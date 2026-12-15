//! 对端链路监听：同一端口上先收一帧决定是配对还是鉴权。
//!
//! - `pair.request`：校验 6 位配对码，成功后下发共享密钥并记录 hub。
//! - `auth`：校验已配对密钥，成功后进入数据循环（输入注入、剪贴板写入）。

use std::net::SocketAddr;

use anyhow::{Context, Result};
use meshdesk_core::protocol::{PEER_SCHEMA, PeerMessage};
use tokio::net::{TcpListener, TcpStream};
use tracing::{info, warn};

use crate::link::{read_message, secret_eq, write_message};
use crate::state::AppState;

/// 监听对端链路，每来一个连接开一个任务。
pub async fn serve(state: AppState) -> Result<()> {
    let addr = state.config().link_listen.clone();
    let listener = TcpListener::bind(&addr)
        .await
        .with_context(|| format!("监听对端链路 {addr} 失败"))?;
    info!(%addr, "对端链路已监听");

    loop {
        let (stream, peer) = listener.accept().await.context("接受链路连接失败")?;
        let state = state.clone();
        tokio::spawn(async move {
            if let Err(err) = handle(state, stream, peer).await {
                warn!(%peer, error = %err, "链路处理结束");
            }
        });
    }
}

async fn handle(state: AppState, stream: TcpStream, peer: SocketAddr) -> Result<()> {
    stream.set_nodelay(true).ok();
    let (mut reader, mut writer) = stream.into_split();
    let first = read_message(&mut reader).await.context("读取首帧失败")?;

    match first {
        PeerMessage::PairRequest { device, code, .. } => {
            if !state.pairing().verify(&code) {
                info!(%peer, peer_id = %device.id, "配对码错误或已过期");
                write_message(&mut writer, &PeerMessage::pair_reject("配对码无效或已过期")).await?;
                return Ok(());
            }
            let secret = crate::util::random_hex(32);
            state.peers().remember(
                &device,
                Some(peer.ip().to_string()),
                0,
                Some(secret.clone()),
            );
            write_message(
                &mut writer,
                &PeerMessage::pair_accept(state.identity().clone(), secret),
            )
            .await?;
            info!(%peer, peer_id = %device.id, name = %device.name, "配对完成");
            Ok(())
        }
        PeerMessage::Auth {
            device_id, secret, ..
        } => {
            let known = state.peers().secret_for(&device_id);
            let allowed = known
                .map(|expected| secret_eq(&expected, &secret))
                .unwrap_or(false);
            if !allowed {
                info!(%peer, %device_id, "鉴权失败");
                write_message(&mut writer, &PeerMessage::auth_fail("未配对或密钥不匹配")).await?;
                return Ok(());
            }
            write_message(&mut writer, &PeerMessage::auth_ok()).await?;
            info!(%peer, %device_id, "数据链路已建立");
            let (tx, rx) = tokio::sync::mpsc::channel(64);
            let link_id = state.attach_peer_link(tx);
            let link_state = state.clone();
            let result = data_loop(state, reader, writer, device_id, rx).await;
            link_state.detach_peer_link(link_id);
            result
        }
        other => {
            warn!(%peer, kind = other.kind(), "首帧类型不符合预期，断开");
            Ok(())
        }
    }
}

async fn data_loop(
    state: AppState,
    mut reader: tokio::net::tcp::OwnedReadHalf,
    mut writer: tokio::net::tcp::OwnedWriteHalf,
    device_id: String,
    mut outbound: tokio::sync::mpsc::Receiver<PeerMessage>,
) -> Result<()> {
    loop {
        tokio::select! {
            incoming = read_message(&mut reader) => {
                let msg = match incoming {
                    Ok(msg) => msg,
                    Err(err) => {
                        info!(%device_id, error = %err, "链路已断开");
                        break;
                    }
                };
                state.peers().touch(&device_id);
                match msg {
                    PeerMessage::Input { event, .. } => {
                        if let Err(err) = state.apply_input(&event) {
                            warn!(%device_id, error = %err, "输入注入失败");
                        }
                    }
                    PeerMessage::Clipboard { text, .. } => {
                        if let Err(err) = state.clipboard_apply_remote(&text) {
                            warn!(%device_id, error = %err, "剪贴板写入失败");
                        }
                    }
                    PeerMessage::Ping { .. } => {
                        if write_message(
                            &mut writer,
                            &PeerMessage::Pong {
                                schema: PEER_SCHEMA,
                            },
                        )
                        .await
                        .is_err()
                        {
                            break;
                        }
                    }
                    PeerMessage::Pong { .. } => {}
                    other => warn!(%device_id, kind = other.kind(), "数据通道收到意外消息"),
                }
            }
            message = outbound.recv() => {
                match message {
                    Some(msg) => {
                        if write_message(&mut writer, &msg).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
        }
    }
    Ok(())
}
