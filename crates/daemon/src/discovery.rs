//! 局域网发现：周期性向 `255.255.255.255:DISCOVERY_PORT` 广播信标，
//! 同时监听别人的信标并写入对端表。
//!
//! 广播只在同一网段有效。换网段时需要手动填地址（M2 的已知限制）。

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, Result};
use meshdesk_core::protocol::Beacon;
use tokio::net::UdpSocket;
use tokio::time;
use tracing::{debug, info, warn};

use crate::state::AppState;

/// 广播间隔。对端 10 秒没消息就算离线，3 秒一次留足了容错。
const BEACON_INTERVAL: Duration = Duration::from_secs(3);

/// 启动广播与监听，两个任务各自在后台运行。
pub fn spawn(state: AppState) {
    let config = state.config().clone();
    if !config.discovery.enabled {
        info!("发现已关闭，不会广播也不会接收信标");
        return;
    }
    let port = config.discovery.port;

    let announcer = state.clone();
    tokio::spawn(async move {
        if let Err(err) = announce(announcer, port).await {
            warn!(error = %err, "发现信标发送已停止");
        }
    });

    let listener = state.clone();
    tokio::spawn(async move {
        if let Err(err) = listen(listener, port).await {
            warn!(error = %err, "发现监听已停止");
        }
    });
}

async fn announce(state: AppState, port: u16) -> Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .await
        .context("绑定发现广播套接字失败")?;
    socket.set_broadcast(true).context("无法开启广播")?;
    let target = SocketAddr::from((Ipv4Addr::BROADCAST, port));
    let identity = state.identity().clone();
    info!(%target, "开始广播发现信标");

    loop {
        let beacon = Beacon {
            schema: meshdesk_core::protocol::PEER_SCHEMA,
            version: meshdesk_core::VERSION.to_string(),
            device: identity.clone(),
            link_port: state.link_port(),
        };
        match serde_json::to_vec(&beacon) {
            Ok(bytes) => {
                if let Err(err) = socket.send_to(&bytes, target).await {
                    debug!(error = %err, "本次信标发送失败");
                }
            }
            Err(err) => warn!(error = %err, "信标序列化失败"),
        }
        time::sleep(BEACON_INTERVAL).await;
    }
}

async fn listen(state: AppState, port: u16) -> Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))
        .await
        .with_context(|| format!("监听发现端口 {port} 失败"))?;
    info!(port, "开始监听发现信标");
    let mut buf = vec![0u8; 2048];
    let self_id = state.identity().id.clone();

    loop {
        let (len, source) = match socket.recv_from(&mut buf).await {
            Ok(pair) => pair,
            Err(err) => {
                warn!(error = %err, "接收信标失败");
                continue;
            }
        };
        let Ok(beacon) = serde_json::from_slice::<Beacon>(&buf[..len]) else {
            debug!(%source, "收到无法解析的广播包，忽略");
            continue;
        };
        if beacon.device.id == self_id {
            continue;
        }
        debug!(peer = %beacon.device.name, %source, "收到对端信标");
        state.peers().observe(&beacon, source.ip());
    }
}
