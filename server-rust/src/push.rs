use std::{
    fs,
    io::{BufReader, Cursor},
    path::Path,
    sync::mpsc::{SyncSender, sync_channel},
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

struct Gateway {
    client: Agent,
    email: String,
    key: RsaKeyPair,
    token_url: String,
    send_url: String,
    relay_secret: Option<String>,
    token: Option<(i64, String)>,
}

impl Push {
    pub fn start(
        store: &Connection,
        database: &Path,
        account: &Path,
        relay: Option<(&str, &Path)>,
    ) -> Result<Self> {
        let mut gateway = Gateway::open(account, relay)?;
        migrate(store)?;
        let db = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let (sender, receiver) = sync_channel::<Notification>(256);
        thread::Builder::new().name("fcm".into()).spawn(move || {
            while let Ok(message) = receiver.recv() {
                if let Err(error) = gateway.notify(&db, &message) {
                    eprintln!("FCM notification failed: {error:#}");
                }
            }
        })?;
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
            email: credentials.client_email,
            key,
            token_url,
            send_url,
            relay_secret,
            token: None,
        })
    }

    fn access_token(&mut self) -> Result<&str> {
        let now = Utc::now().timestamp();
        if self
            .token
            .as_ref()
            .is_none_or(|(expiry, _)| now + 30 >= *expiry)
        {
            let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
            let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json!({
                "iss": self.email, "aud": TOKEN_URL, "iat": now, "exp": now + 3600,
                "scope": "https://www.googleapis.com/auth/firebase.messaging"
            }))?);
            let mut assertion = format!("{header}.{payload}");
            let mut signature = vec![0; self.key.public().modulus_len()];
            self.key
                .sign(
                    &RSA_PKCS1_SHA256,
                    &SystemRandom::new(),
                    assertion.as_bytes(),
                    &mut signature,
                )
                .map_err(|_| anyhow::anyhow!("签署 Firebase OAuth JWT 失败"))?;
            assertion.push('.');
            assertion.push_str(&URL_SAFE_NO_PAD.encode(signature));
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
            self.token = Some((now + token.expires_in, token.access_token));
        }
        Ok(&self.token.as_ref().expect("access token refreshed").1)
    }

    fn notify(&mut self, store: &Connection, message: &Notification) -> Result<()> {
        deliver(store, message, |token| self.send(message, token))
    }

    fn send(&mut self, message: &Notification, token: &str) -> Result<bool> {
        let authorization = format!("Bearer {}", self.access_token()?);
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
            return Ok(false);
        }
        if matches!(status, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND) {
            let result: Value = response
                .body_mut()
                .with_config()
                .limit(MAX_RESPONSE)
                .read_json()?;
            if dead_token(status, &result) {
                return Ok(true);
            }
        }
        bail!("FCM HTTP {}", status.as_u16())
    }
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

/// 逐个令牌发送；`send` 返回 true 表示 FCM 判定该令牌失效，随即删除。
fn deliver(
    store: &Connection,
    message: &Notification,
    mut send: impl FnMut(&str) -> Result<bool>,
) -> Result<()> {
    let tokens = {
        let mut statement = store.prepare(
                "SELECT token FROM online_push_devices WHERE user_code=?1 AND (?2 IS NULL OR EXISTS (
                    SELECT 1 FROM online_group_members g JOIN chat_messages c
                      ON c.kind='online_group' AND c.conversation_key=g.group_id AND c.id>g.joined_after
                    WHERE g.user_code=?1 AND g.group_id=?2 AND c.sender_code=?3 AND c.message_id=?4 AND c.recalled=0
                 ))",
            )?;
        statement
            .query_map(
                params![
                    message.recipient,
                    message.group_id,
                    message.sender,
                    message.message_id
                ],
                |row| row.get::<_, String>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for token in tokens {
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
}
