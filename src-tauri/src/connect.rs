//! 接続の段階（SSH トンネル → サーバーへの到達確認 → DB の認証）を進め、
//! 段階ごとに画面へ `connect-progress` イベントで知らせる（okzMongo v0.10.0 と同じ形）。
//!
//! 到達確認では、名前解決で得た全アドレス（IPv4 / IPv6）へ並行に接続し、最初に届いたものを使う。
//! 順に試すと、届かない経路（ルーティングされていない IPv6 など）で待たされ、
//! 届く IPv4 を試す前にタイムアウトする（v0.22.0 で修正。SSH サーバーにも DB にも当てる）。

use std::future::Future;
use std::time::Duration;

use futures_util::future::select_ok;
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::db::ConnectionConfig;
use crate::errcode::coded;
use crate::ssh::{self, Tunnel};

/// DB サーバーへの到達確認の上限
const TCP_TIMEOUT: Duration = Duration::from_secs(5);

/// 段階の名前（フロントの `ConnectStage` と対応）
pub const STAGE_SSH: &str = "ssh";
pub const STAGE_TCP: &str = "tcp";
pub const STAGE_DB: &str = "db";

#[derive(Clone, Serialize)]
struct ProgressEvent<'a> {
    token: &'a str,
    stage: &'a str,
    /// start / ok / error
    status: &'a str,
}

/// 段階の知らせ先。`token` は画面が自分の接続の知らせを見分けるための値（接続 ID か一時的な値）
pub struct Progress {
    app: Option<AppHandle>,
    token: String,
}

impl Progress {
    pub fn new(app: AppHandle, token: String) -> Self {
        Self { app: Some(app), token }
    }

    /// 知らせを出さない（テスト用）
    #[cfg(test)]
    pub fn silent() -> Self {
        Self { app: None, token: String::new() }
    }

    fn emit(&self, stage: &str, status: &str) {
        if let Some(app) = &self.app {
            let _ = app.emit("connect-progress", ProgressEvent { token: &self.token, stage, status });
        }
    }

    /// 1 つの段階を進める。始まり・成否を知らせる
    pub async fn step<T>(&self, stage: &str, f: impl Future<Output = Result<T, String>>) -> Result<T, String> {
        self.emit(stage, "start");
        let result = f.await;
        self.emit(stage, if result.is_ok() { "ok" } else { "error" });
        result
    }
}

pub enum TcpError {
    Timeout,
    Failed(String),
}

/// host:port へ TCP で接続する。名前解決で得た全アドレスへ並行に試し、最初に届いたものを返す
pub async fn connect_tcp(host: &str, port: u16, budget: Duration) -> Result<TcpStream, TcpError> {
    let attempt = async {
        let addrs: Vec<_> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| TcpError::Failed(e.to_string()))?
            .collect();
        if addrs.is_empty() {
            return Err(TcpError::Failed(format!("{host}: no address")));
        }
        select_ok(addrs.into_iter().map(|a| Box::pin(TcpStream::connect(a))))
            .await
            .map(|(stream, _)| stream)
            .map_err(|e| TcpError::Failed(e.to_string()))
    };
    timeout(budget, attempt).await.unwrap_or(Err(TcpError::Timeout))
}

/// DB への経路。SSH 経由ならトンネルを持つ（Drop で止まる）
pub struct Route {
    pub host: String,
    pub port: u16,
    pub tunnel: Option<Tunnel>,
}

/// DB の手前まで進める：SSH トンネル（設定があれば）→ DB サーバーへの到達確認
pub async fn open_route(cfg: &ConnectionConfig, p: &Progress) -> Result<Route, String> {
    let target = format!("{}:{}", cfg.host, cfg.port);
    let Some(ssh_cfg) = &cfg.ssh else {
        let stream = p
            .step(STAGE_TCP, async {
                connect_tcp(&cfg.host, cfg.port, TCP_TIMEOUT).await.map_err(|e| match e {
                    TcpError::Timeout => coded("tcpTimeout", &[&target]),
                    TcpError::Failed(m) => coded("tcpFailed", &[&target, &m]),
                })
            })
            .await?;
        // 届いたアドレスで DB に接続する（DB のライブラリはアドレスを順に試すので、届かない IPv6 で止まるため）。
        // TLS はホスト名を検証しない設定（Required / Require）なので、IP アドレスで問題ない
        let host = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_else(|_| cfg.host.clone());
        return Ok(Route { host, port: cfg.port, tunnel: None });
    };

    let tunnel = p.step(STAGE_SSH, ssh::start(ssh_cfg, &cfg.host, cfg.port)).await?;
    // SSH サーバーから DB へ届くかを、実際にトンネルの経路を開いて確かめる
    p.step(STAGE_TCP, tunnel.probe()).await?;
    Ok(Route { host: "127.0.0.1".to_string(), port: tunnel.local_port, tunnel: Some(tunnel) })
}
