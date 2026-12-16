//! PostgreSQL の実装（sqlx の postgres ドライバー）。
//!
//! 1 つの接続は 1 つのデータベースに入る。`Session` の引数の database はスキーマとして扱う
//! （MariaDB のデータベースに当たるのが PostgreSQL のスキーマのため。画面のツリーの 2 段目もスキーマ）。
//!
//! - `query`    接続、スキーマとテーブルの一覧、SQL の実行、セル値の JSON 化、テーブルの表示と行の書き込み
//! - `transfer` NDJSON の全件入出力、スキーマのダンプ・リストア（ZIP。定義は簡易な CREATE TABLE）
//! - `objects`  ビュー・関数・プロシージャ・トリガー
//! - `users`    ロールと権限（host は使わない）

pub mod objects;
pub mod query;
pub mod transfer;
pub mod users;

use std::collections::BTreeMap;
use std::path::Path;

use async_trait::async_trait;
use sqlx::postgres::PgPool;

use crate::db::{
    ConnectionConfig, ObjectCounts, ObjectList, QueryResult, RowRef, Session, TablePage, TransferResult,
    UserAccount,
};

pub use query::test_connection;

/// PostgreSQL への接続（接続ごとに 1 つのプール）
pub struct Postgres {
    pool: PgPool,
}

pub async fn open(cfg: &ConnectionConfig, host: &str, port: u16) -> Result<Postgres, String> {
    Ok(Postgres { pool: query::open_pool(cfg, host, port).await? })
}

#[async_trait]
impl Session for Postgres {
    async fn close(&self) {
        self.pool.close().await;
    }

    async fn list_databases(&self) -> Result<Vec<String>, String> {
        query::list_schemas(&self.pool).await
    }

    async fn list_tables(&self, database: &str) -> Result<Vec<String>, String> {
        query::list_tables(&self.pool, database).await
    }

    async fn list_columns(&self, database: &str, table: &str) -> Result<Vec<String>, String> {
        query::list_columns(&self.pool, database, table).await
    }

    async fn table_shape(&self, database: &str, table: &str) -> Result<crate::db::editable::TableShape, String> {
        query::table_shape(&self.pool, database, table).await
    }

    async fn execute(&self, database: Option<&str>, sql: &str) -> Result<QueryResult, String> {
        query::execute(&self.pool, database, sql).await
    }

    async fn fetch_table_page(
        &self,
        database: &str,
        table: &str,
        filter: Option<&str>,
        offset: u64,
        limit: u64,
    ) -> Result<TablePage, String> {
        query::fetch_table_page(&self.pool, database, table, filter, offset, limit).await
    }

    async fn insert_row(
        &self,
        database: &str,
        table: &str,
        values: &BTreeMap<String, Option<String>>,
    ) -> Result<u64, String> {
        query::insert_row(&self.pool, database, table, values).await
    }

    async fn update_row(
        &self,
        database: &str,
        table: &str,
        row: &RowRef,
        values: &BTreeMap<String, Option<String>>,
    ) -> Result<u64, String> {
        query::update_row(&self.pool, database, table, row, values).await
    }

    async fn delete_row(&self, database: &str, table: &str, row: &RowRef) -> Result<u64, String> {
        query::delete_row(&self.pool, database, table, row).await
    }

    async fn drop_table(&self, database: &str, table: &str) -> Result<(), String> {
        query::drop_table(&self.pool, database, table).await
    }

    async fn truncate_table(&self, database: &str, table: &str) -> Result<(), String> {
        query::truncate_table(&self.pool, database, table).await
    }

    async fn export_table(&self, database: &str, table: &str, path: &Path) -> Result<TransferResult, String> {
        transfer::export_table(&self.pool, database, table, path).await
    }

    async fn import_table(
        &self,
        database: &str,
        table: &str,
        path: &Path,
        commit_every: Option<u64>,
    ) -> Result<TransferResult, String> {
        transfer::import_table(&self.pool, database, table, path, commit_every).await
    }

    async fn dump_database(&self, database: &str, path: &Path) -> Result<TransferResult, String> {
        transfer::dump_schema(&self.pool, database, path).await
    }

    async fn restore_database(&self, database: &str, path: &Path) -> Result<TransferResult, String> {
        transfer::restore_schema(&self.pool, database, path).await
    }

    async fn list_objects(&self, database: &str) -> Result<ObjectList, String> {
        objects::list_objects(&self.pool, database).await
    }

    async fn count_objects(&self) -> Result<BTreeMap<String, ObjectCounts>, String> {
        objects::count_objects(&self.pool).await
    }

    async fn show_definition(&self, database: &str, kind: &str, name: &str) -> Result<String, String> {
        objects::show_definition(&self.pool, database, kind, name).await
    }

    async fn drop_object(&self, database: &str, kind: &str, name: &str) -> Result<(), String> {
        objects::drop_object(&self.pool, database, kind, name).await
    }

    async fn list_users(&self) -> Result<Vec<UserAccount>, String> {
        users::list_users(&self.pool).await
    }

    async fn show_grants(&self, user: &str, host: &str) -> Result<Vec<String>, String> {
        let _ = host;
        users::show_grants(&self.pool, user).await
    }

    async fn create_user(&self, user: &str, host: &str, password: Option<&str>) -> Result<(), String> {
        let _ = host;
        users::create_user(&self.pool, user, password).await
    }

    async fn drop_user(&self, user: &str, host: &str) -> Result<(), String> {
        let _ = host;
        users::drop_user(&self.pool, user).await
    }

    async fn grant(
        &self,
        user: &str,
        host: &str,
        privileges: &[String],
        object: &str,
        with_grant_option: bool,
    ) -> Result<(), String> {
        let _ = host;
        users::grant(&self.pool, user, privileges, object, with_grant_option).await
    }

    async fn revoke(&self, user: &str, host: &str, privileges: &[String], object: &str) -> Result<(), String> {
        let _ = host;
        users::revoke(&self.pool, user, privileges, object).await
    }
}
