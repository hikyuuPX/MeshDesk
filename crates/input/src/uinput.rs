//! 用 `uinput` 合成一个内核级虚拟鼠标。
//!
//! 不依赖显示服务器：GNOME/KDE 的 Wayland 会话与 X11 会话都能收到它的
//! 相对位移、按键与滚轮。相比 XTEST 的优势是 Wayland 原生窗口也生效；
//! 代价是这个设备**只能做相对移动**，没法直接把光标放到某个绝对坐标，
//! 因此 Wayland 下跨屏靠显式切换（`meshd switch <target>`），不走边缘越界。

#![cfg(target_os = "linux")]

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent as RawEvent, KeyCode, RelativeAxisCode};
use meshdesk_core::protocol::{InputEvent, MouseButton};

use crate::{InputError, InputSink};

/// `uinput` 设备名；抓取端会跳过带这个前缀的设备，避免自己抓自己。
pub const VIRTUAL_NAME: &str = "MeshDesk Virtual Mouse";

/// 内核级虚拟鼠标。
pub struct UinputSink {
    device: VirtualDevice,
}

impl UinputSink {
    /// 打开 `/dev/uinput` 并注册一个相对坐标鼠标设备。
    ///
    /// 失败通常是权限问题：需要 udev 规则把 `/dev/uinput` 交给 `input` 组
    /// （`KERNEL=="uinput", GROUP="input", MODE="0660"`）。
    pub fn connect() -> Result<Self, InputError> {
        let keys = AttributeSet::from_iter([
            KeyCode::BTN_LEFT,
            KeyCode::BTN_RIGHT,
            KeyCode::BTN_MIDDLE,
            KeyCode::BTN_SIDE,
            KeyCode::BTN_EXTRA,
        ]);
        let axes = AttributeSet::from_iter([
            RelativeAxisCode::REL_X,
            RelativeAxisCode::REL_Y,
            RelativeAxisCode::REL_WHEEL,
            RelativeAxisCode::REL_HWHEEL,
        ]);
        let device = VirtualDevice::builder()
            .map_err(|err| InputError::Uinput(err.to_string()))?
            .name(VIRTUAL_NAME)
            .with_keys(&keys)
            .map_err(|err| InputError::Uinput(err.to_string()))?
            .with_relative_axes(&axes)
            .map_err(|err| InputError::Uinput(err.to_string()))?
            .build()
            .map_err(|err| InputError::Uinput(err.to_string()))?;
        Ok(Self { device })
    }
}

fn button_code(button: MouseButton) -> KeyCode {
    match button {
        MouseButton::Left => KeyCode::BTN_LEFT,
        MouseButton::Right => KeyCode::BTN_RIGHT,
        MouseButton::Middle => KeyCode::BTN_MIDDLE,
        MouseButton::Back => KeyCode::BTN_SIDE,
        MouseButton::Forward => KeyCode::BTN_EXTRA,
    }
}

fn rel_event(code: RelativeAxisCode, value: i32) -> RawEvent {
    RawEvent::new(EventType::RELATIVE.0, code.0, value)
}

impl InputSink for UinputSink {
    fn apply(&mut self, event: &InputEvent) -> Result<(), InputError> {
        match event {
            InputEvent::Pointer { dx, dy, absolute } => {
                // 绝对坐标在这个后端上没有意义：调用方只在 X11 的边缘越界逻辑里用绝对坐标，
                // 那条路径不会选中 uinput（Wayland 下走显式切换）。这里按增量处理，
                // 让"回到本机"时的 warp 至少不会把光标挪到屏幕外。
                if *absolute {
                    return Ok(());
                }
                let (x, y) = (*dx as i32, *dy as i32);
                if x == 0 && y == 0 {
                    return Ok(());
                }
                self.device
                    .emit(&[
                        rel_event(RelativeAxisCode::REL_X, x),
                        rel_event(RelativeAxisCode::REL_Y, y),
                        syn(),
                    ])
                    .map_err(|err| InputError::Uinput(err.to_string()))?;
            }
            InputEvent::Button { button, pressed } => {
                let code = button_code(*button);
                self.device
                    .emit(&[
                        RawEvent::new(EventType::KEY.0, code.0, i32::from(*pressed)),
                        syn(),
                    ])
                    .map_err(|err| InputError::Uinput(err.to_string()))?;
            }
            InputEvent::Wheel { dx, dy } => {
                let mut events: Vec<RawEvent> = wheel_deltas(*dx, *dy)
                    .into_iter()
                    .map(|(code, value)| rel_event(code, value))
                    .collect();
                if events.is_empty() {
                    return Ok(());
                }
                events.push(syn());
                self.device
                    .emit(&events)
                    .map_err(|err| InputError::Uinput(err.to_string()))?;
            }
            InputEvent::Key { .. } => {
                // 键盘还没接进抓取（M3）：这里没有按键集合可以合成，忽略而不是报错。
            }
        }
        Ok(())
    }

    fn backend(&self) -> &'static str {
        "uinput"
    }
}

/// 协议里的滚轮增量 → evdev 的 REL_* 增量。
///
/// evdev 的 `REL_WHEEL` 正方向是"向上滚"，协议里 `dy` 正方向是"向下滚"，所以取反；
/// `REL_HWHEEL` 正方向是向右，与协议一致。
fn wheel_deltas(dx: f64, dy: f64) -> Vec<(RelativeAxisCode, i32)> {
    let mut out = Vec::with_capacity(2);
    if dy != 0.0 {
        out.push((RelativeAxisCode::REL_WHEEL, -(dy as i32)));
    }
    if dx != 0.0 {
        out.push((RelativeAxisCode::REL_HWHEEL, dx as i32));
    }
    out
}

fn syn() -> RawEvent {
    RawEvent::new(EventType::SYNCHRONIZATION.0, 0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_map_to_linux_keycodes() {
        assert_eq!(button_code(MouseButton::Left), KeyCode::BTN_LEFT);
        assert_eq!(button_code(MouseButton::Right), KeyCode::BTN_RIGHT);
        assert_eq!(button_code(MouseButton::Middle), KeyCode::BTN_MIDDLE);
        assert_eq!(button_code(MouseButton::Back), KeyCode::BTN_SIDE);
        assert_eq!(button_code(MouseButton::Forward), KeyCode::BTN_EXTRA);
    }

    #[test]
    fn wheel_vertical_is_inverted_for_evdev() {
        assert_eq!(
            wheel_deltas(0.0, 1.0),
            vec![(RelativeAxisCode::REL_WHEEL, -1)]
        );
        assert_eq!(
            wheel_deltas(0.0, -3.0),
            vec![(RelativeAxisCode::REL_WHEEL, 3)]
        );
        assert_eq!(
            wheel_deltas(2.0, 0.0),
            vec![(RelativeAxisCode::REL_HWHEEL, 2)]
        );
        assert!(wheel_deltas(0.0, 0.0).is_empty());
    }
}
