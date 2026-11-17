//! フロントから `invoke()` で呼ばれるコマンド。ロジックは db.rs / storage.rs に置く

use sqlx::MySqlPool;
use tauri::State;

use crate::db::{self, ConnectionConfig, QueryResult};
use crate::state::AppState;
use crate::storage;

fn not_connected(id: &str) -> String {
    format!("接続 {id} は開かれていません")
}

#[tauri::command]
pub async fn list_connections(state: State<'_, AppState>) -> Result<Vec<ConnectionConfig>, String> {
    Ok(state.connections.lock().await.clone())
}

/// 接続設定を追加・更新して保存する。id が空なら新規に採番する。
/// 更新した接続は開いていたプールを閉じる（次回の接続から新しい設定を使う）
#[tauri::command]
pub async fn save_connection(
    state: State<'_, AppState>,
    config: ConnectionConfig,
) -> Result<ConnectionConfig, String> {
    let mut saved = config;
    if saved.id.is_empty() {
        saved.id = uuid::Uuid::new_v4().to_string();
    }

    if let Some(pool) = state.pools.lock().await.remove(&saved.id) {
        pool.close().await;
    }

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
    if let Some(pool) = state.pools.lock().await.remove(&connection_id) {
        pool.close().await;
    }
    let mut list = state.connections.lock().await;
    list.retain(|c| c.id != connection_id);
    storage::save(&state.data_dir, &state.key, &list)
}

/// 接続テスト（プールは作らず、サーバーバージョンを返す）。保存前の確認に使う
#[tauri::command]
pub async fn test_connection(config: ConnectionConfig) -> Result<String, String> {
    db::test_connection(&config).await
}

/// 保存済みの接続設定で接続し、プールを保持する
#[tauri::command]
pub async fn connect(state: State<'_, AppState>, connection_id: String) -> Result<(), String> {
    let config = state
        .connections
        .lock()
        .await
        .iter()
        .find(|c| c.id == connection_id)
        .cloned()
        .ok_or_else(|| format!("接続 {connection_id} が見つかりません"))?;

    let pool = db::open_pool(&config).await?;
    let old = state.pools.lock().await.insert(connection_id, pool);
    if let Some(old) = old {
        old.close().await;
    }
    Ok(())
}

#[tauri::command]
pub async fn disconnect(state: State<'_, AppState>, connection_id: String) -> Result<(), String> {
    if let Some(pool) = state.pools.lock().await.remove(&connection_id) {
        pool.close().await;
    }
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

/// SQL を実行する。database を指定すると、その DB を選択してから実行する
#[tauri::command]
pub async fn execute_query(
    state: State<'_, AppState>,
    connection_id: String,
    database: Option<String>,
    sql: String,
) -> Result<QueryResult, String> {
    let pool = get_pool(&state, &connection_id).await?;
    db::execute(&pool, database.as_deref(), &sql).await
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
