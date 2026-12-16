//! 对端链路监听：QUIC/TLS 上先收一帧决定是配对还是鉴权。
//!
//! - `pair.request`：校验 6 位配对码，成功后下发共享密钥并记录 hub 的证书指纹。
//! - `auth`：校验已配对密钥与证书指纹，成功后进入数据循环（输入注入、剪贴板写入）。

use std::net::SocketAddr;

use anyhow::{Context, Result};
use meshdesk_core::protocol::{PEER_SCHEMA, PeerMessage};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tracing::{info, warn};

use crate::link::{read_message, secret_eq, write_message};
use crate::state::AppState;

/// 监听对端链路，每条 QUIC 连接开一个任务。
pub async fn serve(state: AppState) -> Result<()> {
    let addr = state.config().link_listen.clone();
    let listen: SocketAddr = addr
        .parse()
        .with_context(|| format!("对端链路监听地址无效：{addr}"))?;
    let endpoint = crate::tls::server_endpoint(state.tls(), listen)?;
    info!(%listen, "对端链路已监听（QUIC）");

    while let Some(incoming) = endpoint.accept().await {
        let state = state.clone();
        tokio::spawn(async move {
            match incoming.await {
                Ok(conn) => {
                    let peer = conn.remote_address();
                    let fingerprint = crate::tls::peer_fingerprint(&conn);
                    if let Err(err) = handle(state, conn, peer, fingerprint).await {
                        warn!(%peer, error = %err, "链路处理结束");
                    }
                }
                Err(err) => warn!(error = %err, "QUIC 握手失败"),
            }
        });
    }
    Ok(())
}

async fn handle(
    state: AppState,
    conn: quinn::Connection,
    peer: SocketAddr,
    fingerprint: Option<String>,
) -> Result<()> {
    let (mut send, mut recv) = conn.accept_bi().await.context("等待链路首条流失败")?;
    let first = read_message(&mut recv).await.context("读取首帧失败")?;

    match first {
        PeerMessage::PairRequest { device, code, .. } => {
            if !state.pairing().verify(&code) {
                info!(%peer, peer_id = %device.id, "配对码错误或已过期");
                write_message(&mut send, &PeerMessage::pair_reject("配对码无效或已过期")).await?;
                send.finish().ok();
                wait_for_peer_close(&conn).await;
                return Ok(());
            }
            let secret = crate::util::random_hex(32);
            state.peers().remember(
                &device,
                Some(peer.ip().to_string()),
                0,
                Some(secret.clone()),
                fingerprint.clone(),
            );
            write_message(
                &mut send,
                &PeerMessage::pair_accept(state.identity().clone(), secret),
            )
            .await?;
            send.finish().ok();
            wait_for_peer_close(&conn).await;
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
                write_message(&mut send, &PeerMessage::auth_fail("未配对或密钥不匹配")).await?;
                send.finish().ok();
                wait_for_peer_close(&conn).await;
                return Ok(());
            }
            if !fingerprint_allowed(&state, &device_id, fingerprint.as_deref()) {
                warn!(%peer, %device_id, "证书指纹不匹配，拒绝连接");
                write_message(&mut send, &PeerMessage::auth_fail("证书指纹不匹配")).await?;
                send.finish().ok();
                wait_for_peer_close(&conn).await;
                return Ok(());
            }
            if state.peers().fingerprint_for(&device_id).is_none() {
                if let Some(fp) = fingerprint {
                    state.peers().set_fingerprint(&device_id, fp);
                }
            }
            write_message(&mut send, &PeerMessage::auth_ok()).await?;
            info!(%peer, %device_id, "数据链路已建立");
            let (tx, rx) = tokio::sync::mpsc::channel(64);
            let link_id = state.attach_peer_link(tx);
            let result = data_loop(
                state.clone(),
                conn.clone(),
                recv,
                send,
                device_id.clone(),
                rx,
            )
            .await;
            state.detach_peer_link(link_id);
            info!(%device_id, "数据链路关闭");
            result
        }
        other => {
            warn!(%peer, kind = other.kind(), "首帧类型不符合预期，断开");
            send.finish().ok();
            wait_for_peer_close(&conn).await;
            Ok(())
        }
    }
}

/// 已记录指纹时必须一致；没有记录（旧版本配对）时允许并稍后补记。
fn fingerprint_allowed(state: &AppState, device_id: &str, presented: Option<&str>) -> bool {
    match state.peers().fingerprint_for(device_id) {
        Some(expected) => presented == Some(expected.as_str()),
        None => true,
    }
}

/// 等对端关闭连接再返回，避免服务端先 drop 导致握手响应丢失。
async fn wait_for_peer_close(conn: &quinn::Connection) {
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), conn.closed()).await;
}

async fn data_loop<R, W>(
    state: AppState,
    conn: quinn::Connection,
    mut reader: R,
    mut writer: W,
    device_id: String,
    mut outbound: tokio::sync::mpsc::Receiver<PeerMessage>,
) -> Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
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
                        if write_message(&mut writer, &PeerMessage::Pong { schema: PEER_SCHEMA })
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    PeerMessage::Pong { .. } => {}
                    PeerMessage::StreamRequest {
                        stream_id,
                        width,
                        height,
                        fps,
                        bitrate_kbps,
                        codec,
                        ..
                    } => {
                        match crate::video::prepare(stream_id, width, height, fps, bitrate_kbps, codec) {
                            Ok(plan) => {
                                let cancelled = state.register_stream(stream_id);
                                let accept = plan.accept.clone();
                                if write_message(&mut writer, &accept).await.is_err() {
                                    state.unregister_stream(stream_id);
                                    break;
                                }
                                tokio::spawn(crate::video::run_sender(
                                    state.clone(),
                                    conn.clone(),
                                    plan,
                                    cancelled,
                                ));
                            }
                            Err(reason) => {
                                info!(%device_id, stream_id, %reason, "拒绝串流请求");
                                if write_message(
                                    &mut writer,
                                    &PeerMessage::stream_reject(stream_id, reason),
                                )
                                .await
                                .is_err()
                                {
                                    break;
                                }
                            }
                        }
                    }
                    PeerMessage::StreamStop { stream_id, .. } => {
                        state.cancel_stream(stream_id);
                    }
                    PeerMessage::StreamAccept { .. } | PeerMessage::StreamReject { .. } => {}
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
    writer.shutdown().await.ok();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::handle;
    use crate::state::AppState;
    use meshdesk_core::config::Config;
    use meshdesk_core::protocol::{DeviceIdentity, Platform, Role};

    fn state(name: &str) -> AppState {
        let mut config = Config::default();
        config.id = format!("id-{name}");
        config.device_name = name.to_string();
        config.role = Role::Node;
        config.link_listen = "127.0.0.1:0".into();
        let identity = DeviceIdentity {
            id: config.id.clone(),
            name: name.to_string(),
            platform: Platform::Linux,
            role: Role::Node,
        };
        AppState::new(config, identity, "token".into())
    }

    #[tokio::test]
    async fn pair_and_auth_over_quic() {
        let node = state("node");
        let hub = state("hub");
        let listen =
            crate::tls::server_endpoint(node.tls(), "127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = listen.local_addr().unwrap().port();
        let node_srv = node.clone();
        let server = tokio::spawn(async move {
            while let Some(incoming) = listen.accept().await {
                let st = node_srv.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        let peer = conn.remote_address();
                        let fp = crate::tls::peer_fingerprint(&conn);
                        let _ = handle(st, conn, peer, fp).await;
                    }
                });
            }
        });

        // node 生成配对码；hub 先在发现表里登记 node 的地址。
        let code = node.pairing().issue();
        hub.peers()
            .remember(&node.identity(), Some("127.0.0.1".into()), addr, None, None);
        let name = crate::session::pair_with(&hub, "id-node", &code)
            .await
            .unwrap();
        assert_eq!(name, "node");
        assert_eq!(
            hub.peers().fingerprint_for("id-node").as_deref(),
            Some(node.tls().fingerprint.as_str())
        );
        // node 侧也记录 hub 的密钥与证书指纹。
        assert_eq!(
            node.peers().fingerprint_for("id-hub").as_deref(),
            Some(hub.tls().fingerprint.as_str())
        );

        // 指纹不匹配时拒绝连接。
        node.peers().set_fingerprint("id-hub", "00".repeat(32));
        let err = crate::session::connect(&hub, "id-node").await.unwrap_err();
        assert!(err.to_string().contains("指纹"), "unexpected: {err}");

        // 恢复指纹后可正常建立会话。
        node.peers()
            .set_fingerprint("id-hub", hub.tls().fingerprint.clone());
        crate::session::connect(&hub, "id-node").await.unwrap();
        assert_eq!(hub.sessions().active_peer().as_deref(), Some("id-node"));
        server.abort();
    }
}
