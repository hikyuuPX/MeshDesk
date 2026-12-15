//! 对端表：发现结果与已配对设备的共享密钥，持久化到 `peers.json`。

use std::fs;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use meshdesk_core::protocol::{Beacon, DeviceIdentity, Platform, Role};
use serde::{Deserialize, Serialize};

/// 超过这个时长没收到信标就算离线。
const ONLINE_WINDOW: Duration = Duration::from_secs(10);

/// 内存中的对端记录。
#[derive(Debug, Clone)]
pub struct PeerRecord {
    pub id: String,
    pub name: String,
    pub platform: Platform,
    pub role: Role,
    /// 最近一次发现到的 IP。
    pub address: Option<String>,
    /// 对端链路端口。
    pub link_port: u16,
    /// 配对后得到的共享密钥；未配对为 `None`。
    pub secret: Option<String>,
    /// 配对时记录的 TLS 证书 SHA-256 指纹（旧记录可能为 `None`，首次连接时补记）。
    pub fingerprint: Option<String>,
    pub last_seen: Option<Instant>,
}

impl PeerRecord {
    pub fn paired(&self) -> bool {
        self.secret.is_some()
    }

    pub fn online(&self) -> bool {
        self.last_seen
            .map(|seen| seen.elapsed() < ONLINE_WINDOW)
            .unwrap_or(false)
    }

    /// `ip:port`；地址或端口缺失时返回 `None`。
    pub fn endpoint(&self) -> Option<String> {
        let ip = self.address.as_deref()?;
        if self.link_port == 0 {
            return None;
        }
        Some(format!("{ip}:{}", self.link_port))
    }
}

#[derive(Serialize, Deserialize)]
struct StoredPeer {
    id: String,
    name: String,
    platform: Platform,
    address: Option<String>,
    link_port: u16,
    secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fingerprint: Option<String>,
}

/// 线程安全的对端表。`path` 为 `None` 时只在内存里（测试与无配置目录场景）。
pub struct PeerStore {
    inner: Mutex<Vec<PeerRecord>>,
    path: Option<PathBuf>,
}

impl PeerStore {
    /// 纯内存表。
    pub fn in_memory() -> Self {
        Self {
            inner: Mutex::new(Vec::new()),
            path: None,
        }
    }

    /// 从 `path` 读取已配对设备；文件不存在视为空表。
    pub fn load(path: PathBuf) -> Self {
        let records = match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<Vec<StoredPeer>>(&raw) {
                Ok(stored) => stored
                    .into_iter()
                    .map(|peer| PeerRecord {
                        id: peer.id,
                        name: peer.name,
                        platform: peer.platform,
                        role: Role::Node,
                        address: peer.address,
                        link_port: peer.link_port,
                        secret: Some(peer.secret),
                        fingerprint: peer.fingerprint,
                        last_seen: None,
                    })
                    .collect(),
                Err(err) => {
                    tracing::warn!(error = %err, path = %path.display(), "对端表解析失败，按空表处理");
                    Vec::new()
                }
            },
            Err(_) => Vec::new(),
        };
        Self {
            inner: Mutex::new(records),
            path: Some(path),
        }
    }

    /// 收到信标：更新静态信息与在线时间，保留已有密钥。
    pub fn observe(&self, beacon: &Beacon, source: IpAddr) {
        let mut peers = lock(&self.inner);
        let address = source.to_string();
        if let Some(peer) = peers.iter_mut().find(|peer| peer.id == beacon.device.id) {
            peer.name = beacon.device.name.clone();
            peer.platform = beacon.device.platform;
            peer.role = beacon.device.role;
            peer.address = Some(address);
            peer.link_port = beacon.link_port;
            peer.last_seen = Some(Instant::now());
            return;
        }
        peers.push(PeerRecord {
            id: beacon.device.id.clone(),
            name: beacon.device.name.clone(),
            platform: beacon.device.platform,
            role: beacon.device.role,
            address: Some(address),
            link_port: beacon.link_port,
            secret: None,
            fingerprint: None,
            last_seen: Some(Instant::now()),
        });
    }

    /// 记录/更新一个已配对设备（node 侧收到配对请求时调用）。
    pub fn remember(
        &self,
        device: &DeviceIdentity,
        address: Option<String>,
        link_port: u16,
        secret: Option<String>,
        fingerprint: Option<String>,
    ) {
        {
            let mut peers = lock(&self.inner);
            match peers.iter_mut().find(|peer| peer.id == device.id) {
                Some(peer) => {
                    peer.name = device.name.clone();
                    peer.platform = device.platform;
                    peer.role = device.role;
                    if address.is_some() {
                        peer.address = address;
                    }
                    if link_port != 0 {
                        peer.link_port = link_port;
                    }
                    if secret.is_some() {
                        peer.secret = secret;
                    }
                    if fingerprint.is_some() {
                        peer.fingerprint = fingerprint;
                    }
                    peer.last_seen = Some(Instant::now());
                }
                None => peers.push(PeerRecord {
                    id: device.id.clone(),
                    name: device.name.clone(),
                    platform: device.platform,
                    role: device.role,
                    address,
                    link_port,
                    secret,
                    fingerprint,
                    last_seen: Some(Instant::now()),
                }),
            }
        }
        if let Err(err) = self.flush() {
            tracing::warn!(error = %err, "保存对端表失败");
        }
    }

    /// 记录一次链路活动时间。
    pub fn touch(&self, id: &str) {
        let mut peers = lock(&self.inner);
        if let Some(peer) = peers.iter_mut().find(|peer| peer.id == id) {
            peer.last_seen = Some(Instant::now());
        }
    }

    pub fn find(&self, id: &str) -> Option<PeerRecord> {
        lock(&self.inner).iter().find(|peer| peer.id == id).cloned()
    }

    /// 记录证书指纹（首次连接 TOFU 补记）。
    pub fn set_fingerprint(&self, id: &str, fingerprint: String) {
        {
            let mut peers = lock(&self.inner);
            if let Some(peer) = peers.iter_mut().find(|peer| peer.id == id) {
                peer.fingerprint = Some(fingerprint);
            }
        }
        if let Err(err) = self.flush() {
            tracing::warn!(error = %err, "保存对端表失败");
        }
    }

    pub fn fingerprint_for(&self, id: &str) -> Option<String> {
        lock(&self.inner)
            .iter()
            .find(|peer| peer.id == id)
            .and_then(|peer| peer.fingerprint.clone())
    }

    pub fn secret_for(&self, id: &str) -> Option<String> {
        lock(&self.inner)
            .iter()
            .find(|peer| peer.id == id)
            .and_then(|peer| peer.secret.clone())
    }

    pub fn snapshot(&self) -> Vec<PeerRecord> {
        lock(&self.inner).clone()
    }

    pub fn len(&self) -> usize {
        lock(&self.inner).len()
    }

    pub fn paired_len(&self) -> usize {
        lock(&self.inner)
            .iter()
            .filter(|peer| peer.paired())
            .count()
    }

    /// 只把已配对设备写盘：密钥是唯一需要跨重启保留的东西。
    fn flush(&self) -> Result<()> {
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        let stored: Vec<StoredPeer> = lock(&self.inner)
            .iter()
            .filter_map(|peer| {
                Some(StoredPeer {
                    id: peer.id.clone(),
                    name: peer.name.clone(),
                    platform: peer.platform,
                    address: peer.address.clone(),
                    link_port: peer.link_port,
                    secret: peer.secret.clone()?,
                    fingerprint: peer.fingerprint.clone(),
                })
            })
            .collect();
        let raw = serde_json::to_vec_pretty(&stored).context("序列化对端表失败")?;
        crate::util::write_private(path, &raw)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshdesk_core::protocol::PEER_SCHEMA;

    fn beacon(id: &str) -> Beacon {
        Beacon {
            schema: PEER_SCHEMA,
            version: "0.1.0".into(),
            device: DeviceIdentity {
                id: id.into(),
                name: format!("dev-{id}"),
                platform: Platform::Linux,
                role: Role::Node,
            },
            link_port: 47802,
        }
    }

    #[test]
    fn beacon_creates_an_unpaired_peer() {
        let store = PeerStore::in_memory();
        store.observe(&beacon("a"), "192.168.1.5".parse().unwrap());
        let peer = store.find("a").unwrap();
        assert!(!peer.paired());
        assert_eq!(peer.endpoint().as_deref(), Some("192.168.1.5:47802"));
        assert_eq!(store.paired_len(), 0);
    }

    #[test]
    fn pairing_keeps_secret_across_beacons() {
        let store = PeerStore::in_memory();
        store.observe(&beacon("a"), "192.168.1.5".parse().unwrap());
        let device = beacon("a").device;
        store.remember(&device, None, 0, Some("s3cret".into()), None);
        store.observe(&beacon("a"), "192.168.1.9".parse().unwrap());
        assert_eq!(store.secret_for("a").as_deref(), Some("s3cret"));
        assert_eq!(
            store.find("a").unwrap().address.as_deref(),
            Some("192.168.1.9")
        );
    }
}
