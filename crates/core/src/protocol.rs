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
}
