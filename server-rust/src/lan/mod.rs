mod approval;
mod attachments;
mod connection;
mod history;
mod host;
mod messages;
mod mls;
mod presence;
mod rooms;
mod store;

use std::{
    collections::{HashMap, HashSet},
    io::{self, Read},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use clap::{Args as ClapArgs, ValueEnum};
use lan_chat_protocol::{LocalHostCredentials, Message};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, mpsc, oneshot},
};
use uuid::Uuid;

use crate::{
    Args, accept_client,
    admission::{AdmissionControl, AdmissionLimits, FailureLimiter, FailureLimits},
    lan::attachments::LanAttachmentLimits,
    lan::connection::{DeviceAuth, DeviceAuthLimits},
    load_tls,
    store::{Identity, Rejected, Store, user_code},
};

const LOBBY: &str = "lobby";
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);
/// Wrong join codes from one source before it is locked, and how long the lock lasts. These
/// are independent of the device-secret limits in `DeviceAuthLimits`.
const JOIN_FAIL_LIMIT: u32 = 5;
const JOIN_LOCK: Duration = Duration::from_secs(60);
const JOIN_MAX_SOURCES: usize = 4096;

fn join_limiter(ipv6_prefix: u8) -> FailureLimiter {
    FailureLimiter::new(FailureLimits {
        fail_limit: JOIN_FAIL_LIMIT,
        lock: JOIN_LOCK,
        ipv6_prefix,
        max_sources: JOIN_MAX_SOURCES,
    })
}

/// How a connection that is not a verified device gets in when it sends no join code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum JoinMode {
    /// Wait for the owner's approval.
    Manual,
    /// Refuse: a join code is required. The owner can switch to manual approval at runtime.
    Code,
}

#[derive(ClapArgs)]
pub(crate) struct Options {
    /// 没带入房码的连接如何处理：`manual` 等房主审批，`code` 直接拒绝并要求入房码。
    #[arg(long, value_enum, default_value_t = JoinMode::Manual)]
    lan_join_mode: JoinMode,
    #[arg(long)]
    auto_cert: bool,
    #[arg(long)]
    initialize_local_host: bool,
    #[arg(long)]
    lan_discovery: bool,
    #[arg(long, default_value = "")]
    discovery_name: String,
    #[arg(long, default_value = "")]
    admin_code: String,
    #[arg(long)]
    local_host_credentials_stdin: bool,
    #[arg(long, default_value_t = 128)]
    lan_max_preauth: usize,
    #[arg(long, default_value_t = 8)]
    lan_max_preauth_per_ip: usize,
    #[arg(long, default_value_t = 5)]
    lan_tls_handshake_timeout_secs: u64,
    #[arg(long, default_value_t = 8)]
    lan_login_frame_timeout_secs: u64,
    #[arg(long, default_value_t = 4)]
    lan_max_pending_uploads: usize,
    #[arg(long, default_value_t = 1024 * 1024 * 1024)]
    lan_max_reserved_bytes_per_user: u64,
    #[arg(long, default_value_t = 200)]
    lan_max_rooms: usize,
    #[arg(long, default_value_t = 50)]
    lan_max_rooms_per_user: usize,
    /// 审批前设备密钥校验（bcrypt）的全局并发名额。
    #[arg(long, default_value_t = 4)]
    lan_auth_concurrency: usize,
    /// 同一来源在 60 秒内设备密钥校验失败达到该次数后被短时封禁。
    #[arg(long, default_value_t = 8)]
    lan_auth_fail_limit: u32,
    #[arg(long, default_value_t = 120)]
    lan_auth_ban_secs: u64,
    /// 所有房间附件（已提交与预留）的总字节上限。
    #[arg(long, default_value_t = 256 * 1024 * 1024 * 1024)]
    lan_max_attachment_bytes: u64,
    /// 每个用户附件（已提交与预留）的总字节上限。
    #[arg(long, default_value_t = 64 * 1024 * 1024 * 1024)]
    lan_max_attachment_bytes_per_user: u64,
    /// attachment.init 要求附件目录所在磁盘在写入后仍保留的可用空间；0 表示不检查。
    #[arg(long, default_value_t = 1024 * 1024 * 1024)]
    lan_min_disk_free_bytes: u64,
}

impl Options {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            (1..=Semaphore::MAX_PERMITS).contains(&self.lan_max_preauth),
            "lan-max-preauth 须在 1–{} 之间",
            Semaphore::MAX_PERMITS
        );
        ensure!(
            self.lan_max_preauth_per_ip >= 1,
            "lan-max-preauth-per-ip 须 >= 1"
        );
        ensure!(
            self.lan_tls_handshake_timeout_secs >= 1 && self.lan_login_frame_timeout_secs >= 1,
            "LAN TLS 与登录帧超时须 >= 1 秒"
        );
        ensure!(
            (1..=Semaphore::MAX_PERMITS).contains(&self.lan_max_pending_uploads),
            "lan-max-pending-uploads 须在 1–{} 之间",
            Semaphore::MAX_PERMITS
        );
        ensure!(
            self.lan_max_reserved_bytes_per_user >= 1,
            "lan-max-reserved-bytes-per-user 须 >= 1"
        );
        ensure!(
            (1..=100_000).contains(&self.lan_max_rooms),
            "lan-max-rooms 须在 1–100000 之间"
        );
        ensure!(
            (1..=100_000).contains(&self.lan_max_rooms_per_user),
            "lan-max-rooms-per-user 须在 1–100000 之间"
        );
        ensure!(
            (1..=Semaphore::MAX_PERMITS).contains(&self.lan_auth_concurrency),
            "lan-auth-concurrency 须在 1–{} 之间",
            Semaphore::MAX_PERMITS
        );
        ensure!(
            self.lan_auth_fail_limit >= 1 && self.lan_auth_ban_secs >= 1,
            "lan-auth-fail-limit 与 lan-auth-ban-secs 须 >= 1"
        );
        ensure!(
            self.lan_max_attachment_bytes >= 1 && self.lan_max_attachment_bytes_per_user >= 1,
            "lan-max-attachment-bytes 与 lan-max-attachment-bytes-per-user 须 >= 1"
        );
        Ok(())
    }

    pub(crate) fn enabled(&self) -> bool {
        self.auto_cert
            || self.initialize_local_host
            || self.lan_discovery
            || !self.discovery_name.is_empty()
            || !self.admin_code.is_empty()
            || self.local_host_credentials_stdin
    }
}

#[derive(Clone)]
struct Room {
    owner: String,
    private: bool,
    allowed: HashMap<String, bool>,
    admins: HashSet<String>,
    password_hash: Option<String>,
    generation: Uuid,
}

struct Peer {
    identity: Identity,
    room: String,
    admin: bool,
    room_roles: bool,
    muted: bool,
    /// The login carried the device secret bound to this account.
    device_bound: bool,
    /// Highest `chat_messages.id` when the session logged in; an unbound session reads
    /// private history only above it.
    login_floor: i64,
    attachment_session: Uuid,
    #[allow(dead_code)]
    capabilities: HashSet<String>,
    send: mpsc::Sender<Message>,
    close: oneshot::Sender<()>,
}

struct Approval {
    display: Message,
    decision: oneshot::Sender<bool>,
}

struct HistoryJob {
    peer: Uuid,
    conversation: String,
    room_generation: Option<Uuid>,
    after_id: i64,
    request: Message,
}

/// Bounds on the LAN channel directory; enforced when a channel is created.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoomLimits {
    pub(crate) max_rooms: usize,
    pub(crate) max_rooms_per_user: usize,
}

impl Default for RoomLimits {
    fn default() -> Self {
        Self {
            max_rooms: 200,
            max_rooms_per_user: 50,
        }
    }
}

struct Hub {
    store: Store,
    attachments: mpsc::Sender<attachments::Work>,
    clients: HashMap<Uuid, Peer>,
    codes: HashMap<String, Uuid>,
    rooms: HashMap<String, Room>,
    pending: HashMap<String, Approval>,
    join: approval::JoinPolicy,
    last_message: u64,
    history: mpsc::Sender<HistoryJob>,
    limits: RoomLimits,
}

struct Server {
    hub: Mutex<Hub>,
    admin_code: String,
    host_token: Option<String>,
    admission: Arc<AdmissionControl>,
    device_auth: DeviceAuth,
    join_failures: FailureLimiter,
    sessions: Arc<Semaphore>,
    tls_handshake_timeout: Duration,
    login_frame_timeout: Duration,
}

impl Server {
    pub(crate) fn lock_hub(&self) -> std::sync::MutexGuard<'_, Hub> {
        self.hub.lock().unwrap_or_else(|poisoned| {
            eprintln!("LAN hub mutex poisoned; recovering after panic");
            poisoned.into_inner()
        })
    }
}

pub(crate) async fn run(args: Args) -> Result<()> {
    let cert = args.cert.context("需要 --cert 或 CHAT_TLS_CERT")?;
    let key = args.key.context("需要 --key 或 CHAT_TLS_KEY")?;
    if args.lan.auto_cert || args.lan.initialize_local_host {
        host::ensure_certificate(&cert, &key)?;
    }
    let tls = load_tls(&cert, &key)?;
    if let Some(parent) = args
        .db
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let store = Store::open_lan(&args.db).context("打开局域网 SQLite 数据库")?;
    if args.lan.initialize_local_host {
        eprintln!("local host files initialized");
        return Ok(());
    }

    let admin_code = if args.lan.admin_code.is_empty() {
        String::new()
    } else {
        user_code(&args.lan.admin_code).context("房主用户代码无效")?
    };
    let host_token = if args.lan.local_host_credentials_stdin {
        ensure!(!admin_code.is_empty(), "读取房主凭据需要 --admin-code");
        let credentials: LocalHostCredentials =
            serde_json::from_reader(io::stdin().take(1024)).context("无法读取房主凭据")?;
        let token = URL_SAFE_NO_PAD
            .decode(&credentials.session_token)
            .context("房主会话凭据无效")?;
        ensure!(token.len() == 32, "房主会话凭据无效");
        store.host_password(&credentials.password)?;
        Some(credentials.session_token)
    } else {
        None
    };

    let mut rooms = store.lan_rooms()?;
    rooms.insert(
        LOBBY.into(),
        Room {
            owner: String::new(),
            private: false,
            allowed: HashMap::new(),
            admins: HashSet::new(),
            password_hash: None,
            generation: Uuid::new_v4(),
        },
    );
    let last_message: u64 = store.0.query_row(
        "SELECT COALESCE(MAX(id), 0) FROM chat_messages",
        [],
        |row| row.get::<_, i64>(0),
    )? as u64;
    let (history, jobs) = mpsc::channel(64);
    let (attachments, attachment_jobs) = mpsc::channel(64);
    let server = Arc::new(Server {
        admin_code,
        host_token,
        admission: Arc::new(AdmissionControl::new(AdmissionLimits {
            global: args.lan.lan_max_preauth,
            per_source: args.lan.lan_max_preauth_per_ip,
            ipv6_prefix: args.ipv6_prefix,
        })),
        device_auth: DeviceAuth::new(DeviceAuthLimits {
            concurrency: args.lan.lan_auth_concurrency,
            fail_limit: args.lan.lan_auth_fail_limit,
            ban: Duration::from_secs(args.lan.lan_auth_ban_secs),
            ipv6_prefix: args.ipv6_prefix,
        }),
        join_failures: join_limiter(args.ipv6_prefix),
        sessions: Arc::new(Semaphore::new(args.max_clients)),
        tls_handshake_timeout: Duration::from_secs(args.lan.lan_tls_handshake_timeout_secs),
        login_frame_timeout: Duration::from_secs(args.lan.lan_login_frame_timeout_secs),
        hub: Mutex::new(Hub {
            store,
            rooms,
            last_message,
            history,
            attachments,
            clients: HashMap::new(),
            codes: HashMap::new(),
            pending: HashMap::new(),
            join: approval::JoinPolicy::new(Instant::now(), args.lan.lan_join_mode == JoinMode::Manual),
            limits: RoomLimits {
                max_rooms: args.lan.lan_max_rooms,
                max_rooms_per_user: args.lan.lan_max_rooms_per_user,
            },
        }),
    });
    attachments::start(
        &server,
        &args.db,
        LanAttachmentLimits {
            max_pending_uploads: args.lan.lan_max_pending_uploads,
            max_reserved_bytes_per_user: args.lan.lan_max_reserved_bytes_per_user,
            max_stored_bytes: args.lan.lan_max_attachment_bytes,
            max_stored_bytes_per_user: args.lan.lan_max_attachment_bytes_per_user,
            min_disk_free_bytes: args.lan.lan_min_disk_free_bytes,
        },
        attachment_jobs,
    )?;
    let cleanup = server.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        tick.tick().await;
        loop {
            tick.tick().await;
            let queue = cleanup.lock_hub().attachments.clone();
            if queue.send(attachments::Work::Cleanup).await.is_err() {
                eprintln!("局域网附件清理失败: 附件服务已停止");
                return;
            }
        }
    });
    let reader = Store::lan_reader(&args.db)?;
    let worker = server.clone();
    tokio::spawn(async move {
        if let Err(error) = history::worker(worker, reader, jobs).await {
            eprintln!("局域网历史服务停止: {error:#}");
        }
    });

    let listener = TcpListener::bind(args.listen)
        .await
        .context("绑定 TCP 地址")?;
    let local = listener.local_addr()?;
    if args.lan.lan_discovery {
        tokio::spawn(async move {
            if let Err(error) = host::discover(&cert, local.port(), &args.lan.discovery_name).await
            {
                eprintln!("局域网发现停止: {error:#}");
            }
        });
    }
    eprintln!("listening on {local}");
    loop {
        let Some((socket, address)) = accept_client(&listener).await? else {
            continue;
        };
        if server.device_auth.banned(address.ip()) {
            eprintln!("preauth rejected: source banned after repeated device check failures");
            drop(socket);
            continue;
        }
        let Some(preauth) = server.admission.try_acquire(address.ip()) else {
            eprintln!("preauth rejected: global or per-source preauth limit reached");
            drop(socket);
            continue;
        };
        let tls = tls.clone();
        let server = server.clone();
        tokio::spawn(async move {
            if let Err(error) = connection::serve(socket, address, preauth, tls, server).await {
                eprintln!("connection {address}: {error:#}");
            }
        });
    }
}

fn validate_room_name(name: &str) -> Result<()> {
    let char_count = name.chars().count();
    ensure!(
        name == name.trim()
            && (1..=32).contains(&char_count)
            && name.len() <= 96
            && name.chars().all(|ch| {
                !ch.is_whitespace()
                    && !ch.is_control()
                    && !matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            }),
        Rejected("Invalid room name")
    );
    Ok(())
}
