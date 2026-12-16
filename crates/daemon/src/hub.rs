//! hub 侧跨屏路由：把本机抓到的输入按虚拟布局送到本机或对端。
//!
//! 布局是 `config.layout` 里的像素矩形，每个矩形属于一台设备（`device_id`）。
//! 本机那块屏用本机 id 标记；缺省时自动补一块 `(0,0,本机分辨率)` 的屏。
//!
//! 指针移动是相对的，所以路由自己维护一个虚拟绝对坐标：
//! 事件先加到坐标上，再看新坐标落在哪块屏——
//! 本机屏就把指针 warp 过去（XTEST 绝对移动），对端屏就把相对增量发过去。
//! 这样两端的指针位置始终一致，跨回来不会跳。

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use meshdesk_core::config::ScreenRect;
use meshdesk_core::protocol::InputEvent;
use tracing::{debug, info, warn};

use crate::session;
use crate::state::AppState;

/// 布局里的一块屏。
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Screen {
    pub fn from_config(rect: &ScreenRect) -> Self {
        Self {
            id: rect.device_id.clone(),
            x: f64::from(rect.x),
            y: f64::from(rect.y),
            width: f64::from(rect.width),
            height: f64::from(rect.height),
        }
    }

    /// 半开区间 `[x, x+width)`，保证共享边界只属于右侧/下侧那块屏。
    pub fn contains(&self, point: (f64, f64)) -> bool {
        let (x, y) = point;
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    /// 把点夹到这块屏内部（右下边界取 `-1`，避免落在相邻屏上）。
    pub fn clamp(&self, point: (f64, f64)) -> (f64, f64) {
        (
            point.0.clamp(self.x, self.x + self.width - 1.0),
            point.1.clamp(self.y, self.y + self.height - 1.0),
        )
    }

    /// 点到矩形的距离（点在内部时为 0）。
    pub fn distance_to(&self, point: (f64, f64)) -> f64 {
        let dx = (self.x - point.0)
            .max(point.0 - (self.x + self.width - 1.0))
            .max(0.0);
        let dy = (self.y - point.1)
            .max(point.1 - (self.y + self.height - 1.0))
            .max(0.0);
        dx.hypot(dy)
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

/// 事件该去哪里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Local,
    Remote(String),
}

/// 一次指针移动的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct PointerStep {
    pub target: Target,
    /// 新的虚拟坐标。
    pub position: (f64, f64),
    /// 实际位移（被屏幕边界夹过）。
    pub delta: (f64, f64),
    /// 这次移动是否换了屏。
    pub switched: bool,
}

/// 路由后要执行的动作。
#[derive(Debug, Clone)]
pub enum Routed {
    /// 注回本机。
    Local(InputEvent),
    /// 发给对端。指针事件一律是绝对坐标，已换算成对端桌面内的本地坐标。
    Remote { peer: String, event: InputEvent },
}

/// 虚拟屏路由（纯逻辑，可单测）。
pub struct Router {
    screens: Vec<Screen>,
    self_id: String,
    position: (f64, f64),
    active: Option<String>,
    /// 注入后端能不能绝对定位光标：XTEST 可以，uinput 合成设备只能相对移动。
    absolute_pointer: bool,
}

impl Router {
    /// `start` 是本机指针当前坐标；缺省落在本机屏中心。
    pub fn new(
        layout: &[ScreenRect],
        self_id: &str,
        self_size: Option<(u32, u32)>,
        start: Option<(f64, f64)>,
    ) -> Self {
        let mut screens: Vec<Screen> = layout.iter().map(Screen::from_config).collect();
        if !screens.iter().any(|screen| screen.id == self_id) {
            let (width, height) = self_size.unwrap_or((1920, 1080));
            screens.insert(
                0,
                Screen {
                    id: self_id.to_string(),
                    x: 0.0,
                    y: 0.0,
                    width: f64::from(width),
                    height: f64::from(height),
                },
            );
        }

        let own = screens
            .iter()
            .find(|screen| screen.id == self_id)
            .expect("上面保证存在本机屏");
        let position = start.map_or_else(
            || own.center(),
            |point| match screens.iter().find(|screen| screen.contains(point)) {
                Some(screen) => screen.clamp(point),
                None => own.clamp(point),
            },
        );
        let active = screens
            .iter()
            .find(|screen| screen.id != self_id && screen.contains(position))
            .map(|screen| screen.id.clone());

        Self {
            screens,
            self_id: self_id.to_string(),
            position,
            active,
            absolute_pointer: true,
        }
    }

    /// 告诉路由器注入后端是否有绝对定位能力；没有时本机事件按相对增量下发。
    pub fn set_absolute_pointer(&mut self, absolute: bool) {
        self.absolute_pointer = absolute;
    }

    /// 某台设备所有屏幕的包围盒左上角（共享布局坐标）。
    fn device_origin(&self, device_id: &str) -> (f64, f64) {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        for screen in self.screens.iter().filter(|screen| screen.id == device_id) {
            min_x = min_x.min(screen.x);
            min_y = min_y.min(screen.y);
        }
        if min_x.is_finite() && min_y.is_finite() {
            (min_x, min_y)
        } else {
            (0.0, 0.0)
        }
    }

    pub fn position(&self) -> (f64, f64) {
        self.position
    }

    /// 当前所在的非本机设备。
    pub fn active_peer(&self) -> Option<&str> {
        self.active.as_deref()
    }

    /// 显式把输入焦点切到某块屏。
    ///
    /// Wayland 下拿不到真实光标坐标，也没法绝对定位，边缘越界不可靠；
    /// 这里提供确定的切换语义：切换后虚拟坐标投影到目标屏的边界上，
    /// 之后的增量从那个点继续，不会立刻又跨回去。
    /// 返回是否真的发生了变化（已在目标屏上返回 false）。
    pub fn switch_to(&mut self, target: Target) -> bool {
        let (id, next) = match target {
            Target::Local => (self.self_id.clone(), None),
            Target::Remote(id) => (id.clone(), Some(id)),
        };
        let Some(screen) = self.screens.iter().find(|screen| screen.id == id).cloned() else {
            return false;
        };
        let changed = self.active != next;
        self.active = next;
        self.position = screen.clamp(self.position);
        changed
    }

    pub fn screens(&self) -> &[Screen] {
        &self.screens
    }

    fn screen_at(&self, point: (f64, f64)) -> Option<&Screen> {
        self.screens.iter().find(|screen| screen.contains(point))
    }

    /// 离目标点最近的屏（按到矩形边界的欧氏距离），全都不含该点时用。
    fn nearest_screen(&self, point: (f64, f64)) -> Option<Screen> {
        self.screens
            .iter()
            .min_by(|a, b| {
                let da = a.distance_to(point);
                let db = b.distance_to(point);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
            .cloned()
    }

    fn own_screen(&self) -> &Screen {
        self.screens
            .iter()
            .find(|screen| screen.id == self.self_id)
            .expect("构造时已保证本机屏存在")
    }

    /// 指针移动一步。越界时沿当前屏边界滑动，不会跑到空白区域。
    pub fn step(&mut self, dx: f64, dy: f64) -> PointerStep {
        let from = self
            .screen_at(self.position)
            .cloned()
            .unwrap_or_else(|| self.own_screen().clone());
        let candidate = (self.position.0 + dx, self.position.1 + dy);

        let (position, target) = match self.screen_at(candidate).cloned() {
            Some(screen) => {
                let target = if screen.id == self.self_id {
                    Target::Local
                } else {
                    Target::Remote(screen.id.clone())
                };
                (candidate, target)
            }
            None => {
                // 出了布局边界（比如一次猛甩越过整块对端屏）：
                // 落到离目标点最近的屏，再做夹取，避免"卡在自己的屏边上"。
                let nearest = self.nearest_screen(candidate);
                let from = nearest.unwrap_or(from);
                let clamped = from.clamp(candidate);
                let target = if from.id == self.self_id {
                    Target::Local
                } else {
                    Target::Remote(from.id.clone())
                };
                (clamped, target)
            }
        };

        let delta = (position.0 - self.position.0, position.1 - self.position.1);
        let switched = match (&target, &self.active) {
            (Target::Local, None) => false,
            (Target::Local, Some(_)) => true,
            (Target::Remote(id), Some(active)) => id != active,
            (Target::Remote(_), None) => true,
        };
        self.position = position;
        self.active = match &target {
            Target::Local => None,
            Target::Remote(id) => Some(id.clone()),
        };

        if switched {
            info!(position = ?position, ?target, "指针跨屏");
        }

        PointerStep {
            target,
            position,
            delta,
            switched,
        }
    }

    /// 把任意事件送到当前指针所在的屏。
    pub fn route(&mut self, event: &InputEvent) -> Routed {
        match event {
            InputEvent::Pointer { dx, dy, .. } => {
                let step = self.step(*dx, *dy);
                match &step.target {
                    Target::Local => {
                        let event = if self.absolute_pointer {
                            // 绝对注入需要本机桌面内的像素坐标，而不是共享布局坐标。
                            let origin = self.device_origin(&self.self_id);
                            InputEvent::Pointer {
                                dx: step.position.0 - origin.0,
                                dy: step.position.1 - origin.1,
                                absolute: true,
                            }
                        } else {
                            InputEvent::Pointer {
                                dx: step.delta.0,
                                dy: step.delta.1,
                                absolute: false,
                            }
                        };
                        Routed::Local(event)
                    }
                    Target::Remote(peer) => {
                        // 对端也收绝对坐标（相对增量会累积漂移）：按对端桌面原点换算。
                        let origin = self.device_origin(peer);
                        Routed::Remote {
                            peer: peer.clone(),
                            event: InputEvent::Pointer {
                                dx: step.position.0 - origin.0,
                                dy: step.position.1 - origin.1,
                                absolute: true,
                            },
                        }
                    }
                }
            }
            other => match &self.active {
                Some(peer) => Routed::Remote {
                    peer: peer.clone(),
                    event: other.clone(),
                },
                None => Routed::Local(other.clone()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(id: &str, x: i32, y: i32, width: u32, height: u32) -> ScreenRect {
        ScreenRect {
            device_id: id.to_string(),
            x,
            y,
            width,
            height,
        }
    }

    /// 本机在左（1920x1080），对端在右。
    fn layout() -> Vec<ScreenRect> {
        vec![
            rect("self", 0, 0, 1920, 1080),
            rect("peer", 1920, 0, 1920, 1080),
        ]
    }

    #[test]
    fn starts_inside_own_screen() {
        let router = Router::new(&layout(), "self", None, None);
        assert_eq!(router.position(), (960.0, 540.0));
        assert_eq!(router.active_peer(), None);
    }

    #[test]
    fn clamps_start_point_into_own_screen() {
        let router = Router::new(&layout(), "self", None, Some((-40.0, 9999.0)));
        assert_eq!(router.position(), (0.0, 1079.0));
    }

    #[test]
    fn crossing_right_edge_switches_to_peer() {
        let mut router = Router::new(&layout(), "self", None, Some((1919.0, 500.0)));
        let step = router.step(5.0, 0.0);
        assert_eq!(step.target, Target::Remote("peer".into()));
        assert!(step.switched);
        assert_eq!(step.position, (1924.0, 500.0));
        assert_eq!(step.delta, (5.0, 0.0));
        assert_eq!(router.active_peer(), Some("peer"));
    }

    #[test]
    fn coming_back_switches_to_local() {
        let mut router = Router::new(&layout(), "self", None, Some((1921.0, 500.0)));
        let step = router.step(-3.0, 0.0);
        assert_eq!(step.target, Target::Local);
        assert!(step.switched);
        assert_eq!(step.position, (1918.0, 500.0));
        assert_eq!(router.active_peer(), None);
    }

    #[test]
    fn outer_edge_slides_along_boundary() {
        let mut router = Router::new(&layout(), "self", None, Some((10.0, 10.0)));
        let step = router.step(-50.0, 30.0);
        assert_eq!(step.target, Target::Local);
        assert_eq!(step.position, (0.0, 40.0));
        assert_eq!(step.delta, (-10.0, 30.0));
    }

    #[test]
    fn key_events_follow_the_local_side() {
        let mut router = Router::new(&layout(), "self", None, Some((100.0, 100.0)));
        let event = InputEvent::Key {
            code: "evdev:30".into(),
            pressed: true,
            modifiers: Vec::new(),
        };
        assert!(matches!(router.route(&event), Routed::Local(_)));
    }

    #[test]
    fn key_events_are_forwarded_to_peer_when_pointer_is_there() {
        let mut router = Router::new(&layout(), "self", None, Some((1925.0, 300.0)));
        let event = InputEvent::Key {
            code: "evdev:30".into(),
            pressed: true,
            modifiers: Vec::new(),
        };
        match router.route(&event) {
            Routed::Remote { peer, event } => {
                assert_eq!(peer, "peer");
                match event {
                    InputEvent::Key { code, pressed, .. } => {
                        assert_eq!(code, "evdev:30");
                        assert!(pressed);
                    }
                    other => panic!("意外事件：{other:?}"),
                }
            }
            other => panic!("意外路由：{other:?}"),
        }
    }

    #[test]
    fn pointer_on_own_screen_is_absolute_warp() {
        let mut router = Router::new(&layout(), "self", None, Some((100.0, 100.0)));
        let routed = router.route(&InputEvent::Pointer {
            dx: 10.0,
            dy: 0.0,
            absolute: false,
        });
        match routed {
            Routed::Local(InputEvent::Pointer { dx, dy, absolute }) => {
                assert!(absolute);
                assert_eq!((dx, dy), (110.0, 100.0));
            }
            other => panic!("意外路由：{other:?}"),
        }
    }

    #[test]
    fn pointer_on_peer_screen_forwards_absolute_local() {
        let mut router = Router::new(&layout(), "self", None, Some((1925.0, 300.0)));
        // 先在右屏上移动一下，active 才会是 peer。
        let _ = router.route(&InputEvent::Pointer {
            dx: 2.0,
            dy: 1.0,
            absolute: false,
        });
        let routed = router.route(&InputEvent::Pointer {
            dx: 3.0,
            dy: -2.0,
            absolute: false,
        });
        match routed {
            Routed::Remote { peer, event } => {
                assert_eq!(peer, "peer");
                // 虚拟坐标 (1930, 299) 减去对端原点 (1920, 0)。
                assert!(matches!(
                    event,
                    InputEvent::Pointer { dx, dy, absolute } if dx == 10.0 && dy == 299.0 && absolute
                ));
            }
            other => panic!("意外路由：{other:?}"),
        }
    }

    #[test]
    fn buttons_follow_active_screen() {
        let mut router = Router::new(&layout(), "self", None, Some((10.0, 10.0)));
        let clicked = InputEvent::Button {
            button: meshdesk_core::protocol::MouseButton::Left,
            pressed: true,
        };
        assert!(matches!(router.route(&clicked), Routed::Local(_)));

        // 跨到右屏后按键应发给对端。
        let _ = router.route(&InputEvent::Pointer {
            dx: 5000.0,
            dy: 0.0,
            absolute: false,
        });
        assert!(matches!(router.route(&clicked), Routed::Remote { .. }));
    }

    #[test]
    fn switching_to_peer_sends_absolute_local_pointer() {
        let mut router = Router::new(&layout(), "self", None, Some((1919.0, 500.0)));
        let routed = router.route(&InputEvent::Pointer {
            dx: 5.0,
            dy: 0.0,
            absolute: false,
        });
        match routed {
            Routed::Remote { event, .. } => {
                // 虚拟坐标 1924/500 落在对端屏内：本地坐标 = 虚拟坐标 - 对端原点。
                assert!(matches!(
                    event,
                    InputEvent::Pointer { dx, dy, absolute } if dx == 4.0 && dy == 500.0 && absolute
                ));
            }
            other => panic!("意外路由：{other:?}"),
        }
    }

    #[test]
    fn moving_within_peer_screen_sends_absolute_local_pointer() {
        let mut router = Router::new(&layout(), "self", None, Some((2000.0, 500.0)));
        let routed = router.route(&InputEvent::Pointer {
            dx: 2.0,
            dy: 0.0,
            absolute: false,
        });
        match routed {
            Routed::Remote { event, .. } => assert!(matches!(
                event,
                InputEvent::Pointer { dx, dy, absolute } if dx == 82.0 && dy == 500.0 && absolute
            )),
            other => panic!("意外路由：{other:?}"),
        }
    }

    #[test]
    fn switch_to_remote_projects_position_onto_that_screen() {
        let mut router = Router::new(&layout(), "self", None, Some((1919.0, 500.0)));
        assert!(router.active_peer().is_none());
        assert!(router.switch_to(Target::Remote("peer".into())));
        assert_eq!(router.active_peer(), Some("peer"));
        // 从本机右边缘切过去：投影到对端屏最左侧，而不是留在 1919（那张屏外）。
        assert_eq!(router.position(), (1920.0, 500.0));
        // 已经在对端屏上再切一次，没有变化。
        assert!(!router.switch_to(Target::Remote("peer".into())));
    }

    #[test]
    fn switch_back_to_local_never_lands_on_peer_screen() {
        let mut router = Router::new(&layout(), "self", None, Some((2500.0, 500.0)));
        assert_eq!(router.active_peer(), Some("peer"));
        assert!(router.switch_to(Target::Local));
        assert!(router.active_peer().is_none());
        assert_eq!(router.position(), (1919.0, 500.0));
        // 切回本机后往右还有一步的空间吗？此刻在右边缘，再往右会立刻跨到对端。
        let step = router.step(4.0, 0.0);
        assert_eq!(step.target, Target::Remote("peer".into()));
    }

    #[test]
    fn switch_to_unknown_screen_is_rejected() {
        let mut router = Router::new(&layout(), "self", None, None);
        assert!(!router.switch_to(Target::Remote("nope".into())));
    }

    #[test]
    fn relative_backend_gets_deltas_not_absolute_coordinates() {
        let mut router = Router::new(&layout(), "self", None, Some((100.0, 100.0)));
        router.set_absolute_pointer(false);
        let routed = router.route(&InputEvent::Pointer {
            dx: 7.0,
            dy: -3.0,
            absolute: false,
        });
        match routed {
            Routed::Local(InputEvent::Pointer { dx, dy, absolute }) => {
                assert_eq!((dx, dy, absolute), (7.0, -3.0, false));
            }
            other => panic!("意外路由：{other:?}"),
        }
        // 绝对后端仍然收到绝对坐标（XTEST 需要它来 warp）。
        let mut router = Router::new(&layout(), "self", None, Some((100.0, 100.0)));
        let routed = router.route(&InputEvent::Pointer {
            dx: 7.0,
            dy: -3.0,
            absolute: false,
        });
        match routed {
            Routed::Local(InputEvent::Pointer { dx, dy, absolute }) => {
                assert_eq!((dx, dy, absolute), (107.0, 97.0, true));
            }
            other => panic!("意外路由：{other:?}"),
        }
    }

    #[test]
    fn relative_backend_clamps_delta_at_screen_edge() {
        let mut router = Router::new(&layout(), "self", None, Some((1918.0, 500.0)));
        router.set_absolute_pointer(false);
        let routed = router.route(&InputEvent::Pointer {
            dx: 50.0,
            dy: 0.0,
            absolute: false,
        });
        match routed {
            Routed::Remote { peer, event } => {
                assert_eq!(peer, "peer");
                // 一步 50px 直接跨进对端 48px 处：绝对坐标 = 虚拟坐标减去对端原点。
                assert!(matches!(
                    event,
                    InputEvent::Pointer { dx, dy, absolute } if dx == 48.0 && dy == 500.0 && absolute
                ));
            }
            other => panic!("意外路由：{other:?}"),
        }
    }

    #[test]
    fn layout_without_self_screen_gets_one() {
        let router = Router::new(&[], "self", Some((2560, 1440)), None);
        assert_eq!(router.screens().len(), 1);
        assert_eq!(router.screens()[0].width, 2560.0);
    }

    #[test]
    fn panic_chord_requires_ctrl_alt_esc() {
        let key = |code: &str, pressed: bool| InputEvent::Key {
            code: code.into(),
            pressed,
            modifiers: Vec::new(),
        };
        let mut panic = PanicChord::new();
        assert!(!panic.observe(&key("evdev:29", true)));
        assert!(!panic.observe(&key("evdev:56", true)));
        assert!(!panic.observe(&key("evdev:30", true))); // 再按别的键不触发
        assert!(panic.observe(&key("evdev:1", true)));
        assert!(!panic.observe(&key("evdev:1", false)));
        // 右侧 Ctrl/Alt 同样生效；松开一个再按 Esc 才重新触发。
        let mut panic = PanicChord::new();
        assert!(!panic.observe(&key("evdev:97", true)));
        assert!(!panic.observe(&key("evdev:100", true)));
        assert!(panic.observe(&key("evdev:1", true)));
        let mut panic = PanicChord::new();
        assert!(!panic.observe(&key("evdev:29", true)));
        assert!(!panic.observe(&key("evdev:1", true)));
        assert!(panic.observe(&key("evdev:56", true))); // 按键顺序无关
    }
}

// ---------------------------------------------------------------------------
// 抓取运行时：把 evdev 抓到的事件接到路由上。
// ---------------------------------------------------------------------------

/// 抓取器类型；非 Linux 平台没有这个能力，先用占位类型占住字段。
#[cfg(target_os = "linux")]
pub type Capturer = meshdesk_input::Capture;
#[cfg(not(target_os = "linux"))]
pub struct Capturer;

/// 一台被抓取的设备（写给 `/api/v1/status`）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceView {
    pub path: String,
    pub name: String,
    pub kind: String,
}

/// 抓取 + 路由的运行状态，挂在 `AppState` 上。
pub struct Hub {
    router: Arc<Mutex<Router>>,
    capture: Mutex<Option<Capturer>>,
    devices: Mutex<Vec<DeviceView>>,
    last_error: Mutex<Option<String>>,
    /// 最近一次连接失败的对端与时间：避免事件流里每秒重连几十次。
    peer_failure: Mutex<Option<(String, Instant)>>,
    running: AtomicBool,
}

impl Hub {
    /// 进程启动时创建；路由先用空布局占位，真正开始抓取时再替换。
    pub fn new(self_id: &str) -> Self {
        Self {
            router: Arc::new(Mutex::new(Router::new(&[], self_id, None, None))),
            capture: Mutex::new(None),
            devices: Mutex::new(Vec::new()),
            last_error: Mutex::new(None),
            peer_failure: Mutex::new(None),
            running: AtomicBool::new(false),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// 写进 `/api/v1/status` 的抓取状态。
    pub fn status_json(&self) -> serde_json::Value {
        let router = lock(&self.router);
        serde_json::json!({
            "running": self.is_running(),
            "devices": *lock(&self.devices),
            "position": [router.position().0, router.position().1],
            "active_peer": router.active_peer(),
            "error": *lock(&self.last_error),
        })
    }

    /// 显式切换输入焦点；`target` 必须是 `local` 或布局里存在的对端 id。
    pub fn switch(&self, target: Target) -> Result<(), anyhow::Error> {
        if !self.is_running() {
            return Err(anyhow!("抓取没有运行，先 meshd capture start"));
        }
        let mut router = lock(&self.router);
        let label = match &target {
            Target::Local => "local".to_string(),
            Target::Remote(id) => id.clone(),
        };
        if !router.switch_to(target) {
            return Err(anyhow!("指针已经在 {label} 上"));
        }
        Ok(())
    }

    fn set_error(&self, error: Option<String>) {
        *lock(&self.last_error) = error;
    }
}

/// 连接失败后的退避时间。
const RETRY_BACKOFF: Duration = Duration::from_secs(2);

impl AppState {
    /// 对端刚失败过就跳过，避免每个输入事件都触发一次 TCP 连接。
    fn can_retry_peer(&self, peer: &str) -> bool {
        match &*lock(&self.hub().peer_failure) {
            Some((failed, at)) => failed != peer || at.elapsed() >= RETRY_BACKOFF,
            None => true,
        }
    }

    fn note_peer_failure(&self, peer: &str) {
        *lock(&self.hub().peer_failure) = Some((peer.to_string(), Instant::now()));
    }

    /// 开始抓取本机指针并按布局路由。重复调用返回错误，不会抓两次。
    pub async fn start_capture(&self) -> Result<()> {
        if self.hub().is_running() {
            return Err(anyhow!("抓取已经在运行"));
        }
        #[cfg(not(target_os = "linux"))]
        {
            return Err(anyhow!("输入抓取目前只支持 Linux（evdev）"));
        }
        #[cfg(target_os = "linux")]
        {
            let (size, _cursor) = local_pointer_context();
            // XTEST 和 uinput 绝对设备都能直接把光标放到坐标上，本机事件按绝对坐标下发；
            // 这样 Wayland 的指针加速不会让 Router 的虚拟坐标与实际光标漂移。
            let absolute = matches!(self.input_backend(), "x11-xtest" | "uinput");
            let layout = self.layout();
            let home = homing_point(&layout, &self.identity().id);
            if absolute {
                let origin = layout_origin(&layout, &self.identity().id);
                let local = (home.0 - origin.0, home.1 - origin.1);
                let _ = self.apply_input(&InputEvent::Pointer {
                    dx: local.0,
                    dy: local.1,
                    absolute: true,
                });
                info!("绝对注入后端：光标归位到本机首屏中心");
            } else {
                // 相对后端拿不到真实光标坐标，但把光标推到桌面左上角就"归零"了：
                // 光标的钳制边界就是 (0,0)，于是之后靠增量累加就能准确判断越界。
                let _ = self.apply_input(&InputEvent::Pointer {
                    dx: -1.0e6,
                    dy: -1.0e6,
                    absolute: false,
                });
                let _ = self.apply_input(&InputEvent::Pointer {
                    dx: home.0,
                    dy: home.1,
                    absolute: false,
                });
                info!("相对注入后端：光标归位（先归零到左上角，再移到本机屏中心）");
            }
            let start = Some(home);
            let mut router = Router::new(&layout, &self.identity().id, size, start);
            router.set_absolute_pointer(absolute);
            debug!(
                screens = router.screens().len(),
                position = ?router.position(),
                "初始化跨屏路由"
            );
            // 只保留本机屏时明确提示：没有对端屏就永远不会跨屏。
            if router.screens().len() < 2 {
                warn!("config.layout 只有本机屏，指针不会跨屏；先配置对端屏的位置");
            }
            *lock(&self.hub().router) = router;

            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<InputEvent>();
            // 只有能把键盘事件真正注回本机的后端才抓键盘；否则抓了也输不出来。
            let grab_keyboard = matches!(self.input_backend(), "x11-xtest" | "uinput");
            let capture = match meshdesk_input::Capture::start(
                move |event| {
                    let _ = tx.send(event);
                },
                grab_keyboard,
            ) {
                Ok(capture) => capture,
                Err(err) => {
                    self.hub().set_error(Some(err.to_string()));
                    return Err(anyhow!("{err}"));
                }
            };

            let devices: Vec<DeviceView> = capture
                .devices()
                .iter()
                .map(|device| DeviceView {
                    path: device.path_str(),
                    name: device.name.clone(),
                    kind: device.kind.as_str().to_string(),
                })
                .collect();
            let skipped = capture.errors().to_vec();
            *lock(&self.hub().devices) = devices;
            self.hub().set_error(if skipped.is_empty() {
                None
            } else {
                Some(skipped.join("；"))
            });
            *lock(&self.hub().capture) = Some(capture);
            self.hub().running.store(true, Ordering::Relaxed);
            info!(grab_keyboard, "输入抓取已启动，键鼠将由 MeshDesk 接管");

            let state = self.clone();
            tokio::spawn(async move {
                let mut panic = PanicChord::new();
                while let Some(event) = rx.recv().await {
                    if panic.observe(&event) {
                        // 热键本身不转发，直接释放键鼠，避免对端卡键或本机失控。
                        info!("紧急释放热键 Ctrl+Alt+Esc 触发，停止抓取并交还键鼠");
                        if let Err(err) = state.stop_capture() {
                            warn!(error = %err, "紧急释放时停止抓取失败");
                        }
                        break;
                    }
                    dispatch(&state, event).await;
                }
                debug!("抓取事件流结束");
            });
            Ok(())
        }
    }

    /// 停止抓取（会 ungrab 物理设备，指针交还系统）。
    pub fn stop_capture(&self) -> Result<()> {
        if !self.hub().is_running() {
            return Err(anyhow!("抓取没有在运行"));
        }
        if let Some(capture) = lock(&self.hub().capture).take() {
            capture.stop();
        }
        self.hub().running.store(false, Ordering::Relaxed);
        *lock(&self.hub().devices) = Vec::new();
        info!("输入抓取已停止");
        Ok(())
    }
}

/// 紧急释放热键：同时按住 Ctrl + Alt + Esc（左右两侧均可）时立刻停止抓取。
///
/// 抓取期间键盘被独占，这套组合键必须由抓取端自己识别，不能依赖桌面快捷键。
/// 只在组合键成立的那一刻触发一次，触发后事件不再转发。
#[derive(Default)]
pub struct PanicChord {
    keys: BTreeSet<u16>,
}

impl PanicChord {
    pub fn new() -> Self {
        Self::default()
    }

    /// 喂一条事件，返回是否应触发紧急释放。
    pub fn observe(&mut self, event: &InputEvent) -> bool {
        if let InputEvent::Key { code, pressed, .. } = event {
            if let Some(number) = code.strip_prefix("evdev:") {
                if let Ok(number) = number.parse::<u16>() {
                    if *pressed {
                        self.keys.insert(number);
                    } else {
                        self.keys.remove(&number);
                    }
                }
            }
        }
        self.triggered()
    }

    fn triggered(&self) -> bool {
        // Linux evdev 键码：Escape=1，左右 Ctrl=29/97，左右 Alt=56/100。
        const ESC: u16 = 1;
        const CTRL: [u16; 2] = [29, 97];
        const ALT: [u16; 2] = [56, 100];
        self.keys.contains(&ESC)
            && CTRL.iter().any(|code| self.keys.contains(code))
            && ALT.iter().any(|code| self.keys.contains(code))
    }
}

/// 一条事件：先问路由，再送去本机或对端。
async fn dispatch(state: &AppState, event: InputEvent) {
    let routed = {
        let mut router = lock(&state.hub().router);
        router.route(&event)
    };
    match routed {
        Routed::Local(event) => {
            if let Err(err) = state.apply_input(&event) {
                warn!(error = %err, "注回本机失败");
            }
        }
        Routed::Remote { peer, event } => {
            if !state.can_retry_peer(&peer) {
                return;
            }
            if let Err(err) = session::ensure(state, &peer).await {
                state.note_peer_failure(&peer);
                warn!(%peer, error = %err, "切换对端失败，2 秒内不再重试");
                return;
            }
            if let Err(err) = state.sessions().send(event) {
                state.note_peer_failure(&peer);
                warn!(%peer, error = %err, "转发输入失败");
            }
        }
    }
}

/// 相对后端的初始落点：布局里本机第一块屏的中心。
/// 注入前指针已被推到桌面左上角 (0,0)，再相对移动 (c.x, c.y) 就恰好落在中心。
fn homing_point(layout: &[ScreenRect], self_id: &str) -> (f64, f64) {
    layout
        .iter()
        .find(|rect| rect.device_id == self_id)
        .map(Screen::from_config)
        .map(|screen| screen.center())
        .unwrap_or((0.0, 0.0))
}

/// 布局里某台设备所有屏幕的包围盒左上角。
fn layout_origin(layout: &[ScreenRect], self_id: &str) -> (f64, f64) {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    for rect in layout.iter().filter(|rect| rect.device_id == self_id) {
        min_x = min_x.min(f64::from(rect.x));
        min_y = min_y.min(f64::from(rect.y));
    }
    if min_x.is_finite() && min_y.is_finite() {
        (min_x, min_y)
    } else {
        (0.0, 0.0)
    }

}

/// 本机屏尺寸与当前指针坐标；拿不到就交给路由用默认值。
#[cfg(all(unix, not(target_os = "macos")))]
fn local_pointer_context() -> (Option<(u32, u32)>, Option<(f64, f64)>) {
    let size = meshdesk_input::screen_size().ok();
    let start = meshdesk_input::cursor_position().map(|(x, y)| (f64::from(x), f64::from(y)));
    (size, start)
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn local_pointer_context() -> (Option<(u32, u32)>, Option<(f64, f64)>) {
    (None, None)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
