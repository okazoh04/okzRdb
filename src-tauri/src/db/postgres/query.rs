//! PostgreSQL の接続、一覧、SQL の実行、セル値の JSON 化、テーブルの表示と行の書き込み。
//!
//! 画面の「データベース」の段はスキーマ（引数名は schema）。接続は接続設定の database に入る。
//!
//! 値の読み書きの前提
//! - 結果は `sqlx::raw_sql`（シンプルクエリプロトコル）で読む。値はすべて文字列の形で届くので、
//!   型名で数値・真偽値・バイナリに振り分ける（`decode_cell`）
//! - 書き込みの値は文字列でバインドし、`CAST($n AS <列の型>)` で列の型に変える。
//!   PostgreSQL は MariaDB のように文字列を暗黙に数値などへ変えないため。
//!   型は長さなどの修飾を外したもの（`format_type(型, NULL)`）にする。varchar(20) への CAST は
//!   黙って切り詰めるが、修飾なしなら代入のときに長さの検査でエラーになる

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use base64::Engine;
use futures_util::TryStreamExt;
use sqlx::postgres::{PgConnectOptions, PgConnection, PgPool, PgPoolOptions, PgRow, PgSslMode};
use sqlx::{Column, Either, Row, TypeInfo, ValueRef};

pub use crate::db::{
    ConnectionConfig, QueryResult, RowKey, RowRef, TablePage, DISPLAY_LIMIT, MAX_RESULT_BYTES, MAX_ROWS, PAGE_MAX,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// 接続設定の database が空のときに入るデータベース
pub const DEFAULT_DATABASE: &str = "postgres";

pub(crate) fn es<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// 接続先（host, port）は呼び出し側で決める（SSH 経由ならトンネルのローカルポート）
fn connect_options(cfg: &ConnectionConfig, host: &str, port: u16) -> PgConnectOptions {
    let database = cfg
        .database
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .unwrap_or(DEFAULT_DATABASE);
    PgConnectOptions::new()
        .host(host)
        .port(port)
        .username(&cfg.username)
        .password(&cfg.password)
        .database(database)
        .application_name("okzRdb")
        .ssl_mode(if cfg.tls { PgSslMode::Require } else { PgSslMode::Disable })
}

/// 接続テストとサーバーバージョン取得（プールは作らない）
pub async fn test_connection(cfg: &ConnectionConfig, host: &str, port: u16) -> Result<String, String> {
    let mut conn: PgConnection = tokio::time::timeout(
        CONNECT_TIMEOUT,
        sqlx::Connection::connect_with(&connect_options(cfg, host, port)),
    )
    .await
    .map_err(|_| crate::errcode::coded("dbTimeout", &[]))?
    .map_err(es)?;
    let version: String = sqlx::query_scalar("SELECT version()").fetch_one(&mut conn).await.map_err(es)?;
    let _ = sqlx::Connection::close(conn).await;
    Ok(version)
}

/// 接続プールを作る（接続ごとに 1 つ保持する）
pub async fn open_pool(cfg: &ConnectionConfig, host: &str, port: u16) -> Result<PgPool, String> {
    PgPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(CONNECT_TIMEOUT)
        .connect_with(connect_options(cfg, host, port))
        .await
        .map_err(es)
}

/// 識別子を二重引用符で囲む
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// 文字列リテラル。E'…' にして \ と ' をエスケープする（standard_conforming_strings の設定によらない）
pub fn literal(s: &str) -> String {
    format!("E'{}'", s.replace('\\', "\\\\").replace('\'', "''"))
}

pub fn target_of(schema: &str, table: &str) -> String {
    format!("{}.{}", quote_ident(schema), quote_ident(table))
}

/// スキーマの一覧（画面の「データベース」の段）。TOAST と一時スキーマは除く
pub async fn list_schemas(pool: &PgPool) -> Result<Vec<String>, String> {
    sqlx::query_scalar(
        "SELECT nspname::text FROM pg_namespace \
         WHERE nspname NOT LIKE 'pg\\_toast%' AND nspname NOT LIKE 'pg\\_temp\\_%' ORDER BY nspname",
    )
    .fetch_all(pool)
    .await
    .map_err(es)
}

/// スキーマの中のテーブル・ビュー（MariaDB の SHOW FULL TABLES と同じくビューも含む）。
/// パーティションの子テーブルは親にまとめて出さない
pub async fn list_tables(pool: &PgPool, schema: &str) -> Result<Vec<String>, String> {
    sqlx::query_scalar(
        "SELECT c.relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
         ORDER BY c.relname",
    )
    .bind(schema)
    .fetch_all(pool)
    .await
    .map_err(es)
}

/// スキーマを選んだ状態（search_path）で SQL を実行する。schema が None なら接続の既定のまま。
/// 使った接続はプールに戻さず閉じる（search_path や利用者の SET・BEGIN が、次の処理へ漏れないように）
pub async fn execute(pool: &PgPool, schema: Option<&str>, sql: &str) -> Result<QueryResult, String> {
    let mut conn = pool.acquire().await.map_err(es)?.detach();
    let result = execute_on(&mut conn, schema, sql).await;
    let _ = sqlx::Connection::close(conn).await;
    result
}

async fn execute_on(conn: &mut PgConnection, schema: Option<&str>, sql: &str) -> Result<QueryResult, String> {
    if let Some(s) = schema.filter(|s| !s.is_empty()) {
        sqlx::query(&format!("SET search_path TO {}", quote_ident(s)))
            .execute(&mut *conn)
            .await
            .map_err(es)?;
    }
    run_on(conn, sql).await
}

pub(crate) async fn run_on(conn: &mut PgConnection, sql: &str) -> Result<QueryResult, String> {
    let started = Instant::now();
    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut affected: Option<u64> = None;
    let mut truncated = false;
    let mut bytes = 0usize;
    // 今の文が行を返したか。行を返す文の終わりにも結果（行数）が来るので、それは影響行数にしない
    let mut returned_rows = false;

    let mut stream = sqlx::raw_sql(sql).fetch_many(&mut *conn);
    while let Some(item) = stream.try_next().await.map_err(es)? {
        match item {
            Either::Left(result) => {
                if returned_rows {
                    returned_rows = false;
                } else {
                    affected = Some(result.rows_affected());
                }
            }
            Either::Right(row) => {
                if columns.is_empty() {
                    columns = row.columns().iter().map(|c| c.name().to_string()).collect();
                }
                affected = None;
                returned_rows = true;
                if rows.len() >= MAX_ROWS || bytes >= MAX_RESULT_BYTES {
                    truncated = true;
                    break;
                }
                let cells: Vec<serde_json::Value> = (0..row.len()).map(|i| crate::db::exact_for_js(decode_cell(&row, i))).collect();
                bytes += cells
                    .iter()
                    .map(|v| match v {
                        serde_json::Value::String(s) => s.len(),
                        _ => 8,
                    })
                    .sum::<usize>();
                rows.push(cells);
            }
        }
    }
    drop(stream);

    Ok(QueryResult { columns, rows, affected_rows: affected, elapsed_ms: started.elapsed().as_millis(), truncated, edit: None })
}

/// 1 セルを JSON 値に写す。テキスト形式（raw_sql）で読んだ行が前提。
/// 整数・浮動小数は数値、boolean は真偽値、bytea は base64、それ以外は文字列
pub(crate) fn decode_cell(row: &PgRow, idx: usize) -> serde_json::Value {
    use serde_json::Value;

    let Ok(raw) = row.try_get_raw(idx) else {
        return Value::Null;
    };
    if raw.is_null() {
        return Value::Null;
    }
    let type_name = raw.type_info().name().to_ascii_uppercase();
    drop(raw);

    match type_name.as_str() {
        "INT2" | "INT4" | "INT8" => {
            if let Ok(v) = row.try_get_unchecked::<i64, _>(idx) {
                return Value::from(v);
            }
        }
        "FLOAT4" | "FLOAT8" => {
            // NaN・Infinity は JSON の数値にできないので、文字列のまま返す（下へ）
            if let Some(n) = row
                .try_get_unchecked::<f64, _>(idx)
                .ok()
                .and_then(serde_json::Number::from_f64)
            {
                return Value::Number(n);
            }
        }
        "BOOL" => {
            if let Ok(v) = row.try_get_unchecked::<String, _>(idx) {
                return Value::Bool(v == "t");
            }
        }
        "BYTEA" => {
            if let Ok(v) = row.try_get_unchecked::<Vec<u8>, _>(idx) {
                return Value::from(base64::engine::general_purpose::STANDARD.encode(v));
            }
        }
        _ => {}
    }
    if let Ok(v) = row.try_get_unchecked::<String, _>(idx) {
        return Value::from(v);
    }
    Value::from(format!("<{type_name}>"))
}

/// 1 列の定義
pub(crate) struct ColumnDef {
    pub name: String,
    /// CAST に使う型（長さなどの修飾なし。例: character varying, integer[]）
    pub cast_type: String,
    /// 型の内部名（int4・bytea など。ドメインはその元の型）
    pub base: String,
    /// GENERATED ALWAYS AS (…) STORED の列（値を入れられない）
    pub generated: bool,
}

impl ColumnDef {
    pub fn is_binary(&self) -> bool {
        self.base == "bytea"
    }

    /// 画面に数値・真偽値で出す型（表示で文字列に変えない）
    fn is_plain(&self) -> bool {
        matches!(self.base.as_str(), "int2" | "int4" | "int8" | "float4" | "float8" | "bool")
    }
}

/// テーブルの列の定義（列の順）
pub(crate) async fn column_defs(conn: &mut PgConnection, schema: &str, table: &str) -> Result<Vec<ColumnDef>, String> {
    let rows: Vec<(String, String, String, bool)> = sqlx::query_as(
        "SELECT a.attname::text, format_type(a.atttypid, NULL), \
                (CASE WHEN t.typtype = 'd' THEN bt.typname ELSE t.typname END)::text, \
                a.attgenerated <> '' \
         FROM pg_attribute a \
         JOIN pg_type t ON t.oid = a.atttypid \
         LEFT JOIN pg_type bt ON bt.oid = t.typbasetype \
         WHERE a.attrelid = $1::regclass AND a.attnum > 0 AND NOT a.attisdropped \
         ORDER BY a.attnum",
    )
    .bind(target_of(schema, table))
    .fetch_all(&mut *conn)
    .await
    .map_err(es)?;
    Ok(rows
        .into_iter()
        .map(|(name, cast_type, base, generated)| ColumnDef { name, cast_type, base, generated })
        .collect())
}

/// テーブル・ビューの列名（列の順）
pub async fn list_columns(pool: &PgPool, schema: &str, table: &str) -> Result<Vec<String>, String> {
    let mut conn = pool.acquire().await.map_err(es)?;
    Ok(column_defs(&mut conn, schema, table).await?.into_iter().map(|d| d.name).collect())
}

/// 列の型と行の特定方法
struct TableMeta {
    defs: Vec<ColumnDef>,
    row_key: RowKey,
}

impl TableMeta {
    fn binary_columns(&self) -> Vec<String> {
        self.defs.iter().filter(|d| d.is_binary()).map(|d| d.name.clone()).collect()
    }

    fn def(&self, name: &str) -> Option<&ColumnDef> {
        self.defs.iter().find(|d| d.name == name)
    }

    /// 値を列の型に変える式。知らない列はそのまま（DB が「列がない」エラーを返す）
    fn cast(&self, column: &str, n: usize) -> String {
        match self.def(column) {
            Some(d) => format!("CAST(${n} AS {})", d.cast_type),
            None => format!("${n}"),
        }
    }
}

async fn table_meta(conn: &mut PgConnection, schema: &str, table: &str) -> Result<TableMeta, String> {
    let defs = column_defs(conn, schema, table).await?;
    // 一意なインデックスの列（式・条件付きのインデックスは行を指せないので除く）。主キーは名前を PRIMARY にする
    let rows: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT CASE WHEN i.indisprimary THEN 'PRIMARY' ELSE ci.relname::text END, a.attname::text, NOT a.attnotnull \
         FROM pg_index i \
         JOIN pg_class ci ON ci.oid = i.indexrelid \
         CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
         JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum \
         WHERE i.indrelid = $1::regclass AND i.indisunique AND i.indpred IS NULL AND i.indexprs IS NULL \
         ORDER BY 1, k.ord",
    )
    .bind(target_of(schema, table))
    .fetch_all(&mut *conn)
    .await
    .map_err(es)?;
    Ok(TableMeta { defs, row_key: crate::db::choose_row_key(&rows) })
}

/// 行の全列の値から作るハッシュの式。各列は文字列表現の md5、NULL は '-'（16 進には現れない）
fn row_hash_expr(defs: &[ColumnDef]) -> String {
    let parts = defs
        .iter()
        .map(|d| format!("coalesce(md5({}::text), '-')", quote_ident(&d.name)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("md5(concat_ws(',', {parts}))")
}

/// bytea を改行なしの base64 にする（encode は 76 文字ごとに改行を入れる）
fn base64_expr(c: &str) -> String {
    format!("translate(encode({c}, 'base64'), E'\\n', '')")
}

/// 表示用の列式。長い値は先頭だけにする（バイナリは長さだけを示す）
fn display_expr(d: &ColumnDef) -> String {
    let c = quote_ident(&d.name);
    if d.is_plain() {
        return c;
    }
    let body = if d.is_binary() {
        format!(
            "CASE WHEN octet_length({c}) > {DISPLAY_LIMIT} THEN '<' || octet_length({c}) || ' bytes>' ELSE {} END",
            base64_expr(&c)
        )
    } else {
        format!(
            "CASE WHEN char_length({c}::text) > {DISPLAY_LIMIT} THEN left({c}::text, {DISPLAY_LIMIT}) || '…' ELSE {c}::text END"
        )
    };
    format!("{body} AS {c}")
}

/// テーブルの一部を取得する。キーがあればキーの順に並べる
/// （PostgreSQL は更新した行の物理的な位置が変わるため、並べないと編集した行がページの間を動く）
pub async fn fetch_table_page(
    pool: &PgPool,
    schema: &str,
    table: &str,
    filter: Option<&str>,
    offset: u64,
    limit: u64,
) -> Result<TablePage, String> {
    let limit = limit.clamp(1, PAGE_MAX);
    let cond = crate::policy::where_clause(filter, crate::db::DbKind::Postgres)?;
    let target = target_of(schema, table);
    let mut conn = pool.acquire().await.map_err(es)?;

    let meta = table_meta(&mut conn, schema, table).await?;
    let columns: Vec<String> = meta.defs.iter().map(|d| d.name.clone()).collect();

    // 件数はプリペアドステートメントで数える。複数の文はここでサーバーも拒否する（下の raw_sql へ進まない）
    let total: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {target}{cond}"))
        .fetch_one(&mut *conn)
        .await
        .map_err(es)?;

    let key_columns = meta.row_key.columns();
    let mut select = meta
        .defs
        .iter()
        .map(|d| {
            let c = quote_ident(&d.name);
            if key_columns.contains(&d.name) {
                // キーの列は切り詰めない（行を指せなくなるため）。バイナリは base64 にして、条件で decode する
                if d.is_binary() {
                    format!("{} AS {c}", base64_expr(&c))
                } else {
                    c
                }
            } else {
                display_expr(d)
            }
        })
        .collect::<Vec<_>>();
    let with_hash = meta.row_key == RowKey::RowHash;
    if with_hash {
        select.push(row_hash_expr(&meta.defs));
    }
    let order = if key_columns.is_empty() {
        String::new()
    } else {
        format!(" ORDER BY {}", key_columns.iter().map(|c| quote_ident(c)).collect::<Vec<_>>().join(", "))
    };
    let sql = format!("SELECT {} FROM {target}{cond}{order} LIMIT {limit} OFFSET {offset}", select.join(", "));
    let mut rows = run_on(&mut conn, &sql).await?.rows;

    let row_hashes = with_hash.then(|| {
        rows.iter_mut()
            .map(|r| r.pop().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default())
            .collect()
    });

    Ok(TablePage {
        columns,
        rows,
        total: total.max(0) as u64,
        offset,
        limit,
        binary_columns: meta.binary_columns(),
        row_key: meta.row_key,
        row_hashes,
    })
}

/// バイナリ列には、表示の base64 を文字列のまま書くと壊れるので、書き込ませない
fn reject_binary(values: &BTreeMap<String, Option<String>>, meta: &TableMeta) -> Result<(), String> {
    match values.keys().find(|c| meta.def(c).is_some_and(ColumnDef::is_binary)) {
        Some(c) => Err(crate::errcode::coded("binaryNotEditable", &[c])),
        None => Ok(()),
    }
}

pub async fn table_shape(pool: &PgPool, schema: &str, table: &str) -> Result<crate::db::editable::TableShape, String> {
    let meta = meta_of(pool, schema, table).await?;
    Ok(crate::db::editable::TableShape {
        columns: meta.defs.iter().map(|d| d.name.clone()).collect(),
        binary_columns: meta.binary_columns(),
        row_key: meta.row_key,
    })
}

async fn meta_of(pool: &PgPool, schema: &str, table: &str) -> Result<TableMeta, String> {
    let mut conn = pool.acquire().await.map_err(es)?;
    table_meta(&mut conn, schema, table).await
}

pub async fn insert_row(
    pool: &PgPool,
    schema: &str,
    table: &str,
    values: &BTreeMap<String, Option<String>>,
) -> Result<u64, String> {
    if values.is_empty() {
        let sql = format!("INSERT INTO {} DEFAULT VALUES", target_of(schema, table));
        return Ok(sqlx::query(&sql).execute(pool).await.map_err(es)?.rows_affected());
    }
    let meta = meta_of(pool, schema, table).await?;
    reject_binary(values, &meta)?;
    let cols = values.keys().map(|c| quote_ident(c)).collect::<Vec<_>>().join(", ");
    let marks = values.keys().enumerate().map(|(i, c)| meta.cast(c, i + 1)).collect::<Vec<_>>().join(", ");
    let sql = format!("INSERT INTO {} ({cols}) VALUES ({marks})", target_of(schema, table));
    let mut q = sqlx::query(&sql);
    for v in values.values() {
        q = q.bind(v.clone());
    }
    Ok(q.execute(pool).await.map_err(es)?.rows_affected())
}

/// 行を特定して更新する。PostgreSQL は値が変わらなくても一致した行を数える
pub async fn update_row(
    pool: &PgPool,
    schema: &str,
    table: &str,
    row: &RowRef,
    values: &BTreeMap<String, Option<String>>,
) -> Result<u64, String> {
    let meta = meta_of(pool, schema, table).await?;
    if values.is_empty() {
        row_condition(&meta, row, 1, schema, table)?;
        return Ok(0);
    }
    reject_binary(values, &meta)?;
    let set = values
        .keys()
        .enumerate()
        .map(|(i, c)| format!("{} = {}", quote_ident(c), meta.cast(c, i + 1)))
        .collect::<Vec<_>>()
        .join(", ");
    let (wh, key_vals) = row_condition(&meta, row, values.len() + 1, schema, table)?;
    let sql = format!("UPDATE {} SET {set} WHERE {wh}", target_of(schema, table));
    let mut q = sqlx::query(&sql);
    for v in values.values() {
        q = q.bind(v.clone());
    }
    for v in key_vals {
        q = q.bind(v);
    }
    Ok(q.execute(pool).await.map_err(es)?.rows_affected())
}

pub async fn delete_row(pool: &PgPool, schema: &str, table: &str, row: &RowRef) -> Result<u64, String> {
    let meta = meta_of(pool, schema, table).await?;
    let (wh, key_vals) = row_condition(&meta, row, 1, schema, table)?;
    let sql = format!("DELETE FROM {} WHERE {wh}", target_of(schema, table));
    let mut q = sqlx::query(&sql);
    for v in key_vals {
        q = q.bind(v);
    }
    Ok(q.execute(pool).await.map_err(es)?.rows_affected())
}

/// 行を指す条件（WHERE の中身とバインドする値）。プレースホルダは $first から振る。
/// キーで指すときは、送られた列がテーブルのキーの列とちょうど同じでなければ拒否する。
/// ハッシュで指すときは、一致する行のうち 1 行だけを ctid で指す（UPDATE・DELETE に LIMIT が無いため）
fn row_condition(
    meta: &TableMeta,
    row: &RowRef,
    first: usize,
    schema: &str,
    table: &str,
) -> Result<(String, Vec<Option<String>>), String> {
    match (&meta.row_key, row) {
        (RowKey::Primary { columns } | RowKey::Unique { columns, .. }, RowRef::Key { values }) => {
            let same = values.len() == columns.len() && columns.iter().all(|c| values.contains_key(c));
            if !same {
                return Err(crate::errcode::coded("rowKeyMismatch", &[]));
            }
            let wh = values
                .keys()
                .enumerate()
                .map(|(i, c)| {
                    let n = first + i;
                    if meta.def(c).is_some_and(ColumnDef::is_binary) {
                        format!("{} = decode(${n}, 'base64')", quote_ident(c))
                    } else {
                        format!("{} = {}", quote_ident(c), meta.cast(c, n))
                    }
                })
                .collect::<Vec<_>>()
                .join(" AND ");
            Ok((wh, values.values().cloned().collect()))
        }
        (RowKey::RowHash, RowRef::Hash { hash }) => Ok((
            format!(
                "ctid = (SELECT ctid FROM {} WHERE {} = ${first} LIMIT 1)",
                target_of(schema, table),
                row_hash_expr(&meta.defs)
            ),
            vec![Some(hash.clone())],
        )),
        _ => Err(crate::errcode::coded("rowKeyMismatch", &[])),
    }
}

pub async fn drop_table(pool: &PgPool, schema: &str, table: &str) -> Result<(), String> {
    sqlx::query(&format!("DROP TABLE {}", target_of(schema, table)))
        .execute(pool)
        .await
        .map_err(es)?;
    Ok(())
}

pub async fn truncate_table(pool: &PgPool, schema: &str, table: &str) -> Result<(), String> {
    sqlx::query(&format!("TRUNCATE TABLE {}", target_of(schema, table)))
        .execute(pool)
        .await
        .map_err(es)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(quote_ident(r#"a"b"#), r#""a""b""#);
        assert_eq!(target_of("s", "t"), r#""s"."t""#);
        assert_eq!(literal(r"o'b\c"), r"E'o''b\\c'");
    }
}
