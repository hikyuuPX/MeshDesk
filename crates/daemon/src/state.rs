//! 共享运行时状态。

use std::sync::{Arc, Mutex};
use std::time::Instant;

use meshdesk_core::config::Config;
use meshdesk_core::protocol::{DeviceIdentity, InputEvent};
use meshdesk_input::{Clipboard, InputError, InputSink};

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
    config: Config,
    identity: DeviceIdentity,
    token: String,
    started_at: Instant,
    input: Mutex<Box<dyn InputSink>>,
    clipboard: Mutex<Box<dyn Clipboard>>,
    input_backend: &'static str,
    peers: PeerStore,
    pairing: Pairing,
    sessions: Sessions,
    hub: Hub,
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
        )
    }

    fn build(
        config: Config,
        identity: DeviceIdentity,
        token: String,
        input: Box<dyn InputSink>,
        clipboard: Box<dyn Clipboard>,
        peers: PeerStore,
    ) -> Self {
        // 绝对注入后端需要本机桌面像素尺寸来归一化坐标：优先用共享布局里
        // 本机所有屏幕的包围盒，其次问 X11，最后退回 1920x1080。
        let mut input = input;
        let size = meshdesk_core::config::device_desktop_size(&config.layout, &config.id)
            .or_else(|| meshdesk_input::screen_size().ok())
            .unwrap_or((1920, 1080));
        input.set_screen_size(size.0, size.1);
        let input_backend = input.backend();
        let hub = Hub::new(&identity.id);
        Self {
            inner: Arc::new(Inner {
                config,
                identity,
                token,
                started_at: Instant::now(),
                input: Mutex::new(input),
                clipboard: Mutex::new(clipboard),
                input_backend,
                peers,
                pairing: Pairing::new(),
                sessions: Sessions::default(),
                hub,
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
        self.inner
            .config
            .link_listen
            .rsplit(':')
            .next()
            .and_then(|port| port.parse().ok())
            .unwrap_or(meshdesk_core::protocol::DISCOVERY_PORT + 1)
    }

    pub fn config(&self) -> &Config {
        &self.inner.config
    }

    pub fn identity(&self) -> &DeviceIdentity {
        &self.inner.identity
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

    pub fn clipboard_set(&self, text: &str) -> Result<(), InputError> {
        lock(&self.inner.clipboard).set_text(text)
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

/// 某个线程 panic 过也要能继续工作，中毒的锁直接取回内部值。
fn lock<T: ?Sized>(mutex: &Mutex<Box<T>>) -> std::sync::MutexGuard<'_, Box<T>> {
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
        state.clipboard_set("MeshDesk").unwrap();
        assert_eq!(state.clipboard_get().unwrap().as_deref(), Some("MeshDesk"));
    }
}
