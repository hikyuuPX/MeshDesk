//! 共享运行时状态。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use meshdesk_core::config::{Config, ScreenRect};
use meshdesk_core::protocol::{DeviceIdentity, InputEvent, PeerMessage};
use meshdesk_input::{Clipboard, InputError, InputSink};
use tokio::sync::{mpsc, oneshot, watch};

use crate::hub::Hub;
use crate::pairing::Pairing;
use crate::peers::PeerStore;
use crate::session::Sessions;

/// 只读状态，克隆只增加引用计数。
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

struct Inner {
    /// 当前配置（布局等运行期可变项已同步）；修改后写回 config.toml。
    config: Mutex<Config>,
    /// 当前生效的屏幕布局；运行期可通过本地 API 修改，并写回 config.toml。
    layout: Mutex<Vec<ScreenRect>>,
    /// 本机桌面像素尺寸（本机所有屏幕的包围盒），绝对注入后端用它归一化坐标。
    desktop_size: Mutex<(u32, u32)>,
    /// config.toml 的位置；测试用的内存状态为 None（不落盘）。
    config_path: Option<PathBuf>,
    identity: Mutex<DeviceIdentity>,
    /// 本机 QUIC/TLS 身份（自签证书、私钥、指纹）。
    tls: crate::tls::Identity,
    token: String,
    started_at: Instant,
    input: Mutex<Box<dyn InputSink>>,
    clipboard: Mutex<Box<dyn Clipboard>>,
    input_backend: &'static str,
    peers: PeerStore,
    pairing: Pairing,
    sessions: Sessions,
    hub: Hub,
    /// 当前对端链路的发送端；hub 出站链路和 node 入站链路都登记在这里，
    /// 剪贴板自动同步用它向对端推送。
    peer_link: Mutex<Option<PeerLink>>,
    next_link_id: AtomicU64,
    /// 最近一次已知的剪贴板文本（本地写入、远端写入或轮询到），
    /// 用于避免把刚收到的内容再推回去形成回环。
    clipboard_last: Mutex<Option<String>>,
    /// 对端传来的最新一帧 JPEG 预览；本地界面通过 `/api/v1/video` 订阅。
    video: watch::Sender<Option<Arc<crate::video::LatestFrame>>>,
    /// 正在发送的视频流取消句柄（stream_id → 取消信号）。
    stream_cancel: Mutex<HashMap<u32, oneshot::Sender<()>>>,
}

struct PeerLink {
    id: u64,
    tx: mpsc::Sender<PeerMessage>,
}

/// 设置页可修改的配置项；缺省表示不改。
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct SettingsPatch {
    pub device_name: Option<String>,
    pub listen: Option<String>,
    pub link_listen: Option<String>,
    pub discovery_port: Option<u16>,
    pub discovery_enabled: Option<bool>,
}

impl AppState {
    /// 无图形会话时的默认状态：事件只被记录，不真正注入，也不落盘。
    #[cfg(test)]
    pub fn new(config: Config, identity: DeviceIdentity, token: String) -> Self {
        Self::build(
            config,
            identity,
            token,
            Box::new(meshdesk_input::NullInputSink::default()),
            Box::new(meshdesk_input::MemoryClipboard::default()),
            PeerStore::in_memory(),
            None,
        )
    }

    /// 无图形后端但需要持久化对端表（serve 的降级路径）。
    pub fn new_persistent(config: Config, identity: DeviceIdentity, token: String) -> Self {
        Self::build(
            config,
            identity,
            token,
            Box::new(meshdesk_input::NullInputSink::default()),
            Box::new(meshdesk_input::MemoryClipboard::default()),
            default_peer_store(),
            default_config_path(),
        )
    }

    pub fn with_backends(
        config: Config,
        identity: DeviceIdentity,
        token: String,
        input: Box<dyn InputSink>,
        clipboard: Box<dyn Clipboard>,
    ) -> Self {
        Self::build(
            config,
            identity,
            token,
            input,
            clipboard,
            default_peer_store(),
            default_config_path(),
        )
    }

    fn build(
        config: Config,
        identity: DeviceIdentity,
        token: String,
        input: Box<dyn InputSink>,
        clipboard: Box<dyn Clipboard>,
        peers: PeerStore,
        config_path: Option<PathBuf>,
    ) -> Self {
        // 绝对注入后端需要本机桌面像素尺寸来归一化坐标：优先用共享布局里
        // 本机所有屏幕的包围盒，其次问 X11，最后退回 1920x1080。
        let mut input = input;
        let layout = config.layout.clone();
        let size = meshdesk_core::config::device_desktop_size(&layout, &config.id)
            .or_else(|| meshdesk_input::screen_size().ok())
            .unwrap_or((1920, 1080));
        input.set_screen_size(size.0, size.1);
        let input_backend = input.backend();
        let hub = Hub::new(&identity.id);
        // 持久化状态使用状态目录下的稳定身份；内存/测试状态用临时身份。
        let tls = match config_path.as_ref().and_then(|path| path.parent()) {
            Some(dir) => match crate::tls::load_or_create(dir) {
                Ok(identity) => identity,
                Err(err) => {
                    tracing::warn!(error = %err, "加载 TLS 身份失败，使用临时身份");
                    crate::tls::ephemeral()
                }
            },
            None => crate::tls::ephemeral(),
        };
        Self {
            inner: Arc::new(Inner {
                config: Mutex::new(config),
                layout: Mutex::new(layout),
                desktop_size: Mutex::new(size),
                config_path,
                identity: Mutex::new(identity),
                tls,
                token,
                started_at: Instant::now(),
                input: Mutex::new(input),
                clipboard: Mutex::new(clipboard),
                input_backend,
                peers,
                pairing: Pairing::new(),
                sessions: Sessions::default(),
                hub,
                peer_link: Mutex::new(None),
                next_link_id: AtomicU64::new(1),
                clipboard_last: Mutex::new(None),
                video: watch::channel(None).0,
                stream_cancel: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub fn peers(&self) -> &PeerStore {
        &self.inner.peers
    }

    pub fn pairing(&self) -> &Pairing {
        &self.inner.pairing
    }

    pub fn hub(&self) -> &Hub {
        &self.inner.hub
    }

    pub fn sessions(&self) -> &Sessions {
        &self.inner.sessions
    }

    /// 对端链路端口，从 `link_listen` 里解析出来用于广播。
    pub fn link_port(&self) -> u16 {
        lock_plain(&self.inner.config)
            .link_listen
            .rsplit(':')
            .next()
            .and_then(|port| port.parse().ok())
            .unwrap_or(meshdesk_core::protocol::DISCOVERY_PORT + 1)
    }

    pub fn config(&self) -> Config {
        lock_plain(&self.inner.config).clone()
    }

    /// 当前配置快照，布局取运行期生效值。
    pub fn config_snapshot(&self) -> Config {
        let mut config = self.config();
        config.layout = self.layout();
        config
    }

    /// 更新名称/监听地址/发现设置并写回 config.toml；这些字段要重启服务后生效。
    pub fn update_settings(&self, patch: SettingsPatch) -> Result<Config, String> {
        let mut config = self.config_snapshot();
        let mut changed = false;
        if let Some(name) = patch.device_name {
            let name = name.trim().to_string();
            if name.is_empty() {
                return Err("设备名称不能为空".to_string());
            }
            if name.chars().count() > 48 {
                return Err("设备名称不能超过 48 个字符".to_string());
            }
            if name != config.device_name {
                config.device_name = name;
                changed = true;
            }
        }
        for (label, value) in [
            ("listen", patch.listen),
            ("link_listen", patch.link_listen),
        ] {
            if let Some(value) = value {
                let value = value.trim().to_string();
                if value.parse::<std::net::SocketAddr>().is_err() {
                    return Err(format!("{label} 需为 ip:port 形式，例如 127.0.0.1:47800"));
                }
                let current = if label == "listen" {
                    &config.listen
                } else {
                    &config.link_listen
                };
                if &value != current {
                    if label == "listen" {
                        config.listen = value;
                    } else {
                        config.link_listen = value;
                    }
                    changed = true;
                }
            }
        }
        if let Some(port) = patch.discovery_port {
            if port == 0 {
                return Err("发现端口必须在 1..=65535".to_string());
            }
            if config.discovery.port != port {
                config.discovery.port = port;
                changed = true;
            }
        }
        if let Some(enabled) = patch.discovery_enabled {
            if config.discovery.enabled != enabled {
                config.discovery.enabled = enabled;
                changed = true;
            }
        }
        if changed {
            if let Some(path) = &self.inner.config_path {
                let raw = config.to_toml().map_err(|err| err.to_string())?;
                crate::util::write_private(path, raw.as_bytes()).map_err(|err| err.to_string())?;
            }
            lock_plain(&self.inner.identity).name = config.device_name.clone();
            let saved = config.clone();
            *lock_plain(&self.inner.config) = saved;
        }
        Ok(config)
    }

    /// 当前生效的屏幕布局（可被本地 API 修改）。
    pub fn layout(&self) -> Vec<ScreenRect> {
        lock_plain(&self.inner.layout).clone()
    }

    /// 本机桌面像素尺寸（本机所有屏幕的包围盒）。
    pub fn desktop_size(&self) -> (u32, u32) {
        *lock_plain(&self.inner.desktop_size)
    }

    /// 校验并应用新布局；有配置文件路径时写回 config.toml。
    pub fn set_layout(&self, layout: Vec<ScreenRect>) -> Result<Vec<ScreenRect>, String> {
        validate_layout(&layout)?;
        let size = meshdesk_core::config::device_desktop_size(&layout, &self.identity().id)
            .or_else(|| meshdesk_input::screen_size().ok())
            .unwrap_or((1920, 1080));
        {
            let mut config = lock_plain(&self.inner.config).clone();
            config.layout = layout.clone();
            if let Some(path) = &self.inner.config_path {
                let raw = config.to_toml().map_err(|err| err.to_string())?;
                crate::util::write_private(path, raw.as_bytes()).map_err(|err| err.to_string())?;
            }
            lock_plain(&self.inner.config).layout = layout.clone();
        }
        lock(&self.inner.input).set_screen_size(size.0, size.1);
        *lock_plain(&self.inner.desktop_size) = size;
        *lock_plain(&self.inner.layout) = layout.clone();
        Ok(layout)
    }

    /// 本机设备身份；修改设备名后名称会立即更新。
    pub fn identity(&self) -> DeviceIdentity {
        lock_plain(&self.inner.identity).clone()
    }

    pub fn tls(&self) -> &crate::tls::Identity {
        &self.inner.tls
    }

    pub fn token(&self) -> &str {
        &self.inner.token
    }

    pub fn uptime_s(&self) -> u64 {
        self.inner.started_at.elapsed().as_secs()
    }

    pub fn input_backend(&self) -> &'static str {
        self.inner.input_backend
    }

    pub fn apply_input(&self, event: &InputEvent) -> Result<(), InputError> {
        lock(&self.inner.input).apply(event)
    }

    pub fn clipboard_get(&self) -> Result<Option<String>, InputError> {
        lock(&self.inner.clipboard).get_text()
    }

    /// 登记一条对端链路的发送端，返回链路编号；断开时用 `detach_peer_link` 清理。
    /// 后登记的链路生效，旧链路迟到的清理不会把新链路清掉。
    pub fn attach_peer_link(&self, tx: mpsc::Sender<PeerMessage>) -> u64 {
        let id = self.inner.next_link_id.fetch_add(1, Ordering::Relaxed);
        *lock_plain(&self.inner.peer_link) = Some(PeerLink { id, tx });
        id
    }

    pub fn detach_peer_link(&self, id: u64) {
        let mut guard = lock_plain(&self.inner.peer_link);
        if guard.as_ref().is_some_and(|link| link.id == id) {
            *guard = None;
        }
    }

    /// 尽力把一条消息发给当前对端链路；没有链路或队列满时返回 false。
    pub fn send_to_peer(&self, msg: PeerMessage) -> bool {
        let guard = lock_plain(&self.inner.peer_link);
        guard
            .as_ref()
            .is_some_and(|link| link.tx.try_send(msg).is_ok())
    }

    /// 本地主动写入剪贴板：更新「已知值」并推送给对端（有链路时）。
    pub fn clipboard_set_local(&self, text: &str) -> Result<(), InputError> {
        let mut last = lock_plain(&self.inner.clipboard_last);
        let result = lock(&self.inner.clipboard).set_text(text);
        if result.is_ok() {
            *last = Some(text.to_string());
            if !self.send_to_peer(PeerMessage::clipboard(text)) {
                tracing::debug!("没有可用的对端链路，剪贴板只保留在本机");
            }
        }
        result
    }

    /// 应用对端推来的剪贴板文本：只写本地并更新「已知值」，不再回推。
    pub fn clipboard_apply_remote(&self, text: &str) -> Result<(), InputError> {
        let mut last = lock_plain(&self.inner.clipboard_last);
        let result = lock(&self.inner.clipboard).set_text(text);
        if result.is_ok() {
            *last = Some(text.to_string());
        }
        result
    }

    /// 轮询系统剪贴板：相对上次已知值有变化时返回新文本，并记为已知值。
    pub fn clipboard_poll(&self) -> Result<Option<String>, InputError> {
        let mut last = lock_plain(&self.inner.clipboard_last);
        let current = lock(&self.inner.clipboard).get_text()?;
        match current {
            Some(text) if last.as_deref() != Some(text.as_str()) => {
                *last = Some(text.clone());
                Ok(Some(text))
            }
            _ => Ok(None),
        }
    }

    /// 发布一帧新的对端画面预览，唤醒所有视频订阅者。
    pub fn publish_video(&self, frame: Arc<crate::video::LatestFrame>) {
        self.inner.video.send_replace(Some(frame));
    }

    /// 订阅对端画面预览；收到 `None` 表示尚未收到任何帧。
    pub fn subscribe_video(&self) -> watch::Receiver<Option<Arc<crate::video::LatestFrame>>> {
        self.inner.video.subscribe()
    }

    /// 是否有界面在观看预览；没有时接收端跳过解码和 JPEG 编码以省 CPU。
    pub fn has_video_subscribers(&self) -> bool {
        self.inner.video.receiver_count() > 0
    }

    /// 登记一路视频发送流并取得取消信号；同名流会替换旧句柄。
    pub fn register_stream(&self, stream_id: u32) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        lock_plain(&self.inner.stream_cancel).insert(stream_id, tx);
        rx
    }

    pub fn cancel_stream(&self, stream_id: u32) {
        if let Some(tx) = lock_plain(&self.inner.stream_cancel).remove(&stream_id) {
            let _ = tx.send(());
        }
    }

    pub fn unregister_stream(&self, stream_id: u32) {
        lock_plain(&self.inner.stream_cancel).remove(&stream_id);
    }

    /// 启动时把当前剪贴板记为已知值，避免守护进程一启动就推送旧内容。
    pub fn clipboard_prime(&self) -> Result<(), InputError> {
        let mut last = lock_plain(&self.inner.clipboard_last);
        *last = lock(&self.inner.clipboard).get_text()?;
        Ok(())
    }
}

/// 对端表落盘位置：`<state_dir>/peers.json`；拿不到目录就退化为内存表。
fn default_peer_store() -> PeerStore {
    match crate::util::state_dir() {
        Ok(dir) => PeerStore::load(dir.join("peers.json")),
        Err(err) => {
            tracing::warn!(error = %err, "无法确定配置目录，对端表只保存在内存中");
            PeerStore::in_memory()
        }
    }
}

/// config.toml 的位置；拿不到配置目录时为 None（只改内存布局）。
fn default_config_path() -> Option<PathBuf> {
    crate::util::state_dir()
        .ok()
        .map(|dir| dir.join("config.toml"))
}

fn validate_layout(layout: &[ScreenRect]) -> Result<(), String> {
    for (index, rect) in layout.iter().enumerate() {
        let number = index + 1;
        if rect.device_id.trim().is_empty() {
            return Err(format!("第 {number} 块屏没有指定设备"));
        }
        if rect.width == 0 || rect.height == 0 {
            return Err(format!("第 {number} 块屏的宽度和高度必须大于 0"));
        }
        if rect.width > 32768 || rect.height > 32768 {
            return Err(format!("第 {number} 块屏尺寸过大"));
        }
        if rect.x.abs() > 1_000_000 || rect.y.abs() > 1_000_000 {
            return Err(format!("第 {number} 块屏的坐标超出范围"));
        }
        for other in &layout[..index] {
            if overlaps(rect, other) {
                return Err(format!("第 {number} 块屏与前面的屏幕重叠"));
            }
        }
    }
    Ok(())
}

fn overlaps(a: &ScreenRect, b: &ScreenRect) -> bool {
    a.x < b.x + b.width as i32
        && b.x < a.x + a.width as i32
        && a.y < b.y + b.height as i32
        && b.y < a.y + a.height as i32
}

/// 某个线程 panic 过也要能继续工作，中毒的锁直接取回内部值。
fn lock<T: ?Sized>(mutex: &Mutex<Box<T>>) -> MutexGuard<'_, Box<T>> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 普通值的锁；中毒后同样取回内部值。
fn lock_plain<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshdesk_core::config::Config;
    use meshdesk_core::protocol::{InputEvent, Platform, Role};

    fn test_state() -> AppState {
        let identity = DeviceIdentity {
            id: "test-device".to_string(),
            name: "test".to_string(),
            platform: Platform::Linux,
            role: Role::Hub,
        };
        AppState::new(Config::default(), identity, "token".to_string())
    }

    #[test]
    fn default_state_uses_placeholder_backends() {
        let state = test_state();
        assert_eq!(state.input_backend(), "null");
    }

    #[test]
    fn input_events_reach_the_sink() {
        let state = test_state();
        state
            .apply_input(&InputEvent::Pointer {
                dx: 3.0,
                dy: -1.0,
                absolute: false,
            })
            .unwrap();
    }

    #[test]
    fn clipboard_roundtrips_through_state() {
        let state = test_state();
        assert_eq!(state.clipboard_get().unwrap(), None);
        state.clipboard_set_local("MeshDesk").unwrap();
        assert_eq!(state.clipboard_get().unwrap().as_deref(), Some("MeshDesk"));
    }

    #[test]
    fn clipboard_poll_reports_external_changes_once() {
        let state = test_state();
        state.clipboard_prime().unwrap();
        // 绕过「已知值」模拟别的程序改了剪贴板。
        lock(&state.inner.clipboard)
            .set_text("copied elsewhere")
            .unwrap();
        assert_eq!(
            state.clipboard_poll().unwrap().as_deref(),
            Some("copied elsewhere")
        );
        // 同一个值不会被重复推送。
        assert_eq!(state.clipboard_poll().unwrap(), None);
    }

    #[test]
    fn remote_clipboard_is_not_echoed_back_by_polling() {
        let state = test_state();
        state.clipboard_apply_remote("from peer").unwrap();
        assert_eq!(state.clipboard_get().unwrap().as_deref(), Some("from peer"));
        assert_eq!(state.clipboard_poll().unwrap(), None);
    }

    #[test]
    fn local_clipboard_write_is_pushed_to_attached_peer() {
        let state = test_state();
        let (tx, mut rx) = mpsc::channel(8);
        let link = state.attach_peer_link(tx);
        state.clipboard_set_local("hello").unwrap();
        match rx.try_recv().unwrap() {
            PeerMessage::Clipboard { text, .. } => assert_eq!(text, "hello"),
            other => panic!("unexpected message: {}", other.kind()),
        }
        // 旧链路迟到的清理不能清掉新链路。
        let (tx2, _rx2) = mpsc::channel(8);
        let _new_link = state.attach_peer_link(tx2);
        state.detach_peer_link(link);
        assert!(state.send_to_peer(PeerMessage::clipboard("still linked")));
        state.detach_peer_link(_new_link);
        assert!(!state.send_to_peer(PeerMessage::clipboard("gone")));
    }

    #[test]
    fn layout_edits_apply_and_validate() {
        let state = test_state();
        let layout = vec![
            ScreenRect {
                device_id: "test-device".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            ScreenRect {
                device_id: "peer".into(),
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080,
            },
        ];
        let applied = state.set_layout(layout.clone()).unwrap();
        assert_eq!(applied, layout);
        assert_eq!(state.layout(), layout);
        assert_eq!(state.desktop_size(), (1920, 1080));

        let overlap = vec![
            ScreenRect {
                device_id: "a".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            ScreenRect {
                device_id: "b".into(),
                x: 100,
                y: 100,
                width: 1920,
                height: 1080,
            },
        ];
        assert!(state.set_layout(overlap).is_err());
        assert_eq!(state.layout(), layout);

        let zero = vec![ScreenRect {
            device_id: "a".into(),
            x: 0,
            y: 0,
            width: 0,
            height: 1080,
        }];
        assert!(state.set_layout(zero).is_err());
    }

    #[test]
    fn update_settings_validates_and_renames_identity() {
        let state = test_state();
        let err = state
            .update_settings(SettingsPatch {
                device_name: Some("   ".to_string()),
                ..Default::default()
            })
            .unwrap_err();
        assert!(err.contains("不能为空"));
        assert!(state
            .update_settings(SettingsPatch {
                listen: Some("not-an-address".to_string()),
                ..Default::default()
            })
            .is_err());

        let saved = state
            .update_settings(SettingsPatch {
                device_name: Some("  studio-pc  ".to_string()),
                discovery_enabled: Some(false),
                discovery_port: Some(47899),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(saved.device_name, "studio-pc");
        assert!(!saved.discovery.enabled);
        assert_eq!(saved.discovery.port, 47899);
        assert_eq!(state.config_snapshot().device_name, "studio-pc");
        assert_eq!(state.identity().name, "studio-pc");
    }
}
