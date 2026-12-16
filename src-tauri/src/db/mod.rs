//! DB の種類によらない窓口。
//!
//! コマンド（commands.rs）は `Session` トレイトだけを通して DB を扱い、特定のライブラリ（sqlx など）には触れない。
//! DB ごとの実装は `db/<種類>/` に置き、`DbKind` の値で `test_connection` / `open` が振り分ける。
//!
//! 新しい DB を足すとき：
//! 1. `DbKind` に値を足す（JSON では小文字の名前。接続設定 `connections.json` の `kind` に入る）
//! 2. `db/<種類>/mod.rs` に `test_connection` と、`Session` を実装した型を返す `open` を作る
//! 3. 下の `test_connection` / `open` の `match` に 1 行ずつ足す（足し忘れはコンパイルエラーになる）

pub mod editable;
pub mod mariadb;
pub mod ndjson;
pub mod postgres;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::ssh::SshConfig;

/// 画面に返す行数の上限（超えた分は切り捨て、truncated を立てる）
pub const MAX_ROWS: usize = 5000;
/// 結果の値の合計サイズの上限（超えたら打ち切る。1 行が巨大な BLOB・TEXT でもメモリを抑える）
pub const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;
/// テーブル表示で、長い文字列・バイナリをサーバー側で切り詰める文字数・バイト数
pub const DISPLAY_LIMIT: usize = 1000;
/// 1 ページの最大行数（画面から要求される値の上限）
pub const PAGE_MAX: u64 = 1000;

/// 接続先の DB の種類
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DbKind {
    /// MariaDB（MySQL 互換のプロトコル）。種類を持たない古い接続設定もこれとして読む
    #[default]
    Mariadb,
    /// PostgreSQL。1 つの接続は 1 つのデータベースに入り（接続設定の database。空なら postgres）、
    /// 画面の「データベース」の段にはスキーマを出す（MariaDB のデータベースに当たるのはスキーマのため）
    Postgres,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionConfig {
    pub id: String,
    pub name: String,
    /// DB の種類（v0.19.1 で追加。無ければ MariaDB）
    #[serde(default)]
    pub kind: DbKind,
    /// "production" | "staging" | "development"（ポリシーはフロント側で判定）
    pub environment: String,
    /// DB のホスト。SSH 経由のときは SSH サーバーから見た値
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    /// MariaDB では既定の DB（省略可）。PostgreSQL では接続するデータベース（空なら postgres）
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
    /// 結果を表の中で編集できるときの書き込み先（判定は editable.rs。コマンドが実行後に入れる）
    pub edit: Option<EditTarget>,
}

/// クエリの結果の書き込み先
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditTarget {
    pub database: String,
    pub table: String,
    /// 結果の列（順番どおり）に当たる、テーブルの列名
    pub columns: Vec<String>,
    pub row_key: RowKey,
    pub binary_columns: Vec<String>,
}

/// 画面（JavaScript）の数値で正確に表せない整数（絶対値が 2^53 以上）を、文字列にする。
/// 丸めた値でキーを組み立てると、別の行を変えてしまうため
pub(crate) fn exact_for_js(v: serde_json::Value) -> serde_json::Value {
    const LIMIT: u64 = 1 << 53;
    let too_big = match &v {
        serde_json::Value::Number(n) => {
            n.as_i64().map(i64::unsigned_abs).or_else(|| n.as_u64()).is_some_and(|x| x >= LIMIT)
        }
        _ => false,
    };
    if too_big { serde_json::Value::from(v.to_string()) } else { v }
}

/// 行の特定方法。主キー → NOT NULL の UNIQUE キー → 行の全列のハッシュ、の順に選ぶ
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RowKey {
    /// 主キー（列は順序どおり）
    Primary { columns: Vec<String> },
    /// 主キーがないとき、全列が NOT NULL の UNIQUE キー（列の少ないもの、同数なら名前順）
    Unique { name: String, columns: Vec<String> },
    /// どちらもないとき、行の全列の値から作るハッシュ。
    /// 全列が同じ行が複数あれば、そのうち 1 行だけが変わる（どれでも結果は同じ）
    RowHash,
}

impl RowKey {
    pub fn columns(&self) -> &[String] {
        match self {
            RowKey::Primary { columns } | RowKey::Unique { columns, .. } => columns,
            RowKey::RowHash => &[],
        }
    }
}

/// (インデックス名, 列名, NULL を入れられるか) の並び（インデックス名・列の順）から、行の特定方法を選ぶ。
/// 主キーのインデックス名は "PRIMARY" で渡す（MariaDB の名前。PostgreSQL の実装もこれに合わせて渡す）
pub fn choose_row_key(rows: &[(String, String, bool)]) -> RowKey {
    let mut indexes: BTreeMap<&str, (Vec<String>, bool)> = BTreeMap::new();
    for (index, column, nullable) in rows {
        let e = indexes.entry(index.as_str()).or_insert_with(|| (Vec::new(), true));
        e.0.push(column.clone());
        // NULL を入れられる列を含む UNIQUE キーは、NULL の行を区別できない
        e.1 &= !nullable;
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
    /// バイナリ列の列名。表示は base64 で、表の中では編集できない
    pub binary_columns: Vec<String>,
}

/// 全件の入出力の結果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferResult {
    pub tables: u64,
    pub rows: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    pub name: String,
    /// "PROCEDURE" または "FUNCTION"
    pub kind: String,
}

/// 1 つのデータベースの、テーブル以外のオブジェクト一覧
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectList {
    pub views: Vec<String>,
    pub routines: Vec<Routine>,
    pub triggers: Vec<String>,
    pub events: Vec<String>,
    /// 読めなかった種類のエラー文（その種類の一覧は空）。すべて読めれば空
    pub errors: Vec<String>,
}

/// DB ごとの件数（簡易モードの表示に使う）
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectCounts {
    pub views: u64,
    pub routines: u64,
    pub triggers: u64,
    pub events: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserAccount {
    pub user: String,
    pub host: String,
}

/// 開いている 1 つの接続（中身はプールなど、DB ごとに違う）。コマンドはこのトレイトだけを使う。
///
/// 値の約束（どの DB でも同じにする。画面はこれを前提にしている）
/// - セルの値は JSON：整数・浮動小数は数値（2^53 以上の整数は文字列。`exact_for_js`）、真偽値（PostgreSQL の boolean）は真偽値、バイナリは base64 の文字列、
///   それ以外は文字列、NULL は null
/// - 行の書き込みの値は文字列（None は NULL）で受け取る
/// - エラーは `errcode::coded` の形か、DB の生の文
#[async_trait]
pub trait Session: Send + Sync {
    /// 接続を閉じる（以後は使わない）
    async fn close(&self);

    // ── 一覧・表示 ──
    async fn list_databases(&self) -> Result<Vec<String>, String>;
    async fn list_tables(&self, database: &str) -> Result<Vec<String>, String>;
    /// テーブル・ビューの列名（列の順）。入力補完に使う
    async fn list_columns(&self, database: &str, table: &str) -> Result<Vec<String>, String>;
    /// テーブルの列・キー・バイナリ列（クエリの結果を編集できるかの判定に使う）
    async fn table_shape(&self, database: &str, table: &str) -> Result<editable::TableShape, String>;
    /// SQL を実行する。database が Some ならその DB を選んでから実行する。
    /// 結果は MAX_ROWS・MAX_RESULT_BYTES で打ち切る。セッションの状態は次の処理へ漏らさない
    async fn execute(&self, database: Option<&str>, sql: &str) -> Result<QueryResult, String>;
    /// filter は WHERE の条件（利用者が書いた SQL の式）。列名で書く。件数もこの条件で数える
    async fn fetch_table_page(
        &self,
        database: &str,
        table: &str,
        filter: Option<&str>,
        offset: u64,
        limit: u64,
    ) -> Result<TablePage, String>;

    // ── 行・テーブル ──
    async fn insert_row(
        &self,
        database: &str,
        table: &str,
        values: &BTreeMap<String, Option<String>>,
    ) -> Result<u64, String>;
    /// 一致した行の数を返す（値が変わらなくても一致すれば数える）
    async fn update_row(
        &self,
        database: &str,
        table: &str,
        row: &RowRef,
        values: &BTreeMap<String, Option<String>>,
    ) -> Result<u64, String>;
    async fn delete_row(&self, database: &str, table: &str, row: &RowRef) -> Result<u64, String>;
    async fn drop_table(&self, database: &str, table: &str) -> Result<(), String>;
    async fn truncate_table(&self, database: &str, table: &str) -> Result<(), String>;

    // ── 全件の入出力（NDJSON・ZIP） ──
    async fn export_table(&self, database: &str, table: &str, path: &Path) -> Result<TransferResult, String>;
    /// commit_every 行ごとにコミットする（None か 0 なら全体を 1 トランザクション）
    async fn import_table(
        &self,
        database: &str,
        table: &str,
        path: &Path,
        commit_every: Option<u64>,
    ) -> Result<TransferResult, String>;
    async fn dump_database(&self, database: &str, path: &Path) -> Result<TransferResult, String>;
    async fn restore_database(&self, database: &str, path: &Path) -> Result<TransferResult, String>;

    // ── テーブル以外のオブジェクト ──
    async fn list_objects(&self, database: &str) -> Result<ObjectList, String>;
    async fn count_objects(&self) -> Result<BTreeMap<String, ObjectCounts>, String>;
    /// kind は "view" "procedure" "function" "trigger" "event"
    async fn show_definition(&self, database: &str, kind: &str, name: &str) -> Result<String, String>;
    async fn drop_object(&self, database: &str, kind: &str, name: &str) -> Result<(), String>;

    // ── ユーザーと権限 ──
    async fn list_users(&self) -> Result<Vec<UserAccount>, String>;
    async fn show_grants(&self, user: &str, host: &str) -> Result<Vec<String>, String>;
    async fn create_user(&self, user: &str, host: &str, password: Option<&str>) -> Result<(), String>;
    async fn drop_user(&self, user: &str, host: &str) -> Result<(), String>;
    async fn grant(
        &self,
        user: &str,
        host: &str,
        privileges: &[String],
        object: &str,
        with_grant_option: bool,
    ) -> Result<(), String>;
    async fn revoke(&self, user: &str, host: &str, privileges: &[String], object: &str) -> Result<(), String>;
}

/// 開いている接続。コマンドどうしで共有する
pub type SharedSession = Arc<dyn Session>;

/// 接続テスト（接続は残さない）。サーバーのバージョンの文字列を返す。
/// 接続先（host, port）は呼び出し側で決める（SSH 経由ならトンネルのローカルポート）
pub async fn test_connection(cfg: &ConnectionConfig, host: &str, port: u16) -> Result<String, String> {
    match cfg.kind {
        DbKind::Mariadb => mariadb::test_connection(cfg, host, port).await,
        DbKind::Postgres => postgres::test_connection(cfg, host, port).await,
    }
}

/// 接続を開く
pub async fn open(cfg: &ConnectionConfig, host: &str, port: u16) -> Result<SharedSession, String> {
    match cfg.kind {
        DbKind::Mariadb => Ok(Arc::new(mariadb::open(cfg, host, port).await?)),
        DbKind::Postgres => Ok(Arc::new(postgres::open(cfg, host, port).await?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_defaults_to_mariadb_for_old_configs() {
        // kind の無い古い connections.json も読める
        let old = r#"{"id":"a","name":"a","environment":"development","host":"h","port":3306,
                      "username":"u","password":"","database":null,"tls":false}"#;
        let cfg: ConnectionConfig = serde_json::from_str(old).unwrap();
        assert_eq!(cfg.kind, DbKind::Mariadb);
        assert!(serde_json::to_string(&cfg).unwrap().contains(r#""kind":"mariadb""#));
        let pg: DbKind = serde_json::from_str(r#""postgres""#).unwrap();
        assert_eq!(pg, DbKind::Postgres);
    }

    fn idx(rows: &[(&str, &str, bool)]) -> Vec<(String, String, bool)> {
        rows.iter().map(|(a, b, c)| (a.to_string(), b.to_string(), *c)).collect()
    }

    #[test]
    fn row_key_prefers_primary_then_not_null_unique() {
        let cols = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // 主キーがあれば主キー
        let k = choose_row_key(&idx(&[("PRIMARY", "id", false), ("u", "code", false)]));
        assert_eq!(k, RowKey::Primary { columns: cols(&["id"]) });
        // NULL を入れられる列を含む UNIQUE は使わず、列の少ない NOT NULL の UNIQUE を選ぶ
        let k = choose_row_key(&idx(&[
            ("a_nullable", "x", true),
            ("b_two", "p", false),
            ("b_two", "q", false),
            ("c_one", "r", false),
        ]));
        assert_eq!(k, RowKey::Unique { name: "c_one".into(), columns: cols(&["r"]) });
        // どれもなければ行のハッシュ
        assert_eq!(choose_row_key(&idx(&[("u", "x", true)])), RowKey::RowHash);
        assert_eq!(choose_row_key(&[]), RowKey::RowHash);
    }
}
