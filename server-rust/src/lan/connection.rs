use super::{
    APPROVAL_TIMEOUT, LOBBY, Peer, Server, approval::JoinCheck, store::password_hash,
    store::verify_device_binding,
};
use crate::{
    Budget,
    admission::{AdmissionPermit, normalize_source},
    pong, read_timeout, reason, send,
    store::{Identity, Rejected},
    wants_heartbeat,
};
use anyhow::{Context, Result, ensure};
use lan_chat_protocol::{
    E2EE_DM_TEXT, E2EE_GROUP_TEXT, HEARTBEAT, LAN_DIRECTORY_PAGE, LAN_HISTORY_PAGES, LAN_JOIN_CODE,
    LAN_ROOM_ROLES, MAX_COMMAND_ID_BYTES, MAX_FRAME_BYTES, Message, ROOM_PASSWORD,
    read_lan_command, read_message,
};
use std::{
    collections::{HashMap, HashSet},
    future::pending,
    io,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{
    io::AsyncReadExt,
    net::TcpStream,
    sync::{Semaphore, mpsc, oneshot},
    task::spawn_blocking,
    time::timeout,
};
use tokio_rustls::TlsAcceptor;
use uuid::Uuid;

const DEVICE_AUTH_QUEUE_WAIT: Duration = Duration::from_secs(3);
const DEVICE_AUTH_FAIL_WINDOW: Duration = Duration::from_secs(60);
const DEVICE_AUTH_MAX_SOURCES: usize = 4096;

#[derive(Clone, Copy, Debug)]
pub(super) struct DeviceAuthLimits {
    pub(super) concurrency: usize,
    pub(super) fail_limit: u32,
    pub(super) ban: Duration,
    pub(super) ipv6_prefix: u8,
}

impl Default for DeviceAuthLimits {
    fn default() -> Self {
        Self {
            concurrency: 4,
            fail_limit: 8,
            ban: Duration::from_secs(120),
            ipv6_prefix: 64,
        }
    }
}

struct DeviceAuthFailure {
    count: u32,
    window_start: Instant,
    banned_until: Option<Instant>,
}

/// Pre-approval device-secret check. bcrypt runs on the blocking pool behind a small global
/// semaphore, and a source that keeps failing is refused for a while (same scheme as the
/// online `AuthControl`).
pub(super) struct DeviceAuth {
    limits: DeviceAuthLimits,
    slots: Semaphore,
    failures: Mutex<HashMap<IpAddr, DeviceAuthFailure>>,
}

impl DeviceAuth {
    pub(super) fn new(limits: DeviceAuthLimits) -> Self {
        Self {
            limits,
            slots: Semaphore::new(limits.concurrency),
            failures: Mutex::new(HashMap::new()),
        }
    }

    fn failure_map(&self) -> std::sync::MutexGuard<'_, HashMap<IpAddr, DeviceAuthFailure>> {
        self.failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn banned(&self, ip: IpAddr) -> bool {
        let source = normalize_source(ip, self.limits.ipv6_prefix);
        let now = Instant::now();
        self.failure_map()
            .get(&source)
            .and_then(|failure| failure.banned_until)
            .is_some_and(|until| now < until)
    }

    fn record_failure(&self, ip: IpAddr) {
        let source = normalize_source(ip, self.limits.ipv6_prefix);
        let now = Instant::now();
        let mut map = self.failure_map();
        if map.len() >= DEVICE_AUTH_MAX_SOURCES {
            map.retain(|_, failure| {
                failure.banned_until.is_some_and(|until| now < until)
                    || now.duration_since(failure.window_start) < DEVICE_AUTH_FAIL_WINDOW
            });
            if map.len() >= DEVICE_AUTH_MAX_SOURCES {
                return;
            }
        }
        let failure = map.entry(source).or_insert(DeviceAuthFailure {
            count: 0,
            window_start: now,
            banned_until: None,
        });
        let expired = failure.banned_until.is_some_and(|until| now >= until)
            || (failure.banned_until.is_none()
                && now.duration_since(failure.window_start) >= DEVICE_AUTH_FAIL_WINDOW);
        if expired {
            failure.count = 0;
            failure.window_start = now;
            failure.banned_until = None;
        }
        failure.count = failure.count.saturating_add(1);
        if failure.count >= self.limits.fail_limit {
            failure.banned_until = Some(now + self.limits.ban);
        }
    }

    async fn verify(
        &self,
        ip: IpAddr,
        device_hash: String,
        device_secret: String,
    ) -> Result<DeviceCheck> {
        // Unbound accounts have nothing to check, so they take no bcrypt slot. A submitted
        // secret proves nothing for them: only the stored hash can make a device `Verified`.
        if device_hash.is_empty() {
            return Ok(DeviceCheck::Unbound);
        }
        let refused = Rejected("Too many failed device checks; try again later");
        ensure!(!self.banned(ip), refused);
        let _slot = timeout(DEVICE_AUTH_QUEUE_WAIT, self.slots.acquire())
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or(Rejected("Server is busy; please retry the connection"))?;
        // Attempts queued behind the slot skip bcrypt once their source is banned.
        ensure!(!self.banned(ip), refused);
        let result =
            spawn_blocking(move || verify_device_binding(&device_hash, &device_secret)).await?;
        if result.is_err() {
            self.record_failure(ip);
        }
        result.map(|()| DeviceCheck::Verified)
    }
}

/// What the stored device binding says about a login.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeviceCheck {
    /// The account has no bound device (new, reset, or kicked): nothing was proven.
    Unbound,
    /// The account has a bound device and the submitted secret matched its stored hash.
    Verified,
}

/// How a login gets past admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    /// No code or approval needed.
    Admitted,
    /// The client sent a join code that must be checked.
    JoinCode,
    /// The room owner must approve the connection.
    Approval,
    /// No code was sent and manual approval is off.
    CodeRequired,
}

/// Only the local host bootstrap and a device whose secret matched an existing stored hash
/// skip the join code and the approval. Everything else, including a first login that merely
/// submits a client-generated device secret, has to present a code or wait for approval.
pub(super) fn entry(
    bootstrap: bool,
    device: DeviceCheck,
    join_code: &str,
    manual_approval: bool,
) -> Entry {
    if bootstrap || device == DeviceCheck::Verified {
        Entry::Admitted
    } else if !join_code.trim().is_empty() {
        Entry::JoinCode
    } else if manual_approval {
        Entry::Approval
    } else {
        Entry::CodeRequired
    }
}

fn login_error(content: impl Into<String>, attempts_left: u32) -> Message {
    Message {
        kind: "login_error".into(),
        content: content.into(),
        attempts_left: i64::from(attempts_left),
        ..Message::default()
    }
}

/// Checks a submitted join code against the room's code and this source's failure count.
/// Returns the `login_error` to send back, or `None` when the code is accepted.
fn join_code_rejection(server: &Server, ip: IpAddr, code: &str) -> Option<Message> {
    let now = Instant::now();
    let locked = |left: Duration| {
        let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
        let mut message = login_error(
            format!("Too many wrong join codes; try again in {seconds} seconds"),
            0,
        );
        message.seconds_left = seconds as i64;
        message
    };
    if let Some(left) = server.join_failures.lock_left(ip, now) {
        return Some(locked(left));
    }
    let check = server.lock_hub().join.code.check(code, now);
    match check {
        JoinCheck::Accepted => {
            server.join_failures.record_success(ip);
            None
        }
        JoinCheck::Wrong => {
            server.join_failures.record_failure(ip, now);
            Some(match server.join_failures.lock_left(ip, now) {
                Some(left) => locked(left),
                None => login_error("Wrong join code", server.join_failures.remaining(ip, now)),
            })
        }
        JoinCheck::Expired => Some(login_error(
            "The join code has expired; ask the room owner for a new one",
            0,
        )),
        JoinCheck::Closed => Some(login_error(
            "The room is not accepting join codes right now",
            0,
        )),
    }
}

async fn bind_approved_device(
    server: &Arc<Server>,
    identity: &Identity,
    device_secret: &str,
    require_bound: bool,
) -> Result<bool> {
    for _ in 0..4 {
        let current = {
            let hub = server.lock_hub();
            hub.store.ensure_lan_account(identity)?;
            hub.store.lan_device_hash(identity)?
        };
        if current.is_empty() {
            // The device was verified against a stored hash that is gone now (kicked or reset
            // in between), so it no longer holds an admission.
            ensure!(
                !require_bound,
                Rejected("The device binding was reset; reconnect to request access again")
            );
            if device_secret.is_empty() {
                return Ok(false);
            }
            let secret = device_secret.to_owned();
            let hash = tokio::task::spawn_blocking(move || password_hash(&secret)).await??;
            let bound = {
                let hub = server.lock_hub();
                hub.store.bind_lan_device_if_empty(identity, &hash)?
            };
            if bound {
                return Ok(true);
            }
            continue;
        }
        if device_secret.is_empty() {
            anyhow::bail!(
                "This account is bound to another device; ask the room owner to reset it"
            );
        }
        let current_for_verify = current.clone();
        let secret = device_secret.to_owned();
        let matches = tokio::task::spawn_blocking(move || {
            bcrypt::verify(&secret, &current_for_verify).unwrap_or(false)
        })
        .await?;
        ensure!(
            matches,
            "This account is bound to another device; ask the room owner to reset it"
        );
        let unchanged = {
            let hub = server.lock_hub();
            hub.store.lan_device_hash(identity)? == current
        };
        if unchanged {
            return Ok(true);
        }
    }
    anyhow::bail!("Device binding changed concurrently; retry the connection")
}

pub(super) async fn serve(
    socket: TcpStream,
    address: SocketAddr,
    preauth: AdmissionPermit,
    tls: TlsAcceptor,
    server: Arc<Server>,
) -> Result<()> {
    socket.set_nodelay(true)?;
    let mut stream = timeout(server.tls_handshake_timeout, tls.accept(socket))
        .await
        .context("TLS 握手超时")??;
    let request = timeout(server.login_frame_timeout, read_message(&mut stream))
        .await
        .context("认证消息超时")??;

    let init = server.clone();
    let auth = spawn_blocking(move || {
        ensure!(
            request.command_id.len() <= MAX_COMMAND_ID_BYTES,
            Rejected("Command ID is too large")
        );
        match request.kind.as_str() {
            "login" => (),
            "register" => {
                return Err(Rejected(
                    "Password registration has been removed; use username and user code",
                )
                .into());
            }
            "login_auth" => {
                return Err(Rejected(
                    "Password login has been removed; use username and user code",
                )
                .into());
            }
            _ => return Err(Rejected("Expected login message").into()),
        }
        let admin =
            !init.admin_code.is_empty() && request.user_code.eq_ignore_ascii_case(&init.admin_code);
        let bootstrap = admin && address.ip().is_loopback();
        if admin && let Some(token) = &init.host_token {
            ensure!(
                bootstrap
                    && bool::from(
                        token
                            .as_bytes()
                            .ct_eq(request.host_session_token.as_bytes())
                    ),
                Rejected("该用户代码用于本机房主，请使用其他用户代码")
            );
        }
        let identity = init
            .lock_hub()
            .store
            .lan_identity(&request.username, &request.user_code)?;
        let capabilities = [
            ROOM_PASSWORD,
            HEARTBEAT,
            LAN_HISTORY_PAGES,
            LAN_ROOM_ROLES,
            LAN_DIRECTORY_PAGE,
            LAN_JOIN_CODE,
            E2EE_GROUP_TEXT,
            E2EE_DM_TEXT,
        ]
        .into_iter()
        .filter(|supported| {
            request
                .capabilities
                .iter()
                .any(|offered| offered == supported)
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
        let heartbeat = wants_heartbeat(&request);
        let (identity, device_hash) = identity;
        Ok((
            identity,
            device_hash,
            request.device_secret.clone(),
            request.join_code.clone(),
            admin,
            bootstrap,
            capabilities,
            heartbeat,
        ))
    })
    .await?;
    let (
        identity,
        device_hash,
        device_secret,
        join_code,
        admin,
        bootstrap,
        capabilities,
        heartbeat,
    ) = match auth {
        Ok(auth) => auth,
        Err(error) => {
            return send(
                &mut stream,
                &Message {
                    kind: "login_error".into(),
                    content: reason(&error, "Connection identity failed").into(),
                    ..Message::default()
                },
            )
            .await;
        }
    };

    // 设备绑定校验要算一次 bcrypt：在 hub 锁外、阻塞线程池上执行，受全局名额与来源封禁限制。
    let device_check = match server
        .device_auth
        .verify(address.ip(), device_hash, device_secret.clone())
        .await
    {
        Ok(check) => check,
        Err(error) => {
            return send(
                &mut stream,
                &Message {
                    kind: "login_error".into(),
                    content: reason(&error, "Connection identity failed").into(),
                    ..Message::default()
                },
            )
            .await;
        }
    };

    let manual_approval = server.lock_hub().join.manual_approval;
    let admission = entry(bootstrap, device_check, &join_code, manual_approval);
    match admission {
        Entry::Admitted | Entry::Approval => (),
        Entry::JoinCode => {
            if let Some(rejection) = join_code_rejection(&server, address.ip(), &join_code) {
                return send(&mut stream, &rejection).await;
            }
        }
        Entry::CodeRequired => {
            return send(
                &mut stream,
                &login_error("A join code is required to enter this room", 0),
            )
            .await;
        }
    }

    if admission == Entry::Approval {
        let (id, decision) = server.lock_hub().request_approval(&identity);
        let mut incoming = [0];
        let outcome = async {
            send(
                &mut stream,
                &Message {
                    kind: "login_pending".into(),
                    seconds_left: APPROVAL_TIMEOUT.as_secs() as i64,
                    message_id: id.clone(),
                    content: "Waiting for the room owner to approve this connection".into(),
                    ..Message::default()
                },
            )
            .await?;
            tokio::select! {
                result = timeout(APPROVAL_TIMEOUT, decision) => Ok(match result {
                    Ok(Ok(true)) => None,
                    Ok(Ok(false)) => Some("The room owner declined this connection"),
                    _ => Some("The room owner did not approve the connection in time"),
                }),
                result = stream.read(&mut incoming) => {
                    result?;
                    Err(anyhow::anyhow!("连接在审批期间关闭或提前发送了请求"))
                },
            }
        }
        .await;
        server.lock_hub().expire_approval(&id);
        if let Some(content) = outcome? {
            return send(
                &mut stream,
                &Message {
                    kind: "login_error".into(),
                    content: content.into(),
                    ..Message::default()
                },
            )
            .await;
        }
    }

    let device_bound = match bind_approved_device(
        &server,
        &identity,
        &device_secret,
        device_check == DeviceCheck::Verified,
    )
    .await
    {
        Ok(device_bound) => device_bound,
        Err(error) => {
            return send(
                &mut stream,
                &Message {
                    kind: "login_error".into(),
                    content: reason(&error, "Approved connection could not be completed").into(),
                    ..Message::default()
                },
            )
            .await;
        }
    };
    let Ok(_session_slot) = server.sessions.clone().try_acquire_owned() else {
        return send(
            &mut stream,
            &Message {
                kind: "login_error".into(),
                content: "服务器当前在线人数已满，请稍后再试".into(),
                ..Message::default()
            },
        )
        .await;
    };
    drop(preauth);

    let id = Uuid::new_v4();
    let (tx, mut outgoing) = mpsc::channel(256);
    let (close, closed) = oneshot::channel();
    let (mut reader, mut writer) = tokio::io::split(stream);
    // 弱引用，避免 Hub 移除该会话后发送端仍被心跳回复持有。
    let heartbeat_reply = tx.downgrade();
    let register = server.clone();
    let initial = spawn_blocking(move || {
        let mut hub = register.lock_hub();
        let welcomes = hub.store.pending_lan_welcomes(&identity.code)?;
        // 未绑定设备的旧客户端仍可登录，但不会取走按用户代码即可猜到的离线私信。
        let backlog = if device_bound {
            hub.store.take_lan_private(&identity)?
        } else {
            Vec::new()
        };
        // 未绑定会话只能读到登录之后的私聊历史，否则扣留的离线私信会经由历史记录泄露。
        let login_floor: i64 = hub.store.0.query_row(
            "SELECT COALESCE(MAX(id), 0) FROM chat_messages",
            [],
            |row| row.get(0),
        )?;
        let muted = hub.store.is_lan_muted(&identity.code)?;
        let capabilities_set = capabilities.iter().cloned().collect::<HashSet<_>>();
        let room_roles = capabilities
            .iter()
            .any(|capability| capability == LAN_ROOM_ROLES);
        let mut initial = vec![Message {
            kind: "login_ok".into(),
            username: identity.username.clone(),
            user_code: identity.display_code.clone(),
            is_admin: admin,
            content: "Login successful".into(),
            capabilities,
            ..Message::default()
        }];
        initial.extend(backlog);
        initial.extend(welcomes);
        if admin && capabilities_set.contains(LAN_JOIN_CODE) {
            initial.push(hub.join_state(Instant::now()));
        }
        hub.register(
            id,
            Peer {
                identity,
                admin,
                room_roles,
                send: tx,
                close,
                muted,
                device_bound,
                login_floor,
                attachment_session: Uuid::new_v4(),
                room: LOBBY.into(),
                capabilities: capabilities_set.clone(),
            },
        );
        Ok::<_, anyhow::Error>(initial)
    })
    .await??;

    let receive = async {
        let mut normal = Budget::new(16.0, 8.0);
        let mut transfer = Budget::new(4.0 * 1024.0 * 1024.0, 32.0 * 1024.0 * 1024.0);
        loop {
            let request = match timeout(read_timeout(heartbeat), read_lan_command(&mut reader))
                .await
                .context("客户端读取超时")?
            {
                Ok(message) => message,
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(error) => return Err(error.into()),
            };
            if request.kind == "quit" {
                return Ok(());
            }
            if heartbeat && request.kind == "ping" {
                if let Some(reply) = heartbeat_reply.upgrade() {
                    let _ = reply.try_send(pong());
                }
                continue;
            }
            let allowed = match (request.kind.as_str(), request.crypto.is_some()) {
                ("attachment.chunk" | "attachment.download", _) => {
                    let delay = transfer.delay(MAX_FRAME_BYTES as f64);
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    true
                }
                (
                    "attachment.init"
                    | "attachment.resume"
                    | "attachment.commit"
                    | "history_request"
                    | "mls.key_package.publish"
                    | "mls.key_package.fetch"
                    | "mls.group.create"
                    | "mls.group.proposal"
                    | "mls.group.commit"
                    | "mls.group.welcome"
                    | "mls.group.welcome.accept"
                    | "mls.group.sync"
                    | "mls.group.rejoin_request",
                    _,
                )
                | ("chat" | "private_chat", true) => {
                    // A single upload sends several control frames in succession.
                    // Pace them at the normal rate so a busy connection can finish the upload.
                    let delay = normal.delay(1.0);
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    true
                }
                _ => normal.allow(),
            };
            let state = server.clone();
            spawn_blocking(move || {
                let mut hub = state.lock_hub();
                let result = if allowed {
                    hub.command(id, &request)
                } else {
                    Err(Rejected("Rate limit exceeded; please slow down").into())
                };
                if let Err(error) = result {
                    if let Some(stale) = error.downcast_ref::<crate::mls_store::StaleEpoch>() {
                        hub.error_stale_epoch(id, &request, stale.current);
                    } else {
                        hub.error(id, &request, reason(&error, "局域网命令处理失败"));
                    }
                }
            })
            .await?;
        }
    };
    let transmit = async {
        for message in initial {
            send(&mut writer, &message).await?;
        }
        while let Some(message) = outgoing.recv().await {
            send(&mut writer, &message).await?;
        }
        Ok(())
    };
    let result = tokio::select! {
        result = receive => result,
        result = transmit => result,
        () = async { if closed.await.is_err() { pending().await } } => Ok(()),
    };
    server.lock_hub().remove(id, true);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn source() -> IpAddr {
        "192.168.1.9".parse().unwrap()
    }

    #[tokio::test]
    async fn submitted_secret_does_not_verify_an_unbound_account() {
        let auth = DeviceAuth::new(DeviceAuthLimits::default());
        let check = auth
            .verify(source(), String::new(), "client-made-secret".into())
            .await
            .unwrap();
        assert_eq!(check, DeviceCheck::Unbound);
        for manual in [true, false] {
            for code in ["", "ab3d"] {
                assert_ne!(entry(false, check, code, manual), Entry::Admitted);
            }
        }
    }

    #[tokio::test]
    async fn only_the_stored_secret_verifies_a_bound_account() {
        let auth = DeviceAuth::new(DeviceAuthLimits::default());
        let hash = password_hash("device-secret").unwrap();
        let verified = auth
            .verify(source(), hash.clone(), "device-secret".into())
            .await
            .unwrap();
        assert_eq!(verified, DeviceCheck::Verified);
        assert_eq!(entry(false, verified, "", false), Entry::Admitted);
        assert!(
            auth.verify(source(), hash.clone(), "other-secret".into())
                .await
                .is_err()
        );
        assert!(auth.verify(source(), hash, String::new()).await.is_err());
    }

    #[test]
    fn code_less_login_follows_the_manual_approval_setting() {
        let unbound = DeviceCheck::Unbound;
        assert_eq!(entry(false, unbound, "", true), Entry::Approval);
        assert_eq!(entry(false, unbound, "  ", true), Entry::Approval);
        assert_eq!(entry(false, unbound, "", false), Entry::CodeRequired);
        assert_eq!(entry(false, unbound, "ab3d", true), Entry::JoinCode);
        assert_eq!(entry(false, unbound, "ab3d", false), Entry::JoinCode);
    }

    #[test]
    fn local_host_bootstrap_skips_admission() {
        assert_eq!(
            entry(true, DeviceCheck::Unbound, "", false),
            Entry::Admitted
        );
    }

    #[test]
    fn kicked_or_reset_device_is_unbound_again() {
        let root = std::env::temp_dir().join(format!("lan-reset-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open_lan(&root.join("chat.db")).unwrap();
        let (identity, hash) = store.lan_identity("Alice", "ALICE1").unwrap();
        assert!(hash.is_empty(), "a new account has no bound device");
        store.ensure_lan_account(&identity).unwrap();
        assert!(
            store
                .bind_lan_device_if_empty(&identity, &password_hash("device-secret").unwrap())
                .unwrap()
        );
        let (_, bound) = store.lan_identity("Alice", "ALICE1").unwrap();
        assert!(verify_device_binding(&bound, "device-secret").is_ok());

        store.reset_lan_device(&identity.code).unwrap();
        let (_, after_reset) = store.lan_identity("Alice", "ALICE1").unwrap();
        assert!(after_reset.is_empty(), "reset clears the stored hash");
        let _ = std::fs::remove_dir_all(root);
    }
}
