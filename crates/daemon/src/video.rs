//! 串流数据面：H.264 采集编码 → QUIC 单向流传帧 → 解码 → 本地 JPEG 预览。
//!
//! 控制消息（`stream.request/accept/reject/stop`）仍走对端链路的双向控制流；
//! 每路视频在 QUIC 连接上各开一条单向流，流内每帧分片前加 4 字节大端长度。

use meshdesk_core::protocol::{PeerMessage, VideoCodec};
use meshdesk_media::{
    Capturer, DEFAULT_MAX_PAYLOAD, EncoderSettings, Frame, FrameAssembler, H264Decoder,
    H264Encoder, TestPattern, fragment_frame,
};
use std::sync::Arc;
use tracing::{info, warn};

use crate::state::AppState;

/// 当前最新一帧的 JPEG 预览，供本地界面通过 WebSocket 拉取。
#[derive(Debug, Clone)]
pub struct LatestFrame {
    pub jpeg: Vec<u8>,
}

/// 把 RGBA 帧编码成 JPEG（质量 0-100）。
pub fn encode_jpeg(frame: &Frame, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let encoder = jpeg_encoder::Encoder::new(&mut out, quality);
    encoder
        .encode(
            &frame.rgba,
            frame.width as u16,
            frame.height as u16,
            jpeg_encoder::ColorType::Rgba,
        )
        .ok()?;
    Some(out)
}

/// 发送端准备结果：接受消息 + 采集器 + 编码器 + 实际参数。
pub struct SendPlan {
    pub accept: PeerMessage,
    pub stream_id: u32,
    pub capturer: Box<dyn Capturer>,
    pub encoder: H264Encoder,
    pub settings: EncoderSettings,
}

/// 决定串流输出尺寸：0 表示跟随桌面；显式请求的分辨率原样生效（不因桌面大小裁掉），
/// 宽高取偶数以满足 H.264 编码要求。
fn resolve_stream_size(
    width: u16,
    height: u16,
    desktop: Option<(u32, u32)>,
) -> Result<(u32, u32), String> {
    let (w, h) = if width == 0 || height == 0 {
        desktop.unwrap_or((1920, 1080))
    } else {
        (width as u32, height as u32)
    };
    let (w, h) = (w & !1, h & !1);
    if w < 2 || h < 2 {
        return Err("屏幕尺寸无效".to_string());
    }
    Ok((w, h))
}

/// 校验请求并准备采集/编码器；任何一步失败都返回给 hub 的拒绝原因。
pub fn prepare(
    stream_id: u32,
    width: u16,
    height: u16,
    fps: u16,
    bitrate_kbps: u32,
    codec: VideoCodec,
) -> Result<SendPlan, String> {
    let test_pattern = std::env::var("MESHDESK_STREAM_TESTPATTERN").is_ok_and(|v| v == "1");
    prepare_with(
        stream_id,
        width,
        height,
        fps,
        bitrate_kbps,
        codec,
        test_pattern,
    )
}

/// 与 `prepare` 相同，但采集源可显式指定（测试用测试图案）。
pub fn prepare_with(
    stream_id: u32,
    width: u16,
    height: u16,
    fps: u16,
    bitrate_kbps: u32,
    codec: VideoCodec,
    test_pattern: bool,
) -> Result<SendPlan, String> {
    if codec != VideoCodec::H264 {
        return Err("只支持 H.264".to_string());
    }
    if fps == 0 || fps > 120 {
        return Err("帧率必须在 1..=120".to_string());
    }
    let desktop = if test_pattern {
        None
    } else {
        meshdesk_input::screen_size().ok()
    };
    // 宽或高为 0 表示“原始”：跟随对端桌面尺寸；否则原样采用请求分辨率，
    // 高于对端桌面时由采集端缩放放大，保证实际画面与界面设置一致。
    let (width, height) = resolve_stream_size(width, height, desktop)?;
    let capturer = make_capturer(width, height, test_pattern)
        .ok_or_else(|| "当前环境无法采集屏幕".to_string())?;
    let settings = EncoderSettings {
        width,
        height,
        fps: fps as u32,
        bitrate_kbps: bitrate_kbps.max(500),
        keyframe_interval: fps as u32,
    };
    settings.validate().map_err(|err| err.to_string())?;
    let encoder = H264Encoder::new(settings).map_err(|err| err.to_string())?;
    Ok(SendPlan {
        accept: PeerMessage::stream_accept(stream_id, width as u16, height as u16, fps, codec),
        stream_id,
        capturer,
        encoder,
        settings,
    })
}

/// 选择采集源：测试图案优先；Wayland 会话走 Portal/PipeWire（gst-launch），
/// 否则用 X11 整屏采集（`MESHDESK_FORCE_X11=1` 可强制 X11 便于排查）。
fn make_capturer(width: u32, height: u32, test_pattern: bool) -> Option<Box<dyn Capturer>> {
    if test_pattern {
        return Some(Box::new(TestPattern::new(width, height)));
    }
    let wayland = std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland")
        || std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty());
    if wayland && !std::env::var("MESHDESK_FORCE_X11").is_ok_and(|v| v == "1") {
        if let Ok(capturer) = meshdesk_media::wayland::capturer(width, height) {
            return Some(capturer);
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(capturer) = meshdesk_media::capture::X11Capturer::new() {
            return Some(Box::new(capturer));
        }
    }
    None
}

/// 把采集帧双线性缩放到编码尺寸；尺寸相同则原样返回。
fn scale_frame(frame: &Frame, dst_width: u32, dst_height: u32) -> Frame {
    if frame.width == dst_width && frame.height == dst_height {
        return Frame {
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba.clone(),
        };
    }
    let sw = frame.width as usize;
    let sh = frame.height as usize;
    let dw = dst_width as usize;
    let dh = dst_height as usize;
    if sw == 0 || sh == 0 || frame.rgba.len() < sw * sh * 4 || dw == 0 || dh == 0 {
        return Frame {
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba.clone(),
        };
    }
    // 16.16 定点坐标，避免每像素浮点运算。
    let step_x = ((sw as u64) << 16) / dw as u64;
    let step_y = ((sh as u64) << 16) / dh as u64;
    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        let fy = (y as u64 * step_y) as usize;
        let y0 = (fy >> 16).min(sh - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let wy = (fy & 0xFFFF) as u32;
        for x in 0..dw {
            let fx = (x as u64 * step_x) as usize;
            let x0 = (fx >> 16).min(sw - 1);
            let x1 = (x0 + 1).min(sw - 1);
            let wx = (fx & 0xFFFF) as u32;
            let row0 = y0 * sw;
            let row1 = y1 * sw;
            let base = (y * dw + x) * 4;
            for c in 0..4 {
                let p00 = frame.rgba[(row0 + x0) * 4 + c] as u32;
                let p10 = frame.rgba[(row0 + x1) * 4 + c] as u32;
                let p01 = frame.rgba[(row1 + x0) * 4 + c] as u32;
                let p11 = frame.rgba[(row1 + x1) * 4 + c] as u32;
                let top = p00 as u64 * (0x10000 - wx) as u64 + p10 as u64 * wx as u64;
                let bottom = p01 as u64 * (0x10000 - wx) as u64 + p11 as u64 * wx as u64;
                let value = (top * (0x10000 - wy) as u64 + bottom * wy as u64) >> 32;
                out[base + c] = value as u8;
            }
        }
    }
    Frame {
        width: dst_width,
        height: dst_height,
        rgba: out,
    }
}

/// 串流结束时自动停止伴随的音频发送任务。
struct StopAudio(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for StopAudio {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// 采集 → 编码 → 分片写入 QUIC 单向流；按帧率节流，取消时结束流。
pub async fn run_sender(
    state: AppState,
    conn: quinn::Connection,
    mut plan: SendPlan,
    mut cancelled: tokio::sync::oneshot::Receiver<()>,
) {
    let stream_id = plan.stream_id;
    let some_interval =
        std::time::Duration::from_micros(1_000_000 / plan.settings.fps.max(1) as u64);
    let mut ticker = tokio::time::interval(some_interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let Ok(mut send) = conn.open_uni().await else {
        warn!(stream_id, "无法打开视频单向流");
        state.unregister_stream(stream_id);
        return;
    };
    // 音频与视频同生命周期：视频流结束（用户停止查看/断线）时一起停止。
    let audio_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    crate::audio::spawn_sender(conn.clone(), audio_stop.clone());
    let _audio_guard = StopAudio(audio_stop);
    let started = std::time::Instant::now();
    let mut frame_id: u32 = 0;
    loop {
        tokio::select! {
            _ = ticker.tick() => {
                let frame = match plan.capturer.capture() {
                    Ok(frame) => frame,
                    Err(err) => {
                        warn!(stream_id, error = %err, "屏幕采集失败，结束串流");
                        break;
                    }
                };
                let pts_ms = started.elapsed().as_millis() as u64;
                let frame = scale_frame(&frame, plan.settings.width, plan.settings.height);
                let encoded = match plan.encoder.encode(&frame, pts_ms) {
                    Ok(encoded) => encoded,
                    Err(err) => {
                        warn!(stream_id, error = %err, "H.264 编码失败，结束串流");
                        break;
                    }
                };
                if encoded.skipped || encoded.data.is_empty() {
                    continue;
                }
                frame_id = frame_id.wrapping_add(1);
                let packets = match fragment_frame(
                    stream_id,
                    frame_id,
                    pts_ms,
                    encoded.keyframe,
                    &encoded.data,
                    DEFAULT_MAX_PAYLOAD,
                ) {
                    Ok(packets) => packets,
                    Err(err) => {
                        warn!(stream_id, error = %err, "帧分片失败，结束串流");
                        break;
                    }
                };
                let mut failed = false;
                for packet in packets {
                    let mut buf = Vec::with_capacity(4 + packet.len());
                    buf.extend_from_slice(&(packet.len() as u32).to_be_bytes());
                    buf.extend_from_slice(&packet);
                    if send.write_all(&buf).await.is_err() {
                        failed = true;
                        break;
                    }
                }
                if failed {
                    info!(stream_id, "视频流对端已关闭");
                    state.unregister_stream(stream_id);
                    return;
                }
            }
            _ = &mut cancelled => {
                info!(stream_id, "串流被取消");
                break;
            }
        }
    }
    send.finish().ok();
    state.unregister_stream(stream_id);
}

/// hub 侧：接受对端在 QUIC 连接上打开的视频单向流，逐条解码并发布最新预览帧。
pub async fn recv_loop(state: AppState, conn: quinn::Connection) {
    loop {
        match conn.accept_uni().await {
            Ok(mut stream) => {
                let st = state.clone();
                tokio::spawn(async move {
                    // 用流首 4 字节区分视频与音频：音频流以魔数 MDAD 开头，
                    // 视频流以首包长度开头（保持旧视频流兼容）。
                    let mut head = [0u8; 4];
                    if stream.read_exact(&mut head).await.is_err() {
                        return;
                    }
                    let value = u32::from_be_bytes(head);
                    if value == crate::audio::AUDIO_MAGIC {
                        crate::audio::recv_stream(stream).await;
                    } else {
                        recv_stream(st, stream, Some(value)).await;
                    }
                });
            }
            Err(_) => break,
        }
    }
}

/// 读取一条视频流：4 字节长度 + 分片包；重组后 H.264 解码，再转 JPEG 发布。
async fn recv_stream(state: AppState, mut recv: quinn::RecvStream, first_len: Option<u32>) {
    let mut assembler = FrameAssembler::new();
    let Ok(mut decoder) = H264Decoder::new() else {
        warn!("初始化解码器失败");
        return;
    };
    let mut pending_len = first_len;
    loop {
        let len = if let Some(first) = pending_len.take() {
            first as usize
        } else {
            let mut len_buf = [0u8; 4];
            if recv.read_exact(&mut len_buf).await.is_err() {
                break;
            }
            u32::from_be_bytes(len_buf) as usize
        };
        if len == 0 || len > 2 * 1024 * 1024 {
            warn!(len, "视频包长度非法");
            break;
        }
        let mut packet = vec![0u8; len];
        if recv.read_exact(&mut packet).await.is_err() {
            break;
        }
        let frame = match assembler.push(&packet) {
            Ok(Some(frame)) => frame,
            Ok(None) => continue,
            Err(err) => {
                warn!(error = %err, "视频分片重组失败");
                continue;
            }
        };
        // 没有画面窗口订阅时不解码、不转 JPEG，避免空耗 CPU。
        if !state.has_video_subscribers() {
            continue;
        }
        match decoder.decode(&frame.data) {
            Ok(Some(image)) => {
                if let Some(jpeg) = encode_jpeg(&image, 80) {
                    state.publish_video(Arc::new(LatestFrame { jpeg }));
                }
            }
            Ok(None) => {}
            Err(err) => warn!(error = %err, "H.264 解码失败"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;
    use meshdesk_core::config::Config;
    use meshdesk_core::protocol::{DeviceIdentity, Platform, Role};
    use std::time::Duration;

    fn state(name: &str) -> AppState {
        let mut config = Config::default();
        config.id = format!("id-{name}");
        config.device_name = name.to_string();
        config.role = Role::Hub;
        let identity = DeviceIdentity {
            id: config.id.clone(),
            name: name.to_string(),
            platform: Platform::Linux,
            role: Role::Hub,
        };
        AppState::new(config, identity, "token".into())
    }

    #[test]
    fn resolve_stream_size_honors_settings_below_and_above_desktop() {
        assert_eq!(
            resolve_stream_size(1280, 720, Some((1920, 1080))).unwrap(),
            (1280, 720)
        );
        assert_eq!(
            resolve_stream_size(2560, 1440, Some((1920, 1080))).unwrap(),
            (2560, 1440)
        );
        assert_eq!(
            resolve_stream_size(0, 0, Some((1920, 1080))).unwrap(),
            (1920, 1080)
        );
        assert_eq!(
            resolve_stream_size(1281, 721, Some((1920, 1080))).unwrap(),
            (1280, 720)
        );
        assert_eq!(resolve_stream_size(0, 0, None).unwrap(), (1920, 1080));
        assert!(resolve_stream_size(0, 0, Some((1, 1))).is_err());
    }

    #[test]
    fn prepare_with_test_pattern_honors_resolution() {
        let plan = prepare_with(1, 640, 360, 30, 2000, VideoCodec::H264, true).unwrap();
        assert_eq!((plan.settings.width, plan.settings.height), (640, 360));
        assert_eq!(plan.settings.fps, 30);
    }

    #[test]
    fn scale_frame_downscales_uniform_image() {
        let frame = Frame {
            width: 4,
            height: 2,
            rgba: [10u8, 20, 30, 255].repeat(8),
        };
        let scaled = scale_frame(&frame, 2, 1);
        assert_eq!((scaled.width, scaled.height), (2, 1));
        assert_eq!(scaled.rgba.len(), 2 * 1 * 4);
        assert!(
            scaled
                .rgba
                .iter()
                .all(|v| *v == 10 || *v == 20 || *v == 30 || *v == 255)
        );
        assert_eq!(&scaled.rgba[0..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn scale_frame_keeps_same_size() {
        let frame = Frame {
            width: 2,
            height: 2,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        };
        let scaled = scale_frame(&frame, 2, 2);
        assert_eq!(scaled.rgba, frame.rgba);
    }

    #[tokio::test]
    async fn test_pattern_stream_reaches_peer_preview() {
        let sender_state = state("sender");
        let receiver_state = state("receiver");
        let server_endpoint =
            crate::tls::server_endpoint(sender_state.tls(), "127.0.0.1:0".parse().unwrap())
                .unwrap();
        let addr = server_endpoint.local_addr().unwrap();
        let client_endpoint = crate::tls::client_endpoint(receiver_state.tls()).unwrap();
        let accept =
            tokio::spawn(async move { server_endpoint.accept().await.unwrap().await.unwrap() });
        let client_conn = client_endpoint
            .connect(addr, "meshdesk")
            .unwrap()
            .await
            .unwrap();
        let server_conn = accept.await.unwrap();

        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        let plan = prepare_with(1, 320, 180, 15, 800, VideoCodec::H264, true).unwrap();
        let sender_task = tokio::spawn(run_sender(
            sender_state.clone(),
            server_conn,
            plan,
            cancel_rx,
        ));
        let recv_state = receiver_state.clone();
        let recv_task = tokio::spawn(async move { recv_loop(recv_state, client_conn).await });

        let mut frames = receiver_state.subscribe_video();
        let frame = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                frames.changed().await.unwrap();
                if let Some(frame) = frames.borrow().clone() {
                    return frame;
                }
            }
        })
        .await
        .expect("超时未收到预览帧");
        assert!(frame.jpeg.starts_with(&[0xFF, 0xD8]));
        let _ = cancel_tx.send(());
        sender_task.abort();
        recv_task.abort();
    }
}
