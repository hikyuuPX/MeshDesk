//! 跨进程共享的协议类型：设备、能力、输入事件、事件流。

use serde::{Deserialize, Serialize};

/// 事件流 schema 版本。改动载荷时递增。
pub const EVENT_SCHEMA: u32 = 1;

fn event_schema() -> u32 {
    EVENT_SCHEMA
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Linux,
    Windows,
    Macos,
    #[default]
    Unknown,
}

impl Platform {
    /// 当前编译目标对应的平台标识。
    pub fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Unknown
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// 键鼠物理所在的机器，通常也是布局的坐标原点。
    Hub,
    #[default]
    Node,
}

/// 设备可承担的能力，配对时用于协商。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    InputInjection,
    ScreenCapture,
    VirtualDisplay,
    Clipboard,
    H264,
    Hevc,
    Av1,
}

/// 本机身份。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceIdentity {
    pub id: String,
    pub name: String,
    pub platform: Platform,
    pub role: Role,
}

/// 对端设备（发现结果 + 配对状态）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub platform: Platform,
    pub role: Role,
    pub address: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    pub paired: bool,
    pub online: bool,
    /// RFC 3339 时间戳；M0 不引入 chrono，由调用方格式化。
    pub last_seen: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modifier {
    Ctrl,
    Shift,
    Alt,
    Meta,
}

/// 数据面输入事件。M0 只定义形状，M1 起走 QUIC。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum InputEvent {
    #[serde(rename = "input.pointer")]
    Pointer {
        dx: f64,
        dy: f64,
        #[serde(default)]
        absolute: bool,
    },
    #[serde(rename = "input.button")]
    Button { button: MouseButton, pressed: bool },
    /// dx > 0 向右滚，dy > 0 向上滚（与 evdev REL_WHEEL/REL_HWHEEL 正方向一致）。
    #[serde(rename = "input.wheel")]
    Wheel { dx: f64, dy: f64 },
    #[serde(rename = "input.key")]
    Key {
        code: String,
        pressed: bool,
        #[serde(default)]
        modifiers: Vec<Modifier>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionMode {
    /// 键鼠跨屏：对端只接收输入。
    Kvm,
    /// 串流：对端接收输入并回传画面。
    Stream,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardKind {
    Text,
    Image,
}

/// 推送给 UI 的事件流（WebSocket）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DaemonEvent {
    Hello {
        #[serde(default = "event_schema")]
        schema: u32,
        daemon_version: String,
    },
    Ping {
        #[serde(default = "event_schema")]
        schema: u32,
    },
    DeviceOnline {
        #[serde(default = "event_schema")]
        schema: u32,
        device: DeviceInfo,
    },
    DeviceOffline {
        #[serde(default = "event_schema")]
        schema: u32,
        id: String,
    },
    SessionStarted {
        #[serde(default = "event_schema")]
        schema: u32,
        id: String,
        peer_id: String,
        mode: SessionMode,
    },
    SessionEnded {
        #[serde(default = "event_schema")]
        schema: u32,
        id: String,
        reason: String,
    },
    ClipboardUpdated {
        #[serde(default = "event_schema")]
        schema: u32,
        kind: ClipboardKind,
        preview: String,
    },
    Error {
        #[serde(default = "event_schema")]
        schema: u32,
        code: String,
        message: String,
    },
}

/// UDP 发现广播端口。
pub const DISCOVERY_PORT: u16 = 47801;
/// 发现与对端帧的 schema 版本。
pub const PEER_SCHEMA: u32 = 1;

fn peer_schema() -> u32 {
    PEER_SCHEMA
}

/// 局域网发现信标，周期性广播到 `255.255.255.255:DISCOVERY_PORT`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Beacon {
    #[serde(default = "peer_schema")]
    pub schema: u32,
    pub version: String,
    pub device: DeviceIdentity,
    /// 对端可连的 TCP 端口：配对与链路共用。
    pub link_port: u16,
}

/// 串流视频编码格式。M3 先只支持 H.264。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodec {
    H264,
}

/// 两台机器之间的帧消息（配对、鉴权、输入转发、串流控制）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum PeerMessage {
    /// hub → node：请求配对，携带 node 上显示的 6 位码。
    #[serde(rename = "pair.request")]
    PairRequest {
        #[serde(default = "peer_schema")]
        schema: u32,
        device: DeviceIdentity,
        code: String,
    },
    /// node → hub：配对通过，下发共享密钥。
    #[serde(rename = "pair.accept")]
    PairAccept {
        #[serde(default = "peer_schema")]
        schema: u32,
        device: DeviceIdentity,
        secret: String,
    },
    #[serde(rename = "pair.reject")]
    PairReject {
        #[serde(default = "peer_schema")]
        schema: u32,
        reason: String,
    },
    /// 已配对设备建立链路时的鉴权。
    #[serde(rename = "auth")]
    Auth {
        #[serde(default = "peer_schema")]
        schema: u32,
        device_id: String,
        secret: String,
    },
    #[serde(rename = "auth.ok")]
    AuthOk {
        #[serde(default = "peer_schema")]
        schema: u32,
    },
    #[serde(rename = "auth.fail")]
    AuthFail {
        #[serde(default = "peer_schema")]
        schema: u32,
        reason: String,
    },
    #[serde(rename = "input")]
    Input {
        #[serde(default = "peer_schema")]
        schema: u32,
        event: InputEvent,
    },
    #[serde(rename = "clipboard")]
    Clipboard {
        #[serde(default = "peer_schema")]
        schema: u32,
        text: String,
    },
    /// 串流请求：请求对端按指定参数采集并编码一屏。
    #[serde(rename = "stream.request")]
    StreamRequest {
        #[serde(default = "peer_schema")]
        schema: u32,
        stream_id: u32,
        width: u16,
        height: u16,
        fps: u16,
        bitrate_kbps: u32,
        codec: VideoCodec,
    },
    /// 串流接受：实际使用的参数（可能被对端裁剪）。
    #[serde(rename = "stream.accept")]
    StreamAccept {
        #[serde(default = "peer_schema")]
        schema: u32,
        stream_id: u32,
        width: u16,
        height: u16,
        fps: u16,
        codec: VideoCodec,
    },
    #[serde(rename = "stream.reject")]
    StreamReject {
        #[serde(default = "peer_schema")]
        schema: u32,
        stream_id: u32,
        reason: String,
    },
    #[serde(rename = "stream.stop")]
    StreamStop {
        #[serde(default = "peer_schema")]
        schema: u32,
        stream_id: u32,
    },
    #[serde(rename = "ping")]
    Ping {
        #[serde(default = "peer_schema")]
        schema: u32,
    },
    #[serde(rename = "pong")]
    Pong {
        #[serde(default = "peer_schema")]
        schema: u32,
    },
}

impl PeerMessage {
    /// 消息类型名，日志与错误信息里用。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::PairRequest { .. } => "pair.request",
            Self::PairAccept { .. } => "pair.accept",
            Self::PairReject { .. } => "pair.reject",
            Self::Auth { .. } => "auth",
            Self::AuthOk { .. } => "auth.ok",
            Self::AuthFail { .. } => "auth.fail",
            Self::Input { .. } => "input",
            Self::Clipboard { .. } => "clipboard",
            Self::StreamRequest { .. } => "stream.request",
            Self::StreamAccept { .. } => "stream.accept",
            Self::StreamReject { .. } => "stream.reject",
            Self::StreamStop { .. } => "stream.stop",
            Self::Ping { .. } => "ping",
            Self::Pong { .. } => "pong",
        }
    }

    pub fn pair_request(device: DeviceIdentity, code: impl Into<String>) -> Self {
        Self::PairRequest {
            schema: PEER_SCHEMA,
            device,
            code: code.into(),
        }
    }

    pub fn pair_accept(device: DeviceIdentity, secret: impl Into<String>) -> Self {
        Self::PairAccept {
            schema: PEER_SCHEMA,
            device,
            secret: secret.into(),
        }
    }

    pub fn pair_reject(reason: impl Into<String>) -> Self {
        Self::PairReject {
            schema: PEER_SCHEMA,
            reason: reason.into(),
        }
    }

    pub fn auth(device_id: impl Into<String>, secret: impl Into<String>) -> Self {
        Self::Auth {
            schema: PEER_SCHEMA,
            device_id: device_id.into(),
            secret: secret.into(),
        }
    }

    pub fn auth_ok() -> Self {
        Self::AuthOk {
            schema: PEER_SCHEMA,
        }
    }

    pub fn auth_fail(reason: impl Into<String>) -> Self {
        Self::AuthFail {
            schema: PEER_SCHEMA,
            reason: reason.into(),
        }
    }

    pub fn input(event: InputEvent) -> Self {
        Self::Input {
            schema: PEER_SCHEMA,
            event,
        }
    }

    pub fn clipboard(text: impl Into<String>) -> Self {
        Self::Clipboard {
            schema: PEER_SCHEMA,
            text: text.into(),
        }
    }

    pub fn stream_request(
        stream_id: u32,
        width: u16,
        height: u16,
        fps: u16,
        bitrate_kbps: u32,
        codec: VideoCodec,
    ) -> Self {
        Self::StreamRequest {
            schema: PEER_SCHEMA,
            stream_id,
            width,
            height,
            fps,
            bitrate_kbps,
            codec,
        }
    }

    pub fn stream_accept(
        stream_id: u32,
        width: u16,
        height: u16,
        fps: u16,
        codec: VideoCodec,
    ) -> Self {
        Self::StreamAccept {
            schema: PEER_SCHEMA,
            stream_id,
            width,
            height,
            fps,
            codec,
        }
    }

    pub fn stream_reject(stream_id: u32, reason: impl Into<String>) -> Self {
        Self::StreamReject {
            schema: PEER_SCHEMA,
            stream_id,
            reason: reason.into(),
        }
    }

    pub fn stream_stop(stream_id: u32) -> Self {
        Self::StreamStop {
            schema: PEER_SCHEMA,
            stream_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_event_matches_wire_format() {
        let ev = InputEvent::Pointer {
            dx: 12.0,
            dy: -3.0,
            absolute: false,
        };
        let json = serde_json::to_value(&ev).unwrap();
        assert_eq!(json["type"], "input.pointer");
        assert_eq!(json["dx"], 12.0);
    }

    #[test]
    fn event_carries_schema() {
        let ev = DaemonEvent::Ping {
            schema: EVENT_SCHEMA,
        };
        let json = serde_json::to_value(&ev).unwrap();
        assert_eq!(json["schema"], 1);
        assert_eq!(json["type"], "ping");
    }

    #[test]
    fn platform_roundtrip() {
        let p: Platform = serde_json::from_str("\"windows\"").unwrap();
        assert_eq!(p, Platform::Windows);
    }

    #[test]
    fn stream_control_messages_roundtrip() {
        let msg = PeerMessage::stream_request(7, 1920, 1080, 60, 12_000, VideoCodec::H264);
        let json = serde_json::to_value(&msg).unwrap();
        assert_eq!(json["type"], "stream.request");
        assert_eq!(json["width"], 1920);
        assert_eq!(json["codec"], "h264");
        let back: PeerMessage = serde_json::from_value(json).unwrap();
        assert_eq!(back.kind(), "stream.request");

        let accept = PeerMessage::stream_accept(7, 1920, 1080, 60, VideoCodec::H264);
        let json = serde_json::to_value(&accept).unwrap();
        assert_eq!(json["type"], "stream.accept");
        let reject = PeerMessage::stream_reject(7, "忙");
        assert_eq!(reject.kind(), "stream.reject");
        let stop = PeerMessage::stream_stop(7);
        assert_eq!(stop.kind(), "stream.stop");
    }
}
