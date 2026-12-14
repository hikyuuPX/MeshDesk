//! X11 输入注入后端，基于 XTEST 扩展。
//!
//! 适用范围：原生 X11 会话，以及 Wayland 下的 XWayland（`DISPLAY` 存在时）。
//! 注意：XWayland 只能影响 X11 客户端的焦点，原生 Wayland 应用收不到这些事件。

use meshdesk_core::protocol::{InputEvent, MouseButton};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, ConnectionExt as _, Window};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::{InputError, InputSink};

pub struct X11Sink {
    conn: RustConnection,
    root: Window,
    min_keycode: u8,
    keysyms_per_keycode: u8,
    keysyms: Vec<u32>,
}

impl X11Sink {
    /// 连接默认 `DISPLAY`，并确认服务端支持 XTEST 2.2。
    pub fn connect() -> Result<Self, InputError> {
        let (conn, screen_num) =
            x11rb::connect(None).map_err(|err| InputError::X11(err.to_string()))?;

        conn.xtest_get_version(2, 2)
            .map_err(|err| InputError::X11(err.to_string()))?
            .reply()
            .map_err(|err| InputError::X11(format!("XTEST 扩展不可用：{err}")))?;

        let root = conn.setup().roots[screen_num].root;
        let min_keycode = conn.setup().min_keycode;
        let max_keycode = conn.setup().max_keycode;
        let count = max_keycode.saturating_sub(min_keycode) + 1;
        let reply = conn
            .get_keyboard_mapping(min_keycode, count)
            .map_err(|err| InputError::X11(err.to_string()))?
            .reply()
            .map_err(|err| InputError::X11(format!("读取键盘映射失败：{err}")))?;

        Ok(Self {
            conn,
            root,
            min_keycode,
            keysyms_per_keycode: reply.keysyms_per_keycode,
            keysyms: reply.keysyms,
        })
    }

    fn fake_input(&self, event_type: u8, detail: u8) -> Result<(), InputError> {
        self.conn
            .xtest_fake_input(event_type, detail, x11rb::CURRENT_TIME, self.root, 0, 0, 0)
            .map_err(|err| InputError::X11(err.to_string()))?;
        Ok(())
    }

    fn fake_button(&self, button: u8, pressed: bool) -> Result<(), InputError> {
        let event_type = if pressed {
            xproto::BUTTON_PRESS_EVENT
        } else {
            xproto::BUTTON_RELEASE_EVENT
        };
        self.fake_input(event_type, button)
    }

    fn fake_key(&self, keycode: u8, pressed: bool) -> Result<(), InputError> {
        let event_type = if pressed {
            xproto::KEY_PRESS_EVENT
        } else {
            xproto::KEY_RELEASE_EVENT
        };
        self.fake_input(event_type, keycode)
    }

    /// 当前指针的根窗口坐标；Wayland 会话下可能拿不到真实光标位置。
    fn pointer_position(&self) -> Result<(i16, i16), InputError> {
        let reply = self
            .conn
            .query_pointer(self.root)
            .map_err(|err| InputError::X11(err.to_string()))?
            .reply()
            .map_err(|err| InputError::X11(format!("查询指针失败：{err}")))?;
        Ok((reply.root_x, reply.root_y))
    }

    fn move_pointer(&self, dx: f64, dy: f64, absolute: bool) -> Result<(), InputError> {
        let (x, y) = if absolute {
            (dx, dy)
        } else {
            let (px, py) = self.pointer_position()?;
            (px as f64 + dx, py as f64 + dy)
        };
        // XTEST 的 MOTION_NOTIFY 用绝对坐标。
        self.conn
            .xtest_fake_input(
                xproto::MOTION_NOTIFY_EVENT,
                0,
                x11rb::CURRENT_TIME,
                self.root,
                clamp_i16(x),
                clamp_i16(y),
                0,
            )
            .map_err(|err| InputError::X11(err.to_string()))?;
        Ok(())
    }

    fn wheel(&self, dx: f64, dy: f64) -> Result<(), InputError> {
        // X11 用按键模拟滚轮：4/5 垂直，6/7 水平，每格一次按下+抬起。
        let (vertical, horizontal) = (dy.round() as i32, dx.round() as i32);
        for _ in 0..vertical.abs() {
            let button = if vertical > 0 { 4 } else { 5 };
            self.fake_button(button, true)?;
            self.fake_button(button, false)?;
        }
        for _ in 0..horizontal.abs() {
            let button = if horizontal > 0 { 7 } else { 6 };
            self.fake_button(button, true)?;
            self.fake_button(button, false)?;
        }
        Ok(())
    }

    /// 按 evdev 键码直接注入：按下与抬起各自独立，不做 keysym 反查。
    fn fake_evdev_key(&self, number: &str, pressed: bool) -> Result<(), InputError> {
        let evcode: u32 = number
            .parse()
            .map_err(|_| InputError::UnknownKey(format!("evdev:{number}")))?;
        let keycode = u8::try_from(evcode + 8)
            .map_err(|_| InputError::UnknownKey(format!("evdev 键码越界：{evcode}")))?;
        self.fake_key(keycode, pressed)
    }

    fn type_key(&self, name: &str) -> Result<(), InputError> {
        let keysym =
            keysym_from_name(name).ok_or_else(|| InputError::UnknownKey(name.to_string()))?;
        let (keycode, needs_shift) = self
            .keycode_for(keysym)
            .ok_or_else(|| InputError::UnknownKey(format!("{name}（keysym 0x{keysym:04x}）")))?;

        if needs_shift {
            let shift_keycode = self
                .keycode_for(keysym_from_name("Shift_L").expect("Shift_L 必须存在"))
                .map(|(code, _)| code)
                .ok_or_else(|| InputError::UnknownKey("Shift_L".to_string()))?;
            self.fake_key(shift_keycode, true)?;
            self.fake_key(keycode, true)?;
            self.fake_key(keycode, false)?;
            self.fake_key(shift_keycode, false)?;
        } else {
            self.fake_key(keycode, true)?;
            self.fake_key(keycode, false)?;
        }
        Ok(())
    }

    /// keysym → (keycode, 是否需要 Shift)。
    fn keycode_for(&self, keysym: u32) -> Option<(u8, bool)> {
        let per = self.keysyms_per_keycode.max(1) as usize;
        for (index, chunk) in self.keysyms.chunks(per).enumerate() {
            if let Some((column, _)) = chunk
                .iter()
                .enumerate()
                .find(|(_, sym)| **sym == keysym && **sym != 0)
            {
                // 只处理前两列：普通列与 Shift 列。
                if column <= 1 {
                    return Some((self.min_keycode + index as u8, column == 1));
                }
            }
        }
        None
    }
}

impl InputSink for X11Sink {
    fn apply(&mut self, event: &InputEvent) -> Result<(), InputError> {
        match event {
            InputEvent::Pointer { dx, dy, absolute } => self.move_pointer(*dx, *dy, *absolute)?,
            InputEvent::Button { button, pressed } => {
                self.fake_button(button_code(*button), *pressed)?
            }
            InputEvent::Wheel { dx, dy } => self.wheel(*dx, *dy)?,
            InputEvent::Key { code, pressed, .. } => {
                if let Some(number) = code.strip_prefix("evdev:") {
                    // 抓取端转发的是 evdev 原始键码：X11 keycode = evdev code + 8，
                    // 按下/抬起分开注入，保留按住修饰键的行为。
                    self.fake_evdev_key(number, *pressed)?;
                } else if *pressed {
                    self.type_key(code)?;
                }
                // 上面这个分支按下时已经成对发送了抬起，单独的抬起事件忽略。
            }
        }
        self.conn
            .flush()
            .map_err(|err| InputError::X11(err.to_string()))?;
        Ok(())
    }

    fn backend(&self) -> &'static str {
        "x11-xtest"
    }
}

/// 本机主屏尺寸（像素）。跨屏路由需要知道自己的屏幕边界。
pub fn screen_size() -> Result<(u32, u32), InputError> {
    let (conn, screen_num) =
        x11rb::connect(None).map_err(|err| InputError::X11(err.to_string()))?;
    let screen = &conn.setup().roots[screen_num];
    Ok((
        screen.width_in_pixels.into(),
        screen.height_in_pixels.into(),
    ))
}

/// 当前指针位置（根窗口坐标）。拿不到时返回 `None`，路由会退回屏幕中心。
pub fn cursor_position() -> Option<(i32, i32)> {
    let (conn, screen_num) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots[screen_num].root;
    let reply = conn.query_pointer(root).ok()?.reply().ok()?;
    Some((reply.root_x.into(), reply.root_y.into()))
}

fn button_code(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 1,
        MouseButton::Middle => 2,
        MouseButton::Right => 3,
        MouseButton::Back => 8,
        MouseButton::Forward => 9,
    }
}

fn clamp_i16(value: f64) -> i16 {
    value.clamp(i16::MIN as f64, i16::MAX as f64) as i16
}

/// 把协议里的键名转成 X11 keysym。单字符键直接取 ASCII，其余查表。
fn keysym_from_name(name: &str) -> Option<u32> {
    let mut chars = name.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        let code = ch as u32;
        if (0x20..=0x7e).contains(&code) {
            return Some(code);
        }
        // 单个非 ASCII 字符（如中文）在 M1 不支持。
        return None;
    }
    let keysym = match name {
        "space" => 0x0020,
        "Return" | "Enter" => 0xff0d,
        "Tab" => 0xff09,
        "BackSpace" => 0xff08,
        "Escape" => 0xff1b,
        "Delete" => 0xffff,
        "Home" => 0xff50,
        "End" => 0xff57,
        "Page_Up" => 0xff55,
        "Page_Down" => 0xff56,
        "Left" => 0xff51,
        "Up" => 0xff52,
        "Right" => 0xff53,
        "Down" => 0xff54,
        "Shift_L" => 0xffe1,
        "Shift_R" => 0xffe2,
        "Control_L" => 0xffe3,
        "Control_R" => 0xffe4,
        "Alt_L" => 0xffe9,
        "Alt_R" => 0xffea,
        "Super_L" => 0xffeb,
        "Super_R" => 0xffec,
        "Caps_Lock" => 0xffe5,
        "F1" => 0xffbe,
        "F2" => 0xffbf,
        "F3" => 0xffc0,
        "F4" => 0xffc1,
        "F5" => 0xffc2,
        "F6" => 0xffc3,
        "F7" => 0xffc4,
        "F8" => 0xffc5,
        "F9" => 0xffc6,
        "F10" => 0xffc7,
        "F11" => 0xffc8,
        "F12" => 0xffc9,
        _ => return None,
    };
    Some(keysym)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keysym_from_ascii_and_names() {
        assert_eq!(keysym_from_name("a"), Some(0x61));
        assert_eq!(keysym_from_name("A"), Some(0x41));
        assert_eq!(keysym_from_name("1"), Some(0x31));
        assert_eq!(keysym_from_name("Return"), Some(0xff0d));
        assert_eq!(keysym_from_name("F12"), Some(0xffc9));
        assert_eq!(keysym_from_name("中"), None);
        assert_eq!(keysym_from_name("NotAKey"), None);
    }

    #[test]
    fn button_codes_follow_x11_convention() {
        assert_eq!(button_code(MouseButton::Left), 1);
        assert_eq!(button_code(MouseButton::Right), 3);
        assert_eq!(button_code(MouseButton::Back), 8);
    }
}

#[cfg(test)]
mod runtime_tests {
    use super::*;

    /// 只在有图形会话的机器上跑；CI 无 `DISPLAY` 时直接跳过。
    #[test]
    fn connects_when_display_is_available() {
        if std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let sink = X11Sink::connect().expect("有 DISPLAY 时应能连上 X 服务端");
        assert_eq!(sink.backend(), "x11-xtest");
    }
}
