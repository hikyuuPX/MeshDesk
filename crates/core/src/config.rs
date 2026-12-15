//! 守护进程配置：`~/.config/meshdesk/config.toml`。

use serde::{Deserialize, Serialize};

use crate::protocol::Role;

/// 配置根。缺省字段回落到 [`Config::default`]。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 本机稳定标识，首次启动写入配置文件。
    pub id: String,
    pub device_name: String,
    pub role: Role,
    /// 本地 API 监听地址；M1 起改为 socket 路径。
    pub listen: String,
    /// 对端链路监听地址（局域网可访问）。
    pub link_listen: String,
    pub discovery: DiscoveryConfig,
    /// 虚拟屏布局（像素坐标），决定键鼠跨屏的边界。
    pub layout: Vec<ScreenRect>,
    pub peers: Vec<PeerConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscoveryConfig {
    pub enabled: bool,
    pub service: String,
    /// UDP 广播端口，默认 [`crate::protocol::DISCOVERY_PORT`]。
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenRect {
    pub device_id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerConfig {
    pub id: String,
    pub name: String,
    /// 对端链路地址 `ip:port`。
    pub address: String,
    #[serde(default)]
    pub auto_connect: bool,
    /// 配对时下发的共享密钥，鉴权链路用。
    #[serde(default)]
    pub secret: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("配置解析失败: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("配置序列化失败: {0}")]
    Serialize(#[from] toml::ser::Error),
}

impl Default for Config {
    fn default() -> Self {
        Self {
            id: String::new(),
            device_name: hostname(),
            role: Role::Hub,
            listen: "127.0.0.1:47800".to_string(),
            link_listen: "0.0.0.0:47802".to_string(),
            discovery: DiscoveryConfig::default(),
            layout: Vec::new(),
            peers: Vec::new(),
        }
    }
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            service: "meshdesk".to_string(),
            port: crate::protocol::DISCOVERY_PORT,
        }
    }
}

impl Config {
    pub fn from_toml(raw: &str) -> Result<Self, ConfigError> {
        Ok(toml::from_str(raw)?)
    }

    pub fn to_toml(&self) -> Result<String, ConfigError> {
        Ok(toml::to_string_pretty(self)?)
    }
}

/// 某台设备在共享布局里所有屏幕的包围盒，返回桌面像素宽高。
/// 绝对注入坐标按这个包围盒归一化；布局里没有这台设备时返回 `None`。
pub fn device_desktop_size(layout: &[ScreenRect], device_id: &str) -> Option<(u32, u32)> {
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    let mut found = false;
    for rect in layout.iter().filter(|rect| rect.device_id == device_id) {
        found = true;
        min_x = min_x.min(rect.x);
        min_y = min_y.min(rect.y);
        max_x = max_x.max(rect.x + rect.width as i32);
        max_y = max_y.max(rect.y + rect.height as i32);
    }
    found.then(|| ((max_x - min_x) as u32, (max_y - min_y) as u32))
}

/// 尽力取主机名；取不到时用固定值，避免依赖额外 crate。
fn hostname() -> String {
    if let Ok(name) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
        let name = name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "meshdesk".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let cfg = Config::from_toml("device_name = \"pc-a\"\n").unwrap();
        assert_eq!(cfg.device_name, "pc-a");
        assert_eq!(cfg.listen, "127.0.0.1:47800");
        assert_eq!(cfg.role, Role::Hub);
        assert!(cfg.discovery.enabled);
    }

    #[test]
    fn toml_roundtrip_keeps_layout() {
        let mut cfg = Config::default();
        cfg.layout.push(ScreenRect {
            device_id: "a".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        });
        let raw = cfg.to_toml().unwrap();
        let back = Config::from_toml(&raw).unwrap();
        assert_eq!(back.layout.len(), 1);
        assert_eq!(back.layout[0].width, 1920);
    }
}
