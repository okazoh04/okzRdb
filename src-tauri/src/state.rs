use std::collections::HashMap;
use std::path::PathBuf;

use sqlx::MySqlPool;
use tokio::sync::Mutex;

use crate::crypto::Key256;
use crate::db::ConnectionConfig;
use crate::policy::Policy;
use crate::ssh::Tunnel;

pub struct AppState {
    /// 接続 ID → 接続プール（開いている接続だけ）
    pub pools: Mutex<HashMap<String, MySqlPool>>,
    /// 接続 ID → SSH トンネル（プールが使っている間は保持する）
    pub tunnels: Mutex<HashMap<String, Tunnel>>,
    /// 保存済みの接続設定（パスワードは復号済みで保持）
    pub connections: Mutex<Vec<ConnectionConfig>>,
    pub data_dir: PathBuf,
    pub key: Key256,
    /// 環境別の操作ポリシー（バックエンドで判定する）
    pub policy: Mutex<Policy>,
}

impl AppState {
    pub fn new(data_dir: PathBuf, key: Key256, connections: Vec<ConnectionConfig>, policy: Policy) -> Self {
        Self {
            pools: Mutex::new(HashMap::new()),
            tunnels: Mutex::new(HashMap::new()),
            connections: Mutex::new(connections),
            data_dir,
            key,
            policy: Mutex::new(policy),
        }
    }
}
