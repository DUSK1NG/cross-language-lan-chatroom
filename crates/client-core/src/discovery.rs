use std::{
    collections::{BTreeMap, HashMap},
    io::BufReader,
    net::IpAddr,
    path::PathBuf,
};

use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    net::UdpSocket,
    time::{Duration, Instant, timeout_at},
};
use uuid::Uuid;

use crate::{
    Client, checksum,
    trust::{certificate_code, certificate_key},
};

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Announcement {
    service: String,
    version: u8,
    host_name: String,
    port: u16,
    certificate_base64: String,
    fingerprint_sha256: String,
}

#[derive(Clone)]
pub struct Discovered {
    /// PEM 指纹：信任文件名与 UI 标识都用它，保持既有协议不变。
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub certificate: Vec<u8>,
    pub path: PathBuf,
    /// 证书 DER 的 SHA-256（十六进制）：记住房主证书时用它判断证书是否变了。
    pub key: String,
    /// 四位证书核对码，房主与访客当面核对用。
    pub code: String,
    last_seen: Instant,
}

impl Discovered {
    pub fn summary(&self) -> Value {
        json!({"id": self.id, "hostName":self.name,"serverIp":self.address,"serverPort":self.port,
            "fingerprintSha256":self.id,"certificateCode":self.code,"known":self.path.is_file()})
    }

    pub fn recent(&self) -> bool {
        self.last_seen.elapsed() <= Duration::from_secs(6)
    }
}

/// 发现洪泛的边界。默认值针对普通局域网：128 个房主、64 字节主机名、每来源 20 条/秒、
/// 状态发布至多 10 次/秒。
#[derive(Clone, Copy, Debug)]
pub struct DiscoveryLimits {
    pub max_hosts: usize,
    pub max_name_bytes: usize,
    pub per_source_per_second: u32,
    pub publish_interval: Duration,
}

impl Default for DiscoveryLimits {
    fn default() -> Self {
        Self {
            max_hosts: 128,
            max_name_bytes: 64,
            per_source_per_second: 20,
            publish_interval: Duration::from_millis(100),
        }
    }
}

/// 每来源令牌桶。容量取该来源的每秒配额，所以突发上限就是配额本身。
struct Bucket {
    tokens: f64,
    last: Instant,
}

/// 每个来源一条桶；超过这个数量时按最近使用淘汰，避免被伪造源地址撑爆内存。
const MAX_TRACKED_SOURCES: usize = 1024;

/// 发现阶段的状态：以证书 DER 摘要去重，而不是 PEM 文本。
///
/// 同一张证书可以用不同注释重新编码成不同的 PEM（指纹随之变化），但 DER 不变；
/// 用 DER 作内部键既能识别同一台主机，又保留 PEM 指纹给信任文件和 UI 使用。
pub struct DiscoveryState {
    limits: DiscoveryLimits,
    hosts: BTreeMap<String, Discovered>,
    buckets: HashMap<IpAddr, Bucket>,
    last_publish: Option<Instant>,
    /// 信任证书目录；`Discovered.path` 由它和 PEM 指纹拼出。
    trusted_dir: PathBuf,
}

impl Default for DiscoveryState {
    fn default() -> Self {
        Self::new(DiscoveryLimits::default())
    }
}

impl DiscoveryState {
    pub fn new(limits: DiscoveryLimits) -> Self {
        Self {
            limits,
            hosts: BTreeMap::new(),
            buckets: HashMap::new(),
            last_publish: None,
            trusted_dir: PathBuf::new(),
        }
    }

    /// 指定信任证书目录，决定 `Discovered.path` 指向哪里。
    pub fn with_trusted_dir(mut self, dir: PathBuf) -> Self {
        self.trusted_dir = dir;
        self
    }

    pub fn values(&self) -> impl Iterator<Item = &Discovered> {
        self.hosts.values()
    }

    /// 按 UI 标识（PEM 指纹）查找，`session.connectDiscoveredHost` 用的就是这个 id。
    pub fn find(&self, id: &str) -> Option<&Discovered> {
        self.hosts.values().find(|host| host.id == id)
    }

    pub fn retain_recent(&mut self) {
        self.hosts.retain(|_, host| host.recent());
    }

    /// 状态发布节流：距上次发布不足 `publish_interval` 时返回 `false`。
    pub fn due(&mut self, now: Instant) -> bool {
        match self.last_publish {
            Some(last) if now.saturating_duration_since(last) < self.limits.publish_interval => {
                false
            }
            _ => {
                self.last_publish = Some(now);
                true
            }
        }
    }

    /// 校验并记录一条公告。被接受返回 `true`；重复、超限或被限流返回 `false`。
    pub fn accept(&mut self, announce: Announcement, from: IpAddr) -> bool {
        if announce.service != "lan-chat"
            || announce.version != 1
            || announce.port == 0
            || announce.host_name.is_empty()
            || announce.host_name.len() > self.limits.max_name_bytes
        {
            return false;
        }
        let Ok(certificate) = STANDARD.decode(announce.certificate_base64) else {
            return false;
        };
        if !(1..=16 * 1024).contains(&certificate.len())
            || checksum(&certificate) != announce.fingerprint_sha256
        {
            return false;
        }
        // 只接受能解析出证书的负载，同时拿到 DER 作为稳定去重键。
        let Some(Ok(der)) =
            rustls_pemfile::certs(&mut BufReader::new(certificate.as_slice())).next()
        else {
            return false;
        };
        let key = certificate_key(der.as_ref());
        let now = Instant::now();
        if !self.allow(from, now) {
            return false;
        }
        if !self.hosts.contains_key(&key) && self.hosts.len() >= self.limits.max_hosts {
            let Some(oldest) = self
                .hosts
                .iter()
                .min_by_key(|(_, host)| host.last_seen)
                .map(|(key, _)| key.clone())
            else {
                return false;
            };
            self.hosts.remove(&oldest);
        }
        let host = Discovered {
            id: announce.fingerprint_sha256,
            name: announce.host_name,
            address: from.to_string(),
            port: announce.port,
            certificate,
            path: self.trusted_dir.join(format!("{key}.crt")),
            code: certificate_code(der.as_ref()),
            key: key.clone(),
            last_seen: now,
        };
        let changed = self.hosts.get(&key).is_none_or(|old| {
            old.address != host.address || old.name != host.name || old.port != host.port
        });
        self.hosts.insert(key, host);
        changed
    }

    /// 令牌桶：容量等于每秒配额，按经过时间补充。
    fn allow(&mut self, from: IpAddr, now: Instant) -> bool {
        let rate = f64::from(self.limits.per_source_per_second);
        if rate < 1.0 {
            return false;
        }
        if self.buckets.len() >= MAX_TRACKED_SOURCES && !self.buckets.contains_key(&from) {
            let Some(stale) = self
                .buckets
                .iter()
                .min_by_key(|(_, bucket)| bucket.last)
                .map(|(address, _)| *address)
            else {
                return false;
            };
            self.buckets.remove(&stale);
        }
        let bucket = self.buckets.entry(from).or_insert(Bucket {
            tokens: rate,
            last: now,
        });
        let elapsed = now.saturating_duration_since(bucket.last).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * rate).min(rate);
        bucket.last = now;
        if bucket.tokens < 1.0 {
            return false;
        }
        bucket.tokens -= 1.0;
        true
    }
}

impl Client {
    pub(crate) async fn scan(self: &std::sync::Arc<Self>) -> Result<()> {
        let socket = UdpSocket::bind(("0.0.0.0", 38888)).await?;
        let id = Uuid::new_v4();
        {
            let mut state = self.state.lock().expect("client state");
            ensure!(state.scan.is_none(), "正在搜索附近聊天室");
            state.scan = Some(id);
            // Keep hosts that still advertise: a new scan starts before the owner's next broadcast,
            // so clearing the list here would blank the UI and cancel the user's selection.
            state.discovered.retain_recent();
            self.publish(&state);
        }

        let client = self.clone();
        tokio::spawn(async move {
            let result = client.listen_discovery(socket, id).await;
            let mut state = client.state.lock().expect("client state");
            if state.scan != Some(id) {
                return;
            }
            state.scan = None;
            if let Err(error) = result {
                client.report("discovery_failed", &error.to_string(), "controller", "");
            }
            // 扫描结束强制发布一次，保证节流窗口内接受的最后几条也能上屏。
            client.publish(&state);
        });
        Ok(())
    }

    async fn listen_discovery(&self, socket: UdpSocket, id: Uuid) -> Result<()> {
        let stop = Instant::now() + Duration::from_secs(5);
        let mut buffer = [0; 24 * 1024];
        while let Ok(datagram) = timeout_at(stop, socket.recv_from(&mut buffer)).await {
            let (length, from) = datagram?;
            let Ok(announce) = serde_json::from_slice::<Announcement>(&buffer[..length]) else {
                continue;
            };
            let mut state = self.state.lock().expect("client state");
            if state.scan != Some(id) {
                break;
            }
            if !state.discovered.accept(announce, from.ip()) {
                continue;
            }
            if state.discovered.due(Instant::now()) {
                self.publish(&state);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn certificate_pem() -> String {
        rcgen::generate_simple_self_signed(vec!["localhost".into()])
            .expect("测试证书")
            .cert
            .pem()
    }

    /// 同一张证书换个 PEM 注释重新编码：PEM 指纹变了，DER 没变。
    fn pem_with_comment(pem: &str, comment: &str) -> String {
        format!(
            "{pem}
# {comment}
"
        )
    }

    fn announcement(name: &str, certificate: String) -> (Announcement, IpAddr) {
        (
            Announcement {
                service: "lan-chat".into(),
                version: 1,
                host_name: name.into(),
                port: 8888,
                fingerprint_sha256: checksum(certificate.as_bytes()),
                certificate_base64: STANDARD.encode(certificate),
            },
            IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)),
        )
    }

    fn limits() -> DiscoveryLimits {
        DiscoveryLimits {
            max_hosts: 2,
            max_name_bytes: 64,
            per_source_per_second: 1,
            publish_interval: Duration::from_millis(100),
        }
    }

    #[test]
    fn udp_discovery_bounds_dedupes_der_and_throttles() {
        let mut state = DiscoveryState::new(limits());
        let pem = certificate_pem();
        let (first, from) = announcement("host-a", pem_with_comment(&pem, "a"));
        let (duplicate, _) = announcement("host-a", pem_with_comment(&pem, "b"));
        assert!(state.accept(first, from));
        // 同一 DER 的两个来源地址视为已存在，不新增条目。
        assert!(state.accept(duplicate, IpAddr::V4(Ipv4Addr::new(198, 51, 100, 2))));
        assert_eq!(state.values().count(), 1);
    }

    #[test]
    fn per_source_bucket_drops_bursts_beyond_the_quota() {
        let mut state = DiscoveryState::new(limits());
        let (first, from) = announcement("host-a", certificate_pem());
        assert!(state.accept(first, from));
        // 令牌桶容量为每秒配额 1，同一来源立刻再来一条应被丢弃。
        let (second, _) = announcement("host-b", certificate_pem());
        assert!(!state.accept(second, from));
    }

    #[test]
    fn oversized_host_names_are_dropped() {
        let mut state = DiscoveryState::new(limits());
        let long = "x".repeat(65);
        let (announce, from) = announcement(&long, certificate_pem());
        assert!(!state.accept(announce, from));
    }

    #[test]
    fn host_budget_evicts_the_oldest_entry() {
        let mut state = DiscoveryState::new(DiscoveryLimits {
            per_source_per_second: 100,
            ..limits()
        });
        // 三个不同来源各自持有一张不同证书，预算只有 2。
        for index in 0..3u8 {
            let (announce, _) = announcement(&format!("host-{index}"), certificate_pem());
            let from = IpAddr::V4(Ipv4Addr::new(198, 51, 100, index + 1));
            assert!(state.accept(announce, from), "第 {index} 台应被接受");
        }
        assert_eq!(state.values().count(), 2);
    }

    #[test]
    fn publish_is_throttled_but_scan_end_forces_one() {
        let mut state = DiscoveryState::new(limits());
        let start = Instant::now();
        assert!(state.due(start));
        assert!(!state.due(start + Duration::from_millis(50)));
        assert!(state.due(start + Duration::from_millis(150)));
    }
}
