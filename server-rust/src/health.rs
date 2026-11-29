//! 健康与指标端点：只读、仅 loopback、不泄露任何账号或消息内容。
//!
//! 三个路径：
//!
//! | 路径 | 用途 | 失败语义 |
//! | --- | --- | --- |
//! | `/healthz` | 进程存活 | 永远 200，只要事件循环还能响应 |
//! | `/readyz` | 能否接客 | 数据库可查、附件目录可写、维护任务未长期停滞 |
//! | `/metrics` | Prometheus 文本格式 | 纯只读，不做检查 |
//!
//! 安全约束：监听地址必须是 loopback（`parse_health_listen` 强制）；请求头上限 8 KiB；
//! 整个请求 2 秒超时；只接受 `GET`。指标里**不出现**用户名、用户代码、会话令牌、消息内容
//! 或文件路径——只有计数、字节数和布尔状态。

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

/// 单个请求头的上限。健康端点只需要一行请求行加少量头。
const MAX_REQUEST_BYTES: usize = 8 * 1024;

/// 整个请求（读头 + 写响应）的超时。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);

/// 维护任务超过这个时长没有成功运行，就认为不健康。
const MAINTENANCE_STALE: Duration = Duration::from_secs(2 * 3600);

/// 只允许 loopback 监听：健康端点不对外暴露。
pub fn parse_health_listen(value: &str) -> Result<SocketAddr> {
    let address: SocketAddr = value
        .parse()
        .with_context(|| format!("健康端点监听地址无效：{value}"))?;
    ensure!(
        address.ip().is_loopback(),
        "健康端点只允许 loopback 地址（例如 127.0.0.1:8889），收到 {value}"
    );
    Ok(address)
}

/// 指标快照。`Default` 表示「还没有任何数据」，用于测试与启动早期。
#[derive(Debug, Default)]
pub struct HealthState {
    /// 当前已认证会话数。
    pub active_sessions: AtomicU64,
    /// 正在握手中、尚未认证的连接数。
    pub pre_auth_connections: AtomicU64,
    /// 认证被拒绝的次数（限流、冷却、凭据错误）。
    pub rejected_authentications: AtomicU64,
    /// 等待在线状态锁的累计次数。
    pub lock_waits: AtomicU64,
    /// 上次维护成功完成的 Unix 秒；0 表示本次启动后尚未完成。
    pub last_maintenance_epoch_secs: AtomicU64,
    /// 数据库文件字节数。
    pub database_bytes: AtomicU64,
    /// WAL 文件字节数。
    pub wal_bytes: AtomicU64,
    /// 数据卷可用字节数。
    pub disk_free_bytes: AtomicU64,
    /// 归档登记的消息数（不含已过期未清理）。
    pub archived_messages: AtomicU64,
    /// 归档目录占用的字节数。
    pub archived_bytes: AtomicU64,
    /// 停用中的拒绝原因计数：`/readyz` 是否通过。
    pub ready: AtomicU64,
}

impl HealthState {
    /// 用真实路径刷新文件大小与磁盘余量。失败时置 0，由 `/readyz` 报告不健康。
    pub fn refresh_storage(&self, database: &Path, wal: &Path) {
        let size = |path: &Path| std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        self.database_bytes.store(size(database), Ordering::Relaxed);
        self.wal_bytes.store(size(wal), Ordering::Relaxed);
        let free = database
            .parent()
            .and_then(|parent| fs2::available_space(parent).ok())
            .unwrap_or(0);
        self.disk_free_bytes.store(free, Ordering::Relaxed);
    }

    /// `/readyz` 的判定：数据库可查、磁盘有余量、维护未停滞。
    fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed) == 0
            && self.disk_free_bytes.load(Ordering::Relaxed) > 0
            && self.maintenance_lag() < MAINTENANCE_STALE.as_secs()
    }

    /// 距上次维护成功的秒数。从未成功过时返回 `u64::MAX`（不健康）。
    fn maintenance_lag(&self) -> u64 {
        let last = self.last_maintenance_epoch_secs.load(Ordering::Relaxed);
        if last == 0 {
            return u64::MAX;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        now.saturating_sub(last)
    }

    /// 记录一次维护成功。
    pub fn mark_maintenance(&self) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        self.last_maintenance_epoch_secs
            .store(now, Ordering::Relaxed);
    }

    fn render_metrics(&self) -> String {
        let mut output = String::with_capacity(1024);
        let mut push = |name: &str, help: &str, value: u64| {
            output.push_str(&format!(
                "# HELP {name} {help}\n# TYPE {name} gauge\n{name} {value}\n"
            ));
        };
        push(
            "lanchat_active_sessions",
            "Authenticated sessions currently connected.",
            self.active_sessions.load(Ordering::Relaxed),
        );
        push(
            "lanchat_pre_auth_connections",
            "Connections still in the handshake phase.",
            self.pre_auth_connections.load(Ordering::Relaxed),
        );
        push(
            "lanchat_rejected_authentications_total",
            "Authentication attempts rejected by rate limiting or credentials.",
            self.rejected_authentications.load(Ordering::Relaxed),
        );
        push(
            "lanchat_lock_waits_total",
            "Times the online state lock was contended.",
            self.lock_waits.load(Ordering::Relaxed),
        );
        push(
            "lanchat_maintenance_lag_seconds",
            "Seconds since the last successful maintenance run.",
            self.maintenance_lag(),
        );
        push(
            "lanchat_database_bytes",
            "Size of the SQLite database file.",
            self.database_bytes.load(Ordering::Relaxed),
        );
        push(
            "lanchat_wal_bytes",
            "Size of the SQLite write-ahead log.",
            self.wal_bytes.load(Ordering::Relaxed),
        );
        push(
            "lanchat_disk_free_bytes",
            "Free bytes on the data volume.",
            self.disk_free_bytes.load(Ordering::Relaxed),
        );
        push(
            "lanchat_archived_messages",
            "Messages kept in the archive tables.",
            self.archived_messages.load(Ordering::Relaxed),
        );
        push(
            "lanchat_archived_bytes",
            "Bytes occupied by archived attachments and images.",
            self.archived_bytes.load(Ordering::Relaxed),
        );
        push(
            "lanchat_ready",
            "1 when /readyz would succeed.",
            u64::from(self.is_ready()),
        );
        output
    }
}

/// 健康端点的共享状态：指标 + 数据库路径（`/readyz` 要真的查一次库）。
#[derive(Clone)]
pub struct HealthServer {
    pub state: Arc<HealthState>,
    pub database: PathBuf,
}

impl HealthServer {
    /// 在已绑定的监听器上服务，直到进程退出。
    pub async fn serve(self, listener: TcpListener) -> Result<()> {
        loop {
            let (socket, _) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(error) => {
                    // 单个连接失败不能让健康端点整体退出。
                    eprintln!("health accept failed: {error}");
                    continue;
                }
            };
            let server = self.clone();
            tokio::spawn(async move {
                if let Err(error) = server.handle(socket).await {
                    eprintln!("health request failed: {error:#}");
                }
            });
        }
    }

    async fn handle(&self, mut socket: TcpStream) -> Result<()> {
        let response = timeout(REQUEST_TIMEOUT, self.respond(&mut socket))
            .await
            .unwrap_or_else(|_| Ok((408, "Request Timeout", "timeout\n".to_string())));
        let (status, reason, body) = response?;
        let payload = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(payload.as_bytes()).await?;
        socket.shutdown().await.ok();
        Ok(())
    }

    async fn respond(&self, socket: &mut TcpStream) -> Result<(u16, &'static str, String)> {
        let mut buffer = vec![0u8; MAX_REQUEST_BYTES];
        let mut filled = 0usize;
        // 只读到第一个空行：健康端点的请求行很小，不需要读 body。
        loop {
            if filled == buffer.len() {
                return Ok((431, "Request Header Fields Too Large", "too large\n".into()));
            }
            let read = socket.read(&mut buffer[filled..]).await?;
            if read == 0 {
                return Ok((400, "Bad Request", "empty request\n".into()));
            }
            filled += read;
            if buffer[..filled]
                .windows(4)
                .any(|window| window == b"\r\n\r\n")
                || buffer[..filled].windows(2).any(|window| window == b"\n\n")
            {
                break;
            }
        }
        let request = String::from_utf8_lossy(&buffer[..filled]);
        let Some(line) = request.lines().next() else {
            return Ok((400, "Bad Request", "empty request\n".into()));
        };
        let mut parts = line.split_whitespace();
        let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
            return Ok((400, "Bad Request", "malformed request line\n".into()));
        };
        if method != "GET" {
            return Ok((405, "Method Not Allowed", "only GET is supported\n".into()));
        }
        // 去掉查询串与片段：只按路径分派。
        let path = path.split(['?', '#']).next().unwrap_or("");
        match path {
            "/healthz" => Ok((200, "OK", "ok\n".into())),
            "/readyz" => {
                if self.ready().await {
                    Ok((200, "OK", "ready\n".into()))
                } else {
                    Ok((503, "Service Unavailable", "not ready\n".into()))
                }
            }
            "/metrics" => Ok((200, "OK", self.state.render_metrics())),
            _ => Ok((404, "Not Found", "not found\n".into())),
        }
    }

    /// 真实检查：数据库可查、附件目录可写、状态判定。
    async fn ready(&self) -> bool {
        if !self.state.is_ready() {
            return false;
        }
        let database = self.database.clone();
        let probe = tokio::task::spawn_blocking(move || -> Result<()> {
            let connection = rusqlite::Connection::open_with_flags(
                &database,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            connection.busy_timeout(Duration::from_secs(1))?;
            // `SELECT 1` 只证明连接可用；必须真的读一次业务表，才能发现「库在但表坏了」。
            let _: i64 =
                connection.query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))?;
            // 附件目录必须可写：只读挂载下服务能启动，但发不出附件。
            let files = database.with_file_name(
                database
                    .file_name()
                    .map(|name| {
                        let mut name = name.to_os_string();
                        name.push(".files");
                        name
                    })
                    .unwrap_or_else(|| "chat.db.files".into()),
            );
            let probe_path = files.join(".readyz-probe");
            std::fs::create_dir_all(&files)?;
            std::fs::write(&probe_path, b"ok")?;
            std::fs::remove_file(&probe_path).ok();
            Ok(())
        })
        .await;
        matches!(probe, Ok(Ok(())))
    }
}

/// 把监听地址绑定成 `TcpListener`。拒绝非 loopback。
pub async fn bind(listen: &str) -> Result<(TcpListener, SocketAddr)> {
    let address = parse_health_listen(listen)?;
    let listener = TcpListener::bind(address)
        .await
        .with_context(|| format!("绑定健康端点 {address}"))?;
    let local = listener.local_addr()?;
    ensure!(
        local.ip().is_loopback(),
        "健康端点解析到非 loopback 地址：{local}"
    );
    Ok((listener, local))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn state_with(ready: u64, free: u64, lag: u64) -> Arc<HealthState> {
        let state = HealthState::default();
        state.ready.store(ready, Ordering::Relaxed);
        state.disk_free_bytes.store(free, Ordering::Relaxed);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        // lag 为 u64::MAX 以外的值时，用「当前时间减 lag」表示上次维护时间。
        state.last_maintenance_epoch_secs.store(
            if lag == u64::MAX {
                0
            } else {
                now.saturating_sub(lag)
            },
            Ordering::Relaxed,
        );
        state.active_sessions.store(3, Ordering::Relaxed);
        Arc::new(state)
    }

    #[test]
    fn non_loopback_listen_addresses_are_rejected() {
        assert!(parse_health_listen("0.0.0.0:8889").is_err());
        assert!(parse_health_listen("[::]:8889").is_err());
        assert!(parse_health_listen("192.168.1.10:8889").is_err());
        assert!(parse_health_listen("not-an-address").is_err());
        assert!(parse_health_listen("127.0.0.1:8889").is_ok());
        assert!(parse_health_listen("[::1]:8889").is_ok());
    }

    #[test]
    fn metrics_contain_no_identity_fields() {
        let state = state_with(0, 1024, 10);
        let rendered = state.render_metrics();
        assert!(rendered.contains("lanchat_active_sessions 3"));
        // 指标里不能出现任何身份或内容字段。
        for forbidden in [
            "username",
            "user_code",
            "alice@example.com",
            "content",
            "token",
        ] {
            assert!(
                !rendered.to_ascii_lowercase().contains(forbidden),
                "指标不能包含 {forbidden}"
            );
        }
    }

    #[test]
    fn readiness_requires_ready_flag_disk_and_recent_maintenance() {
        assert!(state_with(0, 1024, 10).is_ready());
        assert!(!state_with(1, 1024, 10).is_ready(), "ready=1 表示停用");
        assert!(!state_with(0, 0, 10).is_ready(), "磁盘余量为 0");
        assert!(!state_with(0, 1024, u64::MAX).is_ready(), "从未成功维护过");
        assert!(
            !state_with(0, 1024, MAINTENANCE_STALE.as_secs() + 60).is_ready(),
            "维护停滞"
        );
    }

    fn raw_get(address: SocketAddr, request: &str) -> String {
        let mut stream = std::net::TcpStream::connect(address).expect("连接健康端点");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("超时");
        stream.write_all(request.as_bytes()).expect("写请求");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("读响应");
        response
    }

    #[tokio::test]
    async fn serves_health_ready_and_metrics_over_loopback() -> Result<()> {
        let (listener, address) = bind("127.0.0.1:0").await?;
        let database =
            std::env::temp_dir().join(format!("lan-chat-health-{}.db", uuid::Uuid::new_v4()));
        rusqlite::Connection::open(&database)?
            .execute_batch("CREATE TABLE chat_messages(id INTEGER PRIMARY KEY);")?;
        let state = state_with(0, 1024 * 1024, 1);
        let server = HealthServer {
            state,
            database: database.clone(),
        };
        let handle = tokio::spawn(server.serve(listener));

        let response = tokio::task::spawn_blocking(move || {
            raw_get(address, "GET /healthz HTTP/1.1\r\nHost: x\r\n\r\n")
        })
        .await?;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.contains("ok"));

        let response = tokio::task::spawn_blocking(move || {
            raw_get(address, "GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n")
        })
        .await?;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.contains("lanchat_active_sessions 3"));

        let response = tokio::task::spawn_blocking(move || {
            raw_get(address, "GET /readyz HTTP/1.1\r\nHost: x\r\n\r\n")
        })
        .await?;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");

        let response = tokio::task::spawn_blocking(move || {
            raw_get(address, "GET /nope HTTP/1.1\r\nHost: x\r\n\r\n")
        })
        .await?;
        assert!(response.starts_with("HTTP/1.1 404"), "{response}");

        let response = tokio::task::spawn_blocking(move || {
            raw_get(address, "POST /healthz HTTP/1.1\r\nHost: x\r\n\r\n")
        })
        .await?;
        assert!(response.starts_with("HTTP/1.1 405"), "{response}");

        handle.abort();
        std::fs::remove_file(&database).ok();
        Ok(())
    }

    #[tokio::test]
    async fn readyz_reports_unavailable_when_database_is_missing() -> Result<()> {
        let (listener, address) = bind("127.0.0.1:0").await?;
        let server = HealthServer {
            state: state_with(0, 1024 * 1024, 1),
            database: std::env::temp_dir().join("lan-chat-health-missing.db"),
        };
        let handle = tokio::spawn(server.serve(listener));
        let response = tokio::task::spawn_blocking(move || {
            raw_get(address, "GET /readyz HTTP/1.1\r\nHost: x\r\n\r\n")
        })
        .await?;
        assert!(response.starts_with("HTTP/1.1 503"), "{response}");
        handle.abort();
        Ok(())
    }

    #[tokio::test]
    async fn oversized_request_is_rejected() -> Result<()> {
        let (listener, address) = bind("127.0.0.1:0").await?;
        let server = HealthServer {
            state: state_with(0, 1, 1),
            database: std::env::temp_dir().join("unused.db"),
        };
        let handle = tokio::spawn(server.serve(listener));
        let request = format!(
            "GET /healthz HTTP/1.1\r\nHost: x\r\nX-Pad: {}\r\n\r\n",
            "a".repeat(16 * 1024)
        );
        let response = tokio::task::spawn_blocking(move || raw_get(address, &request)).await?;
        assert!(
            response.starts_with("HTTP/1.1 431") || response.starts_with("HTTP/1.1 400"),
            "{response}"
        );
        handle.abort();
        Ok(())
    }
}
