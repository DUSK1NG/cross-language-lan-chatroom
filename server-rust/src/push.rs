use std::{
    fs,
    io::{BufReader, Cursor},
    path::Path,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{SyncSender, sync_channel},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use lan_chat_protocol::Message;
use ring::{
    rand::SystemRandom,
    signature::{RSA_PKCS1_SHA256, RsaKeyPair},
};
use rusqlite::{Connection, OpenFlags, params};
use serde::Deserialize;
use serde_json::{Value, json};
use ureq::{
    Agent,
    http::{StatusCode, Uri},
};

use crate::store::Rejected;

const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const RELAY_PROJECT: &str = "lan-chat-9125d";
const MAX_RESPONSE: u64 = 16 * 1024;
const MAX_TOKENS_PER_ACCOUNT: i64 = 8;
const PUSH_WORKERS: usize = 4;

pub struct Push(SyncSender<Notification>);

struct Notification {
    recipient: String,
    sender: String,
    message_id: String,
    group_id: Option<String>,
}

#[derive(Deserialize)]
struct Credentials {
    #[serde(rename = "type")]
    kind: String,
    project_id: String,
    client_email: String,
    private_key: String,
}

#[derive(Deserialize)]
struct AccessToken {
    access_token: String,
    expires_in: i64,
}

enum TokenSigner {
    Rsa { email: String, key: Box<RsaKeyPair> },
    #[cfg(test)]
    TestStatic,
}

enum SendOutcome {
    Delivered,
    DeadToken,
    Unauthorized,
}

struct Gateway {
    client: Agent,
    signer: TokenSigner,
    token_url: String,
    send_url: String,
    relay_secret: Option<String>,
    token: Mutex<Option<(i64, String)>>,
}

impl Push {
    pub fn start(
        store: &Connection,
        database: &Path,
        account: &Path,
        relay: Option<(&str, &Path)>,
    ) -> Result<Self> {
        let gateway = Arc::new(Gateway::open(account, relay)?);
        migrate(store)?;
        let db = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "foreign_keys", "ON")?;
        let sender = spawn_workers(
            Arc::new(Mutex::new(db)),
            PUSH_WORKERS,
            move |message, token| gateway.send(message, token),
        )?;
        Ok(Self(sender))
    }

    pub fn register(store: &Connection, code: &str, request: &Message) -> Result<()> {
        let token = &request.content;
        ensure!(
            (32..=4096).contains(&token.len())
                && token
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b":_-".contains(&byte)),
            Rejected("系统推送注册令牌格式无效")
        );
        if request.enabled {
            store.execute(
                "INSERT INTO online_push_devices (token,user_code,updated_at) VALUES (?1,?2,?3)
                 ON CONFLICT(token) DO UPDATE SET user_code=excluded.user_code, updated_at=excluded.updated_at",
                params![token, code, Utc::now().timestamp_millis()],
            )?;
            store.execute(
                "DELETE FROM online_push_devices WHERE user_code=?1 AND token NOT IN (
                    SELECT token FROM online_push_devices WHERE user_code=?1
                    ORDER BY updated_at DESC, rowid DESC LIMIT ?2
                 )",
                params![code, MAX_TOKENS_PER_ACCOUNT],
            )?;
        } else {
            delete_token(store, token, code)?;
        }
        Ok(())
    }

    pub fn notify(&self, recipient: &str, sender: &str, message_id: &str) {
        self.enqueue(recipient, sender, message_id, None);
    }

    pub fn notify_group(&self, recipient: &str, sender: &str, message_id: &str, group: &str) {
        self.enqueue(recipient, sender, message_id, Some(group));
    }

    fn enqueue(&self, recipient: &str, sender: &str, message_id: &str, group: Option<&str>) {
        if self
            .0
            .try_send(Notification {
                recipient: recipient.into(),
                sender: sender.into(),
                message_id: message_id.into(),
                group_id: group.map(str::to_owned),
            })
            .is_err()
        {
            eprintln!("FCM notification queue unavailable");
        }
    }
}

impl Gateway {
    fn open(account: &Path, relay: Option<(&str, &Path)>) -> Result<Self> {
        let credentials: Credentials =
            serde_json::from_slice(&fs::read(account)?).context("解析 Firebase 服务账号 JSON")?;
        let project = credentials.project_id;
        ensure!(
            credentials.kind == "service_account"
                && !credentials.client_email.is_empty()
                && (6..=30).contains(&project.len())
                && project.as_bytes()[0].is_ascii_lowercase()
                && project
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
                && !project.ends_with('-'),
            "Firebase 服务账号的 type、project_id 或 client_email 无效"
        );
        let pem = rustls_pemfile::pkcs8_private_keys(&mut BufReader::new(Cursor::new(
            credentials.private_key,
        )))
        .next()
        .transpose()?
        .context("Firebase private_key 须为 PKCS#8 PEM")?;
        let key = RsaKeyPair::from_pkcs8(pem.secret_pkcs8_der())
            .map_err(|error| anyhow::anyhow!("Firebase private_key 须为 RSA：{error}"))?;
        let (token_url, send_url, relay_secret) = if let Some((origin, secret_file)) = relay {
            let uri: Uri = origin.parse().context("解析 FCM 中继地址")?;
            ensure!(
                uri.scheme_str() == Some("https")
                    && uri.host().is_some()
                    && uri
                        .authority()
                        .is_some_and(|authority| !authority.as_str().contains('@'))
                    && (uri.path().is_empty() || uri.path() == "/")
                    && uri.query().is_none()
                    && !origin.contains('#'),
                "FCM 中继地址须为 HTTPS origin"
            );
            ensure!(
                project == RELAY_PROJECT,
                "FCM 中继要求 Firebase 项目 {RELAY_PROJECT}"
            );
            let raw = fs::read_to_string(secret_file)?;
            let secret = raw.trim();
            ensure!(
                (32..=256).contains(&secret.len())
                    && secret.bytes().all(|byte| byte.is_ascii_graphic()),
                "FCM 中继密钥须为 32–256 个可见 ASCII 字符"
            );
            let origin = origin.trim_end_matches('/');
            (
                format!("{origin}/token"),
                format!("{origin}/messages:send"),
                Some(secret.into()),
            )
        } else {
            (
                TOKEN_URL.into(),
                format!("https://fcm.googleapis.com/v1/projects/{project}/messages:send"),
                None,
            )
        };
        let client = Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        Ok(Self {
            client,
            signer: TokenSigner::Rsa {
                email: credentials.client_email,
                key: Box::new(key),
            },
            token_url,
            send_url,
            relay_secret,
            token: Mutex::new(None),
        })
    }

    #[cfg(test)]
    fn for_test(token_url: String, send_url: String, initial: Option<(i64, String)>) -> Self {
        let client = Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            client,
            signer: TokenSigner::TestStatic,
            token_url,
            send_url,
            relay_secret: None,
            token: Mutex::new(initial),
        }
    }

    fn access_token(&self) -> Result<String> {
        let mut guard = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Utc::now().timestamp();
        if let Some((expiry, token)) = guard.as_ref()
            && now + 30 < *expiry
        {
            return Ok(token.clone());
        }
        let assertion = match &self.signer {
            TokenSigner::Rsa { email, key } => {
                let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
                let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json!({
                    "iss": email, "aud": TOKEN_URL, "iat": now, "exp": now + 3600,
                    "scope": "https://www.googleapis.com/auth/firebase.messaging"
                }))?);
                let mut assertion = format!("{header}.{payload}");
                let mut signature = vec![0; key.public().modulus_len()];
                key.sign(
                    &RSA_PKCS1_SHA256,
                    &SystemRandom::new(),
                    assertion.as_bytes(),
                    &mut signature,
                )
                .map_err(|_| anyhow::anyhow!("签署 Firebase OAuth JWT 失败"))?;
                assertion.push('.');
                assertion.push_str(&URL_SAFE_NO_PAD.encode(signature));
                assertion
            }
            #[cfg(test)]
            TokenSigner::TestStatic => "test-jwt".into(),
        };
        let mut request = self.client.post(&self.token_url);
        if let Some(secret) = &self.relay_secret {
            request = request.header("X-Relay-Secret", secret);
        }
        let mut response = request.send_form([
            ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
            ("assertion", assertion.as_str()),
        ])?;
        ensure!(
            response.status() == StatusCode::OK,
            "FCM OAuth HTTP {}",
            response.status().as_u16()
        );
        let token: AccessToken = response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE)
            .read_json()?;
        ensure!(
            !token.access_token.is_empty() && (1..=3600).contains(&token.expires_in),
            "FCM OAuth 响应无效"
        );
        let value = token.access_token;
        *guard = Some((now + token.expires_in, value.clone()));
        Ok(value)
    }

    fn invalidate_token(&self, stale: &str) {
        let mut guard = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.as_ref().is_some_and(|(_, current)| current == stale) {
            *guard = None;
        }
    }

    fn send(&self, message: &Notification, token: &str) -> Result<bool> {
        let mut bearer = self.access_token()?;
        for attempt in 0..2 {
            match self.send_once(message, token, &bearer)? {
                SendOutcome::Delivered => return Ok(false),
                SendOutcome::DeadToken => return Ok(true),
                SendOutcome::Unauthorized if attempt == 0 => {
                    self.invalidate_token(&bearer);
                    bearer = self.access_token()?;
                }
                SendOutcome::Unauthorized => bail!("FCM HTTP 401"),
            }
        }
        unreachable!("loop returns on attempt 1")
    }

    fn send_once(&self, message: &Notification, token: &str, bearer: &str) -> Result<SendOutcome> {
        let authorization = format!("Bearer {bearer}");
        let mut request = self
            .client
            .post(&self.send_url)
            .header("Authorization", authorization);
        if let Some(secret) = &self.relay_secret {
            request = request.header("X-Relay-Secret", secret);
        }
        let data = match &message.group_id {
            Some(group_id) => json!({
                "type": "group_message", "recipient": message.recipient,
                "groupId": group_id, "senderUserCode": message.sender, "messageId": message.message_id
            }),
            None => {
                json!({"type": "direct_message", "recipient": message.recipient, "sender": message.sender, "message_id": message.message_id})
            }
        };
        let mut response = request.send_json(json!({"message": {
            "token": token,
            "data": data,
            "android": {"priority": "HIGH", "ttl": "300s"}
        }}))?;
        let status = response.status();
        if status == StatusCode::OK {
            return Ok(SendOutcome::Delivered);
        }
        if status == StatusCode::UNAUTHORIZED {
            return Ok(SendOutcome::Unauthorized);
        }
        if matches!(status, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND) {
            let result: Value = response
                .body_mut()
                .with_config()
                .limit(MAX_RESPONSE)
                .read_json()?;
            if dead_token(status, &result) {
                return Ok(SendOutcome::DeadToken);
            }
        }
        bail!("FCM HTTP {}", status.as_u16())
    }
}

fn spawn_workers<F>(
    db: Arc<Mutex<Connection>>,
    worker_count: usize,
    send: F,
) -> Result<SyncSender<Notification>>
where
    F: Fn(&Notification, &str) -> Result<bool> + Send + Sync + 'static,
{
    let (sender, receiver) = sync_channel::<Notification>(256);
    let receiver = Arc::new(Mutex::new(receiver));
    let send = Arc::new(send);
    for index in 0..worker_count.max(1) {
        let receiver = Arc::clone(&receiver);
        let db = Arc::clone(&db);
        let send = Arc::clone(&send);
        thread::Builder::new()
            .name(format!("fcm-{index}"))
            .spawn(move || {
                loop {
                    let message = {
                        let guard = receiver.lock().unwrap_or_else(PoisonError::into_inner);
                        guard.recv()
                    };
                    let Ok(message) = message else {
                        break;
                    };
                    if let Err(error) = deliver_concurrent(&db, &message, |tok| send(&message, tok))
                    {
                        eprintln!("FCM notification failed: {error:#}");
                    }
                }
            })?;
    }
    Ok(sender)
}

fn migrate(store: &Connection) -> Result<()> {
    store.execute_batch(
        "CREATE TABLE IF NOT EXISTS online_push_devices (token TEXT PRIMARY KEY, user_code TEXT NOT NULL, updated_at INTEGER NOT NULL DEFAULT 0);
         CREATE INDEX IF NOT EXISTS idx_online_push_devices_user ON online_push_devices(user_code);",
    )?;
    let migrated: bool = store.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('online_push_devices') WHERE name='updated_at')",
        [],
        |row| row.get(0),
    )?;
    if !migrated {
        // 旧表的存量行没有注册时间，记为 0：超出上限时按插入顺序最先淘汰。
        store.execute_batch(
            "ALTER TABLE online_push_devices ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    Ok(())
}

fn lookup_tokens(store: &Connection, message: &Notification) -> Result<Vec<String>> {
    let mut statement = store.prepare(
        "SELECT token FROM online_push_devices WHERE user_code=?1 AND (?2 IS NULL OR EXISTS (
            SELECT 1 FROM online_group_members g JOIN chat_messages c
              ON c.kind='online_group' AND c.conversation_key=g.group_id AND c.id>g.joined_after
            WHERE g.user_code=?1 AND g.group_id=?2 AND c.sender_code=?3 AND c.message_id=?4 AND c.recalled=0
         ))",
    )?;
    Ok(statement
        .query_map(
            params![
                message.recipient,
                message.group_id,
                message.sender,
                message.message_id
            ],
            |row| row.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 并发安全投递：查表与删失效令牌时才短持数据库锁，HTTP 发送完全在锁外执行。
fn deliver_concurrent(
    db: &Mutex<Connection>,
    message: &Notification,
    mut send: impl FnMut(&str) -> Result<bool>,
) -> Result<()> {
    let tokens = {
        let store = db.lock().unwrap_or_else(PoisonError::into_inner);
        lookup_tokens(&store, message)?
    };
    for token in tokens {
        match send(&token) {
            Ok(true) => {
                let store = db.lock().unwrap_or_else(PoisonError::into_inner);
                delete_token(&store, &token, &message.recipient)?;
            }
            Ok(false) => {}
            Err(error) => eprintln!("FCM push failed: {error:#}"),
        }
    }
    Ok(())
}

/// 逐个令牌发送；`send` 返回 true 表示 FCM 判定该令牌失效，随即删除。
#[cfg(test)]
fn deliver(
    store: &Connection,
    message: &Notification,
    mut send: impl FnMut(&str) -> Result<bool>,
) -> Result<()> {
    for token in lookup_tokens(store, message)? {
        match send(&token) {
            Ok(true) => delete_token(store, &token, &message.recipient)?,
            Ok(false) => {}
            Err(error) => eprintln!("FCM push failed: {error:#}"),
        }
    }
    Ok(())
}

/// FCM 判定令牌已注销（404 UNREGISTERED）或格式无效（400 INVALID_ARGUMENT）。
fn dead_token(status: StatusCode, body: &Value) -> bool {
    let code = match status {
        StatusCode::NOT_FOUND => "UNREGISTERED",
        StatusCode::BAD_REQUEST => "INVALID_ARGUMENT",
        _ => return false,
    };
    body.pointer("/error/details")
        .and_then(Value::as_array)
        .is_some_and(|details| {
            details.iter().any(|detail| {
                detail["@type"] == "type.googleapis.com/google.firebase.fcm.v1.FcmError"
                    && detail["errorCode"] == code
            })
        })
}

fn delete_token(store: &Connection, token: &str, code: &str) -> Result<()> {
    store.execute(
        "DELETE FROM online_push_devices WHERE token=? AND user_code=?",
        params![token, code],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::store::Store;

    /// 测试用临时目录。drop 时递归删除。
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("lan-chat-push-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).expect("临时目录");
            Self(path)
        }

        fn db(&self) -> PathBuf {
            self.0.join("chat.db")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    fn open(dir: &TempDir) -> Store {
        let store = Store::open(&dir.db()).expect("打开数据库");
        migrate(&store.0).expect("推送表迁移");
        store
    }

    fn token(index: usize) -> String {
        format!("token-{index:02}-{}", "x".repeat(32))
    }

    fn register(store: &Store, code: &str, token: &str) {
        let request = Message {
            content: token.into(),
            enabled: true,
            ..Message::default()
        };
        Push::register(&store.0, code, &request).expect("注册令牌");
    }

    fn tokens(store: &Store, code: &str) -> Vec<String> {
        let mut statement = store
            .0
            .prepare("SELECT token FROM online_push_devices WHERE user_code=? ORDER BY token")
            .expect("查询");
        statement
            .query_map([code], |row| row.get(0))
            .expect("查询")
            .collect::<rusqlite::Result<_>>()
            .expect("读取")
    }

    fn direct(recipient: &str) -> Notification {
        Notification {
            recipient: recipient.into(),
            sender: "sender".into(),
            message_id: "m1".into(),
            group_id: None,
        }
    }

    #[test]
    fn registering_a_ninth_token_drops_the_oldest() {
        let dir = TempDir::new();
        let store = open(&dir);
        for index in 0..8 {
            register(&store, "alice", &token(index));
        }
        // 等过一毫秒，让重新注册的 token(0) 的 updated_at 严格大于其余令牌。
        thread::sleep(Duration::from_millis(2));
        register(&store, "alice", &token(0));
        register(&store, "alice", &token(8));
        let mut kept = vec![token(0)];
        kept.extend((2..9).map(token));
        assert_eq!(tokens(&store, "alice"), kept);
    }

    #[test]
    fn bad_request_payload_error_keeps_the_token() {
        let dir = TempDir::new();
        let store = open(&dir);
        register(&store, "alice", &token(0));
        let payload = json!({"error": {"code": 400, "status": "INVALID_ARGUMENT", "details": [{
            "@type": "type.googleapis.com/google.rpc.BadRequest",
            "fieldViolations": [{"field": "message.data[0].value", "description": "Invalid value"}]
        }]}});
        deliver(&store.0, &direct("alice"), |_| {
            Ok(dead_token(StatusCode::BAD_REQUEST, &payload))
        })
        .expect("发送");
        assert_eq!(tokens(&store, "alice"), vec![token(0)]);
    }

    #[test]
    fn invalid_argument_from_fcm_deletes_the_token() {
        let dir = TempDir::new();
        let store = open(&dir);
        register(&store, "alice", &token(0));
        register(&store, "alice", &token(1));
        let invalid = json!({"error": {"code": 400, "status": "INVALID_ARGUMENT", "details": [
            {"@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", "errorCode": "INVALID_ARGUMENT"}
        ]}});
        deliver(&store.0, &direct("alice"), |sent| {
            Ok(sent == token(0) && dead_token(StatusCode::BAD_REQUEST, &invalid))
        })
        .expect("发送");
        assert_eq!(tokens(&store, "alice"), vec![token(1)]);
    }

    #[test]
    fn legacy_table_gains_updated_at_and_reopens_cleanly() {
        let dir = TempDir::new();
        {
            let store = Store::open(&dir.db()).expect("打开数据库");
            store
                .0
                .execute_batch(
                    "CREATE TABLE online_push_devices (token TEXT PRIMARY KEY, user_code TEXT NOT NULL);",
                )
                .expect("旧表");
            store
                .0
                .execute(
                    "INSERT INTO online_push_devices (token,user_code) VALUES (?,?)",
                    params![token(0), "alice"],
                )
                .expect("存量行");
            migrate(&store.0).expect("迁移");
            migrate(&store.0).expect("重复迁移");
        }
        let store = open(&dir);
        let updated_at: i64 = store
            .0
            .query_row(
                "SELECT updated_at FROM online_push_devices WHERE token=?",
                [token(0)],
                |row| row.get(0),
            )
            .expect("存量行保留");
        assert_eq!(updated_at, 0);
        for index in 1..9 {
            register(&store, "alice", &token(index));
        }
        assert_eq!(
            tokens(&store, "alice"),
            (1..9).map(token).collect::<Vec<_>>()
        );
    }

    #[test]
    fn token_rebinds_to_the_new_account() {
        let dir = TempDir::new();
        let store = open(&dir);
        register(&store, "alice", &token(0));
        register(&store, "bob", &token(0));
        assert!(tokens(&store, "alice").is_empty());
        let mut sent = Vec::new();
        for recipient in ["alice", "bob"] {
            deliver(&store.0, &direct(recipient), |token| {
                sent.push((recipient, token.to_owned()));
                Ok(false)
            })
            .expect("发送");
        }
        assert_eq!(sent, vec![("bob", token(0))]);
    }

    fn read_http_request(stream: &mut std::net::TcpStream) -> String {
        use std::io::Read;

        let mut raw = Vec::new();
        let mut chunk = [0u8; 1024];
        let header_end = loop {
            let n = stream.read(&mut chunk).expect("read header");
            assert!(n > 0, "unexpected EOF reading HTTP headers");
            raw.extend_from_slice(&chunk[..n]);
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8_lossy(&raw[..header_end]);
        let content_length: usize = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse().ok())
                    .flatten()
            })
            .unwrap_or(0);
        while raw.len() < header_end + content_length {
            let n = stream.read(&mut chunk).expect("read body");
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..n]);
        }
        String::from_utf8_lossy(&raw).into_owned()
    }

    #[test]
    fn unauthorized_fcm_response_refreshes_token_and_retries_once() {
        use std::{
            io::Write,
            net::{Shutdown, TcpListener},
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
        };

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("addr");
        let token_hits = Arc::new(AtomicUsize::new(0));
        let send_hits = Arc::new(AtomicUsize::new(0));
        let t_hits = token_hits.clone();
        let s_hits = send_hits.clone();
        let server = thread::spawn(move || {
            for stream in listener.incoming().take(3) {
                let mut stream = stream.expect("accept");
                let req = read_http_request(&mut stream);
                let first_line = req.lines().next().unwrap_or("");
                if first_line.starts_with("POST /token ") {
                    let count = t_hits.fetch_add(1, Ordering::SeqCst) + 1;
                    let body =
                        format!(r#"{{"access_token":"tok-refreshed-{count}","expires_in":3600}}"#);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    stream.write_all(resp.as_bytes()).expect("write token");
                } else if first_line.starts_with("POST /send ") {
                    let count = s_hits.fetch_add(1, Ordering::SeqCst) + 1;
                    let has_refreshed = req.contains("Bearer tok-refreshed-1");
                    let (status, body) = if count == 1 {
                        ("401 Unauthorized", r#"{"error":{"code":401}}"#)
                    } else if has_refreshed {
                        ("200 OK", r#"{"name":"ok"}"#)
                    } else {
                        ("401 Unauthorized", r#"{"error":{"code":401}}"#)
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    stream.write_all(resp.as_bytes()).expect("write send");
                }
                let _ = stream.flush();
                let _ = stream.shutdown(Shutdown::Write);
            }
        });

        let gateway = Gateway::for_test(
            format!("http://{addr}/token"),
            format!("http://{addr}/send"),
            Some((Utc::now().timestamp() + 3600, "tok-1".into())),
        );
        let dead = gateway
            .send(&direct("alice"), &token(0))
            .expect("401 should refresh token and succeed on retry");
        assert!(!dead);
        server.join().expect("server thread");
        assert_eq!(token_hits.load(Ordering::SeqCst), 1);
        assert_eq!(send_hits.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn persistent_401_fails_after_single_retry() {
        use std::{
            io::Write,
            net::{Shutdown, TcpListener},
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
        };

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("addr");
        let send_hits = Arc::new(AtomicUsize::new(0));
        let s_hits = send_hits.clone();
        let server = thread::spawn(move || {
            for stream in listener.incoming().take(3) {
                let mut stream = stream.expect("accept");
                let req = read_http_request(&mut stream);
                let first_line = req.lines().next().unwrap_or("");
                if first_line.starts_with("POST /token ") {
                    let body = r#"{"access_token":"tok-fresh","expires_in":3600}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    stream.write_all(resp.as_bytes()).expect("write token");
                } else {
                    s_hits.fetch_add(1, Ordering::SeqCst);
                    let body = r#"{"error":{"code":401}}"#;
                    let resp = format!(
                        "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    stream.write_all(resp.as_bytes()).expect("write send");
                }
                let _ = stream.flush();
                let _ = stream.shutdown(Shutdown::Write);
            }
        });

        let gateway = Gateway::for_test(
            format!("http://{addr}/token"),
            format!("http://{addr}/send"),
            Some((Utc::now().timestamp() + 3600, "tok-old".into())),
        );
        let err = gateway
            .send(&direct("alice"), &token(0))
            .expect_err("persistent 401 must fail after retry");
        assert!(format!("{err:#}").contains("401"));
        server.join().expect("server thread");
        assert_eq!(send_hits.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn worker_pool_delivers_concurrently_without_head_of_line_blocking() {
        use std::sync::{Arc, Mutex, mpsc};

        let dir = TempDir::new();
        let store = open(&dir);
        register(&store, "alice", &token(0));
        register(&store, "bob", &token(1));
        let db = Arc::new(Mutex::new(store.0));

        let (alice_entered_tx, alice_entered_rx) = mpsc::channel();
        let (release_alice_tx, release_alice_rx) = mpsc::channel();
        let release_alice_rx = Arc::new(Mutex::new(release_alice_rx));
        let (bob_done_tx, bob_done_rx) = mpsc::channel();

        let sender = spawn_workers(db, PUSH_WORKERS, move |notification, _tok| {
            if notification.recipient == "alice" {
                let _ = alice_entered_tx.send(());
                release_alice_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .expect("bob must finish and unblock alice");
            } else if notification.recipient == "bob" {
                let _ = bob_done_tx.send(());
            }
            Ok(false)
        })
        .expect("spawn push workers");

        sender.send(direct("alice")).expect("enqueue alice");
        alice_entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("alice started");
        sender.send(direct("bob")).expect("enqueue bob");
        bob_done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("bob must complete while alice is still blocked");
        release_alice_tx.send(()).expect("release alice");
    }
}
