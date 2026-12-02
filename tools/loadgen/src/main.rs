//! CLI。只做参数解析与编排，协议与统计都在库层。

use std::{
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use lan_chat_loadgen::{
    Clock, Credentials, HealthLimits, HealthMonitor, RunConfig, Scenario, SessionPlan, Stats,
    StopFlag, Thresholds, Workload, build_report, client_config, load_client_config, prepare_group,
    resolve_loopback, run_with_health,
};

/// 压测账号统一前缀，用于事后按前缀清理（计划 §3.2.4）。
const ACCOUNT_PREFIX: &str = "loadtest";

#[derive(Parser, Debug)]
#[command(
    name = "lan-chat-loadgen",
    about = "LAN Chat 环回压测客户端（只允许 127.0.0.0/8 与 ::1）",
    long_about = "对本地测试实例压测连接、登录与心跳。任何非环回目标都会在连接前被拒绝；\
                  本工具不提供关闭该限制的选项，也不应指向生产。"
)]
struct Cli {
    /// 目标 `host:port`。必须解析为环回地址。
    #[arg(long, default_value = "127.0.0.1:9443")]
    target: String,

    /// 服务端证书 PEM，用于构造信任根。
    #[arg(long)]
    cert: PathBuf,

    /// 场景：connect | login | heartbeat | dm | offline_backlog | group_fanout | image。
    ///
    /// dm / image 至少 2 个连接（互为对端）；offline_backlog 至少 3 个（末位当接收者）；
    /// group_fanout 2–20 个（首位建群当房主）。消息类场景只能打 --mode online 的服务端。
    #[arg(long, default_value = "connect")]
    scenario: String,

    /// 并发连接数。
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u16).range(1..=4096))]
    connections: u16,

    /// 压测时长（秒）。
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..=86_400))]
    duration_secs: u64,

    /// 心跳间隔（毫秒），仅 heartbeat 场景使用。
    #[arg(long, default_value_t = 1_000, value_parser = clap::value_parser!(u64).range(50..=60_000))]
    heartbeat_ms: u64,

    /// offline_backlog 场景：每位发送者向离线接收者堆积多少条私信。
    #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u64).range(1..=200))]
    backlog_count: u64,

    /// 所有压测账号共用的密码（8–72 字节）。
    #[arg(long, default_value = "loadtest-password-1")]
    password: String,

    /// 压测前先用 `account_register` 建号（准备步骤），随后按场景登录。
    /// 受服务端来源限流约束（默认每 5 分钟 5 个）。
    #[arg(long)]
    register: bool,

    /// 错误率上限，越线即自动停止。`0` 表示设成 0（任何错误都停）。
    #[arg(long, default_value_t = 0.001)]
    max_error_rate: f64,

    /// P99 上限（毫秒），越线即自动停止。
    #[arg(long, default_value_t = 300.0)]
    max_p99_ms: f64,

    /// 健康端点 `host:port`（必须环回）。给出后按 1 秒探测 `/metrics` 做安全阀。
    #[arg(long)]
    metrics_addr: Option<String>,

    /// 健康端点路径。默认直接指向 `/metrics`，那里才有磁盘余量与就绪指标。
    #[arg(long, default_value = "/metrics")]
    metrics_path: String,

    /// 磁盘余量下限（字节）。低于此值自动停止；不给则不检查。
    #[arg(long)]
    min_free_bytes: Option<u64>,

    /// 要求 `lanchat_ready` 为 1，否则自动停止。
    #[arg(long)]
    require_ready: bool,

    /// 把 JSON 报表写到文件；不写则只打印到 stdout。
    #[arg(long)]
    output: Option<PathBuf>,

    /// 必填确认：本次目标只用于测试环境。
    #[arg(long)]
    confirm_test_only: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    match execute().await {
        Ok(exceeded) => {
            if exceeded {
                ExitCode::from(2)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(error) => {
            eprintln!("lan-chat-loadgen: {error:#}");
            ExitCode::from(1)
        }
    }
}

/// 返回 `true` 表示提出停止的是本次运行自身的阈值（退出码 2），而不是接线错误。
async fn execute() -> Result<bool> {
    let cli = Cli::parse();
    ensure!(
        cli.confirm_test_only,
        "拒绝运行：请显式加 --confirm-test-only，确认目标只用于测试环境。\
         loadgen 只允许环回地址，不对生产发起负载"
    );
    let scenario = Scenario::parse(&cli.scenario).with_context(|| {
        format!(
            "未知场景 {}；可用：connect、login、heartbeat、dm、offline_backlog、group_fanout、image",
            cli.scenario
        )
    })?;
    let address = resolve_loopback(&cli.target).await?;
    let connector = client_config(load_client_config(&cli.cert)?);
    let thresholds = Thresholds {
        max_error_rate: Some(cli.max_error_rate),
        max_p99_ms: Some(cli.max_p99_ms),
    };
    let duration = Duration::from_secs(cli.duration_secs);
    let health_limits = HealthLimits {
        min_free_bytes: cli.min_free_bytes,
        require_ready: cli.require_ready,
    };
    ensure!(
        cli.metrics_addr.is_some() || health_limits.is_empty(),
        "给了 --min-free-bytes / --require-ready 却没有 --metrics-addr：安全阀无法生效"
    );
    let health = match &cli.metrics_addr {
        Some(addr) => {
            let address = resolve_loopback(addr).await?;
            Some(HealthMonitor::new(
                address,
                &cli.metrics_path,
                health_limits,
            )?)
        }
        None => None,
    };
    let accounts = cli.connections as usize;
    match scenario {
        Scenario::Dm | Scenario::Image if accounts < 2 => {
            bail!(
                "{} 场景至少需要 --connections 2：私信不能发给自己",
                scenario.as_str()
            )
        }
        Scenario::OfflineBacklog if accounts < 2 => {
            bail!("offline_backlog 至少需要 --connections 2：一位发送者 + 一位接收者")
        }
        Scenario::GroupFanout if !(2..=20).contains(&accounts) => {
            bail!("group_fanout 需要 2–20 个连接（在线群上限 20 人）")
        }
        _ => {}
    }
    let make_credentials = |index: usize| Credentials {
        username: account_name(index),
        user_code: account_code(index),
        password: cli.password.clone(),
    };

    // 建号属于准备阶段，单独计数，不污染压测结果。
    if cli.register {
        let prep_stats = Stats::new();
        register_accounts(&cli, address, &connector, &prep_stats, accounts).await?;
    }

    // 群扇出需要先有好友关系才能建群；这一步同样不计入延迟。
    let group = match scenario {
        Scenario::GroupFanout => {
            let owner = make_credentials(0);
            let members: Vec<Credentials> = (1..accounts).map(make_credentials).collect();
            let name = format!("loadtest-group-{}", std::process::id());
            Some(
                prepare_group(
                    address,
                    "localhost",
                    Duration::from_secs(5),
                    Duration::from_secs(10),
                    &connector,
                    &owner,
                    &members,
                    &name,
                )
                .await?,
            )
        }
        _ => None,
    };

    let workload_for = |index: usize| -> Workload {
        match scenario {
            Scenario::Connect => Workload::Connect,
            Scenario::Login => Workload::Login,
            Scenario::Heartbeat => Workload::Heartbeat {
                interval: Duration::from_millis(cli.heartbeat_ms),
            },
            Scenario::Dm => Workload::Dm {
                peer: account_code((index + 1) % accounts),
            },
            Scenario::Image => Workload::Image {
                peer: account_code((index + 1) % accounts),
            },
            Scenario::GroupFanout => Workload::Group {
                group: group.clone().expect("群扇出场景已建好群"),
            },
            Scenario::OfflineBacklog => unreachable!("离线堆积分两阶段，不走单趟会话"),
        }
    };

    let make_plan = |index: usize, workload: Workload, tag: u64| SessionPlan {
        address,
        server_name: "localhost".into(),
        connect_timeout: Duration::from_secs(5),
        read_timeout: Duration::from_secs(10),
        credentials: if matches!(workload, Workload::Connect) {
            None
        } else {
            Some(make_credentials(index))
        },
        workload,
        tag,
        deadline: Instant::now() + duration,
    };

    let config = RunConfig {
        scenario,
        connections: accounts,
        duration,
        thresholds,
        health: lan_chat_loadgen::HealthReport {
            probe_metrics: health.is_some(),
            min_free_bytes: health_limits.min_free_bytes,
            require_ready: health_limits.require_ready,
        },
        target: address.to_string(),
        confirmed_test_only: cli.confirm_test_only,
    };

    let stats = Stats::new();
    let report_stats = stats.clone();
    let stop = StopFlag::default();
    let mut elapsed = Duration::ZERO;
    let stopped_reason = if scenario == Scenario::OfflineBacklog {
        // 阶段一：把私信堆给一位不在线的接收者。
        let receiver = account_code(accounts - 1);
        let clock = Clock::new(duration);
        let plans: Vec<SessionPlan> = (0..accounts - 1)
            .map(|index| {
                make_plan(
                    index,
                    Workload::Seed {
                        peer: receiver.clone(),
                        count: cli.backlog_count,
                    },
                    index as u64,
                )
            })
            .collect();
        let first = run_with_health(
            plans,
            connector.clone(),
            stats.clone(),
            thresholds,
            health.clone(),
            clock,
            stop.clone(),
        )
        .await?;
        elapsed += clock.elapsed();
        if first.is_some() {
            first
        } else {
            // 阶段二：接收者上线，按会话分页拉取全部堆积。
            let peers: Vec<String> = (0..accounts - 1).map(account_code).collect();
            let clock = Clock::new(duration);
            let plans = vec![make_plan(
                accounts - 1,
                Workload::BacklogFetch { peers },
                accounts as u64,
            )];
            let second = run_with_health(
                plans,
                connector,
                stats.clone(),
                thresholds,
                health,
                clock,
                stop,
            )
            .await?;
            elapsed += clock.elapsed();
            second
        }
    } else {
        let clock = Clock::new(duration);
        let plans: Vec<SessionPlan> = (0..accounts)
            .map(|index| make_plan(index, workload_for(index), index as u64))
            .collect();
        let reason = run_with_health(
            plans,
            connector,
            stats.clone(),
            thresholds,
            health,
            clock,
            stop,
        )
        .await?;
        elapsed += clock.elapsed();
        reason
    };

    let report = build_report(
        &config,
        report_stats.snapshot(elapsed),
        stopped_reason.clone(),
    );
    let json = serde_json::to_string_pretty(&report)?;
    println!("{json}");
    if let Some(path) = cli.output {
        std::fs::write(&path, format!("{json}\n"))
            .with_context(|| format!("无法写入 {}", path.display()))?;
    }
    if let Some(reason) = stopped_reason {
        eprintln!("自动停止：{reason}");
        return Ok(true);
    }
    Ok(false)
}

/// 按 `loadtest-<index>` / `loadtest<index>` 生成凭据。用户名 ≤32 字节、用户代码 3–16 位。
fn account_name(index: usize) -> String {
    format!("{ACCOUNT_PREFIX}-{index}")
}

fn account_code(index: usize) -> String {
    format!("{ACCOUNT_PREFIX}{index}")
}

/// 顺序注册账号。服务端对注册有来源限流，超过配额会失败——这里如实计入指标并继续，
/// 不重试、不绕过。
async fn register_accounts(
    cli: &Cli,
    address: std::net::SocketAddr,
    connector: &tokio_rustls::TlsConnector,
    stats: &Stats,
    count: usize,
) -> Result<()> {
    use lan_chat_protocol::{Message, read_message, write_message};
    use tokio::net::TcpStream;
    use tokio_rustls::client::TlsStream;

    ensure!(
        count <= 5,
        "一次性注册 {count} 个账号会触发服务端注册来源限流（默认每 5 分钟 5 个）。\
         请改用 --connections 5 先建号，或预建账号后不带 --register 登录"
    );
    for index in 0..count {
        let started = Instant::now();
        let result = async {
            let socket = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(address))
                .await
                .map_err(|_| anyhow::anyhow!("建连超时"))??;
            let name = lan_chat_loadgen::server_name("localhost")?;
            let mut stream: TlsStream<TcpStream> =
                tokio::time::timeout(Duration::from_secs(5), connector.connect(name, socket))
                    .await
                    .map_err(|_| anyhow::anyhow!("TLS 握手超时"))??;
            write_message(
                &mut stream,
                &Message {
                    kind: "account_register".into(),
                    username: account_name(index),
                    user_code: account_code(index),
                    account_password: cli.password.clone(),
                    ..Message::default()
                },
            )
            .await?;
            let reply = tokio::time::timeout(Duration::from_secs(10), read_message(&mut stream))
                .await
                .map_err(|_| anyhow::anyhow!("注册回复超时"))??;
            if reply.kind != "login_ok" {
                bail!("{}: {}", reply.kind, reply.content);
            }
            Ok::<(), anyhow::Error>(())
        }
        .await;
        match result {
            Ok(()) => stats.record_success(started.elapsed()),
            Err(error) => stats.record_failure(&format!("register: {error}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_identifiers_fit_server_limits() {
        for index in [0usize, 9, 99, 4095] {
            let name = account_name(index);
            assert!(name.len() <= 32, "{name}");
            assert!(name.starts_with(ACCOUNT_PREFIX));
            let code = account_code(index);
            assert!((3..=16).contains(&code.len()), "{code}");
            assert!(code.bytes().all(|byte| byte.is_ascii_alphanumeric()));
            assert!(code.starts_with(ACCOUNT_PREFIX));
        }
    }

    #[test]
    fn cli_defaults_are_safe() {
        let cli = Cli::try_parse_from(["loadgen", "--cert", "a.pem"]).unwrap();
        assert_eq!(cli.target, "127.0.0.1:9443");
        assert_eq!(cli.scenario, "connect");
        assert!(!cli.confirm_test_only);
        assert!(!cli.register);
        // 默认阈值必须能触发停止，而不是形同虚设。
        assert!(cli.max_error_rate > 0.0);
        assert!(cli.max_p99_ms > 0.0);
    }

    #[test]
    fn rejects_out_of_range_connections() {
        assert!(Cli::try_parse_from(["loadgen", "--cert", "a.pem", "--connections", "0"]).is_err());
        assert!(
            Cli::try_parse_from(["loadgen", "--cert", "a.pem", "--connections", "5000"]).is_err()
        );
    }

    #[test]
    fn unknown_scenario_is_a_clear_error() {
        assert!(Scenario::parse("nope").is_none());
        assert!(Scenario::parse("Connect").is_none());
    }
}
