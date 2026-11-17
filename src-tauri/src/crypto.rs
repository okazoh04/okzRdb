//! パスワードの暗号化（AES-256-GCM）。暗号化済みの値は `enc:` で始まる Base64 文字列

use std::fs;
use std::io;
use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::Engine;

pub type Key256 = [u8; 32];

const PREFIX: &str = "enc:";
const NONCE_LEN: usize = 12;

/// 暗号鍵をデータフォルダの key.bin から読む。無ければ作る（権限は 0600）
pub fn load_or_create_key(dir: &Path) -> io::Result<Key256> {
    let path = dir.join("key.bin");
    if path.exists() {
        let bytes = fs::read(&path)?;
        if bytes.len() != 32 {
            // 壊れた鍵で作り直すと、保存済みパスワードが読めなくなるため止める
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "key.bin の形式が不正です。ファイルを確認してください",
            ));
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&bytes);
        return Ok(key);
    }

    let mut key = [0u8; 32];
    key[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    key[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    fs::write(&path, key)?;
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(key)
}

fn random_nonce() -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    nonce.copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..NONCE_LEN]);
    nonce
}

pub fn encrypt(key: &Key256, plain: &str) -> Result<String, String> {
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let nonce = random_nonce();
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), plain.as_bytes())
        .map_err(|_| "暗号化に失敗しました".to_string())?;

    let mut out = nonce.to_vec();
    out.extend(ciphertext);
    Ok(format!("{PREFIX}{}", base64::engine::general_purpose::STANDARD.encode(out)))
}

/// `enc:` が付いていなければ平文として返す（暗号化前の値との互換）
pub fn decrypt(key: &Key256, stored: &str) -> Result<String, String> {
    let Some(body) = stored.strip_prefix(PREFIX) else {
        return Ok(stored.to_string());
    };
    let data = base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|_| "暗号化データの形式が不正です".to_string())?;
    if data.len() < NONCE_LEN {
        return Err("暗号化データが短すぎます".to_string());
    }
    let (nonce, ciphertext) = data.split_at(NONCE_LEN);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| "復号に失敗しました（鍵が変わった可能性があります）".to_string())?;
    String::from_utf8(plain).map_err(|_| "復号結果が UTF-8 ではありません".to_string())
}
