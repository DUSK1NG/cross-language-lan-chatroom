//! `lan-chat-loadgen`：只允许环回目标的 LAN Chat 压测客户端。
//!
//! 复用 [`lan_chat_protocol`] 的 4 字节大端长度前缀 + JSON 编解码与 TLS 客户端栈，
//! 因此抓到的延迟就是真实线上帧往返的延迟，而不是另一套协议实现的延迟。
//!
//! 安全边界是**代码级**的，而不是文档约定：任何目标在解析后只要有一个地址不是环回
//! （`127.0.0.0/8`、`::1`），[`guard_target`] 就直接拒绝，CLI 另有必须显式声明的
//! `--confirm-test-only`。本工具没有关闭这个限制的开关。

mod health;
mod prep;
mod report;
mod runner;
mod session;
mod stats;
mod target;
mod tls;

pub use health::{HealthLimits, HealthMonitor, HealthReading, ProbeGate, parse_metrics};
pub use prep::prepare_group;
pub use report::{HealthReport, Report, RunConfig, Scenario, build_report};
pub use runner::{WATCHDOG_TICK, run, run_with_health, supervise, supervise_with_health};
pub use session::{Credentials, PNG_1X1_BASE64, PNG_1X1_BYTES, SessionPlan, Workload, run_session};
pub use stats::{Clock, Snapshot, Stats, StopFlag, Thresholds, percentile_ms};
pub use target::{guard_target, is_loopback, resolve_loopback};
pub use tls::{client_config, load_client_config, server_name};
