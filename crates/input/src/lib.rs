//! 输入注入与剪贴板的后端抽象。
//!
//! daemon 只依赖这里的 trait；平台后端（X11、Wayland、Windows）各自实现，
//! 在运行时探测可用性并降级到 [`NullInputSink`] / [`MemoryClipboard`]。

use meshdesk_core::protocol::InputEvent;

#[cfg(all(unix, not(target_os = "macos"), feature = "x11"))]
pub mod clipboard;
/// Linux evdev 物理设备抓取；其它平台没有这个模块。
#[cfg(target_os = "linux")]
pub mod evdev;
#[cfg(target_os = "linux")]
pub use evdev::{Capture, DeviceKind, DeviceSummary};
/// Linux uinput 合成虚拟鼠标；Wayland 与 X11 通用。
#[cfg(target_os = "linux")]
pub mod uinput;
#[cfg(target_os = "linux")]
pub use uinput::UinputSink;
#[cfg(all(unix, not(target_os = "macos"), feature = "x11"))]
pub mod x11;
#[cfg(all(unix, not(target_os = "macos"), feature = "x11"))]
pub use x11::{cursor_position, screen_size};

/// 后端统一错误。daemon 会把它翻译成 HTTP 503。
#[derive(Debug, thiserror::Error)]
pub enum InputError {
    #[error("当前平台没有可用的输入后端")]
    Unsupported,
    #[error("X11 连接失败：{0}")]
    X11(String),
    #[error("无法把键名映射到 keycode：{0}")]
    UnknownKey(String),
    #[error("剪贴板不可用：{0}")]
    Clipboard(String),
    #[error("输入抓取失败：{0}")]
    Capture(String),
    #[error("uinput 不可用：{0}")]
    Uinput(String),
}

/// 把协议里的输入事件落到本机。
pub trait InputSink: Send {
    fn apply(&mut self, event: &InputEvent) -> Result<(), InputError>;
    /// 后端标识，写进 `/api/v1/status` 方便排查。
    fn backend(&self) -> &'static str;
    /// 本机桌面像素尺寸；需要把绝对坐标归一到设备轴范围的后端才会用到。
    fn set_screen_size(&mut self, _width: u32, _height: u32) {}
}

/// 本机剪贴板（M1 只支持文本）。
pub trait Clipboard: Send {
    fn get_text(&mut self) -> Result<Option<String>, InputError>;
    fn set_text(&mut self, text: &str) -> Result<(), InputError>;
    fn backend(&self) -> &'static str;
}

/// 记录事件但不真正注入。用于测试、无图形会话和未实现的平台。
#[derive(Debug, Default)]
pub struct NullInputSink {
    applied: Vec<InputEvent>,
}

impl NullInputSink {
    /// 已"注入"的事件，按顺序。
    pub fn applied(&self) -> &[InputEvent] {
        &self.applied
    }
}

impl InputSink for NullInputSink {
    fn apply(&mut self, event: &InputEvent) -> Result<(), InputError> {
        self.applied.push(event.clone());
        Ok(())
    }

    fn backend(&self) -> &'static str {
        "null"
    }
}

/// 进程内剪贴板。测试用，也是没有图形会话时的降级实现。
#[derive(Debug, Default)]
pub struct MemoryClipboard {
    text: Option<String>,
}

impl Clipboard for MemoryClipboard {
    fn get_text(&mut self) -> Result<Option<String>, InputError> {
        Ok(self.text.clone())
    }

    fn set_text(&mut self, text: &str) -> Result<(), InputError> {
        self.text = Some(text.to_string());
        Ok(())
    }

    fn backend(&self) -> &'static str {
        "memory"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshdesk_core::protocol::MouseButton;

    #[test]
    fn null_sink_records_events_in_order() {
        let mut sink = NullInputSink::default();
        sink.apply(&InputEvent::Pointer {
            dx: 4.0,
            dy: -2.0,
            absolute: false,
        })
        .unwrap();
        sink.apply(&InputEvent::Button {
            button: MouseButton::Left,
            pressed: true,
        })
        .unwrap();

        let events = sink.applied();
        assert_eq!(events.len(), 2);
        assert!(matches!(
            events[0],
            InputEvent::Pointer { dx, .. } if dx == 4.0
        ));
        assert!(matches!(
            events[1],
            InputEvent::Button {
                button: MouseButton::Left,
                pressed: true
            }
        ));
        assert_eq!(sink.backend(), "null");
    }

    #[test]
    fn memory_clipboard_roundtrips() {
        let mut clip = MemoryClipboard::default();
        assert_eq!(clip.get_text().unwrap(), None);
        clip.set_text("你好，MeshDesk").unwrap();
        assert_eq!(clip.get_text().unwrap().as_deref(), Some("你好，MeshDesk"));
    }
}
