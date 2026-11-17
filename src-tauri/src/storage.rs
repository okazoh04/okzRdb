//! 接続設定の保存・読み込み（connections.json）。パスワードは暗号化して書く

use std::fs;
use std::path::{Path, PathBuf};

use crate::crypto::{self, Key256};
use crate::db::ConnectionConfig;

const FILE_NAME: &str = "connections.json";

fn file_path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// 接続設定を読み込む。ファイルが無ければ空の一覧を返す。
/// パスワードが復号できない場合は、その接続のパスワードを空にして読み込みは続ける
pub fn load(dir: &Path, key: &Key256) -> Result<Vec<ConnectionConfig>, String> {
    let path = file_path(dir);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut list: Vec<ConnectionConfig> =
        serde_json::from_str(&text).map_err(|e| crate::errcode::coded("storageLoad", &[&e.to_string()]))?;
    for c in &mut list {
        c.password = decrypt_or_empty(key, &c.name, &c.password);
        if let Some(ssh) = c.ssh.as_mut() {
            ssh.password = decrypt_or_empty(key, &format!("{}（SSH）", c.name), &ssh.password);
        }
    }
    Ok(list)
}

fn decrypt_or_empty(key: &Key256, label: &str, stored: &str) -> String {
    match crypto::decrypt(key, stored) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{label} のパスワードを復号できませんでした: {e}");
            String::new()
        }
    }
}

/// 接続設定を書き出す。一時ファイルに書いてから置き換える
pub fn save(dir: &Path, key: &Key256, list: &[ConnectionConfig]) -> Result<(), String> {
    let mut encrypted = Vec::with_capacity(list.len());
    for c in list {
        let mut c = c.clone();
        c.password = crypto::encrypt(key, &c.password)?;
        if let Some(ssh) = c.ssh.as_mut() {
            ssh.password = crypto::encrypt(key, &ssh.password)?;
        }
        encrypted.push(c);
    }
    let text = serde_json::to_string_pretty(&encrypted).map_err(|e| e.to_string())?;

    let path = file_path(dir);
    let tmp = dir.join(format!("{FILE_NAME}.tmp"));
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}
