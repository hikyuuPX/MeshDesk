//! 用 `uinput` 合成一个内核级虚拟鼠标。
//!
//! 不依赖显示服务器：GNOME/KDE 的 Wayland 会话与 X11 会话都能收到。
//! 设备声明了绝对坐标轴（ABS_X/ABS_Y）和滚轮相对轴：Wayland 下相对位移会经过
//! 合成器的指针加速，注入的位移和实际光标位移不一致，Router 的虚拟坐标会漂移；
//! 绝对坐标则 1:1 落到桌面，跨屏边界判断才准确。绝对坐标按本机桌面尺寸归一到
//! 0..65535 的设备轴范围。

#![cfg(target_os = "linux")]

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent as RawEvent, KeyCode,
    RelativeAxisCode, UinputAbsSetup,
};
use meshdesk_core::protocol::{InputEvent, MouseButton};

use crate::{InputError, InputSink};

/// `uinput` 设备名；抓取端会跳过带这个前缀的设备，避免自己抓自己。
pub const VIRTUAL_NAME: &str = "MeshDesk Virtual Mouse";
/// 虚拟键盘设备名；同样带 `MeshDesk` 前缀。
pub const KEYBOARD_NAME: &str = "MeshDesk Virtual Keyboard";

/// Linux 键盘键码上限（`KEY_MAX`），虚拟键盘按这个范围声明能力。
const KEY_MAX: u16 = 0x2ff;

/// 设备绝对坐标轴的上限；实际像素坐标按本机桌面尺寸线性映射进来。
const AXIS_MAX: i32 = 65535;

/// 内核级虚拟鼠标（绝对定位 + 相对滚轮）。
pub struct UinputSink {
    device: VirtualDevice,
    /// 独立的虚拟键盘设备；键位与物理键盘一致，布局由接收端决定。
    keyboard: VirtualDevice,
    /// 本机桌面包围盒的像素尺寸，用来把绝对坐标归一化到设备轴范围。
    size: (u32, u32),
    /// 最近一次注入的桌面像素坐标；收到相对位移时据此推算新位置。
    position: Option<(f64, f64)>,
}

impl UinputSink {
    /// 打开 `/dev/uinput` 并注册一个绝对坐标鼠标设备。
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
        let axes =
            AttributeSet::from_iter([RelativeAxisCode::REL_WHEEL, RelativeAxisCode::REL_HWHEEL]);
        let abs_setup = |code: AbsoluteAxisCode| {
            UinputAbsSetup::new(code, AbsInfo::new(0, 0, AXIS_MAX, 0, 0, 0))
        };
        let device = VirtualDevice::builder()
            .map_err(|err| InputError::Uinput(err.to_string()))?
            .name(VIRTUAL_NAME)
            .with_keys(&keys)
            .map_err(|err| InputError::Uinput(err.to_string()))?
            .with_relative_axes(&axes)
            .map_err(|err| InputError::Uinput(err.to_string()))?
            .with_absolute_axis(&abs_setup(AbsoluteAxisCode::ABS_X))
            .map_err(|err| InputError::Uinput(err.to_string()))?
            .with_absolute_axis(&abs_setup(AbsoluteAxisCode::ABS_Y))
            .map_err(|err| InputError::Uinput(err.to_string()))?
            .build()
            .map_err(|err| InputError::Uinput(err.to_string()))?;

        // 虚拟键盘声明 Linux 的整个键码范围，这样任何键盘事件都能注入。
        let key_codes = AttributeSet::from_iter((1..=KEY_MAX).map(KeyCode));
        let keyboard = VirtualDevice::builder()
            .map_err(|err| InputError::Uinput(err.to_string()))?
            .name(KEYBOARD_NAME)
            .with_keys(&key_codes)
            .map_err(|err| InputError::Uinput(err.to_string()))?
            .build()
            .map_err(|err| InputError::Uinput(err.to_string()))?;

        Ok(Self {
            device,
            keyboard,
            size: (1920, 1080),
            position: None,
        })
    }
}

/// 像素坐标 → 设备轴值。
fn scale_axis(value: f64, size: u32) -> i32 {
    if size <= 1 {
        return 0;
    }
    let last = f64::from(size - 1);
    ((value.clamp(0.0, last) / last) * f64::from(AXIS_MAX)).round() as i32
}

fn abs_event(code: AbsoluteAxisCode, value: i32) -> RawEvent {
    RawEvent::new(EventType::ABSOLUTE.0, code.0, value)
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

/// 协议里的键盘事件统一是 `evdev:<code>`；取不出数字就忽略。
pub(crate) fn evdev_number(code: &str) -> Option<u16> {
    code.strip_prefix("evdev:")?.parse().ok()
}

impl InputSink for UinputSink {
    fn apply(&mut self, event: &InputEvent) -> Result<(), InputError> {
        match event {
            InputEvent::Pointer { dx, dy, absolute } => {
                // 绝对事件是桌面像素坐标；相对事件按上一次注入位置累加推算
                // （老对端或相对后端路径仍可能发相对增量）。
                // 相对事件必须有一个起点；首次收到相对位移（例如画面窗口只发
                // 相对增量）时从桌面中心开始累积，避免被静默丢弃。
                let (px, py) = match self.position {
                    Some(pos) => pos,
                    None => (
                        f64::from(self.size.0.max(1)) / 2.0,
                        f64::from(self.size.1.max(1)) / 2.0,
                    ),
                };
                let (nx, ny) = if *absolute {
                    (*dx, *dy)
                } else {
                    (px + *dx, py + *dy)
                };
                let (width, height) = (self.size.0.max(1), self.size.1.max(1));
                let x = nx.clamp(0.0, f64::from(width - 1));
                let y = ny.clamp(0.0, f64::from(height - 1));
                self.position = Some((x, y));
                self.device
                    .emit(&[
                        abs_event(AbsoluteAxisCode::ABS_X, scale_axis(x, width)),
                        abs_event(AbsoluteAxisCode::ABS_Y, scale_axis(y, height)),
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
            InputEvent::Key { code, pressed, .. } => {
                // 键码统一是 `evdev:<code>`，直接按同一个键码注入，跨机布局
                // 由接收端合成器的 XKB 决定；`modifiers` 只是修饰键快照，不需要用。
                if let Some(raw) = evdev_number(code) {
                    self.keyboard
                        .emit(&[
                            RawEvent::new(EventType::KEY.0, raw, i32::from(*pressed)),
                            syn(),
                        ])
                        .map_err(|err| InputError::Uinput(err.to_string()))?;
                }
            }
        }
        Ok(())
    }

    fn backend(&self) -> &'static str {
        "uinput"
    }

    fn set_screen_size(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.size = (width, height);
        }
    }
}

/// 协议里的滚轮增量 → evdev 的 REL_* 增量。
///
/// 协议 `dy > 0` 表示向上滚，与 evdev `REL_WHEEL` 正方向一致；`dx > 0` 表示向右滚，
/// 与 `REL_HWHEEL` 正方向一致。两端都不需要翻转符号。
fn wheel_deltas(dx: f64, dy: f64) -> Vec<(RelativeAxisCode, i32)> {
    let mut out = Vec::with_capacity(2);
    if dy != 0.0 {
        out.push((RelativeAxisCode::REL_WHEEL, dy as i32));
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
    fn absolute_axis_scales_across_desktop() {
        assert_eq!(scale_axis(0.0, 4480), 0);
        assert_eq!(scale_axis(4479.0, 4480), AXIS_MAX);
        // 轴范围中点对应最后像素坐标的中点。
        let mid = scale_axis((4480.0 - 1.0) / 2.0, 4480);
        assert!((mid - AXIS_MAX / 2).abs() <= 1);
    }

    #[test]
    fn evdev_key_events_are_parsed() {
        assert_eq!(evdev_number("evdev:30"), Some(30));
        assert_eq!(evdev_number("evdev:not-a-number"), None);
        assert_eq!(evdev_number("KeyA"), None);
    }

    #[test]
    fn buttons_map_to_linux_keycodes() {
        assert_eq!(button_code(MouseButton::Left), KeyCode::BTN_LEFT);
        assert_eq!(button_code(MouseButton::Right), KeyCode::BTN_RIGHT);
        assert_eq!(button_code(MouseButton::Middle), KeyCode::BTN_MIDDLE);
        assert_eq!(button_code(MouseButton::Back), KeyCode::BTN_SIDE);
        assert_eq!(button_code(MouseButton::Forward), KeyCode::BTN_EXTRA);
    }

    #[test]
    fn wheel_vertical_matches_protocol_direction() {
        assert_eq!(
            wheel_deltas(0.0, 1.0),
            vec![(RelativeAxisCode::REL_WHEEL, 1)]
        );
        assert_eq!(
            wheel_deltas(0.0, -3.0),
            vec![(RelativeAxisCode::REL_WHEEL, -3)]
        );
        assert_eq!(
            wheel_deltas(2.0, 0.0),
            vec![(RelativeAxisCode::REL_HWHEEL, 2)]
        );
        assert!(wheel_deltas(0.0, 0.0).is_empty());
    }
}
