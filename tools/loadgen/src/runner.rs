//! 运行编排：并发起各会话，并用**进程内**看门狗做自动停止。
//!
//! 计划 §3.2.4 要求「错误率、延迟、磁盘余量任一越线 → 自动停止」。错误率与延迟
//! 直接来自本进程采集的样本；磁盘余量与就绪状态（可选）来自环回 `/metrics`，
//! 由 [`supervise_with_health`] 按 [`HEALTH_TICK`] 节流探测。任何一项越线都置位
//! [`StopFlag`]，所有会话在下一轮检查时退出。

use std::time::{Duration, Instant};

use anyhow::Result;
use tokio_rustls::TlsConnector;

use crate::health::{HealthMonitor, ProbeGate};
use crate::session::{SessionPlan, run_session};
use crate::stats::{Clock, Stats, StopFlag, Thresholds};

/// 判定越线的采样间隔。取 250 ms：足够早地止血，又不会把判定本身变成负载。
pub const WATCHDOG_TICK: Duration = Duration::from_millis(250);

/// 健康端点探测间隔。比看门狗慢一档：`/metrics` 是真实 HTTP 请求，不该每 250 ms 打一次。
pub const HEALTH_TICK: Duration = Duration::from_secs(1);

/// 等待会话全部结束看门狗是否已经置位；返回停止原因（若有）。
pub async fn supervise(
    stats: &Stats,
    thresholds: Thresholds,
    stop: &StopFlag,
    clock: &Clock,
) -> Option<String> {
    supervise_with_health(stats, thresholds, None, stop, clock).await
}

/// 同 [`supervise`]，额外按间隔探测健康端点。
pub async fn supervise_with_health(
    stats: &Stats,
    thresholds: Thresholds,
    health: Option<&HealthMonitor>,
    stop: &StopFlag,
    clock: &Clock,
) -> Option<String> {
    let mut gate = ProbeGate::new(HEALTH_TICK);
    loop {
        let left = clock.deadline().saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        tokio::time::sleep(WATCHDOG_TICK.min(left)).await;
        if stop.is_set() {
            return None;
        }
        if let Some(reason) = thresholds.breach(&stats.snapshot(clock.elapsed())) {
            stop.set();
            return Some(reason);
        }
        if let Some(health) = health
            && gate.due(Instant::now())
        {
            match health.probe().await {
                // 探测本身失败不停机：服务端可能只是短暂忙。真正的越线由读到的值判定。
                Ok(reading) => {
                    if let Some(reason) = health.limits().breach(&reading) {
                        stop.set();
                        return Some(reason);
                    }
                }
                Err(error) => stats.record_failure(&format!("health: {error}")),
            }
        }
    }
}

/// 跑一整轮压测：起 `plans.len()` 个会话，等它们全部结束，返回停止原因。
pub async fn run(
    plans: Vec<SessionPlan>,
    connector: TlsConnector,
    stats: Stats,
    thresholds: Thresholds,
    clock: Clock,
    stop: StopFlag,
) -> Result<Option<String>> {
    run_with_health(plans, connector, stats, thresholds, None, clock, stop).await
}

/// 同 [`run`]，但启用健康端点安全阀。
pub async fn run_with_health(
    plans: Vec<SessionPlan>,
    connector: TlsConnector,
    stats: Stats,
    thresholds: Thresholds,
    health: Option<HealthMonitor>,
    clock: Clock,
    stop: StopFlag,
) -> Result<Option<String>> {
    let mut sessions = Vec::with_capacity(plans.len());
    for plan in plans {
        sessions.push(tokio::spawn({
            let connector = connector.clone();
            let stats = stats.clone();
            let stop = stop.clone();
            async move { run_session(&plan, &connector, &stats, &stop).await }
        }));
    }
    let reason = supervise_with_health(&stats, thresholds, health.as_ref(), &stop, &clock).await;
    for session in sessions {
        // 会话自身的 Err 已在 run_session 内计入指标；这里只等它收尾。
        match session.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => stats.record_failure(&format!("session: {error}")),
            Err(error) => stats.record_failure(&format!("join: {error}")),
        }
    }
    Ok(reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::{Snapshot, Stats};

    #[tokio::test]
    async fn watchdog_trips_and_sets_the_stop_flag() {
        let stats = Stats::new();
        let thresholds = Thresholds {
            max_error_rate: Some(0.1),
            max_p99_ms: None,
        };
        let stop = StopFlag::default();
        let clock = Clock::new(Duration::from_secs(30));
        for _ in 0..10 {
            stats.record_failure("boom");
        }
        let reason = supervise(&stats, thresholds, &stop, &clock).await;
        assert!(reason.is_some(), "watchdog 应当触发停止");
        assert!(stop.is_set(), "停止开关应当被置位");
    }

    #[tokio::test]
    async fn watchdog_stays_quiet_when_healthy() {
        let stats = Stats::new();
        for _ in 0..10 {
            stats.record_success(Duration::from_millis(5));
        }
        let stop = StopFlag::default();
        let clock = Clock::new(Duration::from_millis(600));
        let reason = supervise(
            &stats,
            Thresholds {
                max_error_rate: Some(0.5),
                max_p99_ms: Some(300.0),
            },
            &stop,
            &clock,
        )
        .await;
        assert!(reason.is_none());
        assert!(!stop.is_set());
    }

    #[test]
    fn breach_reads_the_same_snapshot_the_report_prints() {
        let stats = Stats::new();
        stats.record_failure("x");
        let snapshot: Snapshot = stats.snapshot(Duration::from_secs(1));
        assert!(snapshot.failed == 1);
        assert!(
            Thresholds {
                max_error_rate: Some(0.0),
                ..Default::default()
            }
            .breach(&snapshot)
            .is_some()
        );
    }
}
