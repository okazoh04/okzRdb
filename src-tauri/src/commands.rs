//! フロントから `invoke()` で呼ばれるコマンド。ロジックは db.rs に置く

use tauri::State;

use crate::db::{self, ConnectionConfig, QueryResult};
use crate::state::AppState;

fn not_connected(id: &str) -> String {
    format!("接続 {id} は開かれていません")
}

/// 接続テスト（プールは作らず、サーバーバージョンを返す）
#[tauri::command]
pub async fn test_connection(config: ConnectionConfig) -> Result<String, String> {
    db::test_connection(&config).await
}

/// 接続を開き、プールを保持する。既に開いていれば作り直す
#[tauri::command]
pub async fn connect(state: State<'_, AppState>, config: ConnectionConfig) -> Result<(), String> {
    let pool = db::open_pool(&config).await?;
    let old = state.pools.lock().await.insert(config.id.clone(), pool);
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

async fn get_pool(state: &State<'_, AppState>, id: &str) -> Result<sqlx::MySqlPool, String> {
    state
        .pools
        .lock()
        .await
        .get(id)
        .cloned()
        .ok_or_else(|| not_connected(id))
}
