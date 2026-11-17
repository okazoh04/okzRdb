use std::collections::HashMap;

use sqlx::MySqlPool;
use tokio::sync::Mutex;

/// 接続 ID → 接続プール。接続はフロントの接続一覧から指定される
pub struct AppState {
    pub pools: Mutex<HashMap<String, MySqlPool>>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            pools: Mutex::new(HashMap::new()),
        }
    }
}
