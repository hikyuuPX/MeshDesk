//! 本地 IPC：HTTP + WebSocket。契约见仓库根 `api.md`。

use axum::{
    Json, Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use meshdesk_core::protocol::{DaemonEvent, EVENT_SCHEMA, InputEvent};
use meshdesk_input::InputError;
use serde_json::{Value, json};
use tokio::time::{self, Duration};

use crate::state::AppState;

/// 组装路由。`/healthz` 免鉴权，其余接口要求 Bearer token。
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/api/v1/status", get(status))
        .route("/api/v1/devices", get(devices))
        .route("/api/v1/pair", post(pair))
        .route("/api/v1/config", get(get_config))
        .route("/api/v1/events", get(events))
        .route("/api/v1/inject", post(inject))
        .route("/api/v1/clipboard", get(clipboard_get).put(clipboard_set))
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
        "device": device,
        "listen": config.listen,
        "paired_peers": config.peers.len(),
        "active_sessions": 0,
        "input_backend": st.input_backend(),
    })))
}

async fn devices(headers: HeaderMap, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    // M0 没有发现后端，返回空列表。
    Ok(Json(json!([])))
}

async fn pair(headers: HeaderMap, State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    Err(ApiError::NotImplemented)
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
    st.clipboard_set(&body.text).map_err(ApiError::Backend)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_config(
    headers: HeaderMap,
    State(st): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    auth(&headers, &st)?;
    let config = st.config();
    Ok(Json(json!(config)))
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
    NotImplemented,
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
            Self::NotImplemented => (
                StatusCode::NOT_IMPLEMENTED,
                "not_implemented",
                "该能力尚未实现".to_string(),
            ),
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
