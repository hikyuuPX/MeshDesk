//! 设备发现抽象。
//!
//! M0 只有空实现；M1 接入 mDNS（`_meshdesk._udp.local.`），
//! 通过广播 `DeviceInfo` 的服务 TXT 记录完成零配置发现。

use crate::protocol::DeviceInfo;

/// 发现后端。实现方负责后台广播与浏览，UI 只读快照。
pub trait Discovery: Send {
    fn start(&mut self) -> Result<(), String>;
    fn peers(&self) -> Vec<DeviceInfo>;
    fn stop(&mut self);
}

/// 空实现：不广播、不浏览，用于 M0 和测试。
#[derive(Debug, Default)]
pub struct NullDiscovery;

impl Discovery for NullDiscovery {
    fn start(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn peers(&self) -> Vec<DeviceInfo> {
        Vec::new()
    }

    fn stop(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_discovery_is_empty() {
        let mut d = NullDiscovery;
        d.start().unwrap();
        assert!(d.peers().is_empty());
        d.stop();
    }
}
