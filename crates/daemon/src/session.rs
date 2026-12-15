//! hub 侧：发起配对、建立出站链路、转发输入。
//!
//! 一条链路只有一个活动会话。链路断开后会话自动清空，
//! `forward` 会明确返回“没有活动会话”，不会静默丢事件。

use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use meshdesk_core::protocol::{InputEvent, PEER_SCHEMA, PeerMessage};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio::time;
use tracing::{info, warn};

use crate::link::{read_message, write_message};
use crate::state::AppState;

/// 空闲时的保活间隔。
const PING_INTERVAL: Duration = Duration::from_secs(20);
/// 连接/握手超时。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

struct Active {
    peer_id: String,
    tx: mpsc::Sender<PeerMessage>,
}

/// 当前活动会话（简化：同一时刻只有一条）。
#[derive(Default)]
pub struct Sessions {
    inner: Mutex<Option<Active>>,
}

impl Sessions {
    pub fn active_peer(&self) -> Option<String> {
        lock(&self.inner)
            .as_ref()
            .map(|active| active.peer_id.clone())
    }

    /// 监听通道里来的事件；链路断开时由后台任务清理。
    pub fn send(&self, event: InputEvent) -> Result<()> {
        let guard = lock(&self.inner);
        let Some(active) = guard.as_ref() else {
            bail!("没有活动会话");
        };
        active
            .tx
            .try_send(PeerMessage::input(event))
            .map_err(|err| anyhow::anyhow!("写入链路失败: {err}"))
    }

    pub fn stop(&self) -> Option<String> {
        lock(&self.inner).take().map(|active| active.peer_id)
    }

    fn clear(&self, peer_id: &str) {
        let mut guard = lock(&self.inner);
        let is_current = guard
            .as_ref()
            .map(|active| active.peer_id == peer_id)
            .unwrap_or(false);
        if is_current {
            *guard = None;
            info!(%peer_id, "会话已清除");
        }
    }
}

/// 发起 QUIC 连接并完成 TLS 握手。
async fn connect_quic(endpoint: &quinn::Endpoint, target: SocketAddr) -> Result<quinn::Connection> {
    let connecting = endpoint
        .connect(target, "meshdesk")
        .map_err(|err| anyhow::anyhow!("发起 QUIC 连接失败：{err}"))?;
    let conn = time::timeout(CONNECT_TIMEOUT, connecting)
        .await
        .context("连接超时")?
        .context("QUIC 握手失败")?;
    Ok(conn)
}

/// 把对端的 `ip:port` 解析成 socket 地址。
fn target_addr(endpoint: &str) -> Result<SocketAddr> {
    endpoint
        .parse()
        .with_context(|| format!("对端地址无效：{endpoint}"))
}

/// 主动配对：连接对端 → 发配对码 → 收共享密钥并落盘（同时记录对端证书指纹）。
pub async fn pair_with(state: &AppState, peer_id: &str, code: &str) -> Result<String> {
    let peer = state
        .peers()
        .find(peer_id)
        .with_context(|| format!("未知对端 {peer_id}"))?;
    let endpoint = peer
        .endpoint()
        .context("还不知道对端地址：等对方出现在发现列表后重试")?;
    let target = target_addr(&endpoint)?;
    let quic = crate::tls::client_endpoint(state.tls())?;
    let conn = connect_quic(&quic, target)
        .await
        .with_context(|| format!("连接 {endpoint} 失败"))?;
    let presented = crate::tls::peer_fingerprint(&conn);

    let (mut send, mut recv) = conn.open_bi().await.context("打开链路流失败")?;
    write_message(
        &mut send,
        &PeerMessage::pair_request(state.identity().clone(), code),
    )
    .await
    .context("发送配对请求失败")?;

    let response = read_message(&mut recv).await.context("等待配对结果失败")?;
    send.finish().ok();
    match response {
        PeerMessage::PairAccept { device, secret, .. } => {
            state.peers().remember(
                &device,
                peer.address.clone(),
                peer.link_port,
                Some(secret),
                presented,
            );
            info!(%endpoint, peer = %device.name, "配对成功");
            conn.close(0u32.into(), b"paired");
            Ok(device.name)
        }
        PeerMessage::PairReject { reason, .. } => bail!("对端拒绝配对：{reason}"),
        other => bail!("意外的配对响应：{}", other.kind()),
    }
}

/// 确保当前活动会话就是对端 `peer_id`：已经在用就什么都不做，否则重连。
pub async fn ensure(state: &AppState, peer_id: &str) -> Result<()> {
    if state.sessions().active_peer().as_deref() == Some(peer_id) {
        return Ok(());
    }
    connect(state, peer_id).await.map(|_| ())
}

/// 建立出站链路并登记为活动会话。
pub async fn connect(state: &AppState, peer_id: &str) -> Result<String> {
    let peer = state
        .peers()
        .find(peer_id)
        .with_context(|| format!("未知对端 {peer_id}"))?;
    let secret = peer
        .secret
        .clone()
        .context("该设备尚未配对，先执行 meshd pair")?;
    let endpoint = peer
        .endpoint()
        .context("还不知道对端地址：等对方出现在发现列表后重试")?;
    let target = target_addr(&endpoint)?;
    let quic = crate::tls::client_endpoint(state.tls())?;
    let conn = connect_quic(&quic, target)
        .await
        .with_context(|| format!("连接 {endpoint} 失败"))?;

    // 证书指纹校验：已记录则必须一致；旧记录（None）首次连接时补记（TOFU）。
    let presented = crate::tls::peer_fingerprint(&conn);
    if let Some(expected) = state.peers().fingerprint_for(peer_id) {
        if presented.as_deref() != Some(expected.as_str()) {
            conn.close(0u32.into(), b"fingerprint");
            bail!("对端证书指纹不匹配，拒绝连接");
        }
    } else if let Some(fp) = presented {
        state.peers().set_fingerprint(peer_id, fp);
    }

    let (mut send, mut recv) = conn.open_bi().await.context("打开链路流失败")?;
    write_message(
        &mut send,
        &PeerMessage::auth(state.identity().id.clone(), secret),
    )
    .await
    .context("发送鉴权帧失败")?;
    match read_message(&mut recv).await.context("等待鉴权结果失败")? {
        PeerMessage::AuthOk { .. } => {}
        PeerMessage::AuthFail { reason, .. } => {
            conn.close(0u32.into(), b"auth-failed");
            bail!("对端鉴权失败：{reason}");
        }
        other => bail!("意外的握手响应：{}", other.kind()),
    }

    // 接受对端在连接上打开的视频单向流，解码后发布为本地预览帧。
    let video_state = state.clone();
    let video_conn = conn.clone();
    tokio::spawn(async move {
        crate::video::recv_loop(video_state, video_conn).await;
    });

    let (tx, mut rx) = mpsc::channel::<PeerMessage>(256);
    let link_id = state.attach_peer_link(tx.clone());
    let writer_state = state.clone();
    let writer_peer = peer_id.to_string();
    let writer_conn = conn.clone();
    let writer_quic = quic;
    tokio::spawn(async move {
        let mut ticker = time::interval(PING_INTERVAL);
        ticker.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        loop {
            let msg = tokio::select! {
                msg = rx.recv() => match msg {
                    Some(msg) => msg,
                    None => break,
                },
                _ = ticker.tick() => PeerMessage::Ping { schema: PEER_SCHEMA },
            };
            if write_message(&mut send, &msg).await.is_err() {
                break;
            }
        }
        send.shutdown().await.ok();
        writer_conn.close(0u32.into(), b"done");
        writer_state.sessions().clear(&writer_peer);
        writer_state.detach_peer_link(link_id);
        drop(writer_quic);
    });

    let reader_state = state.clone();
    let reader_peer = peer_id.to_string();
    tokio::spawn(async move {
        loop {
            match read_message(&mut recv).await {
                Ok(PeerMessage::Pong { .. }) => {}
                Ok(PeerMessage::StreamAccept {
                    stream_id,
                    width,
                    height,
                    fps,
                    codec,
                    ..
                }) => {
                    info!(stream_id, width, height, fps, ?codec, "对端接受串流请求");
                }
                Ok(PeerMessage::StreamReject {
                    stream_id, reason, ..
                }) => {
                    warn!(stream_id, %reason, "对端拒绝串流请求");
                }
                Ok(PeerMessage::Clipboard { text, .. }) => {
                    if let Err(err) = reader_state.clipboard_apply_remote(&text) {
                        warn!(error = %err, "写入本地剪贴板失败");
                    }
                }
                Ok(other) => warn!(kind = other.kind(), "链路收到意外消息"),
                Err(_) => break,
            }
        }
        reader_state.sessions().clear(&reader_peer);
    });

    {
        let mut guard = lock(&state.sessions().inner);
        if let Some(previous) = guard.take() {
            info!(peer_id = %previous.peer_id, "替换旧的会话");
        }
        *guard = Some(Active {
            peer_id: peer_id.to_string(),
            tx,
        });
    }
    info!(%peer_id, %endpoint, "会话已建立");
    Ok(peer_id.to_string())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
