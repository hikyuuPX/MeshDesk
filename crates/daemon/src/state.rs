//! 共享运行时状态。

use std::sync::Arc;
use std::time::Instant;

use meshdesk_core::config::Config;
use meshdesk_core::protocol::DeviceIdentity;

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
}

impl AppState {
    pub fn new(config: Config, identity: DeviceIdentity, token: String) -> Self {
        Self {
            inner: Arc::new(Inner {
                config,
                identity,
                token,
                started_at: Instant::now(),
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
}
