//! JSON 汇总的组装。字段名是对外契约：下游脚本按名字读，不要随手改。
//!
//! `implemented` 与 `unimplemented` 两张表是刻意的：计划 §3.2.1 列了六个场景，
//! 本版本已全部实现；`unimplemented` 保留为空表，将来新增场景若未实现必须显式登记，
//! 不能被沉默地当成「已覆盖」。

use std::time::Duration;

use serde::Serialize;

use crate::stats::{Snapshot, Thresholds};

/// 已实现的场景。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scenario {
    /// 只做 TCP + TLS 建连后立即断开。
    Connect,
    /// 建连 + 登录 + 断开重连（单独测 bcrypt 槽位）。
    Login,
    /// 建连 + 登录 + 心跳长连接保活。
    Heartbeat,
    /// 私信收发。
    Dm,
    /// 离线消息堆积后集中上线分页拉取。
    OfflineBacklog,
    /// 群消息扇出。
    GroupFanout,
    /// 图片上传/下载。
    Image,
}

impl Scenario {
    /// 全部场景，顺序即报表里的 `implemented` 顺序。
    pub const ALL: [Scenario; 7] = [
        Scenario::Connect,
        Scenario::Login,
        Scenario::Heartbeat,
        Scenario::Dm,
        Scenario::OfflineBacklog,
        Scenario::GroupFanout,
        Scenario::Image,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Scenario::Connect => "connect",
            Scenario::Login => "login",
            Scenario::Heartbeat => "heartbeat",
            Scenario::Dm => "dm",
            Scenario::OfflineBacklog => "offline_backlog",
            Scenario::GroupFanout => "group_fanout",
            Scenario::Image => "image",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|scenario| scenario.as_str() == value)
    }

    /// 本场景是否必须提供账号凭据。
    pub fn needs_credentials(self) -> bool {
        self != Scenario::Connect
    }
}

/// 计划里列出、本版本**未实现**的场景。已全部实现，保留空表以便将来登记。
pub const UNIMPLEMENTED_SCENARIOS: &[(&str, &str)] = &[];

/// 安全信息。写进报表，便于事后核对这次压测确实只打了环回。
#[derive(Clone, Debug, Serialize)]
pub struct Safety {
    pub loopback_only: bool,
    pub confirmed_test_only: bool,
    pub target: String,
    pub note: &'static str,
}

/// 一次运行的完整输出。
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub scenario: Scenario,
    pub connections: usize,
    pub planned_duration_ms: u64,
    pub safety: Safety,
    pub thresholds: ThresholdsReport,
    /// 健康端点安全阀配置。`probe_metrics` 为假表示本次没有启用。
    pub health: HealthReport,
    /// 自动停止的原因；未触发为 `null`。
    pub stopped_reason: Option<String>,
    pub result: Snapshot,
    pub implemented: Vec<&'static str>,
    pub unimplemented: Vec<UnimplementedScenario>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ThresholdsReport {
    pub max_error_rate: Option<f64>,
    pub max_p99_ms: Option<f64>,
}

impl From<Thresholds> for ThresholdsReport {
    fn from(value: Thresholds) -> Self {
        Self {
            max_error_rate: value.max_error_rate,
            max_p99_ms: value.max_p99_ms,
        }
    }
}

/// 健康端点安全阀的配置快照。写进报表是为了事后能核对「当时到底有没有开」。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct HealthReport {
    pub probe_metrics: bool,
    pub min_free_bytes: Option<u64>,
    pub require_ready: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct UnimplementedScenario {
    pub id: &'static str,
    pub reason: &'static str,
}

/// 组装报表的输入。
#[derive(Clone, Debug)]
pub struct RunConfig {
    pub scenario: Scenario,
    pub connections: usize,
    pub duration: Duration,
    pub thresholds: Thresholds,
    pub health: HealthReport,
    pub target: String,
    pub confirmed_test_only: bool,
}

/// 组装报表。纯函数，方便单测直接构造而不起服务。
pub fn build_report(
    config: &RunConfig,
    snapshot: Snapshot,
    stopped_reason: Option<String>,
) -> Report {
    Report {
        scenario: config.scenario,
        connections: config.connections,
        planned_duration_ms: config.duration.as_millis() as u64,
        safety: Safety {
            loopback_only: true,
            confirmed_test_only: config.confirmed_test_only,
            target: config.target.clone(),
            note: "loadgen 在代码层拒绝非环回目标，没有关闭开关",
        },
        thresholds: config.thresholds.into(),
        health: config.health,
        stopped_reason,
        result: snapshot,
        implemented: Scenario::ALL.into_iter().map(Scenario::as_str).collect(),
        unimplemented: UNIMPLEMENTED_SCENARIOS
            .iter()
            .map(|(id, reason)| UnimplementedScenario { id, reason })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::Stats;

    fn config(scenario: Scenario) -> RunConfig {
        RunConfig {
            scenario,
            connections: 4,
            duration: Duration::from_secs(2),
            thresholds: Thresholds {
                max_error_rate: Some(0.1),
                max_p99_ms: Some(300.0),
            },
            health: HealthReport {
                probe_metrics: true,
                min_free_bytes: Some(1 << 30),
                require_ready: true,
            },
            target: "127.0.0.1:9000".into(),
            confirmed_test_only: true,
        }
    }

    #[test]
    fn scenario_names_round_trip() {
        for scenario in Scenario::ALL {
            assert_eq!(Scenario::parse(scenario.as_str()), Some(scenario));
        }
        assert_eq!(Scenario::parse("dm"), Some(Scenario::Dm));
        assert_eq!(Scenario::parse("nope"), None);
        assert!(!Scenario::Connect.needs_credentials());
        for scenario in Scenario::ALL {
            assert_eq!(scenario.needs_credentials(), scenario != Scenario::Connect);
        }
    }

    #[test]
    fn report_lists_every_scenario_as_implemented() {
        let stats = Stats::new();
        stats.record_success(Duration::from_millis(5));
        let report = build_report(
            &config(Scenario::Login),
            stats.snapshot(Duration::from_secs(2)),
            None,
        );
        let ids: Vec<&str> = report.unimplemented.iter().map(|entry| entry.id).collect();
        assert!(ids.is_empty(), "六个场景都已实现，未实现表必须为空");
        assert_eq!(
            report.implemented,
            [
                "connect",
                "login",
                "heartbeat",
                "dm",
                "offline_backlog",
                "group_fanout",
                "image",
            ]
        );
        assert!(report.safety.loopback_only);
        assert!(report.safety.confirmed_test_only);
    }

    #[test]
    fn report_serialises_to_expected_json_shape() {
        let stats = Stats::new();
        stats.record_success(Duration::from_millis(12));
        let report = build_report(
            &config(Scenario::Heartbeat),
            stats.snapshot(Duration::from_secs(2)),
            Some("错误率超限".into()),
        );
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["scenario"], "heartbeat");
        assert_eq!(value["safety"]["loopback_only"], true);
        assert_eq!(value["stopped_reason"], "错误率超限");
        assert_eq!(value["result"]["succeeded"], 1);
        assert!(value["result"]["p99_ms"].is_number());
        assert_eq!(value["thresholds"]["max_error_rate"], 0.1);
        assert_eq!(value["health"]["probe_metrics"], true);
        assert_eq!(value["health"]["min_free_bytes"], 1u64 << 30);
        assert_eq!(value["unimplemented"].as_array().unwrap().len(), 0);
        assert_eq!(value["implemented"].as_array().unwrap().len(), 7);
    }

    #[test]
    fn stopped_reason_is_null_when_not_triggered() {
        let report = build_report(
            &config(Scenario::Connect),
            Stats::new().snapshot(Duration::from_secs(1)),
            None,
        );
        let value = serde_json::to_value(&report).unwrap();
        assert!(value["stopped_reason"].is_null());
    }
}
