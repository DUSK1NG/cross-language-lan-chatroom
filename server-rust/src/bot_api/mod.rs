pub mod media;
pub mod ws;

use std::{
    collections::HashMap,
    fs,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use chrono::Utc;
use lan_chat_protocol::{
    AccountBot, BotConfirmCard, MAX_ONLINE_FILE_BYTES, MAX_ONLINE_IMAGE_BYTES, Message,
};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc::{self, UnboundedReceiver, UnboundedSender},
    time::timeout,
};
use tokio_rustls::TlsAcceptor;
use uuid::Uuid;

use crate::{
    online::{BotRuntimeEvent, Online, files},
    store::{Store, conversation, now},
};

use self::media::{
    MediaClaims, MediaProxySigner, load_scoped_media, now_unix_secs, sanitize_download_name,
};

const MAX_HEADER_BYTES: usize = 32 * 1024;
const MAX_JSON_BODY_BYTES: usize = 512 * 1024;
const MAX_UPLOAD_BODY_BYTES: usize = 48 * 1024 * 1024;
const MAX_BUBBLES_PER_REQUEST: usize = 10;
const MAX_BUBBLE_BYTES: usize = 48 * 1024;
const INTERRUPTED_MARKER: &str = "回复中断，点击重试";

#[derive(Clone, Debug)]
pub struct BotApiConfig {
    pub rate_limit_per_window: u32,
    pub rate_window: Duration,
    pub stream_idle_timeout: Duration,
    pub media_ttl_secs: i64,
}

impl Default for BotApiConfig {
    fn default() -> Self {
        Self {
            rate_limit_per_window: 60,
            rate_window: Duration::from_secs(60),
            stream_idle_timeout: Duration::from_secs(30),
            media_ttl_secs: 300,
        }
    }
}

#[derive(Clone, Debug)]
struct ActiveStream {
    bot_id: String,
    owner_code: String,
    conversation_kind: String,
    conversation_key: String,
    last_activity: Instant,
}

#[derive(Clone, Debug)]
struct RateBucket {
    window_start: Instant,
    count: u32,
}

type WsSubscriberMap = HashMap<String, Vec<(Uuid, UnboundedSender<String>)>>;

pub struct BotApiState {
    pub online: Arc<Mutex<Online>>,
    pub signer: MediaProxySigner,
    pub config: BotApiConfig,
    ws_subscribers: Mutex<WsSubscriberMap>,
    active_streams: Mutex<HashMap<String, ActiveStream>>,
    rate_limits: Mutex<HashMap<String, RateBucket>>,
}

impl BotApiState {
    pub fn new(online: Arc<Mutex<Online>>, config: BotApiConfig) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            online,
            signer: MediaProxySigner::random()?,
            config,
            ws_subscribers: Mutex::new(HashMap::new()),
            active_streams: Mutex::new(HashMap::new()),
            rate_limits: Mutex::new(HashMap::new()),
        }))
    }

    /// Starts the Bot event router and streaming timeout watchdog tasks.
    pub fn spawn_background(self: &Arc<Self>, mut rx: UnboundedReceiver<BotRuntimeEvent>) {
        let router_state = Arc::clone(self);
        tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                router_state.dispatch_runtime_event(event);
            }
        });

        let watchdog_state = Arc::clone(self);
        let poll_interval = (self.config.stream_idle_timeout / 2)
            .clamp(Duration::from_millis(50), Duration::from_secs(2));
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(poll_interval);
            loop {
                interval.tick().await;
                watchdog_state.finalize_stale_streams();
            }
        });
    }

    fn dispatch_runtime_event(&self, mut event: BotRuntimeEvent) {
        // Enrich inbound user messages with short-lived signed media proxy URLs when attachments exist.
        if matches!(
            event.event_type.as_str(),
            "message.dm" | "message.group_mention" | "command.slash"
        ) && let Some(obj) = event.payload.as_object_mut()
        {
            let is_group = obj
                .get("group_id")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            let (conv_kind, conv_key) = if is_group {
                (
                    "online_group".to_owned(),
                    obj.get("group_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                )
            } else {
                let sender = obj
                    .get("sender_code")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                ("private".to_owned(), conversation(sender, &event.bot_id))
            };
            let exp = now_unix_secs() + self.config.media_ttl_secs;
            let image_size = obj.get("image_size").and_then(Value::as_i64).unwrap_or(0);
            let attachment_id = obj
                .get("attachment_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if image_size > 0
                && let Some(msg_id) = obj.get("message_id").and_then(Value::as_str)
                && let Ok(token) = self.signer.sign(&MediaClaims {
                    bot_id: event.bot_id.clone(),
                    conversation_kind: conv_kind.clone(),
                    conversation_key: conv_key.clone(),
                    media_kind: "image".into(),
                    media_id: msg_id.to_owned(),
                    exp,
                })
            {
                obj.insert(
                    "media".into(),
                    json!({
                        "kind": "image",
                        "url": format!("/bot/v1/media/{token}"),
                        "size_bytes": image_size,
                        "expires_at": exp,
                    }),
                );
            } else if !attachment_id.is_empty()
                && let Ok(token) = self.signer.sign(&MediaClaims {
                    bot_id: event.bot_id.clone(),
                    conversation_kind: conv_kind,
                    conversation_key: conv_key,
                    media_kind: "file".into(),
                    media_id: attachment_id,
                    exp,
                })
            {
                obj.insert(
                    "media".into(),
                    json!({
                        "kind": "file",
                        "url": format!("/bot/v1/media/{token}"),
                        "file_name": obj.get("file_name").and_then(Value::as_str).unwrap_or_default(),
                        "expires_at": exp,
                    }),
                );
            }
        }

        // If the user cancelled a stream, unregister it from active_streams immediately.
        if event.event_type == "stream.cancel"
            && let Some(msg_id) = event.payload.get("message_id").and_then(Value::as_str)
        {
            let mut streams = self
                .active_streams
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            streams.remove(msg_id);
        }

        let envelope = json!({
            "event": event.event_type,
            "bot_id": event.bot_id,
            "timestamp": now(),
            "data": event.payload,
        })
        .to_string();

        let mut subs = self
            .ws_subscribers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(list) = subs.get_mut(&event.bot_id) {
            list.retain(|(_, tx)| tx.send(envelope.clone()).is_ok());
        }
    }

    fn check_rate_limit(&self, bot_id: &str) -> Result<(), u64> {
        let mut map = self
            .rate_limits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now_inst = Instant::now();
        let entry = map.entry(bot_id.to_owned()).or_insert_with(|| RateBucket {
            window_start: now_inst,
            count: 0,
        });
        if now_inst.duration_since(entry.window_start) >= self.config.rate_window {
            entry.window_start = now_inst;
            entry.count = 0;
        }
        if entry.count >= self.config.rate_limit_per_window {
            let elapsed = now_inst.duration_since(entry.window_start);
            let remaining = self
                .config
                .rate_window
                .saturating_sub(elapsed)
                .as_secs()
                .max(1);
            return Err(remaining);
        }
        entry.count += 1;
        Ok(())
    }

    fn register_stream(&self, message_id: String, stream: ActiveStream) {
        let mut streams = self
            .active_streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        streams.insert(message_id, stream);
    }

    fn touch_stream(&self, message_id: &str) {
        let mut streams = self
            .active_streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(stream) = streams.get_mut(message_id) {
            stream.last_activity = Instant::now();
        }
    }

    fn remove_stream(&self, message_id: &str) {
        let mut streams = self
            .active_streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        streams.remove(message_id);
    }

    pub fn finalize_stale_streams(&self) {
        let expired: Vec<(String, ActiveStream)> = {
            let mut streams = self
                .active_streams
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let keys: Vec<String> = streams
                .iter()
                .filter(|(_, s)| s.last_activity.elapsed() >= self.config.stream_idle_timeout)
                .map(|(k, _)| k.clone())
                .collect();
            keys.into_iter()
                .filter_map(|k| streams.remove(&k).map(|s| (k, s)))
                .collect()
        };
        for (message_id, stream) in expired {
            let _ = self.mark_stream_interrupted(&message_id, &stream);
        }
    }

    fn finalize_bot_streams(&self, bot_id: &str) {
        let owned: Vec<(String, ActiveStream)> = {
            let mut streams = self
                .active_streams
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let keys: Vec<String> = streams
                .iter()
                .filter(|(_, s)| s.bot_id == bot_id)
                .map(|(k, _)| k.clone())
                .collect();
            keys.into_iter()
                .filter_map(|k| streams.remove(&k).map(|s| (k, s)))
                .collect()
        };
        for (message_id, stream) in owned {
            let _ = self.mark_stream_interrupted(&message_id, &stream);
        }
    }

    fn mark_stream_interrupted(&self, message_id: &str, stream: &ActiveStream) -> Result<()> {
        let mut online = self
            .online
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row: Option<(String, String, i64, String)> = online
            .store
            .0
            .query_row(
                "SELECT content,reasoning_content,revision,stream_state FROM chat_messages
                 WHERE kind=?1 AND conversation_key=?2 AND message_id=?3 AND bot_id=?4",
                params![
                    stream.conversation_kind,
                    stream.conversation_key,
                    message_id,
                    stream.bot_id
                ],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((mut content, reasoning_content, revision, state)) = row else {
            return Ok(());
        };
        if state != "streaming" {
            return Ok(());
        }
        if content.trim().is_empty() {
            content = INTERRUPTED_MARKER.to_owned();
        } else if !content.contains(INTERRUPTED_MARKER) {
            content.push_str("\n\n");
            content.push_str(INTERRUPTED_MARKER);
        }
        let next_rev = revision + 1;
        online.store.0.execute(
            "UPDATE chat_messages SET content=?1,stream_state='interrupted',revision=?2
             WHERE kind=?3 AND conversation_key=?4 AND message_id=?5 AND stream_state='streaming'",
            params![
                content,
                next_rev,
                stream.conversation_kind,
                stream.conversation_key,
                message_id
            ],
        )?;
        let update = Message {
            kind: "dm_edit".into(),
            message_id: message_id.to_owned(),
            user_code: stream.bot_id.clone(),
            bot_id: stream.bot_id.clone(),
            is_bot: true,
            group_id: if stream.conversation_kind == "online_group" {
                stream.conversation_key.clone()
            } else {
                String::new()
            },
            target_user_code: if stream.conversation_kind == "private" {
                stream.owner_code.clone()
            } else {
                String::new()
            },
            content,
            reasoning_content,
            stream_state: "interrupted".into(),
            revision: next_rev,
            ..Message::default()
        };
        if stream.conversation_kind == "online_group" {
            for member in online.store.group_member_codes(&stream.conversation_key)? {
                online.deliver_account(&member, &update);
            }
        } else {
            online.deliver_account(&stream.owner_code, &update);
        }
        Ok(())
    }
}

/// Binds and serves the Open Bot API (`/bot/v1/ws` + `/bot/v1/*`).
/// Security invariant: non-loopback bind addresses MUST wrap connections with TLS.
pub async fn serve(
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    state: Arc<BotApiState>,
) -> Result<()> {
    let local_addr = listener.local_addr()?;
    ensure!(
        local_addr.ip().is_loopback() || tls.is_some(),
        "非 loopback 的开放 Bot 网关地址必须启用 TLS（--cert / --key）"
    );
    loop {
        let (tcp, _) = listener.accept().await?;
        let state = Arc::clone(&state);
        let tls = tls.clone();
        tokio::spawn(async move {
            let result = match tls {
                Some(acceptor) => match timeout(Duration::from_secs(5), acceptor.accept(tcp)).await {
                    Ok(Ok(stream)) => handle_connection(stream, state).await,
                    _ => Ok(()),
                },
                None => handle_connection(tcp, state).await,
            };
            if let Err(error) = result {
                eprintln!("bot api connection ended: {error:#}");
            }
        });
    }
}

pub fn parse_bot_api_listen(value: &str) -> Result<SocketAddr> {
    value
        .parse()
        .with_context(|| format!("开放 Bot 网关监听地址无效：{value}"))
}

struct HttpRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn read_http_request<S: AsyncRead + Unpin>(stream: &mut S) -> Result<Option<HttpRequest>> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        ensure!(buf.len() <= MAX_HEADER_BYTES, "HTTP 请求头超出大小上限");
        let n = timeout(Duration::from_secs(10), stream.read(&mut chunk))
            .await
            .context("读取 HTTP 请求超时")??;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            bail!("HTTP 请求头未读完");
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head_str = std::str::from_utf8(&buf[..header_end - 4]).context("HTTP 请求头非 UTF-8")?;
    let mut lines = head_str.split("\r\n");
    let request_line = lines.next().context("缺少 HTTP 请求行")?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().context("缺少 HTTP 方法")?.to_ascii_uppercase();
    let raw_target = parts.next().context("缺少 HTTP 路径")?;
    let path = raw_target.split('?').next().unwrap_or(raw_target).to_owned();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let content_length: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let max_body = if path == "/bot/v1/media/upload" {
        MAX_UPLOAD_BODY_BYTES
    } else {
        MAX_JSON_BODY_BYTES
    };
    ensure!(content_length <= max_body, "HTTP 请求体超出大小上限");
    let mut body = buf[header_end..].to_vec();
    if body.len() > content_length {
        body.truncate(content_length);
    }
    while body.len() < content_length {
        let remaining = content_length - body.len();
        let to_read = remaining.min(chunk.len());
        let n = timeout(Duration::from_secs(15), stream.read(&mut chunk[..to_read]))
            .await
            .context("读取 HTTP 请求体超时")??;
        ensure!(n > 0, "HTTP 请求体未读完");
        body.extend_from_slice(&chunk[..n]);
    }
    Ok(Some(HttpRequest {
        method,
        path,
        headers,
        body,
    }))
}

struct HttpResponse {
    status: u16,
    reason: &'static str,
    content_type: &'static str,
    extra_headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn json(status: u16, reason: &'static str, value: Value) -> Self {
        Self {
            status,
            reason,
            content_type: "application/json; charset=utf-8",
            extra_headers: vec![("Cache-Control".into(), "no-store".into())],
            body: serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec()),
        }
    }

    fn err(status: u16, reason: &'static str, code: &str, message: &str) -> Self {
        Self::json(status, reason, json!({ "error": code, "message": message }))
    }
}

async fn write_http_response<S: AsyncWrite + Unpin>(
    stream: &mut S,
    resp: HttpResponse,
) -> Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n",
        resp.status,
        resp.reason,
        resp.content_type,
        resp.body.len()
    );
    for (k, v) in resp.extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    if !resp.body.is_empty() {
        stream.write_all(&resp.body).await?;
    }
    stream.flush().await?;
    Ok(())
}

fn extract_bearer(headers: &HashMap<String, String>) -> Option<&str> {
    let value = headers.get("authorization")?;
    let (scheme, token) = value.split_once(' ')?;
    if scheme.eq_ignore_ascii_case("bearer") && !token.trim().is_empty() {
        Some(token.trim())
    } else {
        None
    }
}

async fn handle_connection<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    mut stream: S,
    state: Arc<BotApiState>,
) -> Result<()> {
    let Some(req) = read_http_request(&mut stream).await? else {
        return Ok(());
    };
    let Some(raw_token) = extract_bearer(&req.headers) else {
        return write_http_response(
            &mut stream,
            HttpResponse::err(401, "Unauthorized", "unauthorized", "缺少 Bearer 机器人令牌"),
        )
        .await;
    };
    let auth_result = {
        let online = state
            .online
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        online.store.authenticate_bot_token(raw_token)
    };
    let bot = match auth_result {
        Ok(bot) => bot,
        Err(_) => {
            return write_http_response(
                &mut stream,
                HttpResponse::err(
                    401,
                    "Unauthorized",
                    "invalid_token",
                    "机器人令牌无效或已停用",
                ),
            )
            .await;
        }
    };

    // WebSocket upgrade path: GET /bot/v1/ws
    if req.method == "GET" && req.path == "/bot/v1/ws" {
        return handle_websocket(stream, req, bot, state).await;
    }

    // Per-bot rate limit with Retry-After header.
    if let Err(retry_after) = state.check_rate_limit(&bot.bot_id) {
        let mut resp = HttpResponse::err(
            429,
            "Too Many Requests",
            "rate_limited",
            "机器人请求过于频繁，请按 Retry-After 稍后重试",
        );
        resp.extra_headers
            .push(("Retry-After".into(), retry_after.to_string()));
        return write_http_response(&mut stream, resp).await;
    }

    let response = dispatch_http(req, bot, &state);
    write_http_response(&mut stream, response).await
}

async fn handle_websocket<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    mut stream: S,
    req: HttpRequest,
    bot: AccountBot,
    state: Arc<BotApiState>,
) -> Result<()> {
    let Some(ws_key) = req.headers.get("sec-websocket-key") else {
        return write_http_response(
            &mut stream,
            HttpResponse::err(400, "Bad Request", "bad_request", "缺少 Sec-WebSocket-Key"),
        )
        .await;
    };
    let accept = ws::accept_key(ws_key);
    let upgrade = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(upgrade.as_bytes()).await?;
    stream.flush().await?;

    let conn_id = Uuid::new_v4();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let (pong_tx, mut pong_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    {
        let mut subs = state
            .ws_subscribers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        subs.entry(bot.bot_id.clone())
            .or_default()
            .push((conn_id, tx));
    }

    // Send initial hello frame so the bot knows the connection is ready.
    let hello = json!({
        "event": "session.ready",
        "bot_id": bot.bot_id,
        "owner_code": bot.owner_code,
        "timestamp": now(),
    })
    .to_string();
    let _ = ws::write_server_frame(&mut stream, ws::OP_TEXT, hello.as_bytes()).await;

    let (mut reader, mut writer) = tokio::io::split(stream);
    let writer_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                Some(payload) = rx.recv() => {
                    if ws::write_server_frame(&mut writer, ws::OP_TEXT, payload.as_bytes()).await.is_err() {
                        break;
                    }
                }
                Some(pong_payload) = pong_rx.recv() => {
                    if ws::write_server_frame(&mut writer, ws::OP_PONG, &pong_payload).await.is_err() {
                        break;
                    }
                }
                else => break,
            }
        }
    });

    // Read inbound frames (keepalive pings / close) until disconnect.
    while let Ok(frame) = ws::read_client_frame(&mut reader).await {
        match frame.opcode {
            ws::OP_CLOSE => break,
            ws::OP_PING => {
                let _ = pong_tx.send(frame.payload);
            }
            _ => {}
        }
    }

    writer_task.abort();
    let remaining_conns = {
        let mut subs = state
            .ws_subscribers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(list) = subs.get_mut(&bot.bot_id) {
            list.retain(|(id, _)| *id != conn_id);
            let len = list.len();
            if len == 0 {
                subs.remove(&bot.bot_id);
            }
            len
        } else {
            0
        }
    };
    if remaining_conns == 0 {
        // Disconnect auto-finalization: mark any still-streaming messages as interrupted.
        state.finalize_bot_streams(&bot.bot_id);
    }
    Ok(())
}

fn dispatch_http(req: HttpRequest, bot: AccountBot, state: &BotApiState) -> HttpResponse {
    let method = req.method.clone();
    let path = req.path.clone();
    match (method.as_str(), path.as_str()) {
        ("GET", "/bot/v1/me") => HttpResponse::json(200, "OK", json!({ "bot": bot })),
        ("POST", "/bot/v1/messages") => handle_post_messages(req, bot, state),
        ("POST", "/bot/v1/thinking") => handle_post_thinking(req, bot, state),
        ("POST", "/bot/v1/media/upload") => handle_media_upload(req, bot, state),
        ("POST", "/bot/v1/rooms/actions") => handle_room_actions(req, bot, state),
        ("PATCH", p) if p.starts_with("/bot/v1/messages/") => {
            let msg_id = p.trim_start_matches("/bot/v1/messages/");
            handle_patch_message(msg_id, req, bot, state)
        }
        ("POST", p) if p.starts_with("/bot/v1/messages/") && p.ends_with("/stop") => {
            let msg_id = p
                .trim_start_matches("/bot/v1/messages/")
                .trim_end_matches("/stop");
            handle_stop_message(msg_id, bot, state)
        }
        ("GET", p) if p.starts_with("/bot/v1/media/") => {
            let token = p.trim_start_matches("/bot/v1/media/");
            handle_media_download(token, &bot, state)
        }
        _ => HttpResponse::err(404, "Not Found", "not_found", "未知的 Bot API 路径"),
    }
}

#[derive(Deserialize)]
struct PostConfirmCardInput {
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    allow_label: String,
    #[serde(default)]
    deny_label: String,
}

#[derive(Deserialize)]
struct PostMessageBody {
    #[serde(default)]
    request_id: String,
    #[serde(default)]
    target_user_code: String,
    #[serde(default)]
    group_id: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    bubbles: Vec<String>,
    #[serde(default)]
    reasoning_content: String,
    #[serde(default)]
    streaming: bool,
    #[serde(default)]
    ephemeral: bool,
    #[serde(default)]
    visible_to_user_code: String,
    #[serde(default)]
    reply_to_message_id: String,
    #[serde(default)]
    confirm_card: Option<PostConfirmCardInput>,
}

fn check_bot_target(
    bot: &AccountBot,
    group_id: &str,
    target_user_code: &str,
) -> Result<(String, String), HttpResponse> {
    if !group_id.is_empty() {
        if bot.visibility_scope != "selected_groups"
            || !bot.allowed_group_ids.iter().any(|g| g == group_id)
        {
            return Err(HttpResponse::err(
                403,
                "Forbidden",
                "group_not_allowed",
                "该机器人未被授权访问目标群聊",
            ));
        }
        Ok(("online_group".into(), group_id.to_owned()))
    } else {
        let target = if target_user_code.is_empty() {
            bot.owner_code.clone()
        } else {
            target_user_code.to_ascii_lowercase()
        };
        if target != bot.owner_code {
            return Err(HttpResponse::err(
                403,
                "Forbidden",
                "target_not_allowed",
                "账号独立机器人仅可向所属账号发送私聊消息",
            ));
        }
        Ok(("private".into(), conversation(&bot.bot_id, &target)))
    }
}

fn load_idempotent_response(
    store: &Store,
    bot_id: &str,
    request_id: &str,
) -> Result<Option<(u16, Value)>> {
    let row: Option<(i64, String)> = store
        .0
        .query_row(
            "SELECT status_code,response_json FROM bot_idempotency WHERE bot_id=?1 AND request_id=?2",
            params![bot_id, request_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match row {
        Some((status, raw)) => Ok(Some((status as u16, serde_json::from_str(&raw)?))),
        None => Ok(None),
    }
}

fn save_idempotent_response(
    store: &Store,
    bot_id: &str,
    request_id: &str,
    status: u16,
    value: &Value,
) -> Result<()> {
    store.0.execute(
        "INSERT OR IGNORE INTO bot_idempotency(bot_id,request_id,status_code,response_json,created_at)
         VALUES (?1,?2,?3,?4,?5)",
        params![
            bot_id,
            request_id,
            i64::from(status),
            serde_json::to_string(value)?,
            now()
        ],
    )?;
    Ok(())
}

fn handle_post_messages(req: HttpRequest, bot: AccountBot, state: &BotApiState) -> HttpResponse {
    if !bot.permissions.basic_chat {
        return HttpResponse::err(403, "Forbidden", "permission_denied", "机器人未开启基础对话权限");
    }
    let body: PostMessageBody = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(_) => {
            return HttpResponse::err(400, "Bad Request", "invalid_json", "消息请求体 JSON 无效");
        }
    };
    let request_id = if !body.request_id.trim().is_empty() {
        body.request_id.trim().to_owned()
    } else {
        req.headers
            .get("x-request-id")
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    };
    if request_id.len() > 64 {
        return HttpResponse::err(400, "Bad Request", "invalid_request_id", "request_id 最多 64 字符");
    }

    let (conv_kind, conv_key) = match check_bot_target(&bot, &body.group_id, &body.target_user_code)
    {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };

    let bubbles: Vec<String> = if !body.bubbles.is_empty() {
        body.bubbles
    } else {
        vec![body.content]
    };
    if bubbles.len() > MAX_BUBBLES_PER_REQUEST {
        return HttpResponse::err(
            400,
            "Bad Request",
            "too_many_bubbles",
            "单次最多发送 10 条多气泡消息",
        );
    }
    if bubbles.iter().any(|b| b.len() > MAX_BUBBLE_BYTES) {
        return HttpResponse::err(400, "Bad Request", "bubble_too_large", "单条气泡超出 48 KiB 上限");
    }
    if !body.streaming && bubbles.iter().all(|b| b.trim().is_empty()) && body.confirm_card.is_none()
    {
        return HttpResponse::err(400, "Bad Request", "empty_content", "消息内容不能为空");
    }
    if body.streaming && bubbles.len() != 1 {
        return HttpResponse::err(
            400,
            "Bad Request",
            "invalid_streaming",
            "流式回复每次只允许开启单条气泡",
        );
    }

    let mut online = state
        .online
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    if !request_id.is_empty()
        && let Ok(Some((status, cached))) =
            load_idempotent_response(&online.store, &bot.bot_id, &request_id)
    {
        return HttpResponse::json(status, if status == 200 { "OK" } else { "Created" }, cached);
    }

    // Group ephemeral ("仅触发者可见"): deliver ONLY to `visible_to_user_code`, do not persist publicly.
    if body.ephemeral {
        if conv_kind != "online_group" {
            return HttpResponse::err(
                400,
                "Bad Request",
                "invalid_ephemeral",
                "仅触发者可见回复仅适用于群聊",
            );
        }
        let target_member = body.visible_to_user_code.trim().to_ascii_lowercase();
        let members = match online.store.group_member_codes(&conv_key) {
            Ok(m) => m,
            Err(_) => {
                return HttpResponse::err(404, "Not Found", "group_not_found", "目标群聊不存在");
            }
        };
        if target_member.is_empty() || !members.iter().any(|m| m == &target_member) {
            return HttpResponse::err(
                403,
                "Forbidden",
                "invalid_ephemeral_target",
                "仅触发者可见的目标用户不是该群成员",
            );
        }
        let mut ids = Vec::with_capacity(bubbles.len());
        for text in bubbles {
            let msg_id = format!("bot-eph-{}", Uuid::new_v4());
            let wire = Message {
                kind: "group_message".into(),
                message_id: msg_id.clone(),
                group_id: conv_key.clone(),
                username: bot.display_name.clone(),
                user_code: bot.bot_id.clone(),
                target_user_code: target_member.clone(),
                content: text,
                is_bot: true,
                bot_id: bot.bot_id.clone(),
                bot_type: bot.bot_type.clone(),
                reasoning_content: body.reasoning_content.clone(),
                ephemeral: true,
                reply_to_message_id: body.reply_to_message_id.clone(),
                created_at: now(),
                delivery_state: "delivered".into(),
                ..Message::default()
            };
            online.deliver_account(&target_member, &wire);
            ids.push(msg_id);
        }
        let resp_json = json!({
            "message_ids": ids,
            "ephemeral": true,
            "visible_to_user_code": target_member,
        });
        if !request_id.is_empty() {
            let _ = save_idempotent_response(&online.store, &bot.bot_id, &request_id, 200, &resp_json);
        }
        return HttpResponse::json(200, "OK", resp_json);
    }

    let group_members = if conv_kind == "online_group" {
        match online.store.group_member_codes(&conv_key) {
            Ok(m) if !m.is_empty() => Some(m),
            _ => {
                return HttpResponse::err(404, "Not Found", "group_not_found", "目标群聊不存在");
            }
        }
    } else {
        None
    };

    let mut message_ids = Vec::with_capacity(bubbles.len());
    let mut created_card_id: Option<String> = None;

    for (index, text) in bubbles.into_iter().enumerate() {
        let msg_id = format!("bot-{}", Uuid::new_v4());
        let card = if index == 0 {
            body.confirm_card.as_ref().map(|c| BotConfirmCard {
                card_id: format!("card-{}", Uuid::new_v4()),
                title: c.title.trim().to_owned(),
                description: c.description.trim().to_owned(),
                status: "pending".into(),
                allow_label: if c.allow_label.trim().is_empty() {
                    "允许一次".into()
                } else {
                    c.allow_label.trim().to_owned()
                },
                deny_label: if c.deny_label.trim().is_empty() {
                    "拒绝".into()
                } else {
                    c.deny_label.trim().to_owned()
                },
            })
        } else {
            None
        };
        let card_value = card
            .as_ref()
            .and_then(|c| serde_json::to_value(c).ok());
        let stream_state = if body.streaming {
            "streaming".to_owned()
        } else {
            String::new()
        };
        let wire = Message {
            kind: if conv_kind == "online_group" {
                "group_message".into()
            } else {
                "private_chat".into()
            },
            message_id: msg_id.clone(),
            group_id: if conv_kind == "online_group" {
                conv_key.clone()
            } else {
                String::new()
            },
            username: bot.display_name.clone(),
            user_code: bot.bot_id.clone(),
            target_user_code: if conv_kind == "private" {
                bot.owner_code.clone()
            } else {
                String::new()
            },
            content: text,
            is_bot: true,
            bot_id: bot.bot_id.clone(),
            bot_type: bot.bot_type.clone(),
            reasoning_content: if index == 0 {
                body.reasoning_content.clone()
            } else {
                String::new()
            },
            stream_state: stream_state.clone(),
            confirm_card: card_value,
            reply_to_message_id: if index == 0 {
                body.reply_to_message_id.clone()
            } else {
                String::new()
            },
            created_at: now(),
            delivery_state: "sent".into(),
            ..Message::default()
        };

        let target_col = if conv_kind == "private" {
            bot.owner_code.as_str()
        } else {
            ""
        };
        if let Err(error) = Store::persist_chat(
            &online.store.0,
            &wire,
            &conv_kind,
            &conv_key,
            &bot.bot_id,
            target_col,
            None,
        ) {
            return HttpResponse::err(
                500,
                "Internal Server Error",
                "persist_failed",
                &format!("消息落盘失败: {error}"),
            );
        }
        if let Some(c) = card {
            if let Err(error) = online.store.insert_confirm_card(
                &bot.bot_id,
                &bot.owner_code,
                &conv_kind,
                &conv_key,
                &msg_id,
                &c,
            ) {
                return HttpResponse::err(
                    500,
                    "Internal Server Error",
                    "card_failed",
                    &format!("保存确认卡片失败: {error}"),
                );
            }
            created_card_id = Some(c.card_id);
        }

        if let Some(ref members) = group_members {
            for member in members {
                online.deliver_account(member, &wire);
            }
        } else {
            online.deliver_account(&bot.owner_code, &wire);
        }

        if body.streaming {
            state.register_stream(
                msg_id.clone(),
                ActiveStream {
                    bot_id: bot.bot_id.clone(),
                    owner_code: bot.owner_code.clone(),
                    conversation_kind: conv_kind.clone(),
                    conversation_key: conv_key.clone(),
                    last_activity: Instant::now(),
                },
            );
        }
        message_ids.push(msg_id);
    }

    let resp_json = json!({
        "message_ids": message_ids,
        "message_id": message_ids.first().cloned().unwrap_or_default(),
        "streaming": body.streaming,
        "card_id": created_card_id,
    });
    if !request_id.is_empty() {
        let _ = save_idempotent_response(&online.store, &bot.bot_id, &request_id, 200, &resp_json);
    }
    HttpResponse::json(200, "OK", resp_json)
}

#[derive(Deserialize)]
struct PatchMessageBody {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    append: bool,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    append_reasoning: bool,
    #[serde(default)]
    done: bool,
}

fn handle_patch_message(
    message_id: &str,
    req: HttpRequest,
    bot: AccountBot,
    state: &BotApiState,
) -> HttpResponse {
    if !bot.permissions.basic_chat {
        return HttpResponse::err(403, "Forbidden", "permission_denied", "机器人未开启基础对话权限");
    }
    let body: PatchMessageBody = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(_) => {
            return HttpResponse::err(400, "Bad Request", "invalid_json", "流式更新 JSON 无效");
        }
    };
    let mut online = state
        .online
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let found: Option<(String, String, String, String, String, i64, String)> = online
        .store
        .0
        .query_row(
            "SELECT kind,conversation_key,bot_id,content,reasoning_content,revision,stream_state
             FROM chat_messages WHERE message_id=?1 AND is_bot=1 ORDER BY id DESC LIMIT 1",
            [message_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .optional()
        .unwrap_or(None);
    let Some((conv_kind, conv_key, owner_bot_id, cur_content, cur_reasoning, revision, stream_state)) =
        found
    else {
        return HttpResponse::err(404, "Not Found", "not_found", "找不到目标消息");
    };
    if owner_bot_id != bot.bot_id {
        return HttpResponse::err(403, "Forbidden", "forbidden", "无权修改其他机器人的消息");
    }
    if stream_state == "interrupted" || stream_state == "done" {
        return HttpResponse::err(409, "Conflict", "stream_closed", "该流式消息已结束或已中断");
    }

    let next_content = match body.content {
        Some(c) if body.append => format!("{cur_content}{c}"),
        Some(c) => c,
        None => cur_content,
    };
    let next_reasoning = match body.reasoning_content {
        Some(r) if body.append_reasoning => format!("{cur_reasoning}{r}"),
        Some(r) => r,
        None => cur_reasoning,
    };
    if next_content.len() > MAX_BUBBLE_BYTES || next_reasoning.len() > MAX_BUBBLE_BYTES {
        return HttpResponse::err(400, "Bad Request", "too_large", "流式内容超出 48 KiB 上限");
    }
    let next_state = if body.done { "done" } else { "streaming" };
    let next_rev = revision + 1;

    if let Err(error) = online.store.0.execute(
        "UPDATE chat_messages SET content=?1,reasoning_content=?2,stream_state=?3,revision=?4
         WHERE kind=?5 AND conversation_key=?6 AND message_id=?7 AND bot_id=?8",
        params![
            next_content,
            next_reasoning,
            next_state,
            next_rev,
            conv_kind,
            conv_key,
            message_id,
            bot.bot_id
        ],
    ) {
        return HttpResponse::err(
            500,
            "Internal Server Error",
            "update_failed",
            &format!("更新流式消息失败: {error}"),
        );
    }

    if body.done {
        state.remove_stream(message_id);
    } else {
        state.touch_stream(message_id);
    }

    let update = Message {
        kind: "dm_edit".into(),
        message_id: message_id.to_owned(),
        user_code: bot.bot_id.clone(),
        bot_id: bot.bot_id.clone(),
        bot_type: bot.bot_type.clone(),
        is_bot: true,
        group_id: if conv_kind == "online_group" {
            conv_key.clone()
        } else {
            String::new()
        },
        target_user_code: if conv_kind == "private" {
            bot.owner_code.clone()
        } else {
            String::new()
        },
        content: next_content,
        reasoning_content: next_reasoning,
        stream_state: next_state.into(),
        revision: next_rev,
        ..Message::default()
    };
    if conv_kind == "online_group" {
        if let Ok(members) = online.store.group_member_codes(&conv_key) {
            for member in members {
                online.deliver_account(&member, &update);
            }
        }
    } else {
        online.deliver_account(&bot.owner_code, &update);
    }

    HttpResponse::json(
        200,
        "OK",
        json!({
            "message_id": message_id,
            "revision": next_rev,
            "stream_state": next_state,
        }),
    )
}

fn handle_stop_message(message_id: &str, bot: AccountBot, state: &BotApiState) -> HttpResponse {
    state.remove_stream(message_id);
    let mut online = state
        .online
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match online.store.cancel_bot_stream(&bot.owner_code, message_id) {
        Ok(cancelled) => {
            let update = Message {
                kind: "dm_edit".into(),
                message_id: cancelled.message_id.clone(),
                user_code: bot.bot_id.clone(),
                bot_id: bot.bot_id.clone(),
                is_bot: true,
                group_id: if cancelled.conversation_kind == "online_group" {
                    cancelled.conversation_key.clone()
                } else {
                    String::new()
                },
                target_user_code: if cancelled.conversation_kind == "private" {
                    cancelled.owner_code.clone()
                } else {
                    String::new()
                },
                content: cancelled.content,
                reasoning_content: cancelled.reasoning_content,
                stream_state: "interrupted".into(),
                revision: cancelled.revision,
                ..Message::default()
            };
            if cancelled.conversation_kind == "online_group" {
                if let Ok(members) = online.store.group_member_codes(&cancelled.conversation_key) {
                    for member in members {
                        online.deliver_account(&member, &update);
                    }
                }
            } else {
                online.deliver_account(&cancelled.owner_code, &update);
            }
            HttpResponse::json(
                200,
                "OK",
                json!({ "message_id": message_id, "stream_state": "interrupted" }),
            )
        }
        Err(error) => HttpResponse::err(409, "Conflict", "cannot_stop", &error.to_string()),
    }
}

#[derive(Deserialize)]
struct ThinkingBody {
    #[serde(default)]
    target_user_code: String,
    #[serde(default)]
    group_id: String,
    active: bool,
    #[serde(default)]
    label: String,
}

fn handle_post_thinking(req: HttpRequest, bot: AccountBot, state: &BotApiState) -> HttpResponse {
    let body: ThinkingBody = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(_) => {
            return HttpResponse::err(400, "Bad Request", "invalid_json", "思考状态 JSON 无效");
        }
    };
    let (conv_kind, conv_key) = match check_bot_target(&bot, &body.group_id, &body.target_user_code)
    {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let mut online = state
        .online
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let notice = Message {
        kind: "bot.thinking".into(),
        username: bot.display_name.clone(),
        user_code: bot.bot_id.clone(),
        bot_id: bot.bot_id.clone(),
        bot_type: bot.bot_type.clone(),
        is_bot: true,
        enabled: body.active,
        content: body.label.chars().take(64).collect(),
        group_id: if conv_kind == "online_group" {
            conv_key.clone()
        } else {
            String::new()
        },
        target_user_code: if conv_kind == "private" {
            bot.owner_code.clone()
        } else {
            String::new()
        },
        ..Message::default()
    };
    if conv_kind == "online_group" {
        if let Ok(members) = online.store.group_member_codes(&conv_key) {
            for member in members {
                online.deliver_account(&member, &notice);
            }
        }
    } else {
        online.deliver_account(&bot.owner_code, &notice);
    }
    HttpResponse::json(200, "OK", json!({ "active": body.active }))
}

#[derive(Deserialize)]
struct MediaUploadBody {
    #[serde(default)]
    request_id: String,
    #[serde(default)]
    target_user_code: String,
    #[serde(default)]
    group_id: String,
    #[serde(default)]
    kind: String, // "image" or "file"
    file_name: String,
    content_base64: String,
    #[serde(default)]
    source_url: String,
    #[serde(default)]
    caption: String,
}

fn handle_media_upload(req: HttpRequest, bot: AccountBot, state: &BotApiState) -> HttpResponse {
    if !bot.permissions.rich_media {
        return HttpResponse::err(
            403,
            "Forbidden",
            "permission_denied",
            "机器人未开启富媒体权限（rich_media）",
        );
    }
    let body: MediaUploadBody = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(_) => {
            return HttpResponse::err(400, "Bad Request", "invalid_json", "媒体上传 JSON 无效");
        }
    };
    if !body.source_url.trim().is_empty() {
        if let Err(error) = media::validate_safe_external_media_url(body.source_url.trim()) {
            return HttpResponse::err(400, "Bad Request", "unsafe_media_url", &error.to_string());
        }
        return HttpResponse::err(
            400,
            "Bad Request",
            "direct_upload_required",
            "服务端禁止代拉外部 URL，请直接通过 content_base64 上传文件内容",
        );
    }
    let (conv_kind, conv_key) = match check_bot_target(&bot, &body.group_id, &body.target_user_code)
    {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let bytes = match BASE64.decode(body.content_base64.trim()) {
        Ok(b) if !b.is_empty() => b,
        _ => return HttpResponse::err(400, "Bad Request", "invalid_base64", "无效的 Base64 文件内容"),
    };
    let is_image = body.kind.eq_ignore_ascii_case("image");
    let max_bytes = if is_image {
        MAX_ONLINE_IMAGE_BYTES as usize
    } else {
        MAX_ONLINE_FILE_BYTES as usize
    };
    if bytes.len() > max_bytes {
        return HttpResponse::err(413, "Payload Too Large", "file_too_large", "上传文件超出大小上限");
    }
    let safe_name = sanitize_download_name(&body.file_name);

    let mut online = state
        .online
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !body.request_id.trim().is_empty()
        && let Ok(Some((status, cached))) =
            load_idempotent_response(&online.store, &bot.bot_id, body.request_id.trim())
    {
        return HttpResponse::json(status, "OK", cached);
    }

    let root = match files::root(&online.store.0) {
        Ok(r) => r,
        Err(e) => {
            return HttpResponse::err(500, "Internal Server Error", "storage_error", &e.to_string());
        }
    };
    let _ = fs::create_dir_all(&root);
    let msg_id = format!("bot-media-{}", Uuid::new_v4());
    let file_id = Uuid::new_v4().to_string();
    let mut wire = Message {
        kind: if conv_kind == "online_group" {
            "group_message".into()
        } else {
            "private_chat".into()
        },
        message_id: msg_id.clone(),
        group_id: if conv_kind == "online_group" {
            conv_key.clone()
        } else {
            String::new()
        },
        username: bot.display_name.clone(),
        user_code: bot.bot_id.clone(),
        target_user_code: if conv_kind == "private" {
            bot.owner_code.clone()
        } else {
            String::new()
        },
        content: if body.caption.trim().is_empty() {
            format!("[文件] {safe_name}")
        } else {
            body.caption.clone()
        },
        is_bot: true,
        bot_id: bot.bot_id.clone(),
        bot_type: bot.bot_type.clone(),
        created_at: now(),
        delivery_state: "sent".into(),
        ..Message::default()
    };

    let target_col = if conv_kind == "private" {
        bot.owner_code.as_str()
    } else {
        ""
    };
    if is_image {
        wire.image_size = bytes.len() as i64;
        if let Err(e) = Store::persist_chat(
            &online.store.0,
            &wire,
            &conv_kind,
            &conv_key,
            &bot.bot_id,
            target_col,
            Some(&bytes),
        ) {
            return HttpResponse::err(500, "Internal Server Error", "persist_failed", &e.to_string());
        }
    } else {
        let disk_path = match files::file_path(&root, &file_id) {
            Ok(p) => p,
            Err(e) => {
                return HttpResponse::err(500, "Internal Server Error", "path_error", &e.to_string());
            }
        };
        if let Err(e) = fs::write(&disk_path, &bytes) {
            return HttpResponse::err(500, "Internal Server Error", "write_failed", &e.to_string());
        }
        wire.attachment_id = file_id.clone();
        wire.file_name = safe_name.clone();
        wire.logical_size = bytes.len() as i64;
        if let Err(e) = Store::persist_chat(
            &online.store.0,
            &wire,
            &conv_kind,
            &conv_key,
            &bot.bot_id,
            target_col,
            None,
        ) {
            let _ = fs::remove_file(&disk_path);
            return HttpResponse::err(500, "Internal Server Error", "persist_failed", &e.to_string());
        }
        let chat_id: i64 = online
            .store
            .0
            .query_row(
                "SELECT id FROM chat_messages WHERE kind=?1 AND conversation_key=?2 AND sender_code=?3 AND message_id=?4",
                params![conv_kind, conv_key, bot.bot_id, msg_id],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let _ = online.store.0.execute(
            "INSERT INTO online_files(id,owner,recipient,name,size,received,expires,chat_id,disk_backed,group_id)
             VALUES (?1,?2,?3,?4,?5,?5,?6,?7,1,NULLIF(?8,''))",
            params![
                file_id,
                bot.bot_id,
                target_col,
                safe_name,
                bytes.len() as i64,
                Utc::now().timestamp() + 24 * 60 * 60,
                chat_id,
                if conv_kind == "online_group" { conv_key.as_str() } else { "" }
            ],
        );
    }

    if conv_kind == "online_group" {
        if let Ok(members) = online.store.group_member_codes(&conv_key) {
            for member in members {
                online.deliver_account(&member, &wire);
            }
        }
    } else {
        online.deliver_account(&bot.owner_code, &wire);
    }

    let resp_json = json!({
        "message_id": msg_id,
        "attachment_id": if is_image { Value::Null } else { json!(file_id) },
        "size_bytes": bytes.len(),
    });
    if !body.request_id.trim().is_empty() {
        let _ = save_idempotent_response(
            &online.store,
            &bot.bot_id,
            body.request_id.trim(),
            200,
            &resp_json,
        );
    }
    HttpResponse::json(200, "OK", resp_json)
}

fn handle_media_download(token: &str, bot: &AccountBot, state: &BotApiState) -> HttpResponse {
    let claims = match state.signer.verify(token, &bot.bot_id, now_unix_secs()) {
        Ok(c) => c,
        Err(error) => {
            return HttpResponse::err(403, "Forbidden", "invalid_media_token", &error.to_string());
        }
    };
    let online = state
        .online
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match load_scoped_media(&online.store, &claims) {
        Ok(loaded) => HttpResponse {
            status: 200,
            reason: "OK",
            content_type: loaded.content_type,
            extra_headers: vec![
                (
                    "Content-Disposition".into(),
                    format!("attachment; filename=\"{}\"", loaded.file_name),
                ),
                ("Cache-Control".into(), "no-store".into()),
            ],
            body: loaded.bytes,
        },
        Err(error) => HttpResponse::err(404, "Not Found", "media_not_found", &error.to_string()),
    }
}

#[derive(Deserialize)]
struct RoomActionBody {
    group_id: String,
    action: String, // "announce" | "list_members"
    #[serde(default)]
    content: String,
}

fn handle_room_actions(req: HttpRequest, bot: AccountBot, state: &BotApiState) -> HttpResponse {
    if !bot.permissions.room_actions {
        return HttpResponse::err(
            403,
            "Forbidden",
            "permission_denied",
            "机器人未开启房间动作权限（room_actions）",
        );
    }
    let body: RoomActionBody = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(_) => {
            return HttpResponse::err(400, "Bad Request", "invalid_json", "房间动作 JSON 无效");
        }
    };
    if let Err(resp) = check_bot_target(&bot, &body.group_id, "") {
        return resp;
    }
    let online = state
        .online
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match body.action.as_str() {
        "list_members" => match online.store.group_member_codes(&body.group_id) {
            Ok(members) => HttpResponse::json(200, "OK", json!({ "members": members })),
            Err(e) => HttpResponse::err(500, "Internal Server Error", "query_failed", &e.to_string()),
        },
        "announce" => {
            let text = body.content.trim();
            if text.chars().count() > 300 || text.chars().any(char::is_control) {
                return HttpResponse::err(
                    400,
                    "Bad Request",
                    "invalid_announcement",
                    "群公告最多 300 个单行字符",
                );
            }
            match online.store.0.execute(
                "UPDATE online_groups SET announcement=?1 WHERE id=?2",
                params![text, body.group_id],
            ) {
                Ok(1) => HttpResponse::json(200, "OK", json!({ "announcement": text })),
                Ok(_) => HttpResponse::err(404, "Not Found", "group_not_found", "目标群聊不存在"),
                Err(e) => HttpResponse::err(500, "Internal Server Error", "update_failed", &e.to_string()),
            }
        }
        _ => HttpResponse::err(400, "Bad Request", "unknown_action", "不支持的房间动作"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lan_chat_protocol::{AccountBotCreateRequest, BotPermissions};
    use tokio::net::TcpStream;

    use crate::store::AuthPool;

    async fn http_call(
        addr: SocketAddr,
        method: &str,
        path: &str,
        token: &str,
        body: Option<&str>,
    ) -> (u16, HashMap<String, String>, Vec<u8>) {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let payload = body.unwrap_or("");
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.unwrap();
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = std::str::from_utf8(&raw[..split]).unwrap();
        let mut lines = head.split("\r\n");
        let status: u16 = lines
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
            }
        }
        (status, headers, raw[split + 4..].to_vec())
    }

    fn register(path: &std::path::Path, username: &str, code: &str) -> crate::store::Identity {
        AuthPool::new(path.to_path_buf(), 1)
            .authenticate(Message {
                kind: "account_register".into(),
                username: username.into(),
                user_code: code.into(),
                account_password: "password123".into(),
                ..Message::default()
            })
            .unwrap()
    }

    #[tokio::test]
    async fn full_bot_open_api_ws_streaming_ephemeral_rate_limit_and_media_proxy() {
        let path = std::env::temp_dir().join(format!("lanchat-botapi-{}.db", Uuid::new_v4()));
        let store = Store::open(&path).unwrap();
        let alice = register(&path, "Alice", "a001");
        let bob = register(&path, "Bob", "b002");

        // Make Alice & Bob friends and create a shared group.
        let mut online_inner = Online::new(store, None, None);
        let (tx_a, mut rx_a) = mpsc::channel(64);
        let (tx_b, mut rx_b) = mpsc::channel(64);
        let id_a = Uuid::new_v4();
        let id_b = Uuid::new_v4();
        online_inner.register(id_a, alice.clone(), tx_a, true, true).unwrap();
        online_inner.register(id_b, bob.clone(), tx_b, true, true).unwrap();
        online_inner.store.0.execute(
            "INSERT INTO online_friendships(first_code,second_code,requested_by,accepted) VALUES ('a001','b002','a001',1)",
            [],
        ).unwrap();
        online_inner.command(
            id_a,
            Message {
                kind: "group_create".into(),
                command_id: "g1".into(),
                room: "研发群".into(),
                users: vec!["b002".into()],
                ..Message::default()
            },
        );
        let grp_reply = rx_a.try_recv().unwrap();
        let group_id = grp_reply.groups[0].id.clone();
        while rx_a.try_recv().is_ok() {}
        while rx_b.try_recv().is_ok() {}

        // Create an account bot for Alice bound to the group, with rich_media=false & room_actions=false initially.
        let created = online_inner
            .store
            .create_account_bot(
                "a001",
                AccountBotCreateRequest {
                    bot_type: "open".into(),
                    display_name: "小智".into(),
                    avatar: "🤖".into(),
                    visibility_scope: "selected_groups".into(),
                    allowed_group_ids: vec![group_id.clone()],
                    trigger_mode: "mention".into(),
                    permissions: BotPermissions {
                        basic_chat: true,
                        rich_media: false,
                        room_actions: false,
                    },
                },
            )
            .unwrap();
        let bot_id = created.bot.bot_id.clone();
        let token = created.bot_token.clone();

        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        online_inner.set_bot_event_sink(Some(ev_tx));
        let online = Arc::new(Mutex::new(online_inner));

        let api_state = BotApiState::new(
            Arc::clone(&online),
            BotApiConfig {
                rate_limit_per_window: 20,
                rate_window: Duration::from_secs(60),
                stream_idle_timeout: Duration::from_millis(220),
                media_ttl_secs: 120,
            },
        )
        .unwrap();
        api_state.spawn_background(ev_rx);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_state = Arc::clone(&api_state);
        tokio::spawn(async move {
            let _ = serve(listener, None, srv_state).await;
        });

        // 1. Connect WebSocket `/bot/v1/ws` and verify session.ready + live DM & slash events.
        let mut ws_stream = TcpStream::connect(addr).await.unwrap();
        let ws_key = "dGhlIHNhbXBsZSBub25jZQ==";
        let upgrade_req = format!(
            "GET /bot/v1/ws HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {ws_key}\r\nSec-WebSocket-Version: 13\r\nAuthorization: Bearer {token}\r\n\r\n"
        );
        ws_stream.write_all(upgrade_req.as_bytes()).await.unwrap();
        let mut resp_buf = [0u8; 512];
        let n = ws_stream.read(&mut resp_buf).await.unwrap();
        let header_end = resp_buf[..n].windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let resp_str = std::str::from_utf8(&resp_buf[..header_end]).unwrap();
        assert!(resp_str.contains("101 Switching Protocols"));
        assert!(resp_str.contains(&ws::accept_key(ws_key)));

        let (ws_r, mut ws_w) = tokio::io::split(ws_stream);
        let mut ws_reader: Box<dyn AsyncRead + Unpin + Send> = if header_end < n {
            let leftover = resp_buf[header_end..n].to_vec();
            Box::new(std::io::Cursor::new(leftover).chain(ws_r))
        } else {
            Box::new(ws_r)
        };
        let hello = ws::read_server_frame(&mut ws_reader).await.unwrap();
        let hello_json: Value = serde_json::from_slice(&hello.payload).unwrap();
        assert_eq!(hello_json["event"], "session.ready");

        // Verify RFC 6455 Ping/Pong round-trip over the WebSocket.
        ws::write_client_frame(&mut ws_w, ws::OP_PING, b"ping-check").await.unwrap();
        let pong = timeout(Duration::from_secs(2), ws::read_server_frame(&mut ws_reader))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pong.opcode, ws::OP_PONG);
        assert_eq!(pong.payload, b"ping-check");

        // Trigger a DM slash command from Alice -> pushed in real-time over WS!
        {
            let mut lock = online.lock().unwrap();
            lock.command(
                id_a,
                Message {
                    kind: "private_chat".into(),
                    message_id: "dm-slash-1".into(),
                    target_user_code: bot_id.clone(),
                    content: "/bot-ping".into(),
                    ..Message::default()
                },
            );
        }
        let slash_frame = timeout(Duration::from_secs(2), ws::read_server_frame(&mut ws_reader))
            .await
            .unwrap()
            .unwrap();
        let slash_json: Value = serde_json::from_slice(&slash_frame.payload).unwrap();
        assert_eq!(slash_json["event"], "command.slash");
        assert_eq!(slash_json["data"]["slash_command"], "/bot-ping");

        // 2. Multi-bubble POST + `request_id` idempotency.
        let multi_body = json!({
            "request_id": "idem-1",
            "bubbles": ["第一段", "第二段"]
        })
        .to_string();
        let (s1, _, b1) = http_call(addr, "POST", "/bot/v1/messages", &token, Some(&multi_body)).await;
        assert_eq!(s1, 200);
        let j1: Value = serde_json::from_slice(&b1).unwrap();
        assert_eq!(j1["message_ids"].as_array().unwrap().len(), 2);

        let (s2, _, b2) = http_call(addr, "POST", "/bot/v1/messages", &token, Some(&multi_body)).await;
        assert_eq!(s2, 200);
        let j2: Value = serde_json::from_slice(&b2).unwrap();
        assert_eq!(j1["message_ids"], j2["message_ids"], "idempotent resend must return exact original IDs");

        // 3. Group ephemeral ("仅触发者可见") delivered ONLY to Alice, NOT to Bob!
        while rx_a.try_recv().is_ok() {}
        while rx_b.try_recv().is_ok() {}
        let eph_body = json!({
            "group_id": group_id,
            "content": "这是只给 Alice 看的私密提示",
            "ephemeral": true,
            "visible_to_user_code": "a001"
        })
        .to_string();
        let (se, _, _) = http_call(addr, "POST", "/bot/v1/messages", &token, Some(&eph_body)).await;
        assert_eq!(se, 200);
        let alice_eph = rx_a.try_recv().unwrap();
        assert!(alice_eph.ephemeral);
        assert!(alice_eph.content.contains("只给 Alice"));
        assert!(rx_b.try_recv().is_err(), "ephemeral reply must NOT reach other group members");

        // 4. Streaming PATCH + reasoning_content + timeout watchdog auto-interruption!
        let stream_body = json!({
            "content": "思考中...",
            "reasoning_content": "第一步",
            "streaming": true
        })
        .to_string();
        let (ss, _, bs) = http_call(addr, "POST", "/bot/v1/messages", &token, Some(&stream_body)).await;
        assert_eq!(ss, 200);
        let stream_msg_id = serde_json::from_slice::<Value>(&bs).unwrap()["message_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let patch_body = json!({
            "content": "部分回答",
            "reasoning_content": "\n第二步",
            "append_reasoning": true
        })
        .to_string();
        let (sp, _, _) = http_call(
            addr,
            "PATCH",
            &format!("/bot/v1/messages/{stream_msg_id}"),
            &token,
            Some(&patch_body),
        )
        .await;
        assert_eq!(sp, 200);

        // Wait past stream_idle_timeout (220ms) -> watchdog marks interrupted with "回复中断，点击重试"!
        tokio::time::sleep(Duration::from_millis(450)).await;
        let (final_state, final_content): (String, String) = online
            .lock()
            .unwrap()
            .store
            .0
            .query_row(
                "SELECT stream_state,content FROM chat_messages WHERE message_id=?1",
                [&stream_msg_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(final_state, "interrupted");
        assert!(final_content.contains(INTERRUPTED_MARKER));

        // PATCH after interruption must fail with 409 Conflict.
        let (s_late, _, _) = http_call(
            addr,
            "PATCH",
            &format!("/bot/v1/messages/{stream_msg_id}"),
            &token,
            Some(&json!({"content": "late"}).to_string()),
        )
        .await;
        assert_eq!(s_late, 409);

        // 5. Permission gating: rich_media=false and room_actions=false rejected with 403!
        let (s_media_forbid, _, _) = http_call(
            addr,
            "POST",
            "/bot/v1/media/upload",
            &token,
            Some(&json!({"kind":"file","file_name":"a.txt","content_base64":"aGk="}).to_string()),
        )
        .await;
        assert_eq!(s_media_forbid, 403);
        let (s_room_forbid, _, _) = http_call(
            addr,
            "POST",
            "/bot/v1/rooms/actions",
            &token,
            Some(&json!({"group_id": group_id, "action": "list_members"}).to_string()),
        )
        .await;
        assert_eq!(s_room_forbid, 403);

        // 6. Media security proxy: sign valid image token & verify download + expiry/wrong-bot rejection!
        let png_bytes = b"\x89PNG\r\n\x1a\nFAKEPNGDATA";
        let conv_key = conversation("a001", &bot_id);
        {
            let lock = online.lock().unwrap();
            Store::persist_chat(
                &lock.store.0,
                &Message {
                    kind: "private_chat".into(),
                    message_id: "user-img-1".into(),
                    username: "Alice".into(),
                    user_code: "a001".into(),
                    target_user_code: bot_id.clone(),
                    content: "[图片]".into(),
                    image_size: png_bytes.len() as i64,
                    created_at: now(),
                    delivery_state: "sent".into(),
                    ..Message::default()
                },
                "private",
                &conv_key,
                "a001",
                &bot_id,
                Some(png_bytes),
            )
            .unwrap();
        }
        let media_token = api_state
            .signer
            .sign(&MediaClaims {
                bot_id: bot_id.clone(),
                conversation_kind: "private".into(),
                conversation_key: conv_key.clone(),
                media_kind: "image".into(),
                media_id: "user-img-1".into(),
                exp: now_unix_secs() + 120,
            })
            .unwrap();
        let (s_dl, dl_headers, dl_body) = http_call(
            addr,
            "GET",
            &format!("/bot/v1/media/{media_token}"),
            &token,
            None,
        )
        .await;
        assert_eq!(s_dl, 200);
        assert_eq!(dl_body, png_bytes);
        assert_eq!(dl_headers.get("content-type").map(String::as_str), Some("image/png"));

        // Expired token rejected with 403.
        let expired_token = api_state
            .signer
            .sign(&MediaClaims {
                bot_id: bot_id.clone(),
                conversation_kind: "private".into(),
                conversation_key: conv_key,
                media_kind: "image".into(),
                media_id: "user-img-1".into(),
                exp: now_unix_secs() - 10,
            })
            .unwrap();
        let (s_exp, _, _) = http_call(
            addr,
            "GET",
            &format!("/bot/v1/media/{expired_token}"),
            &token,
            None,
        )
        .await;
        assert_eq!(s_exp, 403);

        // 7. Rate limiter returns 429 + Retry-After header.
        let mut hit_429 = false;
        for _ in 0..25 {
            let (st, hdrs, _) = http_call(addr, "GET", "/bot/v1/me", &token, None).await;
            if st == 429 {
                let retry: u64 = hdrs.get("retry-after").unwrap().parse().unwrap();
                assert!(retry >= 1);
                hit_429 = true;
                break;
            }
        }
        assert!(hit_429, "rate limiter must return 429 with Retry-After");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }

    #[test]
    fn media_url_validator_blocks_ssrf_and_internal_networks() {
        for bad in [
            "http://example.com/a.png",
            "https://user:pass@example.com/a.png",
            "https://localhost/a.png",
            "https://api.internal/a.png",
            "https://printer.local/a.png",
            "https://127.0.0.1/a.png",
            "https://10.0.0.5/a.png",
            "https://172.16.1.2/a.png",
            "https://192.168.1.1/a.png",
            "https://169.254.169.254/latest/meta-data",
            "https://100.64.0.1/a.png",
            "https://[::1]/a.png",
            "https://[fc00::1]/a.png",
            "https://[fe80::1]/a.png",
            "https://[::ffff:127.0.0.1]/a.png",
        ] {
            assert!(
                media::validate_safe_external_media_url(bad).is_err(),
                "SSRF URL must be rejected: {bad}"
            );
        }
        assert!(media::validate_safe_external_media_url("https://cdn.example.com/file.png").is_ok());
    }

    #[tokio::test]
    async fn ws_disconnect_auto_finalizes_open_stream_and_confirm_card_round_trips() {
        let path = std::env::temp_dir().join(format!("lanchat-botws-{}.db", Uuid::new_v4()));
        let store = Store::open(&path).unwrap();
        let alice = register(&path, "Alice", "a001");
        let mut online_inner = Online::new(store, None, None);
        let (tx_a, _rx_a) = mpsc::channel(64);
        let id_a = Uuid::new_v4();
        online_inner.register(id_a, alice, tx_a, true, true).unwrap();

        let created = online_inner
            .store
            .create_account_bot(
                "a001",
                AccountBotCreateRequest {
                    bot_type: "dsh".into(),
                    display_name: "大肥鱼".into(),
                    permissions: BotPermissions {
                        basic_chat: true,
                        rich_media: true,
                        room_actions: false,
                    },
                    ..AccountBotCreateRequest::default()
                },
            )
            .unwrap();
        let token = created.bot_token.clone();

        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        online_inner.set_bot_event_sink(Some(ev_tx));
        let online = Arc::new(Mutex::new(online_inner));

        // Long idle timeout (60s) so ONLY WebSocket disconnect can trigger interruption!
        let api_state = BotApiState::new(
            Arc::clone(&online),
            BotApiConfig {
                rate_limit_per_window: 60,
                rate_window: Duration::from_secs(60),
                stream_idle_timeout: Duration::from_secs(60),
                media_ttl_secs: 120,
            },
        )
        .unwrap();
        api_state.spawn_background(ev_rx);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_state = Arc::clone(&api_state);
        tokio::spawn(async move {
            let _ = serve(listener, None, srv_state).await;
        });

        // Connect WS
        let mut ws_stream = TcpStream::connect(addr).await.unwrap();
        let upgrade = format!(
            "GET /bot/v1/ws HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nAuthorization: Bearer {token}\r\n\r\n"
        );
        ws_stream.write_all(upgrade.as_bytes()).await.unwrap();
        let mut resp_buf = [0u8; 512];
        let n = ws_stream.read(&mut resp_buf).await.unwrap();
        let header_end = resp_buf[..n].windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let (ws_r, _ws_w) = tokio::io::split(ws_stream);
        let mut reader: Box<dyn AsyncRead + Unpin + Send> = if header_end < n {
            Box::new(std::io::Cursor::new(resp_buf[header_end..n].to_vec()).chain(ws_r))
        } else {
            Box::new(ws_r)
        };
        let _hello = ws::read_server_frame(&mut reader).await.unwrap();

        // Bot posts a confirmation card + opens a streaming message.
        let (sc, _, bc) = http_call(
            addr,
            "POST",
            "/bot/v1/messages",
            &token,
            Some(
                &json!({
                    "content": "是否允许执行脚本？",
                    "confirm_card": { "title": "执行脚本", "description": "只运行一次" }
                })
                .to_string(),
            ),
        )
        .await;
        assert_eq!(sc, 200);
        let card_id = serde_json::from_slice::<Value>(&bc).unwrap()["card_id"]
            .as_str()
            .unwrap()
            .to_owned();

        // Alice approves card -> Bot immediately receives `confirm.responded` over WS!
        {
            let mut lock = online.lock().unwrap();
            lock.command(
                id_a,
                Message {
                    kind: "bot.confirm.respond".into(),
                    command_id: "resp-1".into(),
                    content: json!({ "card_id": card_id, "decision": "approve" }).to_string(),
                    ..Message::default()
                },
            );
        }
        let cb_frame = timeout(Duration::from_secs(2), ws::read_server_frame(&mut reader))
            .await
            .unwrap()
            .unwrap();
        let cb_json: Value = serde_json::from_slice(&cb_frame.payload).unwrap();
        assert_eq!(cb_json["event"], "confirm.responded");
        assert_eq!(cb_json["data"]["decision"], "approved");

        // Open a streaming reply, then abruptly drop the WebSocket connection!
        let (ss, _, bs) = http_call(
            addr,
            "POST",
            "/bot/v1/messages",
            &token,
            Some(&json!({"content": "流式输出中", "streaming": true}).to_string()),
        )
        .await;
        assert_eq!(ss, 200);
        let stream_id = serde_json::from_slice::<Value>(&bs).unwrap()["message_id"]
            .as_str()
            .unwrap()
            .to_owned();

        drop(reader);
        drop(_ws_w);
        tokio::time::sleep(Duration::from_millis(150)).await;

        let (state_after, content_after): (String, String) = online
            .lock()
            .unwrap()
            .store
            .0
            .query_row(
                "SELECT stream_state,content FROM chat_messages WHERE message_id=?1",
                [&stream_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(state_after, "interrupted");
        assert!(content_after.contains(INTERRUPTED_MARKER));

        // Bot with rich_media=true can upload a file cleanly!
        let (su, _, bu) = http_call(
            addr,
            "POST",
            "/bot/v1/media/upload",
            &token,
            Some(
                &json!({
                    "kind": "file",
                    "file_name": "report.txt",
                    "content_base64": BASE64.encode(b"hello bot media"),
                    "caption": "附上报告"
                })
                .to_string(),
            ),
        )
        .await;
        assert_eq!(su, 200);
        let uploaded: Value = serde_json::from_slice(&bu).unwrap();
        assert_eq!(uploaded["size_bytes"], 15);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }

    #[tokio::test]
    async fn concurrent_patch_stop_ws_disconnect_and_rate_limit_never_deadlock() {
        let path = std::env::temp_dir().join(format!("lanchat-botconc-{}.db", Uuid::new_v4()));
        let store = Store::open(&path).unwrap();
        let alice = register(&path, "Alice", "a001");
        let mut online_inner = Online::new(store, None, None);
        let (tx_a, _rx_a) = mpsc::channel(256);
        let id_a = Uuid::new_v4();
        online_inner.register(id_a, alice, tx_a, true, true).unwrap();

        let bot1 = online_inner
            .store
            .create_account_bot(
                "a001",
                AccountBotCreateRequest {
                    bot_type: "dsh".into(),
                    display_name: "并发压力机器人1".into(),
                    permissions: BotPermissions {
                        basic_chat: true,
                        rich_media: true,
                        room_actions: false,
                    },
                    ..AccountBotCreateRequest::default()
                },
            )
            .unwrap();
        let bot2 = online_inner
            .store
            .create_account_bot(
                "a001",
                AccountBotCreateRequest {
                    bot_type: "dsh".into(),
                    display_name: "并发压力机器人2".into(),
                    permissions: BotPermissions {
                        basic_chat: true,
                        rich_media: false,
                        room_actions: false,
                    },
                    ..AccountBotCreateRequest::default()
                },
            )
            .unwrap();
        let token1 = bot1.bot_token.clone();
        let token2 = bot2.bot_token.clone();

        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        online_inner.set_bot_event_sink(Some(ev_tx));
        let online = Arc::new(Mutex::new(online_inner));

        let api_state = BotApiState::new(
            Arc::clone(&online),
            BotApiConfig {
                rate_limit_per_window: 12,
                rate_window: Duration::from_secs(60),
                stream_idle_timeout: Duration::from_millis(40),
                media_ttl_secs: 120,
            },
        )
        .unwrap();
        api_state.spawn_background(ev_rx);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_state = Arc::clone(&api_state);
        let server_task = tokio::spawn(async move {
            let _ = serve(listener, None, srv_state).await;
        });

        let swarm_result = timeout(Duration::from_secs(10), async {
            let mut stream_ids = Vec::new();
            for round in 0..4 {
                let (st, _, body) = http_call(
                    addr,
                    "POST",
                    "/bot/v1/messages",
                    &token1,
                    Some(&json!({"content": format!("stream-{round}"), "streaming": true}).to_string()),
                )
                .await;
                if st == 200
                    && let Some(id) = serde_json::from_slice::<Value>(&body)
                        .ok()
                        .and_then(|v| v["message_id"].as_str().map(str::to_owned))
                {
                    stream_ids.push(id);
                }
            }
            assert!(!stream_ids.is_empty(), "at least one streaming message should be created");

            // Concurrently hammer PATCH, /stop, abrupt WS connect+drop, stale watchdog, and rate-limited /me.
            let patch_and_stop = {
                let token1 = token1.clone();
                let ids = stream_ids.clone();
                tokio::spawn(async move {
                    let mut handles = Vec::new();
                    for (idx, msg_id) in ids.into_iter().enumerate() {
                        for chunk in 0..3 {
                            let tok = token1.clone();
                            let id = msg_id.clone();
                            handles.push(tokio::spawn(async move {
                                let (code, _, _) = http_call(
                                    addr,
                                    "PATCH",
                                    &format!("/bot/v1/messages/{id}"),
                                    &tok,
                                    Some(
                                        &json!({
                                            "content": format!(" chunk-{idx}-{chunk}"),
                                            "append": true,
                                            "done": chunk == 2
                                        })
                                        .to_string(),
                                    ),
                                )
                                .await;
                                assert!(matches!(code, 200 | 409 | 429), "unexpected PATCH status: {code}");
                            }));
                        }
                        let tok = token1.clone();
                        let id = msg_id.clone();
                        handles.push(tokio::spawn(async move {
                            let (code, _, _) = http_call(
                                addr,
                                "POST",
                                &format!("/bot/v1/messages/{id}/stop"),
                                &tok,
                                None,
                            )
                            .await;
                            assert!(matches!(code, 200 | 409 | 429), "unexpected stop status: {code}");
                        }));
                    }
                    for h in handles {
                        h.await.unwrap();
                    }
                })
            };

            let ws_churn = {
                let token1 = token1.clone();
                tokio::spawn(async move {
                    for _ in 0..4 {
                        if let Ok(mut ws_stream) = TcpStream::connect(addr).await {
                            let upgrade = format!(
                                "GET /bot/v1/ws HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nAuthorization: Bearer {token1}\r\n\r\n"
                            );
                            let _ = ws_stream.write_all(upgrade.as_bytes()).await;
                            let mut buf = [0u8; 256];
                            let _ = timeout(Duration::from_millis(200), ws_stream.read(&mut buf)).await;
                            // Abrupt drop forces finalize_bot_streams to race with PATCH/stop.
                            drop(ws_stream);
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
            };

            let rate_limit_storm = {
                let token2 = token2.clone();
                tokio::spawn(async move {
                    let mut ok_count = 0usize;
                    let mut limited_count = 0usize;
                    let mut handles = Vec::new();
                    for _ in 0..20 {
                        let tok = token2.clone();
                        handles.push(tokio::spawn(async move {
                            let (code, _, _) = http_call(addr, "GET", "/bot/v1/me", &tok, None).await;
                            code
                        }));
                    }
                    for h in handles {
                        match h.await.unwrap() {
                            200 => ok_count += 1,
                            429 => limited_count += 1,
                            other => panic!("unexpected /bot/v1/me status: {other}"),
                        }
                    }
                    (ok_count, limited_count)
                })
            };

            let watchdog_storm = {
                let st = Arc::clone(&api_state);
                tokio::spawn(async move {
                    for _ in 0..10 {
                        st.finalize_stale_streams();
                        tokio::time::sleep(Duration::from_millis(8)).await;
                    }
                })
            };

            patch_and_stop.await.unwrap();
            ws_churn.await.unwrap();
            let (ok_count, limited_count) = rate_limit_storm.await.unwrap();
            watchdog_storm.await.unwrap();
            assert!(ok_count >= 1, "rate-limited bot should observe initial 200 responses");
            assert!(limited_count >= 1, "rate-limited bot should trigger 429 cleanly under burst");

            // Finalize any remaining streams and verify every created stream reached a terminal state.
            api_state.finalize_bot_streams(&bot1.bot.bot_id);
            for msg_id in &stream_ids {
                let state_after: String = online
                    .lock()
                    .unwrap()
                    .store
                    .0
                    .query_row(
                        "SELECT stream_state FROM chat_messages WHERE message_id=?1",
                        [msg_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert!(
                    state_after == "done" || state_after == "interrupted",
                    "stream {msg_id} stuck in non-terminal state: {state_after}"
                );
            }
        })
        .await;

        server_task.abort();
        swarm_result.expect("bot_api concurrent PATCH/stop/WS-disconnect/rate-limit stress test deadlocked");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }
}
