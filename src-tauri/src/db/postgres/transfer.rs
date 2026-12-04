//! PostgreSQL の全件のインポート・エクスポート、スキーマのダンプ・リストア。形式は `db::ndjson` を参照。
//!
//! ダンプの schema/<テーブル>.sql は、カタログから組み立てる簡易な CREATE TABLE
//! （列・型・NOT NULL・既定値・IDENTITY・生成列・主キー・一意・CHECK 制約）。
//! 外部キー・インデックス（主キー・一意以外）・トリガー・権限・パーティションの定義は含まない。
//! テーブル名はスキーマを付けずに書き、リストアでは戻し先のスキーマを search_path にして実行する。

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;

use futures_util::TryStreamExt;
use serde_json::{Map, Value};
use sqlx::postgres::{PgConnection, PgPool};
use sqlx::{Column, Row, TypeInfo};

use super::query::{column_defs, decode_cell, es, quote_ident, target_of, ColumnDef};
use crate::db::ndjson::{self, Commits, Rows};
use crate::db::TransferResult;

/// 1 回の INSERT の値の合計の目安（PostgreSQL のメッセージの上限 1 GiB より十分に小さく）
const BYTE_BUDGET: usize = 64 * 1024 * 1024;

/// テーブルの全行を NDJSON として書く（1 行ずつ流す）
async fn write_table<W: Write>(conn: &mut PgConnection, schema: &str, table: &str, w: &mut W) -> Result<u64, String> {
    let sql = format!("SELECT * FROM {}", target_of(schema, table));
    let mut stream = sqlx::raw_sql(&sql).fetch(&mut *conn);
    let mut n = 0u64;
    while let Some(row) = stream.try_next().await.map_err(es)? {
        let mut obj = Map::new();
        for (i, col) in row.columns().iter().enumerate() {
            let v = if col.type_info().name().eq_ignore_ascii_case("BYTEA") {
                match row.try_get_unchecked::<Option<Vec<u8>>, _>(i).map_err(es)? {
                    Some(bytes) => ndjson::binary_json(&bytes),
                    None => Value::Null,
                }
            } else {
                decode_cell(&row, i)
            };
            obj.insert(col.name().to_string(), v);
        }
        serde_json::to_writer(&mut *w, &Value::Object(obj)).map_err(es)?;
        w.write_all(b"\n").map_err(es)?;
        n += 1;
    }
    Ok(n)
}

/// INSERT に入れる 1 つの値。バイナリはバイト列、それ以外は文字列で送り、列の型に CAST する
enum Bound {
    Bytes(Vec<u8>),
    Text(Option<String>),
}

fn to_bound(v: &Value) -> Bound {
    if let Some(bytes) = ndjson::binary_bytes(v) {
        return Bound::Bytes(bytes);
    }
    Bound::Text(match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        // {"$binary": …} で base64 として読めないものは、その文字列のまま
        Value::Object(o) => match o.get("$binary") {
            Some(Value::String(b)) => Some(b.clone()),
            _ => Some(v.to_string()),
        },
        Value::Array(_) => Some(v.to_string()),
    })
}

/// 入れる先の列（生成列は値を入れられないので除く）と、その CAST の型
struct Dest {
    target: String,
    defs: Vec<ColumnDef>,
}

impl Dest {
    fn insertable<'a>(&self, names: &'a [String]) -> Vec<&'a String> {
        names
            .iter()
            .filter(|n| !self.defs.iter().any(|d| &d.name == *n && d.generated))
            .collect()
    }

    fn cast_type(&self, name: &str) -> Option<&str> {
        self.defs.iter().find(|d| d.name == name).map(|d| d.cast_type.as_str())
    }
}

async fn flush(conn: &mut PgConnection, dest: &Dest, names: &[String], rows: &[Map<String, Value>]) -> Result<u64, String> {
    let cols = dest.insertable(names);
    if cols.is_empty() {
        return Ok(0);
    }
    let col_list = cols.iter().map(|c| quote_ident(c)).collect::<Vec<_>>().join(", ");
    let mut n = 0usize;
    let mut values = Vec::with_capacity(rows.len());
    let mut bound = Vec::with_capacity(rows.len() * cols.len());
    for row in rows {
        let mut marks = Vec::with_capacity(cols.len());
        for c in &cols {
            n += 1;
            let b = to_bound(row.get(*c).unwrap_or(&Value::Null));
            marks.push(match (&b, dest.cast_type(c)) {
                (Bound::Text(_), Some(ty)) => format!("CAST(${n} AS {ty})"),
                _ => format!("${n}"),
            });
            bound.push(b);
        }
        values.push(format!("({})", marks.join(", ")));
    }
    // IDENTITY（GENERATED ALWAYS）の列にも、ファイルの値をそのまま入れる
    let sql = format!(
        "INSERT INTO {} ({col_list}) OVERRIDING SYSTEM VALUE VALUES {}",
        dest.target,
        values.join(", ")
    );
    let mut q = sqlx::query(&sql);
    for b in bound {
        q = match b {
            Bound::Bytes(v) => q.bind(v),
            Bound::Text(v) => q.bind(v),
        };
    }
    Ok(q.execute(&mut *conn).await.map_err(es)?.rows_affected())
}

/// NDJSON を読んで INSERT する。commits が None なら、呼び出し側のトランザクションの中で入れるだけ
async fn import_lines<R: BufRead>(
    conn: &mut PgConnection,
    schema: &str,
    table: &str,
    reader: R,
    mut commits: Option<&mut Commits>,
) -> Result<u64, String> {
    let dest = Dest { target: target_of(schema, table), defs: column_defs(conn, schema, table).await? };
    let mut rows = Rows::new(reader);
    let mut batch: Vec<Map<String, Value>> = Vec::new();
    let mut batch_bytes = 0usize;
    let mut inserted = 0u64;

    while let Some(obj) = rows.next() {
        let obj = obj?;
        let names = rows.columns().unwrap_or_default().to_vec();
        let row_bytes: usize = obj.values().map(ndjson::value_bytes).sum();
        if !batch.is_empty() && batch_bytes + row_bytes > BYTE_BUDGET {
            inserted += flush(conn, &dest, &names, &batch).await?;
            commit_if_due(conn, &mut commits, batch.len() as u64).await?;
            batch.clear();
            batch_bytes = 0;
        }
        batch.push(obj);
        batch_bytes += row_bytes;
        if batch.len() >= ndjson::batch_limit(names.len(), commits.as_deref()) {
            inserted += flush(conn, &dest, &names, &batch).await?;
            commit_if_due(conn, &mut commits, batch.len() as u64).await?;
            batch.clear();
            batch_bytes = 0;
        }
    }
    if let Some(names) = rows.columns() {
        if !batch.is_empty() {
            inserted += flush(conn, &dest, names, &batch).await?;
            if let Some(c) = commits.as_deref_mut() {
                c.pending += batch.len() as u64;
            }
        }
    }
    sync_sequences(conn, schema, table).await?;
    Ok(inserted)
}

/// SERIAL・IDENTITY の列のシーケンスを、入れた値の最大より先に進める
/// （MariaDB の AUTO_INCREMENT と違い、値を指定して入れてもシーケンスは進まないため）
async fn sync_sequences(conn: &mut PgConnection, schema: &str, table: &str) -> Result<(), String> {
    let target = target_of(schema, table);
    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT a.attname::text FROM pg_attribute a \
         WHERE a.attrelid = $1::regclass AND a.attnum > 0 AND NOT a.attisdropped \
           AND pg_get_serial_sequence($1, a.attname) IS NOT NULL",
    )
    .bind(&target)
    .fetch_all(&mut *conn)
    .await
    .map_err(es)?;
    for c in columns {
        let sql = format!(
            "SELECT setval(pg_get_serial_sequence($1, $2), (SELECT coalesce(max({}), 0) + 1 FROM {target}), false)",
            quote_ident(&c)
        );
        sqlx::query(&sql).bind(&target).bind(&c).execute(&mut *conn).await.map_err(es)?;
    }
    Ok(())
}

async fn commit_if_due(conn: &mut PgConnection, commits: &mut Option<&mut Commits>, rows: u64) -> Result<(), String> {
    let Some(c) = commits.as_deref_mut() else { return Ok(()) };
    if c.add(rows) {
        sqlx::query("COMMIT").execute(&mut *conn).await.map_err(es)?;
        c.committed_now();
        sqlx::query("START TRANSACTION").execute(&mut *conn).await.map_err(es)?;
    }
    Ok(())
}

pub async fn export_table(pool: &PgPool, schema: &str, table: &str, path: &Path) -> Result<TransferResult, String> {
    let mut conn = pool.acquire().await.map_err(es)?;
    let mut w = BufWriter::new(File::create(path).map_err(es)?);
    let rows = write_table(&mut conn, schema, table, &mut w).await?;
    w.flush().map_err(es)?;
    Ok(TransferResult { tables: 1, rows })
}

/// NDJSON ファイルを既存のテーブルへ全件挿入する。commit_every 行ごとにコミットする
pub async fn import_table(
    pool: &PgPool,
    schema: &str,
    table: &str,
    path: &Path,
    commit_every: Option<u64>,
) -> Result<TransferResult, String> {
    let file = File::open(path).map_err(es)?;
    let mut commits = Commits::new(commit_every);
    // トランザクションを自分で区切るので、使った接続はプールに戻さず閉じる
    let mut conn = pool.acquire().await.map_err(es)?.detach();
    let result = async {
        sqlx::query("START TRANSACTION").execute(&mut conn).await.map_err(es)?;
        let rows = import_lines(&mut conn, schema, table, BufReader::new(file), Some(&mut commits)).await?;
        sqlx::query("COMMIT").execute(&mut conn).await.map_err(es)?;
        Ok::<u64, String>(rows)
    }
    .await;
    if result.is_err() {
        let _ = sqlx::query("ROLLBACK").execute(&mut conn).await;
    }
    let _ = sqlx::Connection::close(conn).await;
    match result {
        Ok(rows) => Ok(TransferResult { tables: 1, rows }),
        Err(e) => Err(ndjson::import_error(e, &commits)),
    }
}

/// 簡易な CREATE TABLE を組み立てる（モジュールの説明を参照）
async fn create_table_sql(conn: &mut PgConnection, schema: &str, table: &str) -> Result<String, String> {
    let target = target_of(schema, table);
    // 名前・型（修飾つき）・NOT NULL・既定値の式・IDENTITY（a / d / 空）・生成列（s / 空）
    let columns: Vec<(String, String, bool, Option<String>, String, String)> = sqlx::query_as(
        "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod), a.attnotnull, \
                pg_get_expr(d.adbin, d.adrelid), a.attidentity::text, a.attgenerated::text \
         FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
         WHERE a.attrelid = $1::regclass AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum",
    )
    .bind(&target)
    .fetch_all(&mut *conn)
    .await
    .map_err(es)?;
    let constraints: Vec<(String, String)> = sqlx::query_as(
        "SELECT conname::text, pg_get_constraintdef(oid) FROM pg_constraint \
         WHERE conrelid = $1::regclass AND contype IN ('p', 'u', 'c') \
         ORDER BY CASE contype WHEN 'p' THEN 0 WHEN 'u' THEN 1 ELSE 2 END, conname",
    )
    .bind(&target)
    .fetch_all(&mut *conn)
    .await
    .map_err(es)?;

    let mut lines = Vec::new();
    for (name, ty, not_null, default, identity, generated) in columns {
        let mut line = format!("  {} ", quote_ident(&name));
        match (default.as_deref(), identity.as_str(), generated.as_str()) {
            (_, "a", _) => line.push_str(&format!("{ty} GENERATED ALWAYS AS IDENTITY")),
            (_, "d", _) => line.push_str(&format!("{ty} GENERATED BY DEFAULT AS IDENTITY")),
            (Some(expr), _, "s") => line.push_str(&format!("{ty} GENERATED ALWAYS AS ({expr}) STORED")),
            (Some(expr), _, "v") => line.push_str(&format!("{ty} GENERATED ALWAYS AS ({expr}) VIRTUAL")),
            // SERIAL の既定値は元のシーケンスを指すので、SERIAL に戻す（シーケンスはリストアで作られる）
            (Some(expr), _, _) if expr.starts_with("nextval(") && serial_type(&ty).is_some() => {
                line.push_str(serial_type(&ty).unwrap_or_default())
            }
            (Some(expr), _, _) => line.push_str(&format!("{ty} DEFAULT {expr}")),
            (None, _, _) => line.push_str(&ty),
        }
        if not_null {
            line.push_str(" NOT NULL");
        }
        lines.push(line);
    }
    for (name, def) in constraints {
        lines.push(format!("  CONSTRAINT {} {def}", quote_ident(&name)));
    }
    Ok(format!(
        "-- okzRdb (PostgreSQL): simplified definition. Foreign keys, other indexes, triggers and grants are not included.\n\
         CREATE TABLE {} (\n{}\n);\n",
        quote_ident(table),
        lines.join(",\n")
    ))
}

fn serial_type(ty: &str) -> Option<&'static str> {
    match ty {
        "smallint" => Some("smallserial"),
        "integer" => Some("serial"),
        "bigint" => Some("bigserial"),
        _ => None,
    }
}

/// スキーマのテーブルを ZIP にまとめて書き出す（定義とデータ。ビューは対象外）
pub async fn dump_schema(pool: &PgPool, schema: &str, path: &Path) -> Result<TransferResult, String> {
    let mut conn = pool.acquire().await.map_err(es)?;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT c.relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relkind IN ('r', 'p') AND NOT c.relispartition ORDER BY c.relname",
    )
    .bind(schema)
    .fetch_all(&mut *conn)
    .await
    .map_err(es)?;

    let mut zip = zip::ZipWriter::new(BufWriter::new(File::create(path).map_err(es)?));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut total_rows = 0u64;
    for t in &tables {
        let create = create_table_sql(&mut conn, schema, t).await?;
        zip.start_file(format!("schema/{t}.sql"), opts).map_err(es)?;
        zip.write_all(create.as_bytes()).map_err(es)?;
        zip.start_file(format!("data/{t}.ndjson"), opts).map_err(es)?;
        total_rows += write_table(&mut conn, schema, t, &mut zip).await?;
    }
    zip.finish().map_err(es)?;
    Ok(TransferResult { tables: tables.len() as u64, rows: total_rows })
}

/// ダンプ（ZIP）からスキーマへ戻す。テーブルが無ければ定義から作り、データを入れる。全体を 1 トランザクションで行う
pub async fn restore_schema(pool: &PgPool, schema: &str, path: &Path) -> Result<TransferResult, String> {
    let file = File::open(path).map_err(es)?;
    let mut archive = zip::ZipArchive::new(BufReader::new(file)).map_err(es)?;
    let names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).map(|f| f.name().to_string()))
        .collect::<Result<_, _>>()
        .map_err(es)?;
    // search_path を変えるので、使った接続はプールに戻さず閉じる
    let mut conn = pool.acquire().await.map_err(es)?.detach();
    let result = restore_on(&mut conn, schema, &mut archive, &names).await;
    let _ = sqlx::Connection::close(conn).await;
    result
}

async fn restore_on<R: Read + std::io::Seek>(
    conn: &mut PgConnection,
    schema: &str,
    archive: &mut zip::ZipArchive<R>,
    names: &[String],
) -> Result<TransferResult, String> {
    let mut tx = sqlx::Connection::begin(&mut *conn).await.map_err(es)?;
    sqlx::query(&format!("SET LOCAL search_path TO {}", quote_ident(schema)))
        .execute(&mut *tx)
        .await
        .map_err(es)?;

    let mut tables = 0u64;
    for name in names.iter().filter(|n| n.starts_with("schema/") && n.ends_with(".sql")) {
        let table = name.trim_start_matches("schema/").trim_end_matches(".sql");
        let exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
            .bind(target_of(schema, table))
            .fetch_one(&mut *tx)
            .await
            .map_err(es)?;
        if exists {
            continue;
        }
        let mut sql = String::new();
        archive.by_name(name).map_err(es)?.read_to_string(&mut sql).map_err(es)?;
        sqlx::query(&sql).execute(&mut *tx).await.map_err(es)?;
        tables += 1;
    }

    let mut rows = 0u64;
    for name in names.iter().filter(|n| n.starts_with("data/") && n.ends_with(".ndjson")) {
        let table = name.trim_start_matches("data/").trim_end_matches(".ndjson").to_string();
        let entry = archive.by_name(name).map_err(es)?;
        rows += import_lines(&mut tx, schema, &table, BufReader::new(entry), None).await?;
    }
    tx.commit().await.map_err(es)?;
    Ok(TransferResult { tables, rows })
}
