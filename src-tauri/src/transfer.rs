//! 全件のインポート・エクスポート、DB のダンプ・リストア。
//! 形式は NDJSON（1 行 1 件の JSON）。DB ダンプは ZIP に
//!   schema/<テーブル>.sql（SHOW CREATE TABLE）と data/<テーブル>.ndjson を入れる。
//! バイナリ列は {"$binary": "<base64>"} で書く（文字列として書くと戻せないため）。

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;

use base64::Engine;
use futures_util::TryStreamExt;
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::mysql::MySqlArguments;
use sqlx::query::Query;
use sqlx::{Column, MySql, MySqlConnection, MySqlPool, Row, TypeInfo};

use crate::db::{bytes_as_text, decode_cell, quote_ident};

/// 1 回の INSERT に入れる最大の列×行の数（MariaDB のプレースホルダ上限に余裕を持たせる）
const MAX_PLACEHOLDERS: usize = 60_000;
const MAX_BATCH_ROWS: usize = 1000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferResult {
    pub tables: u64,
    pub rows: u64,
}

fn es<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn target(database: &str, table: &str) -> String {
    format!("{}.{}", quote_ident(database), quote_ident(table))
}

fn is_binary_type(type_name: &str) -> bool {
    let t = type_name.to_ascii_uppercase();
    t.contains("BLOB") || t.contains("BINARY") || t == "BIT"
}

/// sqlx は照合順序が _bin の文字列列（JSON 型を含む）も BLOB・VARBINARY と名付ける。
/// 中身が文字列として読めるなら文字列で書く（読み込むと同じバイト列に戻る）。BIT は常にバイナリで書く
fn binary_value(type_name: &str, bytes: Vec<u8>) -> Value {
    if !type_name.eq_ignore_ascii_case("BIT") {
        if let Some(s) = bytes_as_text(&bytes) {
            return Value::from(s);
        }
    }
    let mut m = Map::new();
    m.insert(
        "$binary".to_string(),
        Value::from(base64::engine::general_purpose::STANDARD.encode(bytes)),
    );
    Value::Object(m)
}

/// テーブルの全行を NDJSON として書く。行数の上限はない（1 行ずつ流す）
async fn write_table<W: Write>(
    conn: &mut MySqlConnection,
    database: &str,
    table: &str,
    w: &mut W,
) -> Result<u64, String> {
    let sql = format!("SELECT * FROM {}", target(database, table));
    // 値の読み方（decode_cell）がテキストプロトコル前提なので、raw_sql で読む
    let mut stream = sqlx::raw_sql(&sql).fetch(&mut *conn);
    let mut n = 0u64;
    while let Some(row) = stream.try_next().await.map_err(es)? {
        let mut obj = Map::new();
        for (i, col) in row.columns().iter().enumerate() {
            let v = if is_binary_type(col.type_info().name()) {
                // BIT は型の照合でバイト列として受け付けられないため、照合を飛ばして読む
                match row.try_get_unchecked::<Option<Vec<u8>>, _>(i).map_err(es)? {
                    Some(bytes) => binary_value(col.type_info().name(), bytes),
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

/// JSON の値を、プレースホルダに型どおりバインドする
fn bind_json<'q>(q: Query<'q, MySql, MySqlArguments>, v: &Value) -> Query<'q, MySql, MySqlArguments> {
    match v {
        Value::Null => q.bind(None::<String>),
        Value::Bool(b) => q.bind(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                q.bind(i)
            } else if let Some(u) = n.as_u64() {
                q.bind(u)
            } else {
                q.bind(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => q.bind(s.clone()),
        Value::Object(o) => match o.get("$binary") {
            Some(Value::String(b)) => match base64::engine::general_purpose::STANDARD.decode(b) {
                Ok(bytes) => q.bind(bytes),
                Err(_) => q.bind(b.clone()),
            },
            _ => q.bind(v.to_string()),
        },
        Value::Array(_) => q.bind(v.to_string()),
    }
}

/// バインドしたときの大きさの目安（バイナリは base64 を戻した長さ）
fn value_bytes(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len(),
        Value::Object(o) => match o.get("$binary") {
            Some(Value::String(b)) => b.len() / 4 * 3,
            _ => v.to_string().len(),
        },
        Value::Array(_) => v.to_string().len(),
        _ => 8,
    }
}

async fn flush(
    conn: &mut MySqlConnection,
    target_sql: &str,
    cols: &[String],
    rows: &[Map<String, Value>],
) -> Result<u64, String> {
    let col_list = cols.iter().map(|c| quote_ident(c)).collect::<Vec<_>>().join(", ");
    let one = format!("({})", vec!["?"; cols.len()].join(", "));
    let values = vec![one.as_str(); rows.len()].join(", ");
    let sql = format!("INSERT INTO {target_sql} ({col_list}) VALUES {values}");
    let mut q = sqlx::query(&sql);
    for row in rows {
        for c in cols {
            q = bind_json(q, row.get(c).unwrap_or(&Value::Null));
        }
    }
    let r = q.execute(&mut *conn).await.map_err(es)?;
    Ok(r.rows_affected())
}

/// 途中でコミットするときの状態。every 行ごとに COMMIT して、次のトランザクションを始める
struct Commits {
    every: u64,
    /// コミット済みの行数（途中で失敗したときに、どこまで入ったかを伝える）
    committed: u64,
    pending: u64,
}

/// NDJSON を読んで INSERT する。全行の列名が同じであることを確かめる。
/// commits が None なら、呼び出し側のトランザクションの中で入れるだけ（コミットしない）
async fn import_lines<R: BufRead>(
    conn: &mut MySqlConnection,
    database: &str,
    table: &str,
    reader: R,
    mut commits: Option<&mut Commits>,
) -> Result<u64, String> {
    let dest = target(database, table);
    let mut cols: Option<Vec<String>> = None;
    let mut batch: Vec<Map<String, Value>> = Vec::new();
    let mut batch_bytes = 0usize;
    let mut inserted = 0u64;

    // 1 回の INSERT はサーバーの max_allowed_packet を超えられない。大きな BLOB の行が続いても
    // 超えないよう、その半分を目安にまとめる（1 行だけで超える場合は DB のエラーになる）
    let max_packet: u64 = sqlx::query_scalar("SELECT @@max_allowed_packet")
        .fetch_one(&mut *conn)
        .await
        .map_err(es)?;
    let byte_budget = (max_packet / 2) as usize;

    for (idx, line) in reader.lines().enumerate() {
        let line = line.map_err(es)?;
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(&line)
            .map_err(|e| crate::errcode::coded("jsonLine", &[&(idx + 1).to_string(), &e.to_string()]))?;
        let Value::Object(obj) = v else {
            return Err(crate::errcode::coded("jsonNotObject", &[&(idx + 1).to_string()]));
        };

        let names = match &cols {
            Some(c) => c.clone(),
            None => {
                let c: Vec<String> = obj.keys().cloned().collect();
                cols = Some(c.clone());
                c
            }
        };
        if obj.len() != names.len() || names.iter().any(|k| !obj.contains_key(k)) {
            return Err(crate::errcode::coded("columnMismatch", &[&(idx + 1).to_string()]));
        }

        let row_bytes: usize = obj.values().map(value_bytes).sum();
        if !batch.is_empty() && batch_bytes + row_bytes > byte_budget {
            inserted += flush(conn, &dest, &names, &batch).await?;
            commit_if_due(conn, &mut commits, batch.len() as u64).await?;
            batch.clear();
            batch_bytes = 0;
        }
        batch.push(obj);
        batch_bytes += row_bytes;
        // 途中でコミットするなら、コミットの区切りを越えてまとめない
        let mut limit = (MAX_PLACEHOLDERS / names.len().max(1)).clamp(1, MAX_BATCH_ROWS);
        if let Some(c) = commits.as_deref() {
            limit = limit.min((c.every - c.pending).clamp(1, usize::MAX as u64) as usize);
        }
        if batch.len() >= limit {
            inserted += flush(conn, &dest, &names, &batch).await?;
            commit_if_due(conn, &mut commits, batch.len() as u64).await?;
            batch.clear();
            batch_bytes = 0;
        }
    }

    if let Some(names) = &cols {
        if !batch.is_empty() {
            inserted += flush(conn, &dest, names, &batch).await?;
            if let Some(c) = commits.as_deref_mut() {
                c.pending += batch.len() as u64;
            }
        }
    }
    Ok(inserted)
}

/// 入れた行を数え、区切りに達していればコミットして次のトランザクションを始める
async fn commit_if_due(conn: &mut MySqlConnection, commits: &mut Option<&mut Commits>, rows: u64) -> Result<(), String> {
    let Some(c) = commits.as_deref_mut() else { return Ok(()) };
    c.pending += rows;
    if c.pending >= c.every {
        sqlx::query("COMMIT").execute(&mut *conn).await.map_err(es)?;
        c.committed += c.pending;
        c.pending = 0;
        sqlx::query("START TRANSACTION").execute(&mut *conn).await.map_err(es)?;
    }
    Ok(())
}

/// テーブルを 1 ファイル（NDJSON）に全件書き出す
pub async fn export_table(
    pool: &MySqlPool,
    database: &str,
    table: &str,
    path: &Path,
) -> Result<TransferResult, String> {
    let mut conn = pool.acquire().await.map_err(es)?;
    let file = File::create(path).map_err(es)?;
    let mut w = BufWriter::new(file);
    let rows = write_table(&mut conn, database, table, &mut w).await?;
    w.flush().map_err(es)?;
    Ok(TransferResult { tables: 1, rows })
}

/// NDJSON ファイルを既存のテーブルへ全件挿入する。
/// commit_every 行ごとにコミットする（None か 0 なら全体を 1 つのトランザクションにする）。
/// 途中で失敗したら、最後のコミットより後だけが戻る。コミット済みの行があれば、その数をエラーに含める
pub async fn import_table(
    pool: &MySqlPool,
    database: &str,
    table: &str,
    path: &Path,
    commit_every: Option<u64>,
) -> Result<TransferResult, String> {
    let file = File::open(path).map_err(es)?;
    let every = commit_every.filter(|n| *n > 0).unwrap_or(u64::MAX);
    let mut commits = Commits { every, committed: 0, pending: 0 };

    // トランザクションを自分で区切るので、使った接続はプールに戻さず閉じる（途中の状態を残さない）
    let mut conn = pool.acquire().await.map_err(es)?.detach();
    let result = async {
        sqlx::query("START TRANSACTION").execute(&mut conn).await.map_err(es)?;
        let rows = import_lines(&mut conn, database, table, BufReader::new(file), Some(&mut commits)).await?;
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
        Err(e) if commits.committed > 0 => Err(crate::errcode::coded_with_cause(
            "importPartial",
            &[&commits.committed.to_string()],
            &e,
        )),
        Err(e) => Err(e),
    }
}

/// DB のテーブルを ZIP にまとめて書き出す（テーブル定義とデータ。ビューは対象外）
pub async fn dump_database(
    pool: &MySqlPool,
    database: &str,
    path: &Path,
) -> Result<TransferResult, String> {
    let mut conn = pool.acquire().await.map_err(es)?;
    let tables: Vec<String> = sqlx::query(&format!(
        "SHOW FULL TABLES FROM {} WHERE Table_type = 'BASE TABLE'",
        quote_ident(database)
    ))
    .fetch_all(&mut *conn)
    .await
    .map_err(es)?
    .iter()
    .map(|r| r.get::<String, _>(0))
    .collect();

    let file = File::create(path).map_err(es)?;
    let mut zip = zip::ZipWriter::new(BufWriter::new(file));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    let mut total_rows = 0u64;
    for t in &tables {
        let row = sqlx::query(&format!("SHOW CREATE TABLE {}", target(database, t)))
            .fetch_one(&mut *conn)
            .await
            .map_err(es)?;
        let create: String = row.get(1);
        zip.start_file(format!("schema/{t}.sql"), opts).map_err(es)?;
        zip.write_all(format!("{create};\n").as_bytes()).map_err(es)?;

        zip.start_file(format!("data/{t}.ndjson"), opts).map_err(es)?;
        total_rows += write_table(&mut conn, database, t, &mut zip).await?;
    }
    zip.finish().map_err(es)?;
    Ok(TransferResult {
        tables: tables.len() as u64,
        rows: total_rows,
    })
}

/// ダンプ（ZIP）から DB を戻す。テーブルが無ければ定義から作り、データを入れる
pub async fn restore_database(
    pool: &MySqlPool,
    database: &str,
    path: &Path,
) -> Result<TransferResult, String> {
    let file = File::open(path).map_err(es)?;
    let mut archive = zip::ZipArchive::new(BufReader::new(file)).map_err(es)?;
    let names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).map(|f| f.name().to_string()))
        .collect::<Result<_, _>>()
        .map_err(es)?;

    // USE と FOREIGN_KEY_CHECKS で接続の状態を変えるので、使った接続はプールに戻さず閉じる
    let mut conn = pool.acquire().await.map_err(es)?.detach();
    let result = restore_on(&mut conn, database, &mut archive, &names).await;
    let _ = sqlx::Connection::close(conn).await;
    result
}

async fn restore_on<R: Read + std::io::Seek>(
    conn: &mut MySqlConnection,
    database: &str,
    archive: &mut zip::ZipArchive<R>,
    names: &[String],
) -> Result<TransferResult, String> {
    let mut tx = sqlx::Connection::begin(&mut *conn).await.map_err(es)?;
    sqlx::query(&format!("USE {}", quote_ident(database)))
        .execute(&mut *tx)
        .await
        .map_err(es)?;
    sqlx::query("SET FOREIGN_KEY_CHECKS = 0")
        .execute(&mut *tx)
        .await
        .map_err(es)?;

    let mut tables = 0u64;
    // 1) 定義：無いテーブルだけ作る
    for name in names.iter().filter(|n| n.starts_with("schema/") && n.ends_with(".sql")) {
        let table = name.trim_start_matches("schema/").trim_end_matches(".sql").to_string();
        let exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
        )
        .bind(database)
        .bind(&table)
        .fetch_one(&mut *tx)
        .await
        .map_err(es)?;
        if exists > 0 {
            continue;
        }
        let mut sql = String::new();
        archive
            .by_name(name)
            .map_err(es)?
            .read_to_string(&mut sql)
            .map_err(es)?;
        sqlx::query(&sql).execute(&mut *tx).await.map_err(es)?;
        tables += 1;
    }

    // 2) データ：定義のあるテーブルへ入れる
    let mut rows = 0u64;
    for name in names.iter().filter(|n| n.starts_with("data/") && n.ends_with(".ndjson")) {
        let table = name.trim_start_matches("data/").trim_end_matches(".ndjson").to_string();
        let entry = archive.by_name(name).map_err(es)?;
        rows += import_lines(&mut tx, database, &table, BufReader::new(entry), None).await?;
    }

    sqlx::query("SET FOREIGN_KEY_CHECKS = 1")
        .execute(&mut *tx)
        .await
        .map_err(es)?;
    tx.commit().await.map_err(es)?;
    Ok(TransferResult { tables, rows })
}
