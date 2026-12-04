//! MariaDB 接続と値の変換。Tauri コマンドから呼ばれる純粋な DB 層

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use base64::Engine;
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlSslMode};
use sqlx::{Column, Either, MySqlConnection, MySqlPool, Row, TypeInfo, ValueRef};

use crate::ssh::SshConfig;

/// 画面に返す行数の上限（超えた分は切り捨て、truncated を立てる）
pub const MAX_ROWS: usize = 5000;
/// 結果の値の合計サイズの上限（超えたら打ち切る。1 行が巨大な BLOB・TEXT でもメモリを抑える）
const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;
/// テーブル表示で、長い文字列・バイナリをサーバー側で切り詰める文字数・バイト数
pub const DISPLAY_LIMIT: usize = 1000;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionConfig {
    pub id: String,
    pub name: String,
    /// "production" | "staging" | "development"（ポリシーはフロント側で判定）
    pub environment: String,
    /// DB のホスト。SSH 経由のときは SSH サーバーから見た値
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub database: Option<String>,
    pub tls: bool,
    /// None なら直接接続。Some なら SSH トンネル経由
    #[serde(default)]
    pub ssh: Option<SshConfig>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    /// 変更系クエリの影響行数（行を返す文では None）
    pub affected_rows: Option<u64>,
    pub elapsed_ms: u128,
    pub truncated: bool,
}

/// 接続先（host, port）は呼び出し側で決める（SSH 経由ならトンネルのローカルポート）
fn connect_options(cfg: &ConnectionConfig, host: &str, port: u16) -> MySqlConnectOptions {
    let mut opts = MySqlConnectOptions::new()
        .host(host)
        .port(port)
        .username(&cfg.username)
        .password(&cfg.password)
        .ssl_mode(if cfg.tls {
            MySqlSslMode::Required
        } else {
            MySqlSslMode::Disabled
        });
    if let Some(db) = cfg.database.as_deref().filter(|d| !d.is_empty()) {
        opts = opts.database(db);
    }
    opts
}

/// 接続テストとサーバーバージョン取得（プールは作らない）
pub async fn test_connection(cfg: &ConnectionConfig, host: &str, port: u16) -> Result<String, String> {
    let mut conn = tokio::time::timeout(
        CONNECT_TIMEOUT,
        sqlx::Connection::connect_with(&connect_options(cfg, host, port)),
    )
    .await
    .map_err(|_| crate::errcode::coded("dbTimeout", &[]))?
    .map_err(|e| e.to_string())?;

    let version: String = sqlx::query_scalar("SELECT VERSION()")
        .fetch_one(&mut conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(version)
}

/// 接続プールを作る（接続ごとに 1 つ保持する）
pub async fn open_pool(cfg: &ConnectionConfig, host: &str, port: u16) -> Result<MySqlPool, String> {
    MySqlPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(CONNECT_TIMEOUT)
        .connect_with(connect_options(cfg, host, port))
        .await
        .map_err(|e| e.to_string())
}

/// 識別子（データベース名・テーブル名）をバッククォートで囲む
pub fn quote_ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

pub async fn list_databases(pool: &MySqlPool) -> Result<Vec<String>, String> {
    sqlx::query_scalar::<_, String>("SHOW DATABASES")
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())
}

pub async fn list_tables(pool: &MySqlPool, database: &str) -> Result<Vec<String>, String> {
    let sql = format!("SHOW FULL TABLES FROM {}", quote_ident(database));
    let rows = sqlx::query(&sql)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?;
    // 1 列目がテーブル名、2 列目が種別（BASE TABLE / VIEW）
    Ok(rows.iter().map(|r| r.get::<String, _>(0)).collect())
}

/// 指定したデータベースを選択した状態で SQL を実行する。
/// database が None なら接続の既定 DB のまま実行する。
///
/// 使った接続はプールに戻さず閉じる。USE による DB の切り替え、利用者の SQL に含まれる
/// SET・BEGIN・一時テーブルなどのセッションの状態や、打ち切りで読み残した結果が、
/// 次にその接続を使う処理へ漏れるのを防ぐため（DB を選ばずに実行した文が、
/// 直前に別の処理が USE した DB に対して走ってしまう）
pub async fn execute(
    pool: &MySqlPool,
    database: Option<&str>,
    sql: &str,
) -> Result<QueryResult, String> {
    let mut conn = pool.acquire().await.map_err(|e| e.to_string())?.detach();
    let result = execute_on(&mut conn, database, sql).await;
    let _ = sqlx::Connection::close(conn).await;
    result
}

async fn execute_on(
    conn: &mut MySqlConnection,
    database: Option<&str>,
    sql: &str,
) -> Result<QueryResult, String> {
    if let Some(db) = database.filter(|d| !d.is_empty()) {
        let use_sql = format!("USE {}", quote_ident(db));
        sqlx::query(&use_sql)
            .execute(&mut *conn)
            .await
            .map_err(|e| e.to_string())?;
    }
    run_on(conn, sql).await
}

async fn run_on(conn: &mut MySqlConnection, sql: &str) -> Result<QueryResult, String> {
    let started = Instant::now();
    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut affected: Option<u64> = None;
    let mut truncated = false;
    let mut bytes = 0usize;
    // 今の文が行を返したか。行を返す文の終わりにも結果（影響行数 0）が来るので、それは影響行数にしない
    let mut returned_rows = false;

    let mut stream = sqlx::raw_sql(sql).fetch_many(&mut *conn);
    while let Some(item) = stream.try_next().await.map_err(|e| e.to_string())? {
        match item {
            Either::Left(result) => {
                // 変更系の文。複数文の場合は最後の影響行数を採る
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
                // 行数か合計サイズの上限に達したら、残りは読まずに止める
                if rows.len() >= MAX_ROWS || bytes >= MAX_RESULT_BYTES {
                    truncated = true;
                    break;
                }
                let cells: Vec<serde_json::Value> =
                    (0..row.len()).map(|i| decode_cell(&row, i)).collect();
                bytes += cells.iter().map(approx_size).sum::<usize>();
                rows.push(cells);
            }
        }
    }
    drop(stream);

    Ok(QueryResult {
        columns,
        rows,
        affected_rows: affected,
        elapsed_ms: started.elapsed().as_millis(),
        truncated,
    })
}

/// 1 セルの大きさの概算（文字列はバイト数、それ以外は固定値）
fn approx_size(v: &serde_json::Value) -> usize {
    match v {
        serde_json::Value::String(s) => s.len(),
        _ => 8,
    }
}

/// 1 セルを JSON 値に写す。型名で振り分け、読めない型は文字列 → base64 の順に退避する。
///
/// テキストプロトコル（`sqlx::raw_sql`）で読んだ行を前提にする。テキストプロトコルでは
/// DECIMAL・DATETIME などが文字列で届くので、型の照合を飛ばして文字列として読める
/// （バイナリプロトコルの `sqlx::query` では日時が構造体で届き、文字列にならない）
pub(crate) fn decode_cell(row: &sqlx::mysql::MySqlRow, idx: usize) -> serde_json::Value {
    use serde_json::Value;

    let Ok(raw) = row.try_get_raw(idx) else {
        return Value::Null;
    };
    if raw.is_null() {
        return Value::Null;
    }
    let type_name = raw.type_info().name().to_ascii_uppercase();
    drop(raw);

    let is_unsigned = type_name.contains("UNSIGNED");
    let base = type_name.replace(" UNSIGNED", "");

    match base.as_str() {
        // YEAR は sqlx の型の照合で整数として受け付けられないため、照合を飛ばして整数で読む
        "YEAR" => {
            if let Ok(v) = row.try_get_unchecked::<i64, _>(idx) {
                return Value::from(v);
            }
        }
        "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "INTEGER" | "BIGINT" => {
            if is_unsigned {
                if let Ok(v) = row.try_get::<u64, _>(idx) {
                    return Value::from(v);
                }
            } else if let Ok(v) = row.try_get::<i64, _>(idx) {
                return Value::from(v);
            }
        }
        "FLOAT" | "DOUBLE" => {
            if let Ok(v) = row.try_get::<f64, _>(idx) {
                return serde_json::Number::from_f64(v)
                    .map(Value::Number)
                    .unwrap_or(Value::Null);
            }
        }
        // sqlx は照合順序が _bin の文字列列（JSON 型を含む）も BLOB・VARBINARY と名付けるため、
        // 型名では本当のバイナリと見分けられない。中身が文字列として読めれば文字列にする
        "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB" | "BINARY" | "VARBINARY" => {
            if let Ok(v) = row.try_get_unchecked::<Vec<u8>, _>(idx) {
                return match bytes_as_text(&v) {
                    Some(s) => Value::from(s),
                    None => Value::from(base64::engine::general_purpose::STANDARD.encode(&v)),
                };
            }
        }
        // BIT は sqlx の型の照合でバイト列として受け付けられないため、照合を飛ばして読む
        "BIT" => {
            if let Ok(v) = row.try_get_unchecked::<Vec<u8>, _>(idx) {
                return Value::from(base64::engine::general_purpose::STANDARD.encode(v));
            }
        }
        _ => {}
    }

    // 文字列として読めるものは文字列（DECIMAL・DATETIME・JSON・TEXT など）。
    // DECIMAL などは型の照合で String を受け付けないため、照合を飛ばして読む（UTF-8 でなければ失敗する）
    if let Ok(v) = row.try_get_unchecked::<String, _>(idx) {
        return Value::from(v);
    }
    if let Ok(v) = row.try_get_unchecked::<Vec<u8>, _>(idx) {
        return Value::from(base64::engine::general_purpose::STANDARD.encode(v));
    }
    Value::from(format!("<{}>", type_name))
}

/// バイト列が文字列として読めれば返す（正しい UTF-8 で、タブ・改行以外の制御文字を含まない）。
/// 接続は utf8mb4 なので、こうして文字列にした値は、書き戻しても同じバイト列になる
pub(crate) fn bytes_as_text(bytes: &[u8]) -> Option<&str> {
    let s = std::str::from_utf8(bytes).ok()?;
    if s.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r')) {
        return None;
    }
    Some(s)
}

/// 行の特定方法。主キー → NOT NULL の UNIQUE キー → 行の全列のハッシュ、の順に選ぶ
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RowKey {
    /// 主キー（列は順序どおり）
    Primary { columns: Vec<String> },
    /// 主キーがないとき、全列が NOT NULL の UNIQUE キー（列の少ないもの、同数なら名前順）
    Unique { name: String, columns: Vec<String> },
    /// どちらもないとき、行の全列の値から作るハッシュ（`row_hash_expr`）。
    /// 全列が同じ行が複数あれば、そのうち 1 行だけが変わる（どれでも結果は同じ）
    RowHash,
}

impl RowKey {
    fn columns(&self) -> &[String] {
        match self {
            RowKey::Primary { columns } | RowKey::Unique { columns, .. } => columns,
            RowKey::RowHash => &[],
        }
    }
}

/// 画面から送られる、書き込む行の指定。テーブルの RowKey と種類・列が合わなければ拒否する
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RowRef {
    /// キー（主キーか UNIQUE キー）の列と値
    Key { values: BTreeMap<String, Option<String>> },
    /// fetch_table_page が返した行のハッシュ
    Hash { hash: String },
}

/// テーブルの 1 ページ分。total は全件数（ページ送りの上限計算に使う）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TablePage {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub total: u64,
    pub offset: u64,
    pub limit: u64,
    /// 行の特定方法（更新・削除で使う）
    pub row_key: RowKey,
    /// row_key が RowHash のときだけ、各行のハッシュ（rows と同じ順）
    pub row_hashes: Option<Vec<String>>,
    /// バイナリ列（BLOB・BINARY・BIT 系）の列名。表示は base64 で、表の中では編集できない
    pub binary_columns: Vec<String>,
}

/// 1 ページの最大行数（画面から要求される値の上限）
pub const PAGE_MAX: u64 = 1000;

/// 列の型と行の特定方法
struct TableMeta {
    /// 列名と型（SHOW COLUMNS の Field と Type）
    defs: Vec<(String, String)>,
    row_key: RowKey,
}

impl TableMeta {
    fn binary_columns(&self) -> Vec<String> {
        self.defs
            .iter()
            .filter(|(_, ty)| is_binary_type(ty))
            .map(|(n, _)| n.clone())
            .collect()
    }
}

async fn table_meta(conn: &mut MySqlConnection, database: &str, table: &str) -> Result<TableMeta, String> {
    let defs: Vec<(String, String)> = sqlx::query(&format!("SHOW COLUMNS FROM {}", target_of(database, table)))
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .map(|r| (r.get::<String, _>(0), r.get::<String, _>(1)))
        .collect();
    let row_key = row_key(conn, database, table).await?;
    Ok(TableMeta { defs, row_key })
}

/// 行の特定方法を決める（information_schema の一意なインデックスを見る）
async fn row_key(conn: &mut MySqlConnection, database: &str, table: &str) -> Result<RowKey, String> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT CAST(s.INDEX_NAME AS CHAR), CAST(s.COLUMN_NAME AS CHAR), CAST(c.IS_NULLABLE AS CHAR) \
         FROM information_schema.STATISTICS s \
         JOIN information_schema.COLUMNS c \
           ON c.TABLE_SCHEMA = s.TABLE_SCHEMA AND c.TABLE_NAME = s.TABLE_NAME AND c.COLUMN_NAME = s.COLUMN_NAME \
         WHERE s.TABLE_SCHEMA = ? AND s.TABLE_NAME = ? AND s.NON_UNIQUE = 0 \
         ORDER BY s.INDEX_NAME, s.SEQ_IN_INDEX",
    )
    .bind(database)
    .bind(table)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| e.to_string())?;
    Ok(choose_row_key(&rows))
}

/// (インデックス名, 列名, IS_NULLABLE) の並び（インデックス名・列の順）から、行の特定方法を選ぶ
fn choose_row_key(rows: &[(String, String, String)]) -> RowKey {
    let mut indexes: BTreeMap<&str, (Vec<String>, bool)> = BTreeMap::new();
    for (index, column, nullable) in rows {
        let e = indexes.entry(index.as_str()).or_insert_with(|| (Vec::new(), true));
        e.0.push(column.clone());
        // NULL を入れられる列を含む UNIQUE キーは、NULL の行を区別できない
        e.1 &= nullable == "NO";
    }
    if let Some((columns, _)) = indexes.remove("PRIMARY") {
        return RowKey::Primary { columns };
    }
    indexes
        .into_iter()
        .filter(|(_, (_, not_null))| *not_null)
        .min_by(|a, b| a.1 .0.len().cmp(&b.1 .0.len()).then(a.0.cmp(b.0)))
        .map(|(name, (columns, _))| RowKey::Unique { name: name.to_string(), columns })
        .unwrap_or(RowKey::RowHash)
}

/// 行の全列の値から作るハッシュの式。値は格納されたバイト列（CAST AS BINARY）の 16 進で並べ、
/// NULL は '-' にする（16 進には現れないので、NULL と値を取り違えない）
fn row_hash_expr(defs: &[(String, String)]) -> String {
    let parts = defs
        .iter()
        .map(|(n, _)| format!("IFNULL(HEX(CAST({} AS BINARY)), '-')", quote_ident(n)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("MD5(CONCAT_WS(',', {parts}))")
}

/// テーブルの一部を取得する。列名は SHOW COLUMNS で取るため、0 件でも見出しが出る
pub async fn fetch_table_page(
    pool: &MySqlPool,
    database: &str,
    table: &str,
    offset: u64,
    limit: u64,
) -> Result<TablePage, String> {
    let limit = limit.clamp(1, PAGE_MAX);
    let target = target_of(database, table);
    let mut conn = pool.acquire().await.map_err(|e| e.to_string())?;

    let meta = table_meta(&mut conn, database, table).await?;
    let columns: Vec<String> = meta.defs.iter().map(|(n, _)| n.clone()).collect();

    let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {target}"))
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;

    // 長い文字列・バイナリは先頭だけをサーバー側で返す（表示用）。キーの列は切り詰めない（行を指せなくなるため）。
    // バイナリのキーは base64 で返し、更新・削除の条件では FROM_BASE64 で戻す（where_clause）
    let key_columns = meta.row_key.columns();
    let mut select = meta
        .defs
        .iter()
        .map(|(name, ty)| {
            if key_columns.contains(name) {
                if is_binary_type(ty) {
                    let c = quote_ident(name);
                    format!("TO_BASE64({c}) AS {c}")
                } else {
                    quote_ident(name)
                }
            } else {
                display_expr(name, ty)
            }
        })
        .collect::<Vec<_>>();
    let with_hash = meta.row_key == RowKey::RowHash;
    if with_hash {
        select.push(row_hash_expr(&meta.defs));
    }
    // limit・offset は u64 の数値なので文字列に埋め込んでも安全
    let sql = format!("SELECT {} FROM {target} LIMIT {limit} OFFSET {offset}", select.join(", "));
    let mut rows = run_on(&mut conn, &sql).await?.rows;

    // ハッシュは最後の列に付けて読み、行から外す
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

/// SHOW COLUMNS の型がバイナリか（BLOB・BINARY・VARBINARY・BIT）
fn is_binary_type(ty: &str) -> bool {
    let t = ty.to_ascii_lowercase();
    t.contains("blob") || t.contains("binary") || t.starts_with("bit")
}

/// バイナリ列には、表示の base64 を文字列のまま書くと壊れるので、書き込ませない
fn reject_binary(values: &BTreeMap<String, Option<String>>, binary: &[String]) -> Result<(), String> {
    match values.keys().find(|c| binary.contains(c)) {
        Some(c) => Err(crate::errcode::coded("binaryNotEditable", &[c])),
        None => Ok(()),
    }
}

async fn meta_of(pool: &MySqlPool, database: &str, table: &str) -> Result<TableMeta, String> {
    let mut conn = pool.acquire().await.map_err(|e| e.to_string())?;
    table_meta(&mut conn, database, table).await
}

fn target_of(database: &str, table: &str) -> String {
    format!("{}.{}", quote_ident(database), quote_ident(table))
}

/// 値は文字列（None は NULL）で受け取り、プレースホルダでバインドする。
/// 数値列への代入は MariaDB の暗黙変換に任せる（厳格モードなら不正値はエラーになる）
pub async fn insert_row(
    pool: &MySqlPool,
    database: &str,
    table: &str,
    values: &BTreeMap<String, Option<String>>,
) -> Result<u64, String> {
    if values.is_empty() {
        return Err(crate::errcode::coded("valuesRequired", &[]));
    }
    reject_binary(values, &meta_of(pool, database, table).await?.binary_columns())?;
    let cols = values.keys().map(|c| quote_ident(c)).collect::<Vec<_>>().join(", ");
    let marks = vec!["?"; values.len()].join(", ");
    let sql = format!("INSERT INTO {} ({cols}) VALUES ({marks})", target_of(database, table));
    let mut q = sqlx::query(&sql);
    for v in values.values() {
        q = q.bind(v.clone());
    }
    let r = q.execute(pool).await.map_err(|e| e.to_string())?;
    Ok(r.rows_affected())
}

/// 行を特定して更新する。行の指定はテーブルの RowKey に合っていなければ拒否する
pub async fn update_row(
    pool: &MySqlPool,
    database: &str,
    table: &str,
    row: &RowRef,
    values: &BTreeMap<String, Option<String>>,
) -> Result<u64, String> {
    let meta = meta_of(pool, database, table).await?;
    let (wh, key_vals, limit) = row_condition(&meta, row)?;
    if values.is_empty() {
        return Ok(0);
    }
    reject_binary(values, &meta.binary_columns())?;
    let set = values
        .keys()
        .map(|c| format!("{} = ?", quote_ident(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("UPDATE {} SET {set} WHERE {wh}{limit}", target_of(database, table));
    let mut q = sqlx::query(&sql);
    for v in values.values() {
        q = q.bind(v.clone());
    }
    for v in key_vals {
        q = q.bind(v);
    }
    let r = q.execute(pool).await.map_err(|e| e.to_string())?;
    Ok(r.rows_affected())
}

/// 行を特定して削除する
pub async fn delete_row(pool: &MySqlPool, database: &str, table: &str, row: &RowRef) -> Result<u64, String> {
    let meta = meta_of(pool, database, table).await?;
    let (wh, key_vals, limit) = row_condition(&meta, row)?;
    let sql = format!("DELETE FROM {} WHERE {wh}{limit}", target_of(database, table));
    let mut q = sqlx::query(&sql);
    for v in key_vals {
        q = q.bind(v);
    }
    let r = q.execute(pool).await.map_err(|e| e.to_string())?;
    Ok(r.rows_affected())
}

/// 行を指す条件（WHERE の中身、バインドする値、LIMIT の句）。
/// キーで指すときは、送られた列がテーブルのキーの列とちょうど同じでなければ拒否する
/// （一意でない列の組で指すと、複数の行が変わるため）
fn row_condition(meta: &TableMeta, row: &RowRef) -> Result<(String, Vec<Option<String>>, &'static str), String> {
    match (&meta.row_key, row) {
        (RowKey::Primary { columns } | RowKey::Unique { columns, .. }, RowRef::Key { values }) => {
            let same = values.len() == columns.len() && columns.iter().all(|c| values.contains_key(c));
            if !same {
                return Err(crate::errcode::coded("rowKeyMismatch", &[]));
            }
            let (wh, vals) = where_clause(values, &meta.binary_columns());
            Ok((wh, vals, ""))
        }
        (RowKey::RowHash, RowRef::Hash { hash }) => {
            Ok((format!("{} = ?", row_hash_expr(&meta.defs)), vec![Some(hash.clone())], " LIMIT 1"))
        }
        _ => Err(crate::errcode::coded("rowKeyMismatch", &[])),
    }
}

/// キーで行を指す条件。バイナリのキーは画面に base64 で出しているので、FROM_BASE64 で戻して比べる
fn where_clause(key: &BTreeMap<String, Option<String>>, binary: &[String]) -> (String, Vec<Option<String>>) {
    let wh = key
        .keys()
        .map(|c| {
            if binary.contains(c) {
                format!("{} = FROM_BASE64(?)", quote_ident(c))
            } else {
                format!("{} = ?", quote_ident(c))
            }
        })
        .collect::<Vec<_>>()
        .join(" AND ");
    (wh, key.values().cloned().collect())
}

/// テーブルを削除する（DROP TABLE）
pub async fn drop_table(pool: &MySqlPool, database: &str, table: &str) -> Result<(), String> {
    sqlx::query(&format!("DROP TABLE {}", target_of(database, table)))
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// テーブルの全行を削除する（TRUNCATE TABLE。定義は残る）
pub async fn truncate_table(pool: &MySqlPool, database: &str, table: &str) -> Result<(), String> {
    sqlx::query(&format!("TRUNCATE TABLE {}", target_of(database, table)))
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 表示用の列式。長い値は長さだけを示し、短い値はそのまま返す（バイナリは base64 の文字列にする）
fn display_expr(name: &str, ty: &str) -> String {
    let c = quote_ident(name);
    let t = ty.to_ascii_lowercase();
    let body = if is_binary_type(ty) {
        format!("IF(LENGTH({c}) > {DISPLAY_LIMIT}, CONCAT('<', LENGTH({c}), ' bytes>'), TO_BASE64({c}))")
    } else if t.contains("char") || t.contains("text") || t.contains("json") || t.contains("enum") || t.contains("set(") {
        format!("IF(CHAR_LENGTH({c}) > {DISPLAY_LIMIT}, CONCAT(LEFT({c}, {DISPLAY_LIMIT}), '…'), {c})")
    } else {
        return c;
    };
    format!("{body} AS {c}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(rows: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
        rows.iter().map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string())).collect()
    }

    #[test]
    fn row_key_prefers_primary_then_not_null_unique() {
        let cols = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // 主キーがあれば主キー
        let k = choose_row_key(&idx(&[("PRIMARY", "id", "NO"), ("u", "code", "NO")]));
        assert_eq!(k, RowKey::Primary { columns: cols(&["id"]) });
        // NULL を入れられる列を含む UNIQUE は使わず、列の少ない NOT NULL の UNIQUE を選ぶ
        let k = choose_row_key(&idx(&[
            ("a_nullable", "x", "YES"),
            ("b_two", "p", "NO"),
            ("b_two", "q", "NO"),
            ("c_one", "r", "NO"),
        ]));
        assert_eq!(k, RowKey::Unique { name: "c_one".into(), columns: cols(&["r"]) });
        // どれもなければ行のハッシュ
        assert_eq!(choose_row_key(&idx(&[("u", "x", "YES")])), RowKey::RowHash);
        assert_eq!(choose_row_key(&[]), RowKey::RowHash);
    }
}
