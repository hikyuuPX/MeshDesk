//! 共享运行时状态。

use std::sync::{Arc, Mutex};
use std::time::Instant;

use meshdesk_core::config::Config;
use meshdesk_core::protocol::{DeviceIdentity, InputEvent};
use meshdesk_input::{Clipboard, InputError, InputSink};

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
}

impl AppState {
    /// 无图形会话时的默认状态：事件只被记录，不真正注入。
    pub fn new(config: Config, identity: DeviceIdentity, token: String) -> Self {
        let input = meshdesk_input::NullInputSink::default();
        let clipboard = meshdesk_input::MemoryClipboard::default();
        Self::with_backends(
            config,
            identity,
            token,
            Box::new(input),
            Box::new(clipboard),
        )
    }

    pub fn with_backends(
        config: Config,
        identity: DeviceIdentity,
        token: String,
        input: Box<dyn InputSink>,
        clipboard: Box<dyn Clipboard>,
    ) -> Self {
        let input_backend = input.backend();
        Self {
            inner: Arc::new(Inner {
                config,
                identity,
                token,
                started_at: Instant::now(),
                input: Mutex::new(input),
                clipboard: Mutex::new(clipboard),
                input_backend,
            }),
        }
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
