//! 本地 IPC：HTTP + WebSocket。契约见仓库根 `api.md`。

use axum::{
    Json, Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use meshdesk_core::config::ScreenRect;
use meshdesk_core::protocol::{DaemonEvent, EVENT_SCHEMA, InputEvent, VideoCodec};
use meshdesk_input::InputError;
use serde_json::{Value, json};
use tokio::time::{self, Duration};

use crate::screens;
use crate::state::{AppState, SettingsPatch};

/// 组装路由。`/healthz` 免鉴权，其余接口要求 Bearer token。
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/api/v1/status", get(status))
        .route("/api/v1/devices", get(devices))
        .route("/api/v1/pair", post(pair))
        .route("/api/v1/pairing", get(pairing_status).post(pairing_issue))
        .route("/api/v1/sessions", post(session_start).delete(session_stop))
        .route("/api/v1/forward", post(forward))
        .route("/api/v1/capture", post(capture))
        .route("/api/v1/switch", post(switch))
        .route("/api/v1/config", get(get_config).put(set_config))
        .route("/api/v1/screens", get(get_screens))
        .route("/api/v1/layout", put(set_layout))
        .route("/api/v1/shutdown", post(shutdown))
        .route("/api/v1/events", get(events))
        .route("/api/v1/inject", post(inject))
        .route("/api/v1/clipboard", get(clipboard_get).put(clipboard_set))
        .route("/api/v1/stream", post(stream_control))
        .route("/api/v1/video", get(video))
        .with_state(state)
}

async fn health(State(st): State<AppState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "version": meshdesk_core::VERSION,
        "uptime_s": st.uptime_s(),
    }))
}

async fn status(headers: HeaderMap, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let device = st.identity();
    let config = st.config();
    Ok(Json(json!({
        "version": meshdesk_core::VERSION,
        "device": device,
        "listen": config.listen,
        "peers_discovered": st.peers().len(),
        "paired_peers": st.peers().paired_len(),
        "active_session": st.sessions().active_peer(),
        "input_backend": st.input_backend(),
        "desktop_size": [st.desktop_size().0, st.desktop_size().1],
        "capture": st.hub().status_json(),
    })))
}

async fn devices(headers: HeaderMap, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let list: Vec<Value> = st
        .peers()
        .snapshot()
        .into_iter()
        .map(|peer| {
            json!({
                "id": peer.id,
                "name": peer.name,
                "platform": peer.platform,
                "role": peer.role,
                "address": peer.endpoint(),
                "paired": peer.paired(),
                "online": peer.online(),
            })
        })
        .collect();
    Ok(Json(json!(list)))
}

#[derive(Debug, serde::Deserialize)]
struct PairBody {
    peer_id: String,
    code: String,
}

/// hub 侧：用对端显示的 6 位码完成配对。
async fn pair(
    headers: HeaderMap,
    State(st): State<AppState>,
    Json(body): Json<PairBody>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    if body.code.len() != 6 || !body.code.chars().all(|c| c.is_ascii_digit()) {
        return Err(ApiError::BadRequest("配对码应为 6 位数字".to_string()));
    }
    let name = crate::session::pair_with(&st, &body.peer_id, &body.code)
        .await
        .map_err(|err| ApiError::Internal(err.to_string()))?;
    Ok(Json(
        json!({ "peer_id": body.peer_id, "name": name, "paired": true }),
    ))
}

/// node 侧：查看当前配对码与剩余秒数。
async fn pairing_status(
    headers: HeaderMap,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    match st.pairing().current() {
        Some((code, remaining)) => Ok(Json(
            json!({ "active": true, "code": code, "remaining_s": remaining }),
        )),
        None => Ok(Json(json!({ "active": false }))),
    }
}

/// node 侧：生成新的配对码（旧的立即失效）。
async fn pairing_issue(
    headers: HeaderMap,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let code = st.pairing().issue();
    let remaining = st.pairing().current().map(|(_, s)| s).unwrap_or(0);
    Ok(Json(
        json!({ "active": true, "code": code, "remaining_s": remaining }),
    ))
}

#[derive(Debug, serde::Deserialize)]
struct SessionBody {
    peer_id: String,
}

/// hub 侧：与已配对设备建立数据链路。
async fn session_start(
    headers: HeaderMap,
    State(st): State<AppState>,
    Json(body): Json<SessionBody>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let peer_id = crate::session::connect(&st, &body.peer_id)
        .await
        .map_err(|err| ApiError::Conflict(err.to_string()))?;
    Ok(Json(json!({ "active": true, "peer_id": peer_id })))
}

async fn session_stop(
    headers: HeaderMap,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    match st.sessions().stop() {
        Some(peer_id) => Ok(Json(json!({ "active": false, "peer_id": peer_id }))),
        None => Ok(Json(json!({ "active": false }))),
    }
}

/// hub 侧：把一条输入事件转发到当前会话。
async fn forward(
    headers: HeaderMap,
    State(st): State<AppState>,
    Json(event): Json<InputEvent>,
) -> Result<StatusCode, ApiError> {
    auth(&headers, &st)?;
    st.sessions()
        .send(event)
        .map_err(|err| ApiError::Conflict(err.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

/// 把一条输入事件注入本机。M1 用于自测，M2 起由数据面调用同一实现。
async fn inject(
    headers: HeaderMap,
    State(st): State<AppState>,
    Json(event): Json<InputEvent>,
) -> Result<StatusCode, ApiError> {
    auth(&headers, &st)?;
    st.apply_input(&event).map_err(ApiError::Backend)?;
    Ok(StatusCode::NO_CONTENT)
}

/// 开/关物理指针抓取。
async fn capture(
    headers: HeaderMap,
    State(st): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let enabled = body
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| ApiError::BadRequest("缺少布尔字段 enabled".to_string()))?;
    if enabled {
        st.start_capture()
            .await
            .map_err(|err| ApiError::Internal(err.to_string()))?;
    } else {
        st.stop_capture()
            .map_err(|err| ApiError::Internal(err.to_string()))?;
    }
    Ok(Json(st.hub().status_json()))
}

/// 显式切换输入焦点（Wayland 下代替边缘越界）。
async fn switch(
    headers: HeaderMap,
    State(st): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let target = body
        .get("target")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::BadRequest("缺少字符串字段 target".to_string()))?;
    let target = if target == "local" {
        crate::hub::Target::Local
    } else {
        crate::hub::Target::Remote(target.to_string())
    };
    st.hub()
        .switch(target)
        .map_err(|err| ApiError::Internal(err.to_string()))?;
    Ok(Json(st.hub().status_json()))
}

async fn clipboard_get(
    headers: HeaderMap,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let text = st.clipboard_get().map_err(ApiError::Backend)?;
    Ok(Json(json!({ "text": text })))
}

#[derive(Debug, serde::Deserialize)]
struct ClipboardWrite {
    text: String,
}

async fn clipboard_set(
    headers: HeaderMap,
    State(st): State<AppState>,
    Json(body): Json<ClipboardWrite>,
) -> Result<StatusCode, ApiError> {
    auth(&headers, &st)?;
    // 写入本地并尽力推给当前对端链路；对端只写本地，不会再推回来。
    st.clipboard_set_local(&body.text)
        .map_err(ApiError::Backend)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_config(
    headers: HeaderMap,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    Ok(Json(json!(st.config_snapshot())))
}

/// 修改设备名称/监听地址/发现设置并写回 config.toml；返回是否需重启服务生效。
async fn set_config(
    headers: HeaderMap,
    State(st): State<AppState>,
    Json(patch): Json<SettingsPatch>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let before = st.config_snapshot();
    let config = st.update_settings(patch).map_err(ApiError::BadRequest)?;
    let restart_required = before.device_name != config.device_name
        || before.listen != config.listen
        || before.link_listen != config.link_listen
        || before.discovery.enabled != config.discovery.enabled
        || before.discovery.port != config.discovery.port;
    Ok(Json(
        json!({ "config": config, "restart_required": restart_required }),
    ))
}

/// 识别本机显示器在桌面里的位置；布局编辑器用它一键填充本机屏幕。
async fn get_screens(
    headers: HeaderMap,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let screens = screens::detect_local_screens().map_err(ApiError::Internal)?;
    Ok(Json(json!({ "screens": screens })))
}

#[derive(Debug, serde::Deserialize)]
struct LayoutBody {
    layout: Vec<ScreenRect>,
}

/// 修改共享屏幕布局并写回 config.toml；接管运行中不允许改，避免路由用到旧布局。
async fn set_layout(
    headers: HeaderMap,
    State(st): State<AppState>,
    Json(body): Json<LayoutBody>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    if st.hub().is_running() {
        return Err(ApiError::Conflict("请先停止键鼠接管再修改布局".to_string()));
    }
    let layout = st.set_layout(body.layout).map_err(ApiError::BadRequest)?;
    Ok(Json(
        json!({ "layout": layout, "desktop_size": [st.desktop_size().0, st.desktop_size().1] }),
    ))
}

/// 停止本机守护进程：先回包，再退出进程，让桌面界面可以自己管理服务生命周期。
async fn shutdown(headers: HeaderMap, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(120)).await;
        std::process::exit(0);
    });
    Ok(Json(json!({ "ok": true })))
}

async fn events(headers: HeaderMap, State(st): State<AppState>, ws: WebSocketUpgrade) -> Response {
    if let Err(err) = auth(&headers, &st) {
        return err.into_response();
    }
    ws.on_upgrade(move |socket| pump(socket, st))
}

/// 连接后先发 `hello`，之后每 10 秒心跳；客户端断开即结束。
async fn pump(mut socket: WebSocket, st: AppState) {
    let hello = DaemonEvent::Hello {
        schema: EVENT_SCHEMA,
        daemon_version: meshdesk_core::VERSION.to_string(),
    };
    if send_event(&mut socket, &hello).await.is_err() {
        return;
    }

    let mut ticker = time::interval(Duration::from_secs(10));
    ticker.set_missed_tick_behavior(time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                let ping = DaemonEvent::Ping { schema: EVENT_SCHEMA };
                if send_event(&mut socket, &ping).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => match incoming {
                None | Some(Ok(Message::Close(_))) | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
        }
    }

    tracing::debug!(device = %st.identity().name, "事件流断开");
}

async fn send_event(socket: &mut WebSocket, event: &DaemonEvent) -> Result<(), axum::Error> {
    let text = serde_json::to_string(event).expect("DaemonEvent 必须可序列化");
    socket.send(Message::Text(text.into())).await
}

/// 请求对端开始/停止串流；实际帧通过 QUIC 单向流抵达后由 `/api/v1/video` 推送。
async fn stream_control(
    headers: HeaderMap,
    State(st): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let enabled = body
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| ApiError::BadRequest("缺少布尔字段 enabled".to_string()))?;
    let stream_id = body.get("stream_id").and_then(Value::as_u64).unwrap_or(1) as u32;
    let message = if enabled {
        // 宽/高为 0 或缺省表示“原始”：由对端按桌面尺寸决定。
        let width = body
            .get("width")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(8192) as u16;
        let height = body
            .get("height")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(8192) as u16;
        let fps = body.get("fps").and_then(Value::as_u64).unwrap_or(30) as u16;
        let bitrate_kbps = body
            .get("bitrate_kbps")
            .and_then(Value::as_u64)
            .unwrap_or(8000) as u32;
        meshdesk_core::protocol::PeerMessage::stream_request(
            stream_id,
            width,
            height,
            fps,
            bitrate_kbps,
            VideoCodec::H264,
        )
    } else {
        meshdesk_core::protocol::PeerMessage::stream_stop(stream_id)
    };
    if !st.send_to_peer(message) {
        return Err(ApiError::Conflict("当前没有可用的对端链路".to_string()));
    }
    Ok(Json(
        json!({ "ok": true, "stream_id": stream_id, "enabled": enabled }),
    ))
}

/// 订阅对端画面预览：每收到新帧就以二进制 WebSocket 消息推送一张 JPEG。
async fn video(headers: HeaderMap, State(st): State<AppState>, ws: WebSocketUpgrade) -> Response {
    if let Err(err) = auth(&headers, &st) {
        return err.into_response();
    }
    ws.on_upgrade(move |socket| push_video(socket, st))
}

async fn push_video(mut socket: WebSocket, st: AppState) {
    let mut frames = st.subscribe_video();
    loop {
        let frame = frames.borrow().clone();
        if let Some(frame) = frame {
            // 二进制帧格式：`MRGB` + u32 宽 + u32 高（大端）+ RGBA 像素。
            let mut message = Vec::with_capacity(12 + frame.rgba.len());
            message.extend_from_slice(b"MRGB");
            message.extend_from_slice(&frame.width.to_be_bytes());
            message.extend_from_slice(&frame.height.to_be_bytes());
            message.extend_from_slice(&frame.rgba);
            if socket.send(Message::Binary(message.into())).await.is_err() {
                break;
            }
        }
        tokio::select! {
            changed = frames.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => match incoming {
                None | Some(Ok(Message::Close(_))) | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
        }
    }
}

fn auth(headers: &HeaderMap, st: &AppState) -> Result<(), ApiError> {
    let supplied = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    match supplied {
        Some(token) if constant_time_eq(token.as_bytes(), st.token().as_bytes()) => Ok(()),
        _ => Err(ApiError::Unauthorized),
    }
}

/// 定长比较，避免 token 校验被计时侧信道利用。
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug)]
enum ApiError {
    Unauthorized,
    BadRequest(String),
    Conflict(String),
    Internal(String),
    Backend(InputError),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "缺少或错误的 Bearer token".to_string(),
            ),
            Self::BadRequest(message) => (StatusCode::BAD_REQUEST, "bad_request", message),
            Self::Conflict(message) => (StatusCode::CONFLICT, "conflict", message),
            Self::Internal(message) => (StatusCode::INTERNAL_SERVER_ERROR, "internal", message),
            Self::Backend(err) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "backend_error",
                format!("输入/剪贴板后端不可用：{err}"),
            ),
        };
        (
            status,
            Json(json!({ "error": { "code": code, "message": message } })),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::constant_time_eq;

    #[test]
    fn constant_time_eq_matches_equality() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
