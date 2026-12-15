//! Linux evdev 物理指针抓取。
//!
//! 抓取时用 `EVIOCGRAB` 独占设备，其它程序（包括本机桌面）收不到鼠标事件，
//! 所以 daemon 必须把这些事件注回本机——这就是跨屏 KVM 的基本回路：
//! 抓到事件 → 判断虚拟坐标落在哪块屏 → 本机屏用 XTEST 注回，对端屏发链路。
//!
//! 权限：`/dev/input/event*` 属于 `input` 组，需要
//! `sudo usermod -aG input $USER` 后重新登录。
//!
//! 抓取指针（含按键与滚轮）和键盘；键盘事件以 `evdev:<code>` 原始键码
//! 转发，接收端按同一个键码注入，两端 XKB 布局差异由接收端合成器处理。
//! 按键自动重复（value == 2）不转发，由接收端在按住期间自己产生。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use evdev::{Device, EventType, KeyCode, RelativeAxisCode};
use meshdesk_core::protocol::{InputEvent, MouseButton};

use crate::InputError;

/// 非阻塞读取的轮询间隔。2ms 对指针手感没有可感知影响，但让停止能及时生效。
const POLL_INTERVAL: Duration = Duration::from_millis(2);

/// evdev 设备类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    /// 有相对位移 + 左键：鼠标、触摸板、轨迹球。
    Pointer,
    /// 有字母键：键盘。
    Keyboard,
    /// 同时具备两类能力（部分一体式接收器）。
    Both,
}

impl DeviceKind {
    /// 写进 API/status 的稳定字符串。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pointer => "pointer",
            Self::Keyboard => "keyboard",
            Self::Both => "both",
        }
    }

    fn has_pointer(&self) -> bool {
        matches!(self, Self::Pointer | Self::Both)
    }
}

/// 一个可抓取的设备。
#[derive(Debug, Clone)]
pub struct DeviceSummary {
    pub path: PathBuf,
    pub name: String,
    pub kind: DeviceKind,
}

impl DeviceSummary {
    pub fn path_str(&self) -> String {
        self.path.display().to_string()
    }
}

/// 正在运行的抓取任务。
pub struct Capture {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    devices: Vec<DeviceSummary>,
    errors: Vec<String>,
}

impl Capture {
    /// 扫描 `/dev/input` 下的键鼠设备（不打开）。
    ///
    /// 会跳过名字里带 `MeshDesk` 的设备，避免将来抓到自己的 `uinput` 虚拟设备。
    pub fn discover() -> Vec<DeviceSummary> {
        let mut out = Vec::new();
        for (path, device) in evdev::enumerate() {
            let name = device.name().unwrap_or("unknown").to_string();
            if name.contains("MeshDesk") {
                continue;
            }

            let keys = device.supported_keys();
            let axes = device.supported_relative_axes();
            let has_motion = axes.is_some_and(|axes| {
                axes.contains(RelativeAxisCode::REL_X) && axes.contains(RelativeAxisCode::REL_Y)
            });
            let has_buttons = keys.is_some_and(|keys| keys.contains(KeyCode::BTN_LEFT));
            let has_typing = keys.is_some_and(|keys| {
                keys.contains(KeyCode::KEY_A) && keys.contains(KeyCode::KEY_SPACE)
            });

            let kind = match (has_motion && has_buttons, has_typing) {
                (true, true) => DeviceKind::Both,
                (true, false) => DeviceKind::Pointer,
                (false, true) => DeviceKind::Keyboard,
                (false, false) => continue,
            };
            out.push(DeviceSummary { path, name, kind });
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    /// 抓取指针设备（以及可选的键盘），每个事件回调一次。
    ///
    /// 回调在独立的抓取线程里执行，必须足够快；daemon 用一个无界通道转给异步任务。
    /// `grab_keyboard` 为 false 时只抓指针，保留本机键盘直通。
    pub fn start<F>(on_event: F, grab_keyboard: bool) -> Result<Self, InputError>
    where
        F: Fn(InputEvent) + Send + Sync + 'static,
    {
        let mut has_pointer = false;
        let targets: Vec<DeviceSummary> = Self::discover()
            .into_iter()
            .filter(|device| {
                if device.kind.has_pointer() {
                    has_pointer = true;
                    true
                } else {
                    grab_keyboard && matches!(device.kind, DeviceKind::Keyboard)
                }
            })
            .collect();
        if !has_pointer {
            return Err(InputError::Capture(
                "没有找到可抓取的指针设备（检查 /dev/input 权限）".to_string(),
            ));
        }
        Self::start_devices(targets, on_event)
    }

    /// 用给定的设备列表启动抓取（测试和显式指定设备时用）。
    pub fn start_devices<F>(targets: Vec<DeviceSummary>, on_event: F) -> Result<Self, InputError>
    where
        F: Fn(InputEvent) + Send + Sync + 'static,
    {
        let stop = Arc::new(AtomicBool::new(false));
        let callback = Arc::new(on_event);
        let mut threads = Vec::new();
        let mut devices = Vec::new();
        let mut errors = Vec::new();

        for (index, target) in targets.into_iter().enumerate() {
            let mut device = match Device::open(&target.path) {
                Ok(device) => device,
                Err(err) => {
                    errors.push(format!("{}：打开失败 {err}", target.path_str()));
                    continue;
                }
            };
            if let Err(err) = device.grab() {
                errors.push(format!("{}：独占失败 {err}", target.path_str()));
                continue;
            }
            let _ = device.set_nonblocking(true);

            let stop = Arc::clone(&stop);
            let callback = Arc::clone(&callback);
            let path = target.path.clone();
            let handle = thread::Builder::new()
                .name(format!("meshdesk-capture-{index}"))
                .spawn(move || {
                    run_device(&mut device, &stop, |event| callback(event));
                    let _ = device.ungrab();
                    tracing::debug!(path = %path.display(), "抓取线程结束");
                })
                .map_err(|err| InputError::Capture(format!("启动抓取线程失败：{err}")))?;

            threads.push(handle);
            devices.push(target);
        }

        if devices.is_empty() {
            let detail = errors.join("；");
            return Err(InputError::Capture(format!("没有设备被抓取：{detail}")));
        }

        Ok(Self {
            stop,
            threads,
            devices,
            errors,
        })
    }

    /// 实际抓取到的设备。
    pub fn devices(&self) -> &[DeviceSummary] {
        &self.devices
    }

    /// 被跳过的设备及原因（权限不足等）。
    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// 停止抓取并等待线程退出（退出前会 `ungrab`）。
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for handle in std::mem::take(&mut self.threads) {
            let _ = handle.join();
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// 单设备读取循环：非阻塞轮询，便于检查停止标志。
fn run_device<F>(device: &mut Device, stop: &AtomicBool, mut emit: F)
where
    F: FnMut(InputEvent),
{
    while !stop.load(Ordering::Relaxed) {
        match device.fetch_events() {
            Ok(events) => {
                for raw in events {
                    if let Some(event) = translate(&raw) {
                        emit(event);
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(POLL_INTERVAL);
            }
            Err(err) => {
                tracing::warn!(error = %err, "读取设备失败，停止该设备");
                return;
            }
        }
    }
}

/// 把 evdev 原始事件翻译成协议事件；不关心的事件返回 `None`。
///
/// 键码统一用 `evdev:<code>` 表示，接收端再换算成自己的键码
/// （Linux 上 X11 keycode = evdev code + 8）。
fn translate(raw: &evdev::InputEvent) -> Option<InputEvent> {
    let value = raw.value();
    match raw.event_type() {
        EventType::RELATIVE => {
            let code = raw.code();
            if code == RelativeAxisCode::REL_X.0 {
                Some(InputEvent::Pointer {
                    dx: f64::from(value),
                    dy: 0.0,
                    absolute: false,
                })
            } else if code == RelativeAxisCode::REL_Y.0 {
                Some(InputEvent::Pointer {
                    dx: 0.0,
                    dy: f64::from(value),
                    absolute: false,
                })
            } else if code == RelativeAxisCode::REL_WHEEL.0 {
                Some(InputEvent::Wheel {
                    dx: 0.0,
                    dy: f64::from(value),
                })
            } else if code == RelativeAxisCode::REL_HWHEEL.0 {
                Some(InputEvent::Wheel {
                    dx: f64::from(value),
                    dy: 0.0,
                })
            } else {
                None
            }
        }
        EventType::KEY => {
            let code = raw.code();
            // 自动重复（value == 2）由接收端自己处理，不重复转发。
            if value == 2 {
                return None;
            }
            let pressed = value != 0;
            if code == KeyCode::BTN_LEFT.0 {
                Some(InputEvent::Button {
                    button: MouseButton::Left,
                    pressed,
                })
            } else if code == KeyCode::BTN_RIGHT.0 {
                Some(InputEvent::Button {
                    button: MouseButton::Right,
                    pressed,
                })
            } else if code == KeyCode::BTN_MIDDLE.0 {
                Some(InputEvent::Button {
                    button: MouseButton::Middle,
                    pressed,
                })
            } else if code == KeyCode::BTN_SIDE.0 {
                Some(InputEvent::Button {
                    button: MouseButton::Back,
                    pressed,
                })
            } else if code == KeyCode::BTN_EXTRA.0 {
                Some(InputEvent::Button {
                    button: MouseButton::Forward,
                    pressed,
                })
            } else {
                Some(InputEvent::Key {
                    code: format!("evdev:{code}"),
                    pressed,
                    modifiers: Vec::new(),
                })
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(event_type: EventType, code: u16, value: i32) -> evdev::InputEvent {
        evdev::InputEvent::new(event_type.0, code, value)
    }

    #[test]
    fn motion_axes_become_pointer_events() {
        let event = translate(&raw(EventType::RELATIVE, RelativeAxisCode::REL_X.0, 7)).unwrap();
        assert!(
            matches!(event, InputEvent::Pointer { dx, dy, absolute } if dx == 7.0 && dy == 0.0 && !absolute)
        );

        let event = translate(&raw(EventType::RELATIVE, RelativeAxisCode::REL_Y.0, -3)).unwrap();
        assert!(matches!(event, InputEvent::Pointer { dx, dy, .. } if dx == 0.0 && dy == -3.0));
    }

    #[test]
    fn wheel_and_horizontal_wheel_map_to_wheel() {
        let event =
            translate(&raw(EventType::RELATIVE, RelativeAxisCode::REL_WHEEL.0, -1)).unwrap();
        assert!(matches!(event, InputEvent::Wheel { dx, dy } if dx == 0.0 && dy == -1.0));

        let event =
            translate(&raw(EventType::RELATIVE, RelativeAxisCode::REL_HWHEEL.0, 2)).unwrap();
        assert!(matches!(event, InputEvent::Wheel { dx, dy } if dx == 2.0 && dy == 0.0));
    }

    #[test]
    fn mouse_buttons_and_autorepeat() {
        let press = translate(&raw(EventType::KEY, KeyCode::BTN_RIGHT.0, 1)).unwrap();
        assert!(matches!(
            press,
            InputEvent::Button {
                button: MouseButton::Right,
                pressed: true
            }
        ));
        assert!(translate(&raw(EventType::KEY, KeyCode::BTN_RIGHT.0, 2)).is_none());
    }

    #[test]
    fn other_keys_keep_evdev_code() {
        let event = translate(&raw(EventType::KEY, KeyCode::KEY_A.0, 1)).unwrap();
        match event {
            InputEvent::Key {
                code,
                pressed,
                modifiers: _,
            } => {
                assert_eq!(code, format!("evdev:{}", KeyCode::KEY_A.0));
                assert!(pressed);
            }
            other => panic!("意外事件：{other:?}"),
        }
    }

    #[test]
    fn unrelated_events_are_ignored() {
        assert!(translate(&raw(EventType::SYNCHRONIZATION, 0, 0)).is_none());
        assert!(translate(&raw(EventType::RELATIVE, 0x0f, 1)).is_none());
    }
}
