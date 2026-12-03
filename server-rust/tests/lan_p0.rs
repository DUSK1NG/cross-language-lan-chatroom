use std::{fs, io, net::SocketAddr, path::Path, process::Stdio, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use lan_chat_protocol::{Message, read_message, write_message};
use rcgen::{
    CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose,
};
use rusqlite::{Connection, params};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    net::TcpStream,
    process::{Child, Command},
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    client::TlsStream,
    rustls::{ClientConfig, RootCertStore, pki_types::ServerName},
};
use uuid::Uuid;

type Peer = TlsStream<TcpStream>;

const WAIT: Duration = Duration::from_secs(6);
const OWNER_CODE: &str = "OWNER1";
const GUEST_CODE: &str = "ALICE1";
const OFFLINE_CONTENT: &str = "offline fixture for the approved device";

fn create_localhost_cert(cert_path: &Path, key_path: &Path) -> Result<()> {
    let mut params = CertificateParams::new(vec!["localhost".into(), "127.0.0.1".into()])?;
    params.distinguished_name = DistinguishedName::new();
    params
        .distinguished_name
        .push(DnType::CommonName, "LAN Chat Test");
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let key_pair = KeyPair::generate()?;
    let cert = params.self_signed(&key_pair)?;
    fs::write(key_path, key_pair.serialize_pem())?;
    fs::write(cert_path, cert.pem())?;
    Ok(())
}

async fn start_lan_server(root: &Path) -> Result<(Child, SocketAddr, TlsConnector)> {
    start_lan_server_with_args(root, &[]).await
}

async fn start_lan_server_with_args(
    root: &Path,
    extra_args: &[&str],
) -> Result<(Child, SocketAddr, TlsConnector)> {
    fs::create_dir_all(root)?;
    let cert = root.join("server.crt");
    let key = root.join("server.key");
    create_localhost_cert(&cert, &key)?;

    let mut child = Command::new(env!("CARGO_BIN_EXE_lan-chat-server"))
        .args(["--mode", "lan", "--listen", "127.0.0.1:0"])
        .arg("--db")
        .arg(root.join("chat.db"))
        .arg("--cert")
        .arg(&cert)
        .arg("--key")
        .arg(&key)
        .arg("--admin-code")
        .arg(OWNER_CODE)
        .args(extra_args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stderr = BufReader::new(child.stderr.take().context("missing stderr")?).lines();
    let address: SocketAddr = timeout(WAIT, async {
        while let Some(line) = stderr.next_line().await? {
            if let Some(address) = line.strip_prefix("listening on ") {
                return Ok::<SocketAddr, anyhow::Error>(address.parse()?);
            }
            eprintln!("{line}");
        }
        anyhow::bail!("LAN server exited before listening")
    })
    .await??;
    tokio::spawn(async move {
        while let Some(line) = stderr.next_line().await? {
            eprintln!("{line}");
        }
        Ok::<(), io::Error>(())
    });

    let mut roots = RootCertStore::empty();
    for certificate in rustls_pemfile::certs(&mut io::BufReader::new(fs::File::open(cert)?)) {
        roots.add(certificate?)?;
    }
    let connector = TlsConnector::from(Arc::new(
        ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ));
    Ok((child, address, connector))
}

async fn connect(
    connector: &TlsConnector,
    address: SocketAddr,
    username: &str,
    user_code: &str,
    device_secret: &str,
) -> Result<Peer> {
    let socket = TcpStream::connect(address).await?;
    let mut peer = connector
        .connect(ServerName::try_from("localhost")?, socket)
        .await?;
    write_message(
        &mut peer,
        &Message {
            kind: "login".into(),
            username: username.into(),
            user_code: user_code.into(),
            device_secret: device_secret.into(),
            ..Message::default()
        },
    )
    .await?;
    Ok(peer)
}

async fn connect_with_capabilities(
    connector: &TlsConnector,
    address: SocketAddr,
    username: &str,
    user_code: &str,
    device_secret: &str,
    capabilities: &[&str],
) -> Result<Peer> {
    let socket = TcpStream::connect(address).await?;
    let mut peer = connector
        .connect(ServerName::try_from("localhost")?, socket)
        .await?;
    write_message(
        &mut peer,
        &Message {
            kind: "login".into(),
            username: username.into(),
            user_code: user_code.into(),
            device_secret: device_secret.into(),
            capabilities: capabilities
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            ..Message::default()
        },
    )
    .await?;
    Ok(peer)
}

async fn expect_disconnected<R>(stream: &mut R, wait: Duration) -> Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut byte = [0];
    match timeout(wait, stream.read(&mut byte)).await {
        Ok(Ok(0)) => Ok(()),
        Ok(Err(error))
            if matches!(
                error.kind(),
                io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::UnexpectedEof
            ) =>
        {
            Ok(())
        }
        Ok(Ok(_)) => anyhow::bail!("expected preauth connection to close"),
        Ok(Err(error)) => Err(error.into()),
        Err(_) => anyhow::bail!("preauth connection was not closed promptly"),
    }
}

async fn next_message(peer: &mut Peer) -> Result<Message> {
    Ok(timeout(WAIT, read_message(peer)).await??)
}

async fn next_kind(peer: &mut Peer, kind: &str) -> Result<Message> {
    timeout(WAIT, async {
        loop {
            let message = read_message(peer).await?;
            if message.kind == kind {
                return Ok(message);
            }
        }
    })
    .await?
}

async fn wait_for_approval(owner: &mut Peer, approval_id: &str) -> Result<()> {
    timeout(WAIT, async {
        loop {
            let message = read_message(owner).await?;
            if message.kind == "connection_approval_request" && message.message_id == approval_id {
                return Ok(());
            }
        }
    })
    .await?
}

async fn approve(owner: &mut Peer, approval_id: &str) -> Result<()> {
    write_message(
        owner,
        &Message {
            kind: "admin_action".into(),
            content: "approve_connection".into(),
            message_id: approval_id.into(),
            ..Message::default()
        },
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn concurrent_approvals_bind_only_one_device() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-bind-{}", Uuid::new_v4()));
    let (mut child, address, connector) = start_lan_server(&root).await?;
    let mut owner = connect(&connector, address, "Owner", OWNER_CODE, "").await?;
    let owner_login = next_kind(&mut owner, "login_ok").await?;
    assert!(owner_login.is_admin);

    let mut device_a = connect(&connector, address, "Alice", GUEST_CODE, "device-a").await?;
    let pending_a = next_kind(&mut device_a, "login_pending").await?;
    let mut device_b = connect(&connector, address, "Alice", GUEST_CODE, "device-b").await?;
    let pending_b = next_kind(&mut device_b, "login_pending").await?;
    wait_for_approval(&mut owner, &pending_a.message_id).await?;
    wait_for_approval(&mut owner, &pending_b.message_id).await?;

    let db = Connection::open(root.join("chat.db"))?;
    db.busy_timeout(WAIT)?;
    db.execute(
        "INSERT INTO offline_messages
         (target_code,sender_username,sender_code,content,message_id,created_at)
         VALUES (?,?,?,?,?,?)",
        params![
            "alice1",
            "Sender",
            "sender",
            OFFLINE_CONTENT,
            "lan-p0-offline",
            "2026-11-28T00:00:00Z"
        ],
    )?;

    approve(&mut owner, &pending_a.message_id).await?;
    let login_a = next_message(&mut device_a).await?;
    assert_eq!(login_a.kind, "login_ok");
    let offline_a = next_kind(&mut device_a, "offline_message").await?;
    assert_eq!(offline_a.content, OFFLINE_CONTENT);

    approve(&mut owner, &pending_b.message_id).await?;
    let login_b = next_message(&mut device_b).await?;
    assert_eq!(login_b.kind, "login_error");

    let remaining: i64 = db.query_row(
        "SELECT COUNT(*) FROM offline_messages WHERE target_code=?",
        ["alice1"],
        |row| row.get(0),
    )?;
    assert_eq!(remaining, 0);

    drop((owner, device_a, device_b, db));
    child.kill().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn lan_preauth_exhaustion_preserves_existing_session_and_approval() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-preauth-{}", Uuid::new_v4()));
    let (mut child, address, connector) = start_lan_server_with_args(
        &root,
        &[
            "--lan-max-preauth",
            "2",
            "--lan-max-preauth-per-ip",
            "2",
            "--lan-tls-handshake-timeout-secs",
            "30",
            "--max-clients",
            "4",
        ],
    )
    .await?;
    let mut owner = connect(&connector, address, "Owner", OWNER_CODE, "").await?;
    next_kind(&mut owner, "login_ok").await?;

    let stalled_one = TcpStream::connect(address).await?;
    let stalled_two = TcpStream::connect(address).await?;
    let mut rejected = TcpStream::connect(address).await?;
    expect_disconnected(&mut rejected, Duration::from_secs(1)).await?;

    write_message(
        &mut owner,
        &Message {
            kind: "users_request".into(),
            ..Message::default()
        },
    )
    .await?;
    let users = next_kind(&mut owner, "users_response").await?;
    assert!(users.users.iter().any(|user| user == "Owner#OWNER1@lobby"));

    drop((stalled_one, stalled_two));
    let mut restored = timeout(WAIT, async {
        loop {
            match connect(&connector, address, "Bob", "BOB1", "device-bob").await {
                Ok(peer) => return Ok::<_, anyhow::Error>(peer),
                Err(_) => tokio::time::sleep(Duration::from_millis(25)).await,
            }
        }
    })
    .await??;
    let pending = next_kind(&mut restored, "login_pending").await?;
    wait_for_approval(&mut owner, &pending.message_id).await?;
    approve(&mut owner, &pending.message_id).await?;
    next_kind(&mut restored, "login_ok").await?;

    drop((owner, restored));
    child.kill().await?;
    child.wait().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn lan_formal_slot_is_acquired_after_approval_and_device_binding() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-session-slot-{}", Uuid::new_v4()));
    let (mut child, address, connector) = start_lan_server_with_args(
        &root,
        &[
            "--lan-max-preauth",
            "2",
            "--lan-max-preauth-per-ip",
            "2",
            "--max-clients",
            "1",
        ],
    )
    .await?;
    let mut owner = connect(&connector, address, "Owner", OWNER_CODE, "").await?;
    next_kind(&mut owner, "login_ok").await?;

    let mut guest = connect(&connector, address, "Alice", GUEST_CODE, "device-a").await?;
    let pending = next_kind(&mut guest, "login_pending").await?;
    wait_for_approval(&mut owner, &pending.message_id).await?;
    approve(&mut owner, &pending.message_id).await?;
    let full = next_message(&mut guest).await?;
    assert_eq!(full.kind, "login_error");
    assert_eq!(full.content, "服务器当前在线人数已满，请稍后再试");

    let db = Connection::open(root.join("chat.db"))?;
    db.busy_timeout(WAIT)?;
    let device_hash: String = db.query_row(
        "SELECT device_secret_hash FROM accounts WHERE normalized_code=?",
        ["alice1"],
        |row| row.get(0),
    )?;
    assert!(!device_hash.is_empty());

    write_message(
        &mut owner,
        &Message {
            kind: "users_request".into(),
            ..Message::default()
        },
    )
    .await?;
    let users = next_kind(&mut owner, "users_response").await?;
    assert!(users.users.iter().any(|user| user == "Owner#OWNER1@lobby"));

    drop((owner, guest, db));
    child.kill().await?;
    child.wait().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn lan_preauth_timeouts_release_permits() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-preauth-timeout-{}", Uuid::new_v4()));
    let (mut child, address, connector) = start_lan_server_with_args(
        &root,
        &[
            "--lan-max-preauth",
            "1",
            "--lan-max-preauth-per-ip",
            "1",
            "--lan-tls-handshake-timeout-secs",
            "1",
            "--lan-login-frame-timeout-secs",
            "1",
            "--max-clients",
            "1",
        ],
    )
    .await?;

    let mut handshake_stall = TcpStream::connect(address).await?;
    expect_disconnected(&mut handshake_stall, Duration::from_secs(3)).await?;

    let socket = TcpStream::connect(address).await?;
    let mut login_stall = connector
        .connect(ServerName::try_from("localhost")?, socket)
        .await?;
    expect_disconnected(&mut login_stall, Duration::from_secs(3)).await?;

    let mut owner = connect(&connector, address, "Owner", OWNER_CODE, "").await?;
    next_kind(&mut owner, "login_ok").await?;

    drop(owner);
    child.kill().await?;
    child.wait().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn lan_directory_page_capability_is_negotiated() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-directory-page-{}", Uuid::new_v4()));
    let (mut child, address, connector) = start_lan_server_with_args(
        &root,
        &[
            "--lan-max-preauth",
            "4",
            "--lan-max-preauth-per-ip",
            "4",
            "--max-clients",
            "4",
        ],
    )
    .await?;
    let mut owner = connect_with_capabilities(
        &connector,
        address,
        "Owner",
        OWNER_CODE,
        "",
        &[lan_chat_protocol::LAN_DIRECTORY_PAGE],
    )
    .await?;
    // The server echoes only what both sides support, so a client can rely on the handshake
    // answer instead of assuming the paging field is honoured.
    let login = next_kind(&mut owner, "login_ok").await?;
    assert!(
        login
            .capabilities
            .iter()
            .any(|capability| capability == lan_chat_protocol::LAN_DIRECTORY_PAGE)
    );

    // A paged request is answered in one bounded frame and reports whether more follow.
    write_message(
        &mut owner,
        &Message {
            kind: "rooms_request".into(),
            limit: 100,
            rooms_offset: 0,
            ..Message::default()
        },
    )
    .await?;
    let rooms = next_kind(&mut owner, "rooms_response").await?;
    assert!(rooms.room_details.len() <= 100);
    assert!(rooms.rooms.len() == rooms.room_details.len());

    drop(owner);
    child.kill().await?;
    child.wait().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn lan_rejects_invalid_admission_configuration() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-invalid-admission-{}", Uuid::new_v4()));
    fs::create_dir_all(&root)?;
    let cert = root.join("server.crt");
    let key = root.join("server.key");
    create_localhost_cert(&cert, &key)?;

    for flag in [
        "--lan-max-preauth",
        "--lan-max-preauth-per-ip",
        "--lan-tls-handshake-timeout-secs",
        "--lan-login-frame-timeout-secs",
        "--lan-auth-concurrency",
        "--lan-auth-fail-limit",
        "--lan-auth-ban-secs",
        "--lan-max-attachment-bytes",
        "--lan-max-attachment-bytes-per-user",
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lan-chat-server"));
        command
            .args(["--mode", "lan", "--listen", "127.0.0.1:0"])
            .arg("--db")
            .arg(root.join("chat.db"))
            .arg("--cert")
            .arg(&cert)
            .arg("--key")
            .arg(&key)
            .arg(flag)
            .arg("0")
            .kill_on_drop(true);
        let output = timeout(WAIT, command.output()).await??;
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("unexpected argument"), "{stderr}");
        assert!(stderr.contains("须"), "{stderr}");
    }

    fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lan_device_check_failures_ban_source_without_stalling_sessions() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-device-ban-{}", Uuid::new_v4()));
    let (mut child, address, connector) = start_lan_server_with_args(
        &root,
        &[
            "--lan-max-preauth",
            "32",
            "--lan-max-preauth-per-ip",
            "32",
            "--max-clients",
            "4",
            "--lan-auth-concurrency",
            "2",
            "--lan-auth-fail-limit",
            "2",
        ],
    )
    .await?;
    let mut owner = connect_with_capabilities(
        &connector,
        address,
        "Owner",
        OWNER_CODE,
        "",
        &[lan_chat_protocol::HEARTBEAT],
    )
    .await?;
    next_kind(&mut owner, "login_ok").await?;

    let mut alice = connect(&connector, address, "Alice", GUEST_CODE, "device-a").await?;
    let pending = next_kind(&mut alice, "login_pending").await?;
    wait_for_approval(&mut owner, &pending.message_id).await?;
    approve(&mut owner, &pending.message_id).await?;
    next_kind(&mut alice, "login_ok").await?;
    drop(alice);

    // More wrong-secret logins than the server has worker threads on CI: before the fix each
    // bcrypt ran on a tokio worker and the owner's pings stalled behind them.
    let attempts = (0..6)
        .map(|_| {
            let connector = connector.clone();
            tokio::spawn(async move {
                let mut peer = connect(&connector, address, "Alice", GUEST_CODE, "wrong").await?;
                Ok::<_, anyhow::Error>(
                    timeout(Duration::from_secs(20), read_message(&mut peer)).await??,
                )
            })
        })
        .collect::<Vec<_>>();
    let mut slowest = Duration::ZERO;
    while !attempts.iter().all(|attempt| attempt.is_finished()) {
        let started = tokio::time::Instant::now();
        write_message(
            &mut owner,
            &Message {
                kind: "ping".into(),
                ..Message::default()
            },
        )
        .await?;
        next_kind(&mut owner, "pong").await?;
        slowest = slowest.max(started.elapsed());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for attempt in attempts {
        assert_eq!(attempt.await??.kind, "login_error");
    }
    assert!(
        slowest < Duration::from_millis(200),
        "pong took {slowest:?}"
    );

    // The source is now banned: a new connection is closed before TLS, the session stays.
    let mut refused = TcpStream::connect(address).await?;
    expect_disconnected(&mut refused, Duration::from_secs(1)).await?;
    write_message(
        &mut owner,
        &Message {
            kind: "ping".into(),
            ..Message::default()
        },
    )
    .await?;
    next_kind(&mut owner, "pong").await?;

    drop(owner);
    child.kill().await?;
    child.wait().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn lan_unbound_session_reads_private_history_only_after_login() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-unbound-history-{}", Uuid::new_v4()));
    let (mut child, address, connector) = start_lan_server_with_args(
        &root,
        &[
            "--lan-max-preauth",
            "8",
            "--lan-max-preauth-per-ip",
            "8",
            "--max-clients",
            "4",
        ],
    )
    .await?;
    let mut owner = connect(&connector, address, "Owner", OWNER_CODE, "owner-device").await?;
    next_kind(&mut owner, "login_ok").await?;

    // Alice has an account but never bound a device.
    let db = Connection::open(root.join("chat.db"))?;
    db.busy_timeout(WAIT)?;
    db.execute(
        "INSERT INTO accounts (username,normalized_username,user_code,normalized_code,password_hash,created_at)
         VALUES ('Alice','alice',?,'alice1','','2026-12-01T00:00:00Z')",
        [GUEST_CODE],
    )?;

    let send = |kind: &str, target: &str, content: &str| Message {
        kind: kind.into(),
        target_user_code: target.into(),
        content: content.into(),
        message_id: Uuid::new_v4().to_string(),
        ..Message::default()
    };
    write_message(
        &mut owner,
        &send("private_chat", GUEST_CODE, "before login"),
    )
    .await?;
    next_kind(&mut owner, "private_chat").await?;
    write_message(&mut owner, &send("chat", "", "lobby before login")).await?;
    next_kind(&mut owner, "chat").await?;

    let mut alice = connect(&connector, address, "Alice", GUEST_CODE, "").await?;
    let pending = next_kind(&mut alice, "login_pending").await?;
    wait_for_approval(&mut owner, &pending.message_id).await?;
    approve(&mut owner, &pending.message_id).await?;
    next_kind(&mut alice, "login_ok").await?;
    let held: i64 = db.query_row(
        "SELECT COUNT(*) FROM offline_messages WHERE target_code='alice1'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(
        held, 1,
        "an unbound login must not take the offline message"
    );

    write_message(&mut owner, &send("private_chat", GUEST_CODE, "after login")).await?;
    assert_eq!(
        next_kind(&mut alice, "private_chat").await?.content,
        "after login"
    );

    let history = |private: bool, target: &str| Message {
        kind: "history_request".into(),
        private,
        target_user_code: target.into(),
        room: if private {
            String::new()
        } else {
            "lobby".into()
        },
        ..Message::default()
    };
    let contents = |message: Message| {
        message
            .messages
            .into_iter()
            .map(|item| item.content)
            .collect::<Vec<_>>()
    };
    write_message(&mut alice, &history(true, OWNER_CODE)).await?;
    assert_eq!(
        contents(next_kind(&mut alice, "history_response").await?),
        ["after login"]
    );
    // Channel history is not limited by the device binding.
    write_message(&mut alice, &history(false, "")).await?;
    assert!(
        contents(next_kind(&mut alice, "history_response").await?)
            .iter()
            .any(|content| content == "lobby before login")
    );

    // A bound session that logs in later still reads the whole conversation.
    drop(owner);
    let mut owner = connect(&connector, address, "Owner", OWNER_CODE, "owner-device").await?;
    next_kind(&mut owner, "login_ok").await?;
    write_message(&mut owner, &history(true, GUEST_CODE)).await?;
    assert_eq!(
        contents(next_kind(&mut owner, "history_response").await?),
        ["before login", "after login"]
    );

    drop((owner, alice, db));
    child.kill().await?;
    child.wait().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

async fn connect_with_join_code(
    connector: &TlsConnector,
    address: SocketAddr,
    (username, user_code, device_secret): (&str, &str, &str),
    join_code: &str,
) -> Result<Peer> {
    let socket = TcpStream::connect(address).await?;
    let mut peer = connector
        .connect(ServerName::try_from("localhost")?, socket)
        .await?;
    write_message(
        &mut peer,
        &Message {
            kind: "login".into(),
            username: username.into(),
            user_code: user_code.into(),
            device_secret: device_secret.into(),
            join_code: join_code.into(),
            capabilities: vec![lan_chat_protocol::LAN_JOIN_CODE.into()],
            ..Message::default()
        },
    )
    .await?;
    Ok(peer)
}

async fn owner_with_join_state(
    connector: &TlsConnector,
    address: SocketAddr,
) -> Result<(Peer, Message)> {
    let mut owner = connect_with_capabilities(
        connector,
        address,
        "Owner",
        OWNER_CODE,
        "",
        &[lan_chat_protocol::LAN_JOIN_CODE],
    )
    .await?;
    next_kind(&mut owner, "login_ok").await?;
    let state = next_kind(&mut owner, "join_code_state").await?;
    Ok((owner, state))
}

async fn owner_join_action(
    owner: &mut Peer,
    action: &str,
    enabled: bool,
    join_code: &str,
) -> Result<Message> {
    write_message(
        owner,
        &Message {
            kind: "admin_action".into(),
            content: action.into(),
            enabled,
            join_code: join_code.into(),
            ..Message::default()
        },
    )
    .await?;
    next_kind(owner, "join_code_state").await
}

#[tokio::test]
async fn code_mode_refuses_codeless_logins_but_admits_codes_and_bound_devices() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-code-mode-{}", Uuid::new_v4()));
    let (mut child, address, connector) =
        start_lan_server_with_args(&root, &["--lan-join-mode", "code"]).await?;
    let (mut owner, state) = owner_with_join_state(&connector, address).await?;
    assert!(state.join_open && !state.manual_approval);

    let carol = ("Carol", "CAROL1", "carol-device");
    let mut codeless = connect_with_join_code(&connector, address, carol, "").await?;
    let refused = next_message(&mut codeless).await?;
    assert_eq!(refused.kind, "login_error");
    assert!(refused.content.contains("join code"));

    let mut joined = connect_with_join_code(&connector, address, carol, &state.join_code).await?;
    assert_eq!(next_message(&mut joined).await?.kind, "login_ok");
    drop(joined);
    let mut returned = connect_with_join_code(&connector, address, carol, "").await?;
    assert_eq!(next_message(&mut returned).await?.kind, "login_ok");

    // The owner can still switch to manual approval at runtime.
    let state = owner_join_action(&mut owner, "join_manual_approval", true, "").await?;
    assert!(state.manual_approval);
    let dave = ("Dave", "DAVE01", "dave-device");
    let mut waiting = connect_with_join_code(&connector, address, dave, "").await?;
    assert_eq!(next_message(&mut waiting).await?.kind, "login_pending");

    drop((owner, returned, waiting));
    child.kill().await?;
    child.wait().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn unknown_join_mode_is_rejected_at_startup() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-bad-mode-{}", Uuid::new_v4()));
    assert!(
        start_lan_server_with_args(&root, &["--lan-join-mode", "anyone"])
            .await
            .is_err()
    );
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[tokio::test]
async fn bound_device_skips_approval_but_new_and_reset_devices_do_not() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-bound-{}", Uuid::new_v4()));
    let (mut child, address, connector) = start_lan_server(&root).await?;
    let mut owner = connect(&connector, address, "Owner", OWNER_CODE, "").await?;
    next_kind(&mut owner, "login_ok").await?;

    // A first login that submits its own device secret still waits for the owner.
    let mut first = connect(&connector, address, "Alice", GUEST_CODE, "device-a").await?;
    let pending = next_kind(&mut first, "login_pending").await?;
    assert!(pending.seconds_left > 0);
    wait_for_approval(&mut owner, &pending.message_id).await?;
    approve(&mut owner, &pending.message_id).await?;
    next_kind(&mut first, "login_ok").await?;
    drop(first);

    // The bound device comes back without approval; another device does not get in.
    let mut again = connect(&connector, address, "Alice", GUEST_CODE, "device-a").await?;
    assert_eq!(next_message(&mut again).await?.kind, "login_ok");
    let mut other = connect(&connector, address, "Alice", GUEST_CODE, "device-b").await?;
    assert_eq!(next_message(&mut other).await?.kind, "login_error");
    let mut stranger = connect(&connector, address, "Bob", "BOB001", "bob-device").await?;
    assert_eq!(next_message(&mut stranger).await?.kind, "login_pending");

    // Kicking resets the binding, so the same device has to be approved again.
    write_message(
        &mut owner,
        &Message {
            kind: "admin_action".into(),
            content: "kick".into(),
            target_user_code: GUEST_CODE.into(),
            ..Message::default()
        },
    )
    .await?;
    timeout(WAIT, async {
        while read_message(&mut again).await.is_ok() {}
    })
    .await?;
    let mut reset = connect(&connector, address, "Alice", GUEST_CODE, "device-a").await?;
    assert_eq!(next_message(&mut reset).await?.kind, "login_pending");

    drop((owner, reset, stranger, other));
    child.kill().await?;
    child.wait().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn join_code_admits_without_approval_and_owner_controls_it() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-join-{}", Uuid::new_v4()));
    let (mut child, address, connector) = start_lan_server(&root).await?;
    let (mut owner, state) = owner_with_join_state(&connector, address).await?;
    assert_eq!(state.join_code.len(), 4);
    assert!(state.join_open && state.manual_approval);
    assert!((1..=300).contains(&state.seconds_left));

    let carol = ("Carol", "CAROL1", "carol-device");
    let mut joined =
        connect_with_join_code(&connector, address, carol, &state.join_code.to_lowercase()).await?;
    assert_eq!(next_message(&mut joined).await?.kind, "login_ok");
    drop(joined);
    // The code bound the device, so it returns without a code.
    let mut returned = connect_with_join_code(&connector, address, carol, "").await?;
    assert_eq!(next_message(&mut returned).await?.kind, "login_ok");

    // Without a code the default is still manual approval.
    let mut waiting =
        connect_with_join_code(&connector, address, ("Dave", "DAVE01", "dave-device"), "").await?;
    assert_eq!(next_message(&mut waiting).await?.kind, "login_pending");

    let state = owner_join_action(&mut owner, "join_manual_approval", false, "").await?;
    assert!(!state.manual_approval);
    let dave = ("Dave", "DAVE01", "dave-device");
    let mut refused = connect_with_join_code(&connector, address, dave, "").await?;
    let error = next_message(&mut refused).await?;
    assert_eq!(error.kind, "login_error");
    assert!(error.content.contains("join code"));

    let state = owner_join_action(&mut owner, "join_code_open", false, "").await?;
    assert!(!state.join_open);
    let erin = ("Erin", "ERIN01", "erin-device");
    let mut closed = connect_with_join_code(&connector, address, erin, &state.join_code).await?;
    assert_eq!(next_message(&mut closed).await?.kind, "login_error");

    owner_join_action(&mut owner, "join_code_open", true, "").await?;
    let state = owner_join_action(&mut owner, "join_code_set", false, "k7m2").await?;
    assert_eq!(state.join_code, "K7M2");
    assert!(state.join_open, "setting a code keeps the entry open");
    let mut custom = connect_with_join_code(&connector, address, erin, "k7m2").await?;
    assert_eq!(next_message(&mut custom).await?.kind, "login_ok");

    let before = state.join_code;
    let state = owner_join_action(&mut owner, "join_code_refresh", false, "").await?;
    assert_ne!(state.join_code, before);

    drop((owner, returned, waiting, refused, closed, custom));
    child.kill().await?;
    child.wait().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn wrong_join_codes_lock_the_source_without_touching_bound_devices() -> Result<()> {
    let root = std::env::temp_dir().join(format!("lan-p0-join-lock-{}", Uuid::new_v4()));
    let (mut child, address, connector) = start_lan_server(&root).await?;
    let (owner, state) = owner_with_join_state(&connector, address).await?;

    let alice = ("Alice", "ALICE1", "device-a");
    let mut bound = connect_with_join_code(&connector, address, alice, &state.join_code).await?;
    assert_eq!(next_message(&mut bound).await?.kind, "login_ok");
    drop(bound);

    // "0000" can never be generated: the alphabet has no zero.
    let dave = ("Dave", "DAVE01", "dave-device");
    for left in [4, 3, 2, 1] {
        let mut peer = connect_with_join_code(&connector, address, dave, "0000").await?;
        let error = next_message(&mut peer).await?;
        assert_eq!(
            (error.kind.as_str(), error.attempts_left),
            ("login_error", left)
        );
    }
    let mut fifth = connect_with_join_code(&connector, address, dave, "0000").await?;
    let locked = next_message(&mut fifth).await?;
    assert_eq!(locked.kind, "login_error");
    assert_eq!(locked.attempts_left, 0);
    assert!((1..=60).contains(&locked.seconds_left));

    // Even the right code is refused while the source is locked.
    let mut right = connect_with_join_code(&connector, address, dave, &state.join_code).await?;
    let refused = next_message(&mut right).await?;
    assert_eq!(refused.kind, "login_error");
    assert!(refused.content.contains("Too many"));

    // The lock is separate from the device check: the bound device still gets in.
    let mut returned = connect_with_join_code(&connector, address, alice, "").await?;
    assert_eq!(next_message(&mut returned).await?.kind, "login_ok");

    drop((owner, returned));
    child.kill().await?;
    child.wait().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}
