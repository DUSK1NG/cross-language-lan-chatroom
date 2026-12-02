//! `/metrics` 安全阀：按计划 §3.2.4，磁盘余量或就绪状态越线时自动停止。
//!
//! 只允许环回健康地址，原因与压测目标一致：这个模块会持续向目标发请求，
//! 一旦指错就等于对生产做轮询。地址在构造时校验，之后每次探测再校验一次。

use std::{
    collections::HashMap,
    net::SocketAddr,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, ensure};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

use crate::target::guard_target;

/// 健康探测超时。取 1 秒：比看门狗间隔长，避免把慢响应当成越线。
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(1);

/// 单次探测读到的健康指标。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HealthReading {
    /// `lanchat_disk_free_bytes`，缺失为 `None`。
    pub disk_free_bytes: Option<u64>,
    /// `lanchat_ready`，缺失为 `None`。
    pub ready: Option<bool>,
}

/// 判停阈值。两个都是可选：不配置就不检查，避免默认值意外停掉健康运行。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HealthLimits {
    pub min_free_bytes: Option<u64>,
    pub require_ready: bool,
}

impl HealthLimits {
    pub fn is_empty(&self) -> bool {
        self.min_free_bytes.is_none() && !self.require_ready
    }

    /// 返回越线原因；健康则 `None`。缺指标不算越线（无法判断时不误杀），
    /// 但会在报表里由调用方标注「未采集」。
    pub fn breach(&self, reading: &HealthReading) -> Option<String> {
        if let (Some(min), Some(free)) = (self.min_free_bytes, reading.disk_free_bytes)
            && free < min
        {
            return Some(format!("磁盘余量 {free} 字节低于下限 {min}"));
        }
        if self.require_ready && reading.ready == Some(false) {
            return Some("服务端 /readyz 报告未就绪".into());
        }
        None
    }
}

/// 健康端点客户端。
#[derive(Clone, Debug)]
pub struct HealthMonitor {
    address: SocketAddr,
    path: String,
    limits: HealthLimits,
}

impl HealthMonitor {
    pub fn new(address: SocketAddr, path: &str, limits: HealthLimits) -> Result<Self> {
        guard_target(address)?;
        ensure!(
            path.starts_with('/') && !path.contains(char::is_whitespace),
            "健康端点路径必须是以 / 开头的相对路径"
        );
        Ok(Self {
            address,
            path: path.into(),
            limits,
        })
    }

    pub fn limits(&self) -> HealthLimits {
        self.limits
    }

    pub async fn probe(&self) -> Result<HealthReading> {
        guard_target(self.address)?;
        let body = timeout(PROBE_TIMEOUT, get(self.address, &self.path))
            .await
            .map_err(|_| anyhow!("健康探测超时"))??;
        parse_metrics(&body)
    }
}

/// 最小 HTTP/1.1 GET。服务端健康端点只回纯文本，不值得为它引入 HTTP 客户端。
async fn get(address: SocketAddr, path: &str) -> Result<String> {
    let mut stream = TcpStream::connect(address)
        .await
        .with_context(|| format!("无法连接健康端点 {address}"))?;
    stream.set_nodelay(true)?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await?;
    let text = String::from_utf8(response).context("健康端点返回的不是 UTF-8")?;
    let (head, body) = text
        .split_once("\r\n\r\n")
        .context("健康端点响应缺少头部结束标记")?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .context("健康端点响应缺少状态行")?;
    ensure!(status == "200", "健康端点返回 {status}");
    Ok(body.to_owned())
}

/// 解析 Prometheus 文本格式，只取本工具关心的两个指标。
pub fn parse_metrics(body: &str) -> Result<HealthReading> {
    let mut values: HashMap<&str, f64> = HashMap::new();
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(name), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        if let Ok(value) = value.parse::<f64>() {
            values.insert(name, value);
        }
    }
    ensure!(
        !values.is_empty(),
        "健康端点没有返回可解析的指标，确认 --metrics-path 指向 /metrics"
    );
    Ok(HealthReading {
        disk_free_bytes: values
            .get("lanchat_disk_free_bytes")
            .filter(|value| **value >= 0.0)
            .map(|value| *value as u64),
        ready: values.get("lanchat_ready").map(|value| *value != 0.0),
    })
}

/// 探测节流：按固定间隔真正发请求，但允许看门狗每 tick 调用。
#[derive(Debug)]
pub struct ProbeGate {
    interval: Duration,
    next: Instant,
}

impl ProbeGate {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            next: Instant::now(),
        }
    }

    pub fn due(&mut self, now: Instant) -> bool {
        if now >= self.next {
            self.next = now + self.interval;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_two_metrics_and_ignores_comments() {
        let body = "# HELP lanchat_ready 1 when ready\n\
                    lanchat_ready 1\n\
                    lanchat_disk_free_bytes 1048576\n\
                    lanchat_active_sessions 42\n";
        let reading = parse_metrics(body).unwrap();
        assert_eq!(reading.ready, Some(true));
        assert_eq!(reading.disk_free_bytes, Some(1_048_576));
    }

    #[test]
    fn missing_metric_is_none_not_zero() {
        let reading = parse_metrics("lanchat_ready 0\n").unwrap();
        assert_eq!(reading.ready, Some(false));
        assert_eq!(reading.disk_free_bytes, None, "缺失不能被当成 0 字节");
    }

    #[test]
    fn empty_or_unparseable_body_is_an_error() {
        assert!(parse_metrics("").is_err());
        assert!(parse_metrics("# only comments\n").is_err());
    }

    #[test]
    fn breach_only_when_a_configured_limit_is_crossed() {
        let healthy = HealthReading {
            disk_free_bytes: Some(10_000),
            ready: Some(true),
        };
        let low = HealthReading {
            disk_free_bytes: Some(10),
            ready: Some(false),
        };
        assert_eq!(HealthLimits::default().breach(&low), None);
        assert!(
            HealthLimits {
                min_free_bytes: Some(1_000),
                require_ready: false,
            }
            .breach(&low)
            .is_some()
        );
        assert!(
            HealthLimits {
                min_free_bytes: None,
                require_ready: true,
            }
            .breach(&low)
            .is_some()
        );
        assert_eq!(
            HealthLimits {
                min_free_bytes: Some(1_000),
                require_ready: true,
            }
            .breach(&healthy),
            None
        );
        // 缺指标时无法判断，不误杀。
        let unknown = HealthReading {
            disk_free_bytes: None,
            ready: None,
        };
        assert_eq!(
            HealthLimits {
                min_free_bytes: Some(1_000),
                require_ready: true,
            }
            .breach(&unknown),
            None
        );
    }

    #[test]
    fn refuses_non_loopback_health_address() {
        let error = HealthMonitor::new(
            "203.0.113.7:80".parse().unwrap(),
            "/metrics",
            HealthLimits::default(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("只允许环回"));
    }

    #[test]
    fn refuses_absolute_or_whitespace_metric_path() {
        for path in ["metrics", "/met rics", "http://x/metrics"] {
            assert!(
                HealthMonitor::new(
                    "127.0.0.1:9000".parse().unwrap(),
                    path,
                    HealthLimits::default()
                )
                .is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn probe_gate_throttles_to_its_interval() {
        let mut gate = ProbeGate::new(Duration::from_secs(1));
        let start = Instant::now();
        assert!(gate.due(start));
        assert!(!gate.due(start + Duration::from_millis(100)));
        assert!(gate.due(start + Duration::from_millis(1_001)));
    }
}
