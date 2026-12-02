//! 单个压测会话：TLS 建连、登录，以及计划 §3.2.1 列出的消息场景。
//!
//! 每一轮都重新校验目标地址，即便调用方已经校验过一次；连接层是最后一道闸门，
//! 不能依赖上游记得检查。
//!
//! 消息场景共用一套「发一条、等自己的回显」节奏：服务端会把私信与群消息也投递给
//! 发送者本人，所以回显本身就是一次完整的落库 + 扇出往返，适合作为延迟样本。
//! 读到的不相关帧（`friends_changed`、别人的消息）会被丢弃，不参与计时。

use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use lan_chat_protocol::{Message, read_message, write_message};
use tokio::{net::TcpStream, time::timeout};
use tokio_rustls::{TlsConnector, client::TlsStream};

use crate::stats::{Stats, StopFlag};
use crate::target::guard_target;

/// 服务端测试固件使用的 1×1 PNG。图片场景只验证上传与下载闭环，不验证画质。
pub const PNG_1X1_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jR1sAAAAASUVORK5CYII=";
/// 上面那张 PNG 解码后的字节数。服务端会按声明大小核对分块。
pub const PNG_1X1_BYTES: i64 = 68;

/// 服务端给每条连接的普通命令预算是「容量 16、每秒补 8 个令牌」
/// （server-rust/src/main.rs 的 `Budget::new(16.0, 8.0)`）。被限流时这条命令根本没有
/// 落库，等一个令牌周期后原样重发即可，重发不会产生重复消息。
const THROTTLE_PAUSE: Duration = Duration::from_millis(130);
/// 同一条消息最多重发多少次。正常运行一次都不会用满，这个上限只防死循环。
const MAX_THROTTLE_RETRIES: u32 = 240;

/// 登录凭据。
#[derive(Clone, Debug)]
pub struct Credentials {
    pub username: String,
    pub user_code: String,
    pub password: String,
}

/// 一个会话要做的事。
#[derive(Clone, Debug)]
pub enum Workload {
    /// 只做 TCP + TLS 建连。
    Connect,
    /// 建连 + 登录后立刻断开。
    Login,
    /// 登录后按间隔发 `ping` 保活。
    Heartbeat { interval: Duration },
    /// 登录后向 `peer` 发私信并等待自己的回显。
    Dm { peer: String },
    /// 登录后向 `group` 发群消息并等待自己的回显。
    Group { group: String },
    /// 登录后向 `peer` 上传并下载一张 1×1 PNG。
    Image { peer: String },
    /// 单趟：向 `peer` 连发 `count` 条私信（每条等回显），用于制造离线堆积。
    Seed { peer: String, count: u64 },
    /// 单趟：按会话分页拉取 `peers` 的历史消息，统计拉取延迟与总数。
    BacklogFetch { peers: Vec<String> },
}

impl Workload {
    /// 单趟任务只执行一次，不按「断开重连」循环。
    pub fn is_single_pass(&self) -> bool {
        matches!(self, Workload::Seed { .. } | Workload::BacklogFetch { .. })
    }

    /// 是否需要登录。只有纯建连场景不需要。
    pub fn needs_credentials(&self) -> bool {
        !matches!(self, Workload::Connect)
    }
}

/// 一个会话的参数。
#[derive(Clone, Debug)]
pub struct SessionPlan {
    pub address: SocketAddr,
    pub server_name: String,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    /// 登录凭据；`Connect` 场景为 `None`。
    pub credentials: Option<Credentials>,
    pub workload: Workload,
    /// 会话编号，用于生成互不重复的消息编号。
    pub tag: u64,
    /// 整个会话的截止时刻，到点后不再开新连接。
    pub deadline: Instant,
}

impl SessionPlan {
    pub fn needs_credentials(&self) -> bool {
        self.workload.needs_credentials()
    }
}

/// 跑一个会话直到截止或收到停止信号。协议层的单次错误计入指标后继续，
/// 只有无法继续的情形（例如目标非环回）才返回 `Err`。
pub async fn run_session(
    plan: &SessionPlan,
    connector: &TlsConnector,
    stats: &Stats,
    stop: &StopFlag,
) -> Result<()> {
    // 最后一道闸门：即使上游传进来的地址被改过，这里也会拒绝。
    guard_target(plan.address)?;
    // 消息编号必须跨重连单调递增：服务端按消息编号去重，一旦重复就只回投递回执，
    // 等待回显的一侧会一直等下去。
    let mut seq = 0u64;
    while !stop.is_set() && Instant::now() < plan.deadline {
        let mut connection = match open(plan, connector, stats).await {
            Ok(connection) => connection,
            Err(error) => {
                stats.record_failure(&format!("connect: {error}"));
                // 建连失败后短暂退避，避免把失败变成忙等。
                tokio::time::sleep(Duration::from_millis(50).min(remaining(plan))).await;
                continue;
            }
        };
        stats.connection_opened();
        let outcome = converse(plan, &mut connection, stats, stop, &mut seq).await;
        stats.connection_closed();
        drop(connection);
        if let Err(error) = outcome {
            // 压测时长用完会让正在等回包的那一轮读超时；这是正常收工，不是失败。
            if error.is::<DeadlineReached>() || Instant::now() >= plan.deadline {
                break;
            }
            // 会话级错误（连接被对端关闭等）只记一次，不当作建连失败。
            stats.record_failure(&format!("session: {error}"));
        }
        // 单趟任务（造堆积、拉历史）做完就结束，绝不重连重跑。
        if plan.workload.is_single_pass() {
            break;
        }
    }
    Ok(())
}

fn remaining(plan: &SessionPlan) -> Duration {
    plan.deadline.saturating_duration_since(Instant::now())
}

async fn open(
    plan: &SessionPlan,
    connector: &TlsConnector,
    stats: &Stats,
) -> Result<TlsStream<TcpStream>> {
    let started = Instant::now();
    let stream = open_raw(
        plan.address,
        &plan.server_name,
        plan.connect_timeout,
        connector,
    )
    .await?;
    stats.record_success(started.elapsed());
    Ok(stream)
}

/// 建 TCP + TLS，不记账。准备阶段（建好友、建群）复用它。
pub(crate) async fn open_raw(
    address: SocketAddr,
    server_name: &str,
    connect_timeout: Duration,
    connector: &TlsConnector,
) -> Result<TlsStream<TcpStream>> {
    let socket = timeout(connect_timeout, TcpStream::connect(address))
        .await
        .map_err(|_| anyhow!("TCP 建连超时"))??;
    socket.set_nodelay(true)?;
    let name = crate::tls::server_name(server_name)?;
    let stream = timeout(connect_timeout, connector.connect(name, socket))
        .await
        .map_err(|_| anyhow!("TLS 握手超时"))??;
    Ok(stream)
}

async fn converse(
    plan: &SessionPlan,
    stream: &mut TlsStream<TcpStream>,
    stats: &Stats,
    stop: &StopFlag,
    seq: &mut u64,
) -> Result<()> {
    let Some(credentials) = &plan.credentials else {
        // `Connect` 场景在建连成功之后就结束了。
        return Ok(());
    };
    let started = Instant::now();
    login_account(stream, plan.read_timeout, credentials).await?;
    stats.record_success(started.elapsed());

    match &plan.workload {
        Workload::Connect | Workload::Login => Ok(()),
        Workload::Heartbeat { interval } => {
            heartbeat_loop(plan, stream, *interval, stats, stop).await
        }
        Workload::Dm { peer } => dm_loop(plan, stream, peer, stats, stop, seq).await,
        Workload::Group { group } => group_loop(plan, stream, group, stats, stop, seq).await,
        Workload::Image { peer } => image_loop(plan, stream, peer, stats, stop, seq).await,
        Workload::Seed { peer, count } => seed_loop(plan, stream, peer, *count, stats).await,
        Workload::BacklogFetch { peers } => backlog_fetch(plan, stream, peers, stats).await,
    }
}

/// 发送登录帧并等待 `login_ok`。准备阶段也复用它。
pub(crate) async fn login_account(
    stream: &mut TlsStream<TcpStream>,
    read_timeout: Duration,
    credentials: &Credentials,
) -> Result<()> {
    let request = Message {
        kind: "account_login".into(),
        username: credentials.username.clone(),
        user_code: credentials.user_code.clone(),
        account_password: credentials.password.clone(),
        capabilities: vec![lan_chat_protocol::HEARTBEAT.into()],
        ..Message::default()
    };
    write_message(stream, &request).await?;
    let reply = timeout(read_timeout, read_message(stream))
        .await
        .map_err(|_| anyhow!("登录回复超时"))??;
    ensure!(
        reply.kind == "login_ok",
        "登录被拒绝（{}: {}）",
        reply.kind,
        reply.content.chars().take(80).collect::<String>()
    );
    Ok(())
}

async fn heartbeat_loop(
    plan: &SessionPlan,
    stream: &mut TlsStream<TcpStream>,
    interval: Duration,
    stats: &Stats,
    stop: &StopFlag,
) -> Result<()> {
    let mut next = Instant::now() + interval;
    loop {
        if stop.is_set() {
            return Ok(());
        }
        let now = Instant::now();
        if now >= plan.deadline {
            return Ok(());
        }
        if now < next {
            // 睡到下一次心跳，但绝不超过截止时刻。
            tokio::time::sleep((next - now).min(plan.deadline.saturating_duration_since(now)))
                .await;
            continue;
        }
        let started = Instant::now();
        write_message(
            stream,
            &Message {
                kind: "ping".into(),
                ..Message::default()
            },
        )
        .await?;
        let reply = wait_for(plan, stream, |message| message.kind == "pong").await?;
        ensure!(
            reply.kind == "pong",
            "心跳回复类型为 {}：{}",
            reply.kind,
            reply.content.chars().take(120).collect::<String>()
        );
        stats.record_success(started.elapsed());
        next += interval;
    }
}

async fn dm_loop(
    plan: &SessionPlan,
    stream: &mut TlsStream<TcpStream>,
    peer: &str,
    stats: &Stats,
    stop: &StopFlag,
    seq: &mut u64,
) -> Result<()> {
    loop {
        if stop.is_set() {
            return Ok(());
        }
        if Instant::now() >= plan.deadline {
            return Ok(());
        }
        let id = uuid_like(plan.tag, *seq);
        let request = Message {
            kind: "private_chat".into(),
            message_id: id.clone(),
            target_user_code: peer.into(),
            content: format!("loadtest dm {seq}", seq = *seq),
            ..Message::default()
        };
        let started = Instant::now();
        exchange(plan, stream, &request, stats, |message| {
            message.kind == "private_chat" && message.message_id == id
        })
        .await?;
        stats.record_success(started.elapsed());
        *seq += 1;
    }
}

async fn group_loop(
    plan: &SessionPlan,
    stream: &mut TlsStream<TcpStream>,
    group: &str,
    stats: &Stats,
    stop: &StopFlag,
    seq: &mut u64,
) -> Result<()> {
    loop {
        if stop.is_set() {
            return Ok(());
        }
        if Instant::now() >= plan.deadline {
            return Ok(());
        }
        // 群消息编号必须是规范 UUID，服务端会 parse 并回写成同一种形式。
        let id = uuid_like(plan.tag, *seq);
        let request = Message {
            kind: "group_send".into(),
            group_id: group.into(),
            message_id: id.clone(),
            content: format!("loadtest group {seq}", seq = *seq),
            ..Message::default()
        };
        let started = Instant::now();
        exchange(plan, stream, &request, stats, |message| {
            message.kind == "group_message" && message.message_id == id
        })
        .await?;
        stats.record_success(started.elapsed());
        *seq += 1;
    }
}

async fn image_loop(
    plan: &SessionPlan,
    stream: &mut TlsStream<TcpStream>,
    peer: &str,
    stats: &Stats,
    stop: &StopFlag,
    seq: &mut u64,
) -> Result<()> {
    loop {
        if stop.is_set() {
            return Ok(());
        }
        if Instant::now() >= plan.deadline {
            return Ok(());
        }
        let id = uuid_like(plan.tag, *seq);
        let command = format!("loadtest-image-{}-{seq}", plan.tag, seq = *seq);
        let started = Instant::now();
        let upload = Message {
            kind: "dm_image_chunk".into(),
            message_id: id.clone(),
            target_user_code: peer.into(),
            image_size: PNG_1X1_BYTES,
            chunk_index: Some(0),
            image_data: PNG_1X1_BASE64.into(),
            ..Message::default()
        };
        // 图片封片后，服务端会把带 image_size 的私信回显给收发双方。
        exchange(plan, stream, &upload, stats, |message| {
            message.kind == "private_chat"
                && message.message_id == id
                && message.image_size == PNG_1X1_BYTES
        })
        .await?;
        let download = Message {
            kind: "dm_image_get".into(),
            message_id: id.clone(),
            command_id: command.clone(),
            user_code: plan
                .credentials
                .as_ref()
                .map(|credentials| credentials.user_code.clone())
                .unwrap_or_default(),
            target_user_code: peer.into(),
            chunk_index: Some(0),
            ..Message::default()
        };
        let reply = exchange(plan, stream, &download, stats, |message| {
            message.kind == "dm_image_get" && message.command_id == command
        })
        .await?;
        ensure!(
            reply.image_data == PNG_1X1_BASE64,
            "下载到的图片内容与上传的不一致"
        );
        stats.record_success(started.elapsed());
        *seq += 1;
    }
}

async fn seed_loop(
    plan: &SessionPlan,
    stream: &mut TlsStream<TcpStream>,
    peer: &str,
    count: u64,
    stats: &Stats,
) -> Result<()> {
    for seq in 0..count {
        if Instant::now() >= plan.deadline {
            bail!("造堆积超时：只写出 {seq}/{count} 条");
        }
        let id = uuid_like(plan.tag, seq);
        let started = Instant::now();
        exchange(
            plan,
            stream,
            &Message {
                kind: "private_chat".into(),
                message_id: id.clone(),
                target_user_code: peer.into(),
                content: format!("loadtest backlog {seq}"),
                ..Message::default()
            },
            stats,
            |message| message.kind == "private_chat" && message.message_id == id,
        )
        .await?;
        stats.record_success(started.elapsed());
    }
    Ok(())
}

async fn backlog_fetch(
    plan: &SessionPlan,
    stream: &mut TlsStream<TcpStream>,
    peers: &[String],
    stats: &Stats,
) -> Result<()> {
    const PAGE: i64 = 100;
    for peer in peers {
        let mut before = String::new();
        loop {
            if Instant::now() >= plan.deadline {
                bail!("拉取历史超时");
            }
            let command = format!("loadtest-history-{}-{peer}-{}", plan.tag, before);
            let started = Instant::now();
            let reply = exchange(
                plan,
                stream,
                &Message {
                    kind: "history_request".into(),
                    command_id: command.clone(),
                    private: true,
                    target_user_code: peer.clone(),
                    before_message_id: before.clone(),
                    limit: PAGE,
                    ..Message::default()
                },
                stats,
                |message| message.kind == "history_response" && message.command_id == command,
            )
            .await?;
            stats.record_success(started.elapsed());
            if !reply.has_more {
                break;
            }
            before = reply
                .messages
                .first()
                .map(|message| message.message_id.clone())
                .context("历史分页缺少锚点")?;
            ensure!(!before.is_empty(), "历史分页锚点为空");
        }
    }
    Ok(())
}

/// 压测时长用完。不是失败：最后一轮可能正卡在等回包上，到点就该收工。
#[derive(Debug)]
struct DeadlineReached;

impl std::fmt::Display for DeadlineReached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("到达压测结束时间")
    }
}

impl std::error::Error for DeadlineReached {}

/// 读到匹配 `want` 的帧为止。期间的心跳、事件与别人的消息都丢弃。
/// 错误帧原样返回给调用方：限流是可以重试的，只有调用方知道这条命令该不该重发。
async fn wait_for(
    plan: &SessionPlan,
    stream: &mut TlsStream<TcpStream>,
    want: impl Fn(&Message) -> bool,
) -> Result<Message> {
    let until = Instant::now() + plan.read_timeout;
    loop {
        let now = Instant::now();
        if now >= plan.deadline {
            return Err(DeadlineReached.into());
        }
        ensure!(now < until, "等待回复超时");
        let wait = (until - now).min(plan.deadline - now);
        let reply = match timeout(wait, read_message(stream)).await {
            Ok(reply) => reply?,
            Err(_) => {
                if Instant::now() >= plan.deadline {
                    return Err(DeadlineReached.into());
                }
                bail!("等待回复超时");
            }
        };
        if reply.kind == "error" || want(&reply) {
            return Ok(reply);
        }
    }
}

/// 发一条命令并等到期望的回包，被限流时自动等一个令牌周期后重发同一条。
///
/// 服务端把「普通命令」限制在每条连接容量 16、每秒 8 个令牌。压测的目标是测消息
/// 链路，不是测限流，所以撞上限流就退避再发；重发用的还是同一个消息编号，服务端
/// 不会因此多存一条消息（真正的重复投递仍然会计入错误）。
async fn exchange(
    plan: &SessionPlan,
    stream: &mut TlsStream<TcpStream>,
    request: &Message,
    stats: &Stats,
    want: impl Fn(&Message) -> bool,
) -> Result<Message> {
    for _ in 0..MAX_THROTTLE_RETRIES {
        write_message(stream, request).await?;
        let reply = wait_for(plan, stream, &want).await?;
        if reply.kind != "error" {
            return Ok(reply);
        }
        if reply.content.contains("Rate limit") {
            stats.record_throttled();
            let pause = THROTTLE_PAUSE.min(plan.deadline.saturating_duration_since(Instant::now()));
            ensure!(!pause.is_zero(), DeadlineReached);
            tokio::time::sleep(pause).await;
            continue;
        }
        bail!(
            "服务器拒绝：{}",
            reply.content.chars().take(120).collect::<String>()
        );
    }
    bail!("服务器持续返回限流，放弃这条消息")
}

/// 生成唯一的消息编号。群消息要求规范 UUID，私信只要求非纯数字，所以统一用 UUID 形式。
fn uuid_like(tag: u64, seq: u64) -> String {
    format!("{:08x}-0000-4000-8000-{:012x}", tag as u32, seq)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::Thresholds;

    fn plan_for(address: SocketAddr, deadline: Instant) -> SessionPlan {
        SessionPlan {
            address,
            server_name: "localhost".into(),
            connect_timeout: Duration::from_millis(200),
            read_timeout: Duration::from_millis(200),
            credentials: None,
            workload: Workload::Connect,
            tag: 0,
            deadline,
        }
    }

    fn insecure_connector() -> TlsConnector {
        use tokio_rustls::rustls::{ClientConfig, RootCertStore};
        TlsConnector::from(std::sync::Arc::new(
            ClientConfig::builder()
                .with_root_certificates(RootCertStore::empty())
                .with_no_client_auth(),
        ))
    }

    #[tokio::test]
    async fn refuses_a_non_loopback_plan_before_connecting() {
        let connector = insecure_connector();
        let plan = plan_for(
            "203.0.113.7:443".parse().unwrap(),
            Instant::now() + Duration::from_millis(50),
        );
        let stats = Stats::new();
        let error = run_session(&plan, &connector, &stats, &StopFlag::default())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("只允许环回"));
        // 没有发起任何尝试，指标保持为零。
        let snapshot = stats.snapshot(Duration::from_secs(1));
        assert_eq!(snapshot.attempted, 0);
        assert!(Thresholds::default().breach(&snapshot).is_none());
    }

    #[tokio::test]
    async fn records_connection_failure_when_nothing_listens() {
        let connector = insecure_connector();
        // 环回但无人监听：应当计为失败而不是挂住。
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let plan = plan_for(
            format!("127.0.0.1:{port}").parse().unwrap(),
            Instant::now() + Duration::from_millis(150),
        );
        let stats = Stats::new();
        run_session(&plan, &connector, &stats, &StopFlag::default())
            .await
            .unwrap();
        let snapshot = stats.snapshot(Duration::from_secs(1));
        assert!(snapshot.attempted > 0);
        assert!(snapshot.failed > 0);
        assert_eq!(snapshot.succeeded, 0);
    }

    #[test]
    fn uuid_like_is_a_canonical_uuid() {
        let id = uuid_like(7, 0x1234);
        assert_eq!(id, "00000007-0000-4000-8000-000000001234");
        assert_eq!(id.len(), 36);
        // 群消息服务端要求 parse 后回写一致，这里用最简单的形状检查覆盖到。
        let groups: Vec<&str> = id.split('-').collect();
        assert_eq!(
            groups.iter().map(|part| part.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
    }

    #[test]
    fn single_pass_workloads_do_not_reconnect() {
        assert!(
            Workload::Seed {
                peer: "x".into(),
                count: 1
            }
            .is_single_pass()
        );
        assert!(Workload::BacklogFetch { peers: vec![] }.is_single_pass());
        assert!(!Workload::Dm { peer: "x".into() }.is_single_pass());
        assert!(Workload::Dm { peer: "x".into() }.needs_credentials());
        assert!(!Workload::Connect.needs_credentials());
    }
}
