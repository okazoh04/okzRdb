//! フロントから `invoke()` で呼ばれるコマンド。ロジックは db.rs / ssh.rs / storage.rs に置く

use std::collections::BTreeMap;

use sqlx::MySqlPool;
use tauri::State;

use crate::db::{self, ConnectionConfig, QueryResult};
use crate::objects::{self, ObjectCounts, ObjectList};
use crate::policy::{self, Level, Op, Policy};
use crate::users::{self, UserAccount};
use crate::ssh;
use crate::state::AppState;
use crate::storage;
use crate::transfer::{self, TransferResult};
use std::path::PathBuf;

/// 操作が「禁止」なら止める。環境は接続 ID からバックエンドが引く（フロントの値は使わない）
async fn enforce(state: &AppState, connection_id: &str, op: Op) -> Result<(), String> {
    let environment = state
        .connections
        .lock()
        .await
        .iter()
        .find(|c| c.id == connection_id)
        .map(|c| c.environment.clone())
        .ok_or_else(|| crate::errcode::coded("connectionNotFound", &[&connection_id]))?;
    let level = state.policy.lock().await.level(&environment, op);
    if level == Level::Block {
        return Err(crate::errcode::coded("policyBlocked", &[&environment, op.key()]));
    }
    Ok(())
}

#[tauri::command]
pub async fn get_policy(state: State<'_, AppState>) -> Result<Policy, String> {
    Ok(state.policy.lock().await.clone())
}

/// ポリシーを保存する。以後の判定はこの値で行う
#[tauri::command]
pub async fn set_policy(state: State<'_, AppState>, policy: Policy) -> Result<(), String> {
    policy::save(&state.data_dir, &policy)?;
    *state.policy.lock().await = policy;
    Ok(())
}

fn not_connected(id: &str) -> String {
    crate::errcode::coded("notConnected", &[id])
}

#[tauri::command]
pub async fn list_connections(state: State<'_, AppState>) -> Result<Vec<ConnectionConfig>, String> {
    Ok(state.connections.lock().await.clone())
}

/// 接続設定を追加・更新して保存する。id が空なら新規に採番する。
/// 更新した接続は開いていたプールとトンネルを閉じる（次回の接続から新しい設定を使う）
#[tauri::command]
pub async fn save_connection(
    state: State<'_, AppState>,
    config: ConnectionConfig,
) -> Result<ConnectionConfig, String> {
    let mut saved = config;
    if saved.id.is_empty() {
        saved.id = uuid::Uuid::new_v4().to_string();
    }
    close_connection(&state, &saved.id).await;

    let mut list = state.connections.lock().await;
    match list.iter_mut().find(|c| c.id == saved.id) {
        Some(existing) => *existing = saved.clone(),
        None => list.push(saved.clone()),
    }
    storage::save(&state.data_dir, &state.key, &list)?;
    Ok(saved)
}

#[tauri::command]
pub async fn remove_connection(
    state: State<'_, AppState>,
    connection_id: String,
) -> Result<(), String> {
    close_connection(&state, &connection_id).await;
    let mut list = state.connections.lock().await;
    list.retain(|c| c.id != connection_id);
    storage::save(&state.data_dir, &state.key, &list)
}

/// 接続テスト（プールは残さず、サーバーバージョンを返す）。保存前の確認に使う
#[tauri::command]
pub async fn test_connection(config: ConnectionConfig) -> Result<String, String> {
    let (host, port, tunnel) = ssh::open_route(&config).await?;
    let result = db::test_connection(&config, &host, port).await;
    drop(tunnel);
    result
}

/// 保存済みの接続設定で接続する。SSH 経由なら先にトンネルを張る。
/// 初回の SSH 接続で見つかったホストキーは、接続設定に記録する
#[tauri::command]
pub async fn connect(state: State<'_, AppState>, connection_id: String) -> Result<(), String> {
    let config = state
        .connections
        .lock()
        .await
        .iter()
        .find(|c| c.id == connection_id)
        .cloned()
        .ok_or_else(|| crate::errcode::coded("connectionNotFound", &[&connection_id]))?;

    let (host, port, tunnel) = ssh::open_route(&config).await?;
    let pool = db::open_pool(&config, &host, port).await?;

    if let (Some(t), Some(ssh_cfg)) = (&tunnel, &config.ssh) {
        if ssh_cfg.host_key_fingerprint.is_none() {
            record_host_key(&state, &connection_id, &t.host_key_fingerprint).await;
        }
    }

    if let Some(old) = state.pools.lock().await.insert(connection_id.clone(), pool) {
        old.close().await;
    }
    match tunnel {
        Some(t) => {
            state.tunnels.lock().await.insert(connection_id, t);
        }
        None => {
            state.tunnels.lock().await.remove(&connection_id);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn disconnect(state: State<'_, AppState>, connection_id: String) -> Result<(), String> {
    close_connection(&state, &connection_id).await;
    Ok(())
}

#[tauri::command]
pub async fn list_databases(
    state: State<'_, AppState>,
    connection_id: String,
) -> Result<Vec<String>, String> {
    let pool = get_pool(&state, &connection_id).await?;
    db::list_databases(&pool).await
}

#[tauri::command]
pub async fn list_tables(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
) -> Result<Vec<String>, String> {
    let pool = get_pool(&state, &connection_id).await?;
    db::list_tables(&pool, &database).await
}

/// テーブルの 1 ページを取得する（閲覧専用。ポリシーの対象外）
#[tauri::command]
pub async fn fetch_table_page(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    table: String,
    offset: u64,
    limit: u64,
) -> Result<db::TablePage, String> {
    let pool = get_pool(&state, &connection_id).await?;
    db::fetch_table_page(&pool, &database, &table, offset, limit).await
}

/// 行を追加する。values は列名と値（None は NULL）。書き込みのポリシーはフロント側で判定する
#[tauri::command]
pub async fn insert_row(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    table: String,
    values: BTreeMap<String, Option<String>>,
) -> Result<u64, String> {
    enforce(&state, &connection_id, Op::InsertRow).await?;
    let pool = get_pool(&state, &connection_id).await?;
    db::insert_row(&pool, &database, &table, &values).await
}

/// 指定した行（キーか行のハッシュ）の、values の列を更新する。対象がなければエラーにする
#[tauri::command]
pub async fn update_row(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    table: String,
    row: db::RowRef,
    values: BTreeMap<String, Option<String>>,
) -> Result<u64, String> {
    enforce(&state, &connection_id, Op::UpdateRow).await?;
    let pool = get_pool(&state, &connection_id).await?;
    let n = db::update_row(&pool, &database, &table, &row, &values).await?;
    // 接続は FOUND_ROWS 付きなので、値が変わらなくても一致した行があれば 1 になる
    if n == 0 && !values.is_empty() {
        return Err(crate::errcode::coded("rowNotFound", &[]));
    }
    Ok(n)
}

/// 指定した行（キーか行のハッシュ）を削除する。対象がなければエラーにする
#[tauri::command]
pub async fn delete_row(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    table: String,
    row: db::RowRef,
) -> Result<u64, String> {
    enforce(&state, &connection_id, Op::DeleteRow).await?;
    let pool = get_pool(&state, &connection_id).await?;
    let n = db::delete_row(&pool, &database, &table, &row).await?;
    if n == 0 {
        return Err(crate::errcode::coded("rowNotFound", &[]));
    }
    Ok(n)
}

/// テーブルを削除する。ポリシーの「テーブル削除」で判定する
#[tauri::command]
pub async fn drop_table(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    table: String,
) -> Result<(), String> {
    enforce(&state, &connection_id, Op::DropTable).await?;
    let pool = get_pool(&state, &connection_id).await?;
    db::drop_table(&pool, &database, &table).await
}

/// テーブルの全行を削除する。ポリシーの「TRUNCATE」で判定する
#[tauri::command]
pub async fn truncate_table(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    table: String,
) -> Result<(), String> {
    enforce(&state, &connection_id, Op::TruncateTable).await?;
    let pool = get_pool(&state, &connection_id).await?;
    db::truncate_table(&pool, &database, &table).await
}

/// テーブルの全件を NDJSON ファイルへ書き出す（件数の上限なし）
#[tauri::command]
pub async fn export_table(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    table: String,
    path: String,
) -> Result<TransferResult, String> {
    let pool = get_pool(&state, &connection_id).await?;
    transfer::export_table(&pool, &database, &table, &PathBuf::from(path)).await
}

/// NDJSON ファイルの全行を、既存のテーブルへ挿入する
#[tauri::command]
pub async fn import_table(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    table: String,
    path: String,
    commit_every: Option<u64>,
) -> Result<TransferResult, String> {
    enforce(&state, &connection_id, Op::ImportTable).await?;
    let pool = get_pool(&state, &connection_id).await?;
    transfer::import_table(&pool, &database, &table, &PathBuf::from(path), commit_every).await
}

/// DB の全テーブルを ZIP（定義とデータ）へ書き出す
#[tauri::command]
pub async fn dump_database(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    path: String,
) -> Result<TransferResult, String> {
    let pool = get_pool(&state, &connection_id).await?;
    transfer::dump_database(&pool, &database, &PathBuf::from(path)).await
}

/// ダンプ（ZIP）から DB を戻す
#[tauri::command]
pub async fn restore_database(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    path: String,
) -> Result<TransferResult, String> {
    enforce(&state, &connection_id, Op::RestoreDatabase).await?;
    let pool = get_pool(&state, &connection_id).await?;
    transfer::restore_database(&pool, &database, &PathBuf::from(path)).await
}

/// DB 内のビュー・ルーチン・トリガー・イベントの一覧（読み取り）
#[tauri::command]
pub async fn list_objects(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
) -> Result<ObjectList, String> {
    let pool = get_pool(&state, &connection_id).await?;
    objects::list_objects(&pool, &database).await
}

/// 全 DB のオブジェクト件数（読み取り）
#[tauri::command]
pub async fn count_objects(
    state: State<'_, AppState>,
    connection_id: String,
) -> Result<BTreeMap<String, ObjectCounts>, String> {
    let pool = get_pool(&state, &connection_id).await?;
    objects::count_objects(&pool).await
}

/// オブジェクトの定義（SHOW CREATE）を読む（読み取り）
#[tauri::command]
pub async fn show_definition(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    kind: String,
    name: String,
) -> Result<String, String> {
    let pool = get_pool(&state, &connection_id).await?;
    objects::show_definition(&pool, &database, &kind, &name).await
}

/// オブジェクト（ビュー・ルーチン・トリガー・イベント）を削除する。ポリシーの「オブジェクトの削除」で判定する
#[tauri::command]
pub async fn drop_object(
    state: State<'_, AppState>,
    connection_id: String,
    database: String,
    kind: String,
    name: String,
) -> Result<(), String> {
    enforce(&state, &connection_id, Op::DropObject).await?;
    let pool = get_pool(&state, &connection_id).await?;
    objects::drop_object(&pool, &database, &kind, &name).await
}

/// サーバーのユーザー一覧（読み取り）
#[tauri::command]
pub async fn list_users(
    state: State<'_, AppState>,
    connection_id: String,
) -> Result<Vec<UserAccount>, String> {
    let pool = get_pool(&state, &connection_id).await?;
    users::list_users(&pool).await
}

/// ユーザーの権限（SHOW GRANTS）を読む（読み取り）
#[tauri::command]
pub async fn show_grants(
    state: State<'_, AppState>,
    connection_id: String,
    user: String,
    host: String,
) -> Result<Vec<String>, String> {
    let pool = get_pool(&state, &connection_id).await?;
    users::show_grants(&pool, &user, &host).await
}

/// アカウントを作る（ポリシーの「アカウントの変更」で判定）
#[tauri::command]
pub async fn create_user(
    state: State<'_, AppState>,
    connection_id: String,
    user: String,
    host: String,
    password: Option<String>,
) -> Result<(), String> {
    enforce(&state, &connection_id, Op::AccountChange).await?;
    let pool = get_pool(&state, &connection_id).await?;
    users::create_user(&pool, &user, &host, password.as_deref()).await
}

#[tauri::command]
pub async fn drop_user(
    state: State<'_, AppState>,
    connection_id: String,
    user: String,
    host: String,
) -> Result<(), String> {
    enforce(&state, &connection_id, Op::AccountChange).await?;
    let pool = get_pool(&state, &connection_id).await?;
    users::drop_user(&pool, &user, &host).await
}

#[tauri::command]
pub async fn grant_privileges(
    state: State<'_, AppState>,
    connection_id: String,
    user: String,
    host: String,
    privileges: Vec<String>,
    object: String,
    with_grant_option: bool,
) -> Result<(), String> {
    enforce(&state, &connection_id, Op::AccountChange).await?;
    let pool = get_pool(&state, &connection_id).await?;
    users::grant(&pool, &user, &host, &privileges, &object, with_grant_option).await
}

#[tauri::command]
pub async fn revoke_privileges(
    state: State<'_, AppState>,
    connection_id: String,
    user: String,
    host: String,
    privileges: Vec<String>,
    object: String,
) -> Result<(), String> {
    enforce(&state, &connection_id, Op::AccountChange).await?;
    let pool = get_pool(&state, &connection_id).await?;
    users::revoke(&pool, &user, &host, &privileges, &object).await
}

/// SQL を実行する。database を指定すると、その DB を選択してから実行する
#[tauri::command]
pub async fn execute_query(
    state: State<'_, AppState>,
    connection_id: String,
    database: Option<String>,
    sql: String,
) -> Result<QueryResult, String> {
    if let Some(op) = policy::sql_operation(&sql) {
        enforce(&state, &connection_id, op).await?;
    }
    let pool = get_pool(&state, &connection_id).await?;
    db::execute(&pool, database.as_deref(), &sql).await
}

/// プールとトンネルを閉じる（トンネルは Drop で止まる）
async fn close_connection(state: &State<'_, AppState>, id: &str) {
    if let Some(pool) = state.pools.lock().await.remove(id) {
        pool.close().await;
    }
    state.tunnels.lock().await.remove(id);
}

async fn record_host_key(state: &State<'_, AppState>, id: &str, fingerprint: &str) {
    let mut list = state.connections.lock().await;
    if let Some(ssh_cfg) = list
        .iter_mut()
        .find(|c| c.id == id)
        .and_then(|c| c.ssh.as_mut())
    {
        ssh_cfg.host_key_fingerprint = Some(fingerprint.to_string());
        if let Err(e) = storage::save(&state.data_dir, &state.key, &list) {
            eprintln!("ホストキーの保存に失敗しました: {e}");
        }
    }
}

async fn get_pool(state: &State<'_, AppState>, id: &str) -> Result<MySqlPool, String> {
    state
        .pools
        .lock()
        .await
        .get(id)
        .cloned()
        .ok_or_else(|| not_connected(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(environment: &str) -> AppState {
        let cfg = ConnectionConfig {
            id: "c1".into(),
            name: "c1".into(),
            environment: environment.into(),
            host: "h".into(),
            port: 3306,
            username: "u".into(),
            password: String::new(),
            database: None,
            tls: false,
            ssh: None,
        };
        AppState::new(std::env::temp_dir(), [0u8; 32], vec![cfg], Policy::default())
    }

    #[tokio::test]
    async fn enforce_uses_environment_of_connection() {
        let prod = state_with("production");
        // 本番の既定：DDL・オブジェクト削除・アカウント変更は禁止、行の更新は警告（止めない）
        for op in [Op::QueryDdl, Op::DropObject, Op::AccountChange, Op::ImportTable, Op::RestoreDatabase] {
            assert!(enforce(&prod, "c1", op).await.is_err(), "{}", op.key());
        }
        // テーブル削除・TRUNCATE は okzMongo のコレクション削除と同じく本番でも警告（バックエンドは止めない）
        for op in [Op::UpdateRow, Op::DropTable, Op::TruncateTable] {
            assert!(enforce(&prod, "c1", op).await.is_ok(), "{}", op.key());
        }

        let dev = state_with("development");
        assert!(enforce(&dev, "c1", Op::QueryDdl).await.is_ok());

        // 知らない接続 ID は止める
        assert!(enforce(&dev, "nope", Op::UpdateRow).await.is_err());
    }
}
