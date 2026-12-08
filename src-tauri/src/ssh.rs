//! SSH トンネル。russh で SSH 接続し、ローカルの 127.0.0.1 の空きポートを
//! サーバー側の DB（host:port）へ転送する。MySQL 接続はそのローカルポートへ向ける。
//!
//! ホストキーは初回接続時に記録し（TOFU）、以後に変わっていたら接続を拒否する。

use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use async_trait::async_trait;
use russh::client;
use russh::ChannelMsg;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::task::AbortHandle;
use tokio::time::timeout;


const STEP_TIMEOUT: Duration = Duration::from_secs(10);

pub const HOST_KEY_CHANGED: &str = "@@hostKeyChanged";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SshConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    /// 暗号化して保存する（storage.rs）
    pub password: String,
    /// 鍵ファイルのパス（空ならパスワード認証）
    pub key_file: String,
    /// 初回接続で記録した SHA256 フィンガープリント。None なら未記録
    #[serde(default)]
    pub host_key_fingerprint: Option<String>,
}

/// 起動中のトンネル。Drop で受け付けループを止める
pub struct Tunnel {
    pub local_port: u16,
    pub host_key_fingerprint: String,
    accept_task: AbortHandle,
    handle: Arc<Mutex<client::Handle<HostKeyCheck>>>,
    remote_host: String,
    remote_port: u16,
}

impl Tunnel {
    /// SSH サーバーから DB（転送先）へ届くかを、経路（direct-tcpip）を 1 本開いて確かめる。
    /// 受け付けループは経路を開けなくても黙って閉じるだけなので、ここで原因を返す
    pub async fn probe(&self) -> Result<(), String> {
        let target = format!("{}:{}", self.remote_host, self.remote_port);
        let opened = timeout(STEP_TIMEOUT, async {
            self.handle
                .lock()
                .await
                .channel_open_direct_tcpip(self.remote_host.clone(), self.remote_port as u32, "127.0.0.1".to_string(), 0)
                .await
        })
        .await
        .map_err(|_| crate::errcode::coded("tcpTimeout", &[&target]))?
        .map_err(|e| crate::errcode::coded("tunnelTargetFailed", &[&target, &e.to_string()]))?;
        let _ = opened.close().await;
        Ok(())
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

struct HostKeyCheck {
    expected: Option<String>,
    observed: Arc<StdMutex<Option<String>>>,
}

#[async_trait]
impl client::Handler for HostKeyCheck {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &russh_keys::key::PublicKey,
    ) -> Result<bool, Self::Error> {
        let fingerprint = key.fingerprint();
        *self.observed.lock().unwrap() = Some(fingerprint.clone());
        // 記録済みと一致しなければ拒否する（認証情報は送られない）
        Ok(match &self.expected {
            Some(expected) => *expected == fingerprint,
            None => true,
        })
    }
}

/// 接続先の経路を決める（結合テスト用。画面からは `connect::open_route` で段階を知らせながら進める）
#[cfg(test)]
pub async fn open_route(cfg: &crate::db::ConnectionConfig) -> Result<(String, u16, Option<Tunnel>), String> {
    let r = crate::connect::open_route(cfg, &crate::connect::Progress::silent()).await?;
    Ok((r.host, r.port, r.tunnel))
}

/// SSH で接続・認証し、ローカルの空きポートから remote_host:remote_port への転送を始める
pub async fn start(ssh: &SshConfig, remote_host: &str, remote_port: u16) -> Result<Tunnel, String> {
    let observed = Arc::new(StdMutex::new(None::<String>));
    let check = HostKeyCheck {
        expected: ssh.host_key_fingerprint.clone(),
        observed: observed.clone(),
    };

    // 全アドレス（IPv4 / IPv6）へ並行に試す（届かない IPv6 で待たされないため）
    let tcp = crate::connect::connect_tcp(&ssh.host, ssh.port, STEP_TIMEOUT)
        .await
        .map_err(|e| match e {
            crate::connect::TcpError::Timeout => crate::errcode::coded("sshTimeout", &[]),
            crate::connect::TcpError::Failed(m) => crate::errcode::coded("sshConnectFailed", &[&m]),
        })?;

    let config = Arc::new(client::Config::default());
    let mut handle = match timeout(STEP_TIMEOUT, client::connect_stream(config, tcp, check)).await {
        Err(_) => return Err(crate::errcode::coded("sshHandshakeTimeout", &[])),
        Ok(Err(e)) => {
            let seen = observed.lock().unwrap().clone();
            if let (Some(expected), Some(seen)) = (&ssh.host_key_fingerprint, seen) {
                if *expected != seen {
                    return Err(HOST_KEY_CHANGED.to_string());
                }
            }
            return Err(crate::errcode::coded("sshHandshake", &[&e.to_string()]));
        }
        Ok(Ok(h)) => h,
    };

    let authenticated = if !ssh.key_file.trim().is_empty() {
        let path = expand_tilde(ssh.key_file.trim());
        let key = russh_keys::load_secret_key(&path, None)
            .map_err(|e| crate::errcode::coded("keyLoadFailed", &[&path.display().to_string(), &e.to_string()]))?;
        timeout(
            STEP_TIMEOUT,
            handle.authenticate_publickey(ssh.username.clone(), Arc::new(key)),
        )
        .await
        .map_err(|_| crate::errcode::coded("pubkeyTimeout", &[]))?
        .map_err(|e| crate::errcode::coded("pubkeyFailed", &[&e.to_string()]))?
    } else if !ssh.password.is_empty() {
        timeout(
            STEP_TIMEOUT,
            handle.authenticate_password(ssh.username.clone(), ssh.password.clone()),
        )
        .await
        .map_err(|_| crate::errcode::coded("passwordTimeout", &[]))?
        .map_err(|e| crate::errcode::coded("passwordFailed", &[&e.to_string()]))?
    } else {
        // 鍵ファイルもパスワードも無ければ SSH エージェント（okzMongo と同じ順番）
        agent_auth(&mut handle, &ssh.username).await?
    };

    if !authenticated {
        return Err(crate::errcode::coded("sshAuthFailed", &[]));
    }

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| crate::errcode::coded("localPort", &[&e.to_string()]))?;
    let local_port = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .port();

    let remote_host = remote_host.to_string();
    let handle = Arc::new(Mutex::new(handle));
    let shared = handle.clone();
    let target_host = remote_host.clone();
    let accept_task = tokio::spawn(async move {
        loop {
            let Ok((tcp, peer)) = listener.accept().await else { break };
            let h = handle.clone();
            let rh = remote_host.clone();
            tokio::spawn(async move {
                let ch = h
                    .lock()
                    .await
                    .channel_open_direct_tcpip(
                        rh,
                        remote_port as u32,
                        peer.ip().to_string(),
                        peer.port() as u32,
                    )
                    .await;
                if let Ok(ch) = ch {
                    proxy(tcp, ch).await;
                }
            });
        }
    });

    let host_key_fingerprint = observed.lock().unwrap().clone().unwrap_or_default();
    Ok(Tunnel {
        local_port,
        host_key_fingerprint,
        accept_task: accept_task.abort_handle(),
        handle: shared,
        remote_host: target_host,
        remote_port,
    })
}

/// SSH エージェント（環境変数 SSH_AUTH_SOCK のソケット）にある鍵を順に試す。
/// 秘密鍵はエージェントの外に出ず、署名だけをエージェントに頼む
async fn agent_auth(handle: &mut client::Handle<HostKeyCheck>, username: &str) -> Result<bool, String> {
    let mut agent = russh_keys::agent::client::AgentClient::connect_env()
        .await
        .map_err(|e| crate::errcode::coded("sshAgentUnavailable", &[&e.to_string()]))?;
    let keys = timeout(STEP_TIMEOUT, agent.request_identities())
        .await
        .map_err(|_| crate::errcode::coded("sshAgentTimeout", &[]))?
        .map_err(|e| crate::errcode::coded("sshAgentUnavailable", &[&e.to_string()]))?;
    if keys.is_empty() {
        return Err(crate::errcode::coded("sshAgentNoKeys", &[]));
    }
    for key in keys {
        let (back, result) = timeout(STEP_TIMEOUT, handle.authenticate_future(username, key, agent))
            .await
            .map_err(|_| crate::errcode::coded("sshAgentTimeout", &[]))?;
        agent = back;
        // 署名に失敗した鍵（エージェントでロック中など）は飛ばして次を試す
        if let Ok(true) = result {
            return Ok(true);
        }
    }
    Ok(false)
}

/// TCP ストリームと SSH チャンネルの双方向プロキシ
async fn proxy(mut tcp: TcpStream, mut ch: russh::Channel<client::Msg>) {
    let mut buf = vec![0u8; 16384];
    loop {
        tokio::select! {
            result = tcp.read(&mut buf) => {
                match result {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if ch.data(&buf[..n]).await.is_err() { break; }
                    }
                }
            }
            msg = ch.wait() => {
                match msg {
                    Some(ChannelMsg::Data { ref data }) => {
                        if tcp.write_all(data).await.is_err() { break; }
                    }
                    Some(ChannelMsg::Eof) | None => break,
                    _ => {}
                }
            }
        }
    }
    let _ = ch.eof().await;
}

fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path)
}
