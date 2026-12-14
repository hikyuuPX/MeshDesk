//! hub 侧：发起配对、建立出站链路、转发输入。
//!
//! 一条链路只有一个活动会话。链路断开后会话自动清空，
//! `forward` 会明确返回“没有活动会话”，不会静默丢事件。

use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use meshdesk_core::protocol::{InputEvent, PEER_SCHEMA, PeerMessage};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time;
use tracing::{info, warn};

use crate::link::{read_message, write_message};
use crate::state::AppState;

/// 空闲时的保活间隔。
const PING_INTERVAL: Duration = Duration::from_secs(20);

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

    pub fn send_clipboard(&self, text: String) -> Result<()> {
        let guard = lock(&self.inner);
        let Some(active) = guard.as_ref() else {
            bail!("没有活动会话");
        };
        active
            .tx
            .try_send(PeerMessage::clipboard(text))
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

/// 主动配对：连接对端 → 发配对码 → 收共享密钥并落盘。
pub async fn pair_with(state: &AppState, peer_id: &str, code: &str) -> Result<String> {
    let peer = state
        .peers()
        .find(peer_id)
        .with_context(|| format!("未知对端 {peer_id}"))?;
    let endpoint = peer
        .endpoint()
        .context("还不知道对端地址：等对方出现在发现列表后重试")?;

    let stream = TcpStream::connect(&endpoint)
        .await
        .with_context(|| format!("连接 {endpoint} 失败"))?;
    stream.set_nodelay(true).ok();
    let (mut reader, mut writer) = stream.into_split();

    write_message(
        &mut writer,
        &PeerMessage::pair_request(state.identity().clone(), code),
    )
    .await
    .context("发送配对请求失败")?;

    match read_message(&mut reader)
        .await
        .context("等待配对结果失败")?
    {
        PeerMessage::PairAccept { device, secret, .. } => {
            state
                .peers()
                .remember(&device, peer.address.clone(), peer.link_port, Some(secret));
            info!(%endpoint, peer = %device.name, "配对成功");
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

    let stream = TcpStream::connect(&endpoint)
        .await
        .with_context(|| format!("连接 {endpoint} 失败"))?;
    stream.set_nodelay(true).ok();
    let (mut reader, mut writer) = stream.into_split();

    write_message(
        &mut writer,
        &PeerMessage::auth(state.identity().id.clone(), secret),
    )
    .await
    .context("发送鉴权帧失败")?;
    match read_message(&mut reader)
        .await
        .context("等待鉴权结果失败")?
    {
        PeerMessage::AuthOk { .. } => {}
        PeerMessage::AuthFail { reason, .. } => bail!("对端鉴权失败：{reason}"),
        other => bail!("意外的握手响应：{}", other.kind()),
    }

    let (tx, mut rx) = mpsc::channel::<PeerMessage>(256);
    let writer_state = state.clone();
    let writer_peer = peer_id.to_string();
    tokio::spawn(async move {
        let mut ticker = time::interval(PING_INTERVAL);
        loop {
            let msg = tokio::select! {
                msg = rx.recv() => match msg {
                    Some(msg) => msg,
                    None => break,
                },
                _ = ticker.tick() => PeerMessage::Ping { schema: PEER_SCHEMA },
            };
            if write_message(&mut writer, &msg).await.is_err() {
                break;
            }
        }
        writer_state.sessions().clear(&writer_peer);
    });

    let reader_state = state.clone();
    let reader_peer = peer_id.to_string();
    tokio::spawn(async move {
        loop {
            match read_message(&mut reader).await {
                Ok(PeerMessage::Pong { .. }) => {}
                Ok(PeerMessage::Clipboard { text, .. }) => {
                    if let Err(err) = reader_state.clipboard_set(&text) {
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
