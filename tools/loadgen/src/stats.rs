//! 延迟样本、错误计数与自动停止阈值。
//!
//! 采集在进程内完成，越线判定也在进程内完成（[`Thresholds::breach`] 由
//! [`crate::session::run_session`] 的看门狗每个 tick 检查一次），因此「自动停止」
//! 不依赖任何外部脚本或轮询 `/metrics`。

use std::{
    collections::BTreeMap,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde::Serialize;

/// 最多保留的延迟样本数。超出后只计数、不再存样本，避免压测把生成器自己 OOM。
pub const MAX_SAMPLES: usize = 200_000;

/// 错误信息写入采集前的截断长度，避免把整帧内容塞进报表。
const MAX_ERROR_CHARS: usize = 200;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct Observations {
    latencies: Vec<f64>,
    dropped: u64,
    errors: BTreeMap<String, u64>,
    open: u64,
    peak_open: u64,
}

/// 可跨任务共享的采集器。内部用 `Arc`，克隆是廉价的句柄复制。
#[derive(Clone, Default)]
pub struct Stats {
    inner: std::sync::Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    attempted: AtomicU64,
    succeeded: AtomicU64,
    failed: AtomicU64,
    throttled: AtomicU64,
    observations: Mutex<Observations>,
}

impl Stats {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_success(&self, latency: Duration) {
        self.inner.attempted.fetch_add(1, Ordering::Relaxed);
        self.inner.succeeded.fetch_add(1, Ordering::Relaxed);
        let mut observations = lock(&self.inner.observations);
        if observations.latencies.len() < MAX_SAMPLES {
            observations.latencies.push(latency.as_secs_f64() * 1000.0);
        } else {
            observations.dropped += 1;
        }
    }

    pub fn record_failure(&self, error: &str) {
        self.inner.attempted.fetch_add(1, Ordering::Relaxed);
        self.inner.failed.fetch_add(1, Ordering::Relaxed);
        let mut observations = lock(&self.inner.observations);
        let key: String = error.chars().take(MAX_ERROR_CHARS).collect();
        *observations.errors.entry(key).or_insert(0) += 1;
    }

    /// 记录一次被服务端限流（命令被拒绝、随后重发成功）。不计入失败：限流是服务端
    /// 的预期保护，不是压测的错，但次数要露出来，否则「吞吐上不去」看起来像客户端慢。
    pub fn record_throttled(&self) {
        self.inner.throttled.fetch_add(1, Ordering::Relaxed);
    }

    /// 记录一条已经成功但不想计入吞吐的连接（例如场景切换时的空转）。
    pub fn record_attempt_only(&self) {
        self.inner.attempted.fetch_add(1, Ordering::Relaxed);
    }

    pub fn connection_opened(&self) {
        let mut observations = lock(&self.inner.observations);
        observations.open += 1;
        observations.peak_open = observations.peak_open.max(observations.open);
    }

    pub fn connection_closed(&self) {
        let mut observations = lock(&self.inner.observations);
        observations.open = observations.open.saturating_sub(1);
    }

    pub fn open_connections(&self) -> u64 {
        lock(&self.inner.observations).open
    }

    pub fn snapshot(&self, elapsed: Duration) -> Snapshot {
        let observations = lock(&self.inner.observations);
        let mut latencies = observations.latencies.clone();
        latencies.sort_by(|left, right| left.total_cmp(right));
        let attempted = self.inner.attempted.load(Ordering::Relaxed);
        let failed = self.inner.failed.load(Ordering::Relaxed);
        let succeeded = self.inner.succeeded.load(Ordering::Relaxed);
        let seconds = elapsed.as_secs_f64().max(f64::EPSILON);
        Snapshot {
            attempted,
            succeeded,
            failed,
            error_rate: if attempted == 0 {
                0.0
            } else {
                failed as f64 / attempted as f64
            },
            throughput_per_sec: succeeded as f64 / seconds,
            p50_ms: percentile_ms(&latencies, 50.0),
            p95_ms: percentile_ms(&latencies, 95.0),
            p99_ms: percentile_ms(&latencies, 99.0),
            max_ms: latencies.last().copied().unwrap_or(0.0),
            samples: latencies.len() as u64,
            samples_dropped: observations.dropped,
            throttled: self.inner.throttled.load(Ordering::Relaxed),
            errors: observations
                .errors
                .iter()
                .map(|(key, count)| (key.clone(), *count))
                .collect(),
            peak_connections: observations.peak_open,
            connections_open: observations.open,
            duration_ms: elapsed.as_millis() as u64,
        }
    }
}

/// 最近秩（nearest-rank）分位数，`p` 取 0–100。空样本返回 0。
pub fn percentile_ms(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((p.clamp(0.0, 100.0) / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

/// JSON 汇总。字段名是报表契约的一部分，改动会破坏下游脚本。
#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub attempted: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub error_rate: f64,
    pub throughput_per_sec: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub samples: u64,
    pub samples_dropped: u64,
    /// 撞上服务端命令预算、退避重发过的次数。
    pub throttled: u64,
    pub errors: BTreeMap<String, u64>,
    pub peak_connections: u64,
    pub connections_open: u64,
    pub duration_ms: u64,
}

/// 自动停止阈值。`None` 表示该项不判。
#[derive(Clone, Copy, Debug, Default)]
pub struct Thresholds {
    pub max_error_rate: Option<f64>,
    pub max_p99_ms: Option<f64>,
}

impl Thresholds {
    /// 越线时返回一句人读的原因；用于日志和 `stopped_reason`。
    pub fn breach(&self, snapshot: &Snapshot) -> Option<String> {
        if let Some(limit) = self.max_error_rate
            && snapshot.error_rate > limit
        {
            return Some(format!(
                "错误率 {:.4} 超过上限 {limit}",
                snapshot.error_rate
            ));
        }
        if let Some(limit) = self.max_p99_ms
            && snapshot.attempted > 0
            && snapshot.p99_ms > limit
        {
            return Some(format!("P99 {:.1} ms 超过上限 {limit} ms", snapshot.p99_ms));
        }
        None
    }
}

/// 自动停止开关：任一任务或看门狗置位后其余任务在下一轮检查时退出。
#[derive(Clone, Default)]
pub struct StopFlag(std::sync::Arc<AtomicBool>);

impl StopFlag {
    pub fn set(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// 场景计时器，把「已过多久」和「是否到点」统一。
#[derive(Clone, Copy)]
pub struct Clock {
    started: Instant,
    deadline: Instant,
}

impl Clock {
    pub fn new(duration: Duration) -> Self {
        let started = Instant::now();
        Self {
            started,
            deadline: started + duration,
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_uses_nearest_rank() {
        let sorted = [1.0, 2.0, 3.0, 4.0, 100.0];
        assert_eq!(percentile_ms(&sorted, 50.0), 3.0);
        assert_eq!(percentile_ms(&sorted, 99.0), 100.0);
        assert_eq!(percentile_ms(&sorted, 100.0), 100.0);
        assert_eq!(percentile_ms(&sorted, 0.0), 1.0);
        assert_eq!(percentile_ms(&[], 99.0), 0.0);
    }

    #[test]
    fn snapshots_count_success_failure_and_errors() {
        let stats = Stats::new();
        stats.record_success(Duration::from_millis(10));
        stats.record_success(Duration::from_millis(30));
        stats.record_failure("login_error: 密码错误");
        stats.record_failure("login_error: 密码错误");
        let snapshot = stats.snapshot(Duration::from_secs(1));
        assert_eq!(snapshot.attempted, 4);
        assert_eq!(snapshot.succeeded, 2);
        assert_eq!(snapshot.failed, 2);
        assert!((snapshot.error_rate - 0.5).abs() < 1e-9);
        assert_eq!(snapshot.errors["login_error: 密码错误"], 2);
        assert_eq!(snapshot.p99_ms, 30.0);
        assert_eq!(snapshot.max_ms, 30.0);
        assert!((snapshot.throughput_per_sec - 2.0).abs() < 1e-9);
    }

    #[test]
    fn empty_snapshot_has_no_error_rate() {
        let snapshot = Stats::new().snapshot(Duration::from_secs(1));
        assert_eq!(snapshot.attempted, 0);
        assert_eq!(snapshot.error_rate, 0.0);
        assert_eq!(snapshot.p99_ms, 0.0);
    }

    #[test]
    fn sample_buffer_is_bounded() {
        let stats = Stats::new();
        for _ in 0..(MAX_SAMPLES + 5) {
            stats.record_success(Duration::from_millis(1));
        }
        let snapshot = stats.snapshot(Duration::from_secs(1));
        assert_eq!(snapshot.samples, MAX_SAMPLES as u64);
        assert_eq!(snapshot.samples_dropped, 5);
        assert_eq!(snapshot.succeeded, MAX_SAMPLES as u64 + 5);
    }

    #[test]
    fn connection_gauge_tracks_peak() {
        let stats = Stats::new();
        stats.connection_opened();
        stats.connection_opened();
        stats.connection_closed();
        let snapshot = stats.snapshot(Duration::from_secs(1));
        assert_eq!(snapshot.peak_connections, 2);
        assert_eq!(snapshot.connections_open, 1);
    }

    #[test]
    fn thresholds_breach_on_error_rate_and_latency() {
        let stats = Stats::new();
        stats.record_success(Duration::from_millis(500));
        stats.record_failure("boom");
        let snapshot = stats.snapshot(Duration::from_secs(1));

        let strict = Thresholds {
            max_error_rate: Some(0.1),
            max_p99_ms: Some(300.0),
        };
        let reason = strict.breach(&snapshot).expect("should breach");
        assert!(reason.contains("错误率"), "{reason}");

        let latency_only = Thresholds {
            max_error_rate: None,
            max_p99_ms: Some(300.0),
        };
        assert!(latency_only.breach(&snapshot).unwrap().contains("P99"));

        let lenient = Thresholds {
            max_error_rate: Some(0.9),
            max_p99_ms: Some(900.0),
        };
        assert!(lenient.breach(&snapshot).is_none());
    }

    #[test]
    fn thresholds_ignore_empty_runs() {
        let snapshot = Stats::new().snapshot(Duration::from_secs(1));
        let thresholds = Thresholds {
            max_error_rate: Some(0.0),
            max_p99_ms: Some(0.0),
        };
        assert!(thresholds.breach(&snapshot).is_none());
    }

    #[test]
    fn stop_flag_is_shared_between_clones() {
        let flag = StopFlag::default();
        let copy = flag.clone();
        assert!(!copy.is_set());
        flag.set();
        assert!(copy.is_set());
    }
}
