pub mod lan_uri;
pub mod mls;
pub mod recovery;

#[cfg(feature = "desktop")]
mod discovery;
#[cfg(feature = "desktop")]
mod session;
#[cfg(feature = "desktop")]
mod state;
#[cfg(feature = "desktop")]
mod transfers;
#[cfg(feature = "desktop")]
mod trust;

#[cfg(feature = "desktop")]
pub use trust::{certificate_code, certificate_code_from_pem};

#[cfg(feature = "desktop")]
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[cfg(feature = "desktop")]
use anyhow::{Context, Result, bail, ensure};
#[cfg(feature = "desktop")]
use chrono::{SecondsFormat, Utc};
#[cfg(feature = "desktop")]
use lan_chat_protocol::{
    AccountBot, AccountBotWithToken, BOT_PERSONA_ERROR_MAX_BYTES, BOT_PERSONA_ID_MAX_BYTES,
    BOT_PERSONA_PROMPT_MAX_BYTES, BOT_PLATFORM, BotPersona, BotPersonaRef, BotPersonaSummary,
    E2EE_DM_TEXT, E2EE_GROUP_TEXT, JoinUri, LAN_DIRECTORY_PAGE, LAN_HISTORY_PAGES, LAN_ROOM_ROLES,
    MAX_FRAME_BYTES, Message, ONLINE_BOT_KEY_SYNC, ONLINE_BOT_PERSONA_SYNC, ONLINE_BOT_SETTINGS,
    ONLINE_CHUNK_BYTES, ONLINE_FILES, ONLINE_GROUP_ATTACHMENTS, ONLINE_GROUP_MANAGEMENT,
    ONLINE_GROUPS, ONLINE_HISTORY_PAGES, ONLINE_IMAGES, ONLINE_SOCIAL, OnlineBotSettings,
    OnlineBotSettingsWithKey, RECOVERY_BACKUP, ROOM_PASSWORD,
};
#[cfg(feature = "desktop")]
use ring::digest::{SHA256, digest};
#[cfg(feature = "desktop")]
use serde::Deserialize;
#[cfg(feature = "desktop")]
use serde_json::{Value, json};
#[cfg(feature = "desktop")]
use uuid::Uuid;

#[cfg(feature = "desktop")]
use session::{Login, Network};
#[cfg(feature = "desktop")]
use state::{ConnectionForm, Conversation, State, merge};
#[cfg(feature = "desktop")]
use trust::{CertificateChanged, PINS_FILE, PinCheck, Pins};

#[cfg(feature = "desktop")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Edition {
    Lan,
    Online,
}

#[cfg(feature = "desktop")]
impl Edition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lan => "lan",
            Self::Online => "online",
        }
    }
}

#[cfg(feature = "desktop")]
pub enum Pick {
    Certificate,
    Attachment,
    Image,
    OnlineFiles,
}

#[cfg(feature = "desktop")]
pub trait Ui: Send + Sync {
    fn emit(&self, event: &str, payload: Value);
    fn choose(&self, kind: Pick) -> Result<Vec<PathBuf>>;
    fn save(&self, filename: &str) -> Result<Option<PathBuf>>;
    fn copy(&self, text: &str) -> Result<()>;
}

#[cfg(feature = "desktop")]
pub struct Client {
    dir: PathBuf,
    /// 首次运行生成并落盘的设备密钥，用于把局域网账号绑定到这台设备。
    device_secret: String,
    /// 从历史在线目录迁移的独立设备密钥（若有），避免双旧目录合并时破坏既有 MLS 状态。
    online_device_secret: Option<String>,
    /// 从历史局域网目录迁移的独立设备密钥（若有），避免破坏房主端设备绑定。
    lan_device_secret: Option<String>,
    host_dir: PathBuf,
    server_file: PathBuf,
    state: Mutex<State>,
    lifecycle: tokio::sync::Mutex<()>,
    /// 最近一次窗口拖放的文件：一次性 id 与宿主登记的路径。前端只拿到 id。
    dropped: Mutex<Option<(String, Vec<PathBuf>)>>,
    ui: Arc<dyn Ui>,
}

#[cfg(feature = "desktop")]
#[derive(Deserialize)]
struct Command {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    payload: Value,
}

#[cfg(feature = "desktop")]
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Payload {
    #[serde(flatten)]
    form: ConnectionForm,
    password: String,
    join_code: String,
    register: bool,
    room: String,
    room_password: String,
    is_private: bool,
    host_id: String,
    display_name: String,
    target_user_code: String,
    group_id: String,
    users: Vec<String>,
    message_id: String,
    attachment_id: String,
    image_size: i64,
    drop_id: String,
    fingerprint_sha256: String,
    content: String,
    openapi_key: Option<String>,
    query: String,
    action: String,
    text: String,
    mode: String,
    enabled: bool,
    revision: i64,
    recovery_code: String,
    force_reset: bool,
    card_id: String,
    decision: String,
}

/// 在线版首次启动预置的服务器地址。
///
/// 刻意留空：把生产地址写进安装包等于把它公开给每个下载者，也让自建部署的连接页默认连到
/// 别人的服务器。用户保存过的地址始终优先；首次启动时由连接页要求填写。
#[cfg(feature = "desktop")]
const ONLINE_DEFAULT_SERVER: &str = "";

#[cfg(feature = "desktop")]
fn read_optional_connection(path: &Path) -> Result<Option<ConnectionForm>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).context("读取连接设置")?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("读取连接设置"),
    }
}

#[cfg(feature = "desktop")]
fn read_optional_secret(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| value.len() >= 16)
}

#[cfg(feature = "desktop")]
fn probe_local_host_port_busy() -> bool {
    match std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 8888)) {
        Ok(listener) => {
            drop(listener);
            false
        }
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => true,
        Err(_) => false,
    }
}

#[cfg(feature = "desktop")]
impl Client {
    pub fn new(
        edition: Edition,
        dir: PathBuf,
        host_dir: PathBuf,
        server_file: PathBuf,
        ui: Arc<dyn Ui>,
    ) -> Result<Self> {
        fs::create_dir_all(&dir)?;
        let legacy_saved = read_optional_connection(&dir.join("desktop-connection.json"))?;
        let saved_online = read_optional_connection(&dir.join("desktop-connection-online.json"))?
            .or_else(|| (edition == Edition::Online).then(|| legacy_saved.clone()).flatten())
            .unwrap_or_else(|| ConnectionForm {
                server_ip: ONLINE_DEFAULT_SERVER.into(),
                ..ConnectionForm::default()
            });
        let saved_lan = read_optional_connection(&dir.join("desktop-connection-lan.json"))?
            .or_else(|| (edition == Edition::Lan).then(|| legacy_saved.clone()).flatten())
            .unwrap_or_default();
        let saved = match edition {
            Edition::Online => saved_online.clone(),
            Edition::Lan => saved_lan.clone(),
        };
        let secret_path = dir.join("device-secret");
        let device_secret = match read_optional_secret(&secret_path) {
            Some(value) => value,
            None => {
                let generated = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
                fs::write(&secret_path, &generated).context("保存设备密钥")?;
                generated
            }
        };
        let online_device_secret = read_optional_secret(&dir.join("device-secret-online"));
        let lan_device_secret = read_optional_secret(&dir.join("device-secret-lan"));
        let trusted = dir.join("trusted-hosts");
        let mut initial_state = State::new(edition, saved)
            .with_saved_forms(saved_online, saved_lan)
            .with_trusted_dir(trusted);
        if server_file.is_file() {
            initial_state.host_port_busy = probe_local_host_port_busy();
        }
        Ok(Self {
            dir,
            device_secret,
            online_device_secret,
            lan_device_secret,
            host_dir,
            server_file,
            state: Mutex::new(initial_state),
            lifecycle: tokio::sync::Mutex::new(()),
            dropped: Mutex::new(None),
            ui,
        })
    }

    pub(crate) fn device_secret_for(&self, edition: Edition) -> &str {
        match edition {
            Edition::Online => self
                .online_device_secret
                .as_deref()
                .unwrap_or(&self.device_secret),
            Edition::Lan => self
                .lan_device_secret
                .as_deref()
                .unwrap_or(&self.device_secret),
        }
    }

    fn current_edition(&self) -> Edition {
        self.state.lock().expect("client state").edition
    }

    /// 登记一次窗口拖放的文件，返回给前端的一次性 id；新的拖放会顶替尚未使用的旧拖放。
    pub fn register_drop(&self, paths: Vec<PathBuf>) -> String {
        let id = Uuid::new_v4().to_string();
        *self.dropped.lock().expect("dropped files") = Some((id.clone(), paths));
        id
    }

    /// 取出与 id 匹配的拖放路径。无论是否匹配，登记都在这次调用后作废。
    fn take_drop(&self, id: &str) -> Result<Vec<PathBuf>> {
        match self.dropped.lock().expect("dropped files").take() {
            Some((registered, paths)) if registered == id => Ok(paths),
            _ => bail!("拖入的文件已失效，请重新拖入"),
        }
    }

    pub fn state(&self) -> Value {
        self.snapshot(&self.state.lock().expect("client state"))
    }

    pub async fn close(&self) -> Result<()> {
        let _lifecycle = self.lifecycle.lock().await;
        self.stop_session().await?;
        self.publish(&self.state.lock().expect("client state"));
        Ok(())
    }

    pub async fn dispatch(self: &Arc<Self>, raw: &str) -> Result<()> {
        let command: Command = serde_json::from_str(raw).context("读取桌面命令")?;
        ensure!(
            (1..=48).contains(&command.id.len())
                && !command.kind.is_empty()
                && command.payload.is_object(),
            "桌面命令需要有效的 id、type 和 payload"
        );
        let payload =
            serde_json::from_value(command.payload.clone()).context("读取桌面命令参数")?;
        match Box::pin(self.execute(&command, payload)).await {
            Ok(Some(mut fields)) => {
                fields["id"] = json!(command.id);
                fields["ok"] = json!(true);
                self.ui.emit("chat:result", fields);
            }
            Ok(None) => (),
            Err(error) => self.result(&command.id, Err(error)),
        }
        Ok(())
    }

    async fn execute(
        self: &Arc<Self>,
        command: &Command,
        mut payload: Payload,
    ) -> Result<Option<Value>> {
        let kind = command.kind.as_str();
        let id = &command.id;
        match kind {
            "session.setMode" => {
                let target = match payload.mode.as_str() {
                    "online" => Edition::Online,
                    "lan" => Edition::Lan,
                    _ => bail!("未知连接模式"),
                };
                let _lifecycle = self.lifecycle.lock().await;
                self.stop_session_for(target).await?;
                let mut state = self.state.lock().expect("client state");
                if target == Edition::Lan && self.server_file.is_file() {
                    state.host_port_busy = probe_local_host_port_busy();
                }
                self.publish(&state);
            }
            "session.connectOnline"
            | "session.connectRemote"
            | "session.connectLocalHost"
            | "session.connectDiscoveredHost" => {
                let online = kind == "session.connectOnline";
                let target_edition = if online {
                    Edition::Online
                } else {
                    Edition::Lan
                };
                let host = kind == "session.connectLocalHost";
                if host {
                    ensure!(
                        self.server_file.is_file(),
                        "未找到本地房主引擎 lan-chat-server.exe，仅禁用创建本地聊天室，可正常加入局域网或登录在线账号"
                    );
                    if probe_local_host_port_busy() {
                        let mut state = self.state.lock().expect("client state");
                        state.host_port_busy = true;
                        self.publish(&state);
                        bail!(
                            "本地 8888 端口已被占用，仅禁用创建本地聊天室，可正常加入局域网或登录在线账号"
                        );
                    }
                    payload.form.server_ip = "127.0.0.1".into();
                    payload.form.server_port = 8888;
                    payload.form.tls_server_name = "localhost".into();
                    payload.form.ca_file = self.host_dir.join("certs/server-lan.crt");
                }
                let mut trust = None;
                let mut pin = None;
                if kind == "session.connectDiscoveredHost" {
                    let discovered = self
                        .state
                        .lock()
                        .expect("client state")
                        .discovered
                        .find(&payload.host_id)
                        .cloned()
                        .filter(|host| host.recent())
                        .context("房主已离开，请重新搜索")?;
                    payload.form.server_ip = discovered.address;
                    payload.form.server_port = discovered.port;
                    payload.form.tls_server_name = "localhost".into();
                    if discovered.path.is_file() {
                        payload.form.ca_file = discovered.path;
                    } else {
                        if Pins::load(self.dir.join(PINS_FILE))?
                            .check(&discovered.name, &discovered.key)
                            == PinCheck::Changed
                        {
                            return Err(CertificateChanged {
                                host: discovered.name,
                            }
                            .into());
                        }
                        ensure!(
                            payload.fingerprint_sha256 == discovered.id,
                            "请先核对并确认房主证书指纹"
                        );
                        // 未信任的证书先放在 trusted-hosts 之外；TLS 与登录成功后才移入。
                        let pending = self
                            .dir
                            .join(format!(".pending-host-{}.crt", Uuid::new_v4()));
                        fs::write(&pending, discovered.certificate)?;
                        payload.form.ca_file = pending;
                        trust = Some(discovered.path);
                        pin = Some((discovered.name, discovered.key));
                    }
                }
                let pending = trust.is_some().then(|| payload.form.ca_file.clone());
                let result = self
                    .connect(Login {
                        edition: target_edition,
                        form: payload.form,
                        password: payload.password,
                        join_code: payload.join_code,
                        register: payload.register,
                        host,
                        trust,
                        pin,
                    })
                    .await;
                // 会话没有启动时由这里清理；启动后由会话在结束时清理。
                if result.is_err()
                    && let Some(pending) = pending
                {
                    fs::remove_file(pending)?;
                }
                result?;
            }
            "session.disconnect" => {
                self.close().await?;
            }
            "session.discoverLanHosts" => {
                {
                    let state = self.state.lock().expect("client state");
                    ensure!(
                        state.phase != "connected" || state.edition == Edition::Lan,
                        "当前处于在线模式，请先切换到局域网模式"
                    );
                }
                self.scan().await?;
            }
            "session.chooseCertificate" => {
                let file = self.choose(Pick::Certificate).await?.into_iter().next();
                return Ok(Some(json!({"certificateFile":file})));
            }
            "session.forgetHostPin" => {
                let name = self
                    .state
                    .lock()
                    .expect("client state")
                    .discovered
                    .find(&payload.host_id)
                    .map(|host| host.name.clone())
                    .context("房主已离开，请重新搜索")?;
                let forgotten = Pins::load(self.dir.join(PINS_FILE))?.forget(&name)?;
                return Ok(Some(json!({"forgotten":forgotten})));
            }
            "session.hostCertificateCode" => {
                let pem = fs::read(self.host_dir.join("certs/server-lan.crt"))
                    .context("房主证书还没有生成")?;
                return Ok(Some(
                    json!({"certificateCode":certificate_code_from_pem(&pem)?}),
                ));
            }
            "session.joinInvite" => {
                ensure!(self.current_edition() == Edition::Lan, "在线模式没有入房码");
                let (code, name) = {
                    let state = self.state.lock().expect("client state");
                    let (join, _) = state
                        .join
                        .as_ref()
                        .context("入房码尚未就绪，请先作为房主连接")?;
                    (join.join_code.clone(), state.identity.username.clone())
                };
                let host = if payload.form.server_ip.trim().is_empty() {
                    lan_ipv4().context("无法确定本机局域网地址，请手动填写")?
                } else {
                    payload.form.server_ip.trim().to_owned()
                };
                let pem = fs::read(self.host_dir.join("certs/server-lan.crt"))
                    .context("房主证书还没有生成")?;
                let invite = JoinUri {
                    host,
                    port: 8888,
                    code: code.to_ascii_uppercase(),
                    fingerprint: certificate_code_from_pem(&pem)?,
                    name: (!name.is_empty()).then(|| truncate(&name, INVITE_NAME_BYTES).to_owned()),
                };
                // Round-trip through the parser so the QR never carries a link guests reject.
                let uri = invite.to_string();
                uri.parse::<JoinUri>().context("入房链接无效")?;
                return Ok(Some(json!({"joinInvite":{
                    "uri":uri,"host":invite.host,"port":invite.port,"code":invite.code,
                    "certificateCode":invite.fingerprint
                }})));
            }
            "message.copy" => self.ui.copy(&payload.text)?,
            "recovery.backup.generateCode" => {
                let code = crate::recovery::generate_recovery_code()?;
                return Ok(Some(json!({ "recoveryCode": code })));
            }
            "recovery.backup.create" => {
                let session = self.active_session()?;
                ensure!(
                    self.current_edition() == Edition::Online && session.has(RECOVERY_BACKUP),
                    "当前服务器不支持聊天记录云端恢复备份"
                );
                let result = Box::pin(
                    self.create_recovery_backup(&session.connection, &payload.recovery_code),
                )
                .await?;
                return Ok(Some(json!({ "recoveryBackup": result })));
            }
            "recovery.backup.restore" => {
                let session = self.active_session()?;
                ensure!(
                    self.current_edition() == Edition::Online && session.has(RECOVERY_BACKUP),
                    "当前服务器不支持聊天记录云端恢复备份"
                );
                let result = Box::pin(
                    self.restore_recovery_backup(&session.connection, &payload.recovery_code),
                )
                .await?;
                return Ok(Some(json!({ "recoveryBackup": result })));
            }
            "recovery.backup.delete" => {
                let session = self.active_session()?;
                ensure!(
                    self.current_edition() == Edition::Online && session.has(RECOVERY_BACKUP),
                    "当前服务器不支持聊天记录云端恢复备份"
                );
                session
                    .connection
                    .request(Message {
                        kind: "recovery_backup_delete".into(),
                        ..Message::default()
                    })
                    .await?;
                return Ok(Some(json!({ "recoveryBackup": { "deleted": true } })));
            }
            "e2ee.resetKeys" => {
                let session = self.active_session()?;
                Box::pin(self.reset_e2ee_keys(&session, payload.force_reset)).await?;
                return Ok(Some(json!({})));
            }
            "chat.sendPrivate" => {
                ensure!(
                    !payload.content.trim().is_empty()
                        && payload.content.len() <= MAX_FRAME_BYTES,
                    "消息为空或超过长度上限"
                );
                ensure!(
                    !payload.target_user_code.trim().is_empty(),
                    "私信对象代码不能为空"
                );
                let session = self.active_session()?;
                let (self_code, peer_title, formal_is_bot) = {
                    let state = self.state.lock().expect("client state");
                    let self_code = state.identity.user_code.clone();
                    let lower = payload.target_user_code.to_ascii_lowercase();
                    let peer = state.direct.get(&lower);
                    let title = peer.map(|c| c.title.clone()).unwrap_or_default();
                    let is_bot = peer.is_some_and(|c| c.is_bot);
                    (self_code, title, is_bot)
                };
                let is_self = !self_code.is_empty()
                    && self_code.eq_ignore_ascii_case(&payload.target_user_code);
                let peer_is_bot = if session.has(BOT_PLATFORM) {
                    formal_is_bot
                } else {
                    formal_is_bot || transfers::is_bot_peer(&payload.target_user_code, &peer_title)
                };
                let encrypt_dm = session.has(E2EE_DM_TEXT) && (is_self || !peer_is_bot);
                let message_id = if lan_chat_protocol::is_valid_client_message_id(id) {
                    id.to_owned()
                } else {
                    Uuid::new_v4().to_string()
                };
                if encrypt_dm {
                    let dm_gid = transfers::dm_mls_group_id(&self_code, &payload.target_user_code);
                    let targets = if is_self {
                        vec![self_code.to_ascii_lowercase()]
                    } else {
                        vec![
                            self_code.to_ascii_lowercase(),
                            payload.target_user_code.to_ascii_lowercase(),
                        ]
                    };
                    Box::pin(self.ensure_group_e2ee(
                        &session.connection,
                        "",
                        &dm_gid,
                        &targets,
                    ))
                    .await?;
                    let crypto_envelope = {
                        let mut guard = session.connection.crypto.lock().expect("MLS state");
                        let crypto = guard.as_mut().context("加密组件未就绪")?;
                        crypto.protect_group_text(&dm_gid, &message_id, &payload.content)?
                    };
                    let mut wire = Message {
                        kind: "private_chat".into(),
                        message_id: message_id.clone(),
                        command_id: id.clone(),
                        room: payload.room.clone(),
                        target_user_code: payload.target_user_code.clone(),
                        group_id: payload.group_id.clone(),
                        content: String::new(),
                        crypto: Some(crypto_envelope),
                        ..Message::default()
                    };
                    session.connection.send(wire.clone())?;
                    let mut state = self.state.lock().expect("client state");
                    state.outgoing.insert(message_id, wire.clone());
                    wire.username.clone_from(&state.identity.username);
                    wire.user_code.clone_from(&state.identity.user_code);
                    wire.content = payload.content;
                    wire.created_at = now();
                    wire.delivery_state = "queued".into();
                    let edition = state.edition;
                    state.add(wire, edition, None, false);
                    self.publish(&state);
                    return Ok(Some(json!({})));
                }
                let mut state = self.state.lock().expect("client state");
                let mut message = Message {
                    kind: "private_chat".into(),
                    message_id: message_id.clone(),
                    command_id: id.clone(),
                    room: payload.room,
                    target_user_code: payload.target_user_code,
                    group_id: payload.group_id,
                    content: payload.content,
                    ..Message::default()
                };
                session.connection.send(message.clone())?;
                state.outgoing.insert(message_id, message.clone());
                message.username.clone_from(&state.identity.username);
                message.user_code.clone_from(&state.identity.user_code);
                message.created_at = now();
                message.delivery_state = "queued".into();
                let edition = state.edition;
                state.add(message, edition, None, false);
                self.publish(&state);
                return Ok(Some(json!({})));
            }
            "chat.sendRoom" | "chat.sendGroup" => {
                ensure!(
                    !payload.content.trim().is_empty() && payload.content.len() <= MAX_FRAME_BYTES,
                    "消息为空或超过长度上限"
                );
                let session = self.active_session()?;
                let encrypt_group = session.has(E2EE_GROUP_TEXT);
                if encrypt_group {
                    let (scope, mls_group_id, target_members) = {
                        let state = self.state.lock().expect("client state");
                        if kind == "chat.sendGroup" {
                            ensure!(
                                session.has(ONLINE_GROUPS)
                                    && state.groups.contains_key(&payload.group_id),
                                "这个群聊已不可访问"
                            );
                            let members = state
                                .group_members
                                .iter()
                                .map(|member| member.user_code.clone())
                                .collect::<Vec<_>>();
                            (
                                payload.group_id.clone(),
                                transfers::online_mls_group_id(&payload.group_id),
                                members,
                            )
                        } else {
                            let room_name = if payload.room.is_empty() {
                                "lobby".to_owned()
                            } else {
                                payload.room.clone()
                            };
                            let members = state
                                .members
                                .iter()
                                .filter(|member| member.room == room_name)
                                .map(|member| member.user_code.clone())
                                .collect::<Vec<_>>();
                            (
                                room_name.clone(),
                                transfers::room_mls_group_id(&room_name),
                                members,
                            )
                        }
                    };
                    Box::pin(self.ensure_group_e2ee(
                        &session.connection,
                        &scope,
                        &mls_group_id,
                        &target_members,
                    ))
                    .await?;
                    let message_id = if lan_chat_protocol::is_valid_client_message_id(id) {
                        id.to_owned()
                    } else {
                        Uuid::new_v4().to_string()
                    };
                    let crypto_envelope = {
                        let mut guard = session.connection.crypto.lock().expect("MLS state");
                        guard
                            .as_mut()
                            .context("加密组件未就绪")?
                            .protect_group_text(&mls_group_id, &message_id, &payload.content)?
                    };
                    let mut wire = Message {
                        kind: if kind == "chat.sendRoom" {
                            "chat"
                        } else {
                            "group_send"
                        }
                        .into(),
                        message_id: message_id.clone(),
                        command_id: id.clone(),
                        room: payload.room.clone(),
                        group_id: payload.group_id.clone(),
                        content: String::new(),
                        crypto: Some(crypto_envelope),
                        ..Message::default()
                    };
                    session.connection.send(wire.clone())?;
                    let mut state = self.state.lock().expect("client state");
                    state.outgoing.insert(message_id, wire.clone());
                    wire.content = payload.content;
                    wire.username.clone_from(&state.identity.username);
                    wire.user_code.clone_from(&state.identity.user_code);
                    wire.created_at = now();
                    wire.delivery_state = "queued".into();
                    let edition = state.edition;
                    state.add(wire, edition, None, false);
                    self.publish(&state);
                    return Ok(Some(json!({})));
                }
                let mut state = self.state.lock().expect("client state");
                let msg_kind = if kind == "chat.sendRoom" {
                    "chat"
                } else {
                    ensure!(
                        session.has(ONLINE_GROUPS)
                            && state.groups.contains_key(&payload.group_id),
                        "这个群聊已不可访问"
                    );
                    "group_send"
                };
                let message_id = if lan_chat_protocol::is_valid_client_message_id(id) {
                    id.to_owned()
                } else {
                    Uuid::new_v4().to_string()
                };
                let mut message = Message {
                    kind: msg_kind.into(),
                    room: payload.room,
                    group_id: payload.group_id,
                    content: payload.content,
                    message_id: message_id.clone(),
                    command_id: id.clone(),
                    ..Message::default()
                };
                session.connection.send(message.clone())?;
                state.outgoing.insert(message_id, message.clone());
                message.username.clone_from(&state.identity.username);
                message.user_code.clone_from(&state.identity.user_code);
                message.created_at = now();
                message.delivery_state = "queued".into();
                let edition = state.edition;
                state.add(message, edition, None, false);
                self.publish(&state);
                return Ok(Some(json!({})));
            }
            "settings.setPerformanceMode" => {
                ensure!(
                    matches!(
                        payload.mode.as_str(),
                        "Automatic" | "High" | "Balanced" | "Power Saving"
                    ),
                    "性能模式无效"
                );
                let mut state = self.state.lock().expect("client state");
                state.performance = payload.mode;
                self.publish(&state);
            }
            "settings.setConnectionLogging" => {
                let mut state = self.state.lock().expect("client state");
                state.logging = payload.enabled;
                self.publish(&state);
            }
            "diagnostics.frontendError" => {
                if self.state.lock().expect("client state").logging {
                    let path = self.dir.join("frontend-errors.log");
                    let mut file = fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)?;
                    // 只记录错误名和栈，各截断到 2048 字节，避免把消息内容或大段文本写进日志。
                    let field = |name: &str| {
                        truncate(
                            command
                                .payload
                                .get(name)
                                .and_then(Value::as_str)
                                .unwrap_or(""),
                            2048,
                        )
                    };
                    let error = json!({"name":field("name"),"stack":field("stack")});
                    writeln!(file, "{}", json!({"at":now(),"error":error}))?;
                }
            }
            "performance.reportFrameTimes" => (),
            "attachment.chooseUpload"
            | "attachment.download"
            | "onlineFile.chooseUpload"
            | "onlineFile.dropUpload"
            | "image.chooseUpload"
            | "image.read" => {
                // 拖放 id 先兑现再做其他检查：无论后面成败，这次拖放都只能用一次。
                let dropped = if kind == "onlineFile.dropUpload" {
                    Some(self.take_drop(&payload.drop_id)?)
                } else {
                    None
                };
                let session = self.active_session()?;
                let edition = self.current_edition();
                if kind == "attachment.chooseUpload" {
                    ensure!(edition == Edition::Lan, "在线文件请选择在线传输入口");
                    let _transfer = session
                        .connection
                        .transfer
                        .try_lock()
                        .context("正在发送附件")?;
                    if let Some(path) = self.choose(Pick::Attachment).await?.into_iter().next() {
                        let result = Box::pin(
                            self.upload(&session.connection, id, &payload.room, &path),
                        )
                        .await;
                        if let Err(error) = &result {
                            self.attachment_event(id, json!({"type":"error","code":"attachment_upload","message":error.to_string()}));
                        }
                        result?;
                    } else {
                        self.attachment_event(
                            id,
                            json!({"type":"attachment.commit","content":"cancelled"}),
                        );
                    }
                } else if kind == "attachment.download" {
                    let result = if edition == Edition::Online {
                        ensure!(session.has(ONLINE_FILES), "服务器尚未支持文件传输");
                        Box::pin(self.download_online(&session.connection, &payload.attachment_id))
                            .await
                    } else {
                        Box::pin(self.download(&session.connection, &payload.attachment_id)).await
                    };
                    if let Err(error) = &result {
                        self.report("attachment_download", &error.to_string(), "controller", id);
                    }
                    result?;
                } else if kind == "image.read" {
                    ensure!(session.has(ONLINE_IMAGES), "当前在线服务器不支持图片私信");
                    ensure!(
                        payload.group_id.is_empty() || session.has(ONLINE_GROUP_ATTACHMENTS),
                        "当前服务端不支持群图片"
                    );
                    let url = self.read_image(&session.connection, payload).await?;
                    return Ok(Some(json!({"imageUrl":url})));
                } else if kind == "image.chooseUpload" {
                    ensure!(session.has(ONLINE_IMAGES), "当前在线服务器不支持图片私信");
                    ensure!(
                        payload.group_id.is_empty() || session.has(ONLINE_GROUP_ATTACHMENTS),
                        "当前服务端不支持群图片"
                    );
                    self.validate_online_scope(&payload.target_user_code, &payload.group_id)?;
                    if let Some(path) = self.choose(Pick::Image).await?.into_iter().next() {
                        self.upload_image(
                            &session.connection,
                            &payload.target_user_code,
                            &payload.group_id,
                            id,
                            &path,
                        )
                        .await?;
                    }
                } else {
                    ensure!(session.has(ONLINE_FILES), "服务器尚未支持文件传输");
                    let _transfer = session
                        .connection
                        .transfer
                        .try_lock()
                        .context("正在发送附件")?;
                    ensure!(
                        payload.group_id.is_empty() || session.has(ONLINE_GROUP_ATTACHMENTS),
                        "当前服务端不支持群文件"
                    );
                    self.validate_online_scope(&payload.target_user_code, &payload.group_id)?;
                    let paths = match dropped {
                        Some(paths) => paths,
                        None => self.choose(Pick::OnlineFiles).await?,
                    };
                    for path in paths {
                        self.upload_online(
                            &session.connection,
                            id,
                            &payload.target_user_code,
                            &payload.group_id,
                            &path,
                        )
                        .await?;
                    }
                    self.attachment_event(
                        id,
                        json!({"type":"attachment.commit","content":"finished"}),
                    );
                }
            }
            _ => {
                let mut state = self.state.lock().expect("client state");
                ensure!(state.phase == "connected", "聊天室未连接");
                let session = state.session.as_ref().expect("connected session").clone();
                let mut message = Message {
                    ..Message::default()
                };
                let mut delayed = false;
                let mut page_request = false;
                match kind {
                    "directory.refreshRooms" => message.kind = "rooms_request".into(),
                    "directory.loadMoreRooms" => {
                        ensure!(state.edition == Edition::Lan, "在线模式没有频道目录分页");
                        ensure!(session.has(LAN_DIRECTORY_PAGE), "服务器不支持频道目录分页");
                        // 请求发出前就进入加载态，失败时在下面统一复位，保留已加载的频道。
                        state.rooms_loading = true;
                        page_request = true;
                        message.kind = "rooms_request".into();
                        message.limit = 100;
                        message.rooms_offset = state.rooms_offset;
                    }
                    "directory.refreshGroups" => {
                        ensure!(session.has(ONLINE_GROUPS), "服务器不支持群聊");
                        message.kind = "group_list".into();
                        if session.has(ONLINE_SOCIAL) {
                            session.connection.send(Message {
                                kind: "friend_list".into(),
                                ..Message::default()
                            })?;
                        }
                    }
                    "directory.refreshUsers" => {
                        message.kind = if state.edition == Edition::Online {
                            "dm_contacts"
                        } else {
                            "users_request"
                        }
                        .into()
                    }
                    "conversation.selectRoom" | "room.create" => {
                        ensure!(!payload.room.is_empty(), "频道名称不能为空");
                        let create = kind == "room.create";
                        message.kind = if create { "room_create" } else { "room_join" }.into();
                        message.room = payload.room.clone();
                        message.room_password = payload.room_password;
                        message.private = payload.is_private;
                        if session.has(ROOM_PASSWORD) {
                            delayed = true;
                            message.command_id = id.clone();
                        } else {
                            ensure!(message.room_password.is_empty(), "当前服务端不支持频道密码");
                            session.connection.send(message)?;
                            message = state.select(Conversation::room(&payload.room));
                        }
                    }
                    "conversation.selectDirect" | "conversation.openPrivate" => {
                        ensure!(!payload.form.user_code.is_empty(), "私信对象代码不能为空");
                        let is_self = !state.identity.user_code.is_empty()
                            && state
                                .identity
                                .user_code
                                .eq_ignore_ascii_case(&payload.form.user_code);
                        if state.edition == Edition::Online
                            && kind == "conversation.openPrivate"
                            && !is_self
                        {
                            message.kind = "dm_lookup".into();
                            message.target_user_code = payload.form.user_code;
                            message.command_id = id.clone();
                            delayed = true;
                        } else {
                            let code = if is_self {
                                state.identity.user_code.clone()
                            } else {
                                payload.form.user_code
                            };
                            let name = if is_self {
                                state::FILE_HELPER_TITLE
                            } else if payload.display_name.is_empty() {
                                &code
                            } else {
                                &payload.display_name
                            };
                            let reference = Conversation::dm(&code, name);
                            let reference = state
                                .direct
                                .entry(reference.id.clone())
                                .or_insert(reference)
                                .clone();
                            message = state.select(reference);
                        }
                    }
                    "conversation.selectGroup" => {
                        ensure!(session.has(ONLINE_GROUPS), "服务器不支持群聊");
                        let group = state
                            .groups
                            .get(&payload.group_id)
                            .context("这个群聊已不可访问")?;
                        let reference = Conversation::group(&group.id, &group.name);
                        session.connection.send(Message {
                            kind: "group_detail".into(),
                            group_id: reference.id.clone(),
                            ..Message::default()
                        })?;
                        message = state.select(reference);
                    }
                    "group.create" | "group.action" => {
                        ensure!(session.has(ONLINE_GROUPS), "服务器不支持群聊");
                        message.kind = if kind == "group.create" {
                            "group_create"
                        } else {
                            let action = match payload.action.as_str() {
                                "leave" => "group_leave",
                                "dissolve" => "group_dissolve",
                                "invite" => "group_invite",
                                "kick" => "group_kick",
                                "role" => "group_role",
                                "transfer" => "group_transfer",
                                "rename" => "group_update",
                                "announce" => "group_announce",
                                _ => bail!("未知群管理操作"),
                            };
                            ensure!(
                                action == "group_leave" || session.has(ONLINE_GROUP_MANAGEMENT),
                                "服务器不支持群管理"
                            );
                            ensure!(
                                state.groups.contains_key(&payload.group_id),
                                "这个群聊已不可访问"
                            );
                            action
                        }
                        .into();
                        message.group_id = payload.group_id;
                        message.room = payload.room;
                        message.users = payload.users;
                        message.target_user_code = payload.target_user_code;
                        message.content = payload.content;
                        message.command_id = id.clone();
                        delayed = true;
                    }
                    "friend.request" | "friend.respond" => {
                        ensure!(session.has(ONLINE_SOCIAL), "服务器不支持好友操作");
                        message.kind = if kind == "friend.request" {
                            "friend_request"
                        } else {
                            "friend_respond"
                        }
                        .into();
                        message.target_user_code = payload.target_user_code;
                        message.action = payload.action;
                        message.command_id = id.clone();
                        delayed = true;
                    }
                    "botSettings.get" | "botSettings.save" => {
                        ensure!(
                            session.has(ONLINE_BOT_SETTINGS),
                            "服务器不支持机器人设置同步"
                        );
                        let save = kind == "botSettings.save";
                        let with_key = session.has(ONLINE_BOT_KEY_SYNC)
                            && (!save || payload.openapi_key.is_some());
                        message.kind = match (save, with_key) {
                            (false, false) => "bot_settings_get",
                            (true, false) => "bot_settings_save",
                            (false, true) => "bot_settings_get_with_key",
                            (true, true) => "bot_settings_save_with_key",
                        }
                        .into();
                        message.command_id = id.clone();
                        message.content = if save && with_key {
                            serde_json::to_string(&OnlineBotSettingsWithKey {
                                settings: serde_json::from_str(&payload.content)
                                    .context("机器人设置格式无效")?,
                                openapi_key: payload
                                    .openapi_key
                                    .context("缺少 OpenAPI Key 字段")?,
                            })?
                        } else {
                            payload.content
                        };
                        message.revision = payload.revision;
                        delayed = true;
                    }
                    "botPersona.list" | "botPersona.get" | "botPersona.save"
                    | "botPersona.delete" => {
                        ensure!(
                            session.has(ONLINE_BOT_PERSONA_SYNC),
                            "服务器不支持账号人格同步"
                        );
                        message = persona_request(kind, &payload.content, payload.revision)?;
                        message.command_id = id.clone();
                        delayed = true;
                    }
                    "bot.list" | "bot.create" | "bot.update" | "bot.rotateToken"
                    | "bot.delete" | "bot.confirmRespond" | "bot.streamCancel" => {
                        ensure!(
                            session.has(BOT_PLATFORM),
                            "当前服务器不支持多类型机器人管理"
                        );
                        message.command_id = id.clone();
                        match kind {
                            "bot.list" => message.kind = "bot.list".into(),
                            "bot.create" => {
                                message.kind = "bot.create".into();
                                message.content = payload.content;
                            }
                            "bot.update" => {
                                message.kind = "bot.update".into();
                                message.content = payload.content;
                            }
                            "bot.rotateToken" => {
                                message.kind = "bot.rotate_token".into();
                                message.content = payload.content;
                            }
                            "bot.delete" => {
                                message.kind = "bot.delete".into();
                                message.content = payload.content;
                            }
                            "bot.confirmRespond" => {
                                message.kind = "bot.confirm.respond".into();
                                message.content = json!({
                                    "card_id": payload.card_id,
                                    "decision": payload.decision,
                                })
                                .to_string();
                            }
                            "bot.streamCancel" => {
                                message.kind = "bot.stream.cancel".into();
                                message.message_id = payload.message_id;
                            }
                            _ => unreachable!(),
                        }
                        delayed = true;
                    }
                    "history.groupMore" => {
                        let group = state
                            .active
                            .as_ref()
                            .filter(|active| active.kind == "group")
                            .context("请先选择群聊")?;
                        message = group.history("");
                        message.before_message_id = state
                            .group_before
                            .get(&group.id)
                            .cloned()
                            .context("没有更早的群消息")?;
                    }
                    "history.search" | "history.searchMore" => {
                        let (local_e2ee_search, ref_key) = {
                            let reference = state.active.as_ref().context("请选择会话")?;
                            let is_e2ee_group = session.has(E2EE_GROUP_TEXT)
                                && matches!(reference.kind, "room" | "group");
                            let peer_is_bot = if session.has(BOT_PLATFORM) {
                                reference.is_bot
                                    || state
                                        .direct
                                        .get(&reference.id)
                                        .is_some_and(|c| c.is_bot)
                            } else {
                                reference.is_bot
                                    || transfers::is_bot_peer(
                                        &reference.user_code,
                                        &reference.title,
                                    )
                            };
                            let is_e2ee_dm = session.has(E2EE_DM_TEXT)
                                && reference.kind == "dm"
                                && (reference
                                    .user_code
                                    .eq_ignore_ascii_case(&state.identity.user_code)
                                    || !peer_is_bot);
                            (is_e2ee_group || is_e2ee_dm, reference.key())
                        };
                        if local_e2ee_search {
                            let append = kind == "history.searchMore";
                            if !append {
                                let trimmed = payload.query.trim();
                                state.query = trimmed.into();
                                state.search_before = None;
                                state.search_request = None;
                                if trimmed.is_empty() {
                                    state.search.clear();
                                } else {
                                    let needle = trimmed.to_lowercase();
                                    state.search = state
                                        .histories
                                        .get(&ref_key)
                                        .map(|rows| {
                                            rows.iter()
                                                .filter(|row| {
                                                    row.content.to_lowercase().contains(&needle)
                                                        || row
                                                            .display_name
                                                            .to_lowercase()
                                                            .contains(&needle)
                                                })
                                                .cloned()
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                }
                            }
                            self.publish(&state);
                            return Ok(Some(json!({})));
                        }
                        let reference = state.active.as_ref().context("请选择会话")?;
                        let paged =
                            session.has(LAN_HISTORY_PAGES) || session.has(ONLINE_HISTORY_PAGES);
                        let append = kind == "history.searchMore";
                        let query = if append { &state.query } else { &payload.query };
                        let mut request =
                            reference.history(if paged { query.trim() } else { query });
                        if append {
                            ensure!(
                                paged && state.search_request.is_none(),
                                "当前不能加载更多搜索结果"
                            );
                            request.before_message_id =
                                state.search_before.clone().context("没有更早的搜索结果")?;
                        }
                        let track = paged && !query.trim().is_empty();
                        if track {
                            request.command_id.clone_from(id);
                        }
                        session.connection.send(request)?;
                        if !append {
                            state.query = if paged {
                                payload.query.trim().into()
                            } else {
                                payload.query
                            };
                            state.search.clear();
                            state.search_before = None;
                        }
                        state.search_request = track.then(|| (id.clone(), append));
                        self.publish(&state);
                        return Ok(Some(json!({})));
                    }
                    "room.action" => {
                        message.kind = "room_action".into();
                        message.room = payload.room;
                        message.content = payload.action;
                        message.target_user_code = payload.target_user_code;
                        message.room_password = payload.room_password;
                        if session.has(LAN_ROOM_ROLES) {
                            message.command_id = id.clone();
                            delayed = true;
                        }
                    }
                    "admin.action" | "message.recall"
                        if kind == "message.recall" && state.edition == Edition::Online =>
                    {
                        message.kind = "message_recall".into();
                        message.message_id = payload.message_id;
                        message.command_id = id.clone();
                        delayed = true;
                    }
                    "admin.action" | "message.recall" => {
                        message.kind = "admin_action".into();
                        message.content = if kind == "message.recall" {
                            "recall".into()
                        } else {
                            payload.action
                        };
                        message.target_user_code = payload.target_user_code;
                        message.message_id = payload.message_id;
                        message.join_code = payload.join_code;
                        message.enabled = payload.enabled;
                        message.command_id = id.clone();
                        delayed = kind == "message.recall"
                            || (session.has(LAN_ROOM_ROLES) && message.content == "mute");
                    }
                    "message.removeLocal" => {
                        state.hidden.insert(payload.message_id);
                        self.publish(&state);
                        return Ok(Some(json!({})));
                    }
                    "message.retry" => {
                        message = state
                            .outgoing
                            .get(&payload.message_id)
                            .context("找不到可重新发送的消息")?
                            .clone();
                        state.update_delivery(&payload.message_id, "queued");
                    }
                    _ => bail!("桌面命令 {kind} 不受支持"),
                }
                if let Err(error) = session.connection.send(message) {
                    if page_request {
                        // 发送失败时保留已加载的列表，只让「加载更多」回到可重试状态。
                        state.rooms_loading = false;
                    }
                    return Err(error);
                }
                if delayed {
                    state.room_commands.insert(id.clone());
                }
                self.publish(&state);
                if delayed {
                    return Ok(None);
                }
            }
        }
        Ok(Some(json!({})))
    }

    fn received(&self, network: &Network, mut message: Message) {
        let mut state = self.state.lock().expect("client state");
        if state.generation != Some(network.generation) {
            return;
        }
        let result = self.apply(&mut state, network, &mut message);
        if let Err(error) = result {
            self.report(
                "message_receive",
                &format!("{error:#}"),
                "controller",
                &message.command_id,
            );
        }
        self.publish(&state);
    }

    fn apply(&self, state: &mut State, network: &Network, message: &mut Message) -> Result<()> {
        match message.kind.as_str() {
            "chat" | "private_chat" | "offline_message" | "dm_edited" | "dm_edit"
            | "group_message" => {
                self.decrypt_group_text(network, message);
                let attachment = self.received_attachment(network, message);
                let offline = message.kind == "offline_message";
                if state.edition == Edition::Online
                    && message.kind == "private_chat"
                    && !message
                        .user_code
                        .eq_ignore_ascii_case(&state.identity.user_code)
                {
                    network.send(Message {
                        kind: "dm_received".into(),
                        message_id: message.message_id.clone(),
                        target_user_code: message.user_code.clone(),
                        ..Message::default()
                    })?;
                }
                if message.kind == "group_message"
                    && state
                        .identity
                        .user_code
                        .eq_ignore_ascii_case(&message.user_code)
                {
                    state.outgoing.remove(&message.message_id);
                }
                let edition = state.edition;
                state.add(message.clone(), edition, attachment, !offline);
            }
            "dm_backlog_end" => network.send(Message {
                kind: "dm_ack_batch".into(),
                message_id: message.message_id.clone(),
                ..Message::default()
            })?,
            "system" if !message.room.is_empty() => {
                self.ui.emit("chat:presence", json!(message.content));
                network.send(Message {
                    kind: "users_request".into(),
                    ..Message::default()
                })?;
            }
            "system" => {
                let edition = state.edition;
                state.add(message.clone(), edition, None, false);
            }
            "delivery_receipt" => {
                state.update_delivery(&message.message_id, &message.delivery_state);
                if message.delivery_state == "delivered" {
                    state.outgoing.remove(&message.message_id);
                }
            }
            "rooms_response" => {
                let page = std::mem::take(&mut message.room_details);
                state.apply_room_page(page, message.has_more, message.rooms_offset);
            }
            "users_response" => state.members = std::mem::take(&mut message.user_details),
            "dm_contacts" => {
                for user in &message.user_details {
                    let reference = Conversation::dm_bot(
                        &user.user_code,
                        &user.username,
                        user.is_bot,
                        &user.bot_type,
                    );
                    state.direct.insert(reference.id.clone(), reference);
                }
            }
            "group_list" => {
                state.replace_groups(std::mem::take(&mut message.groups));
                if let Some(active) = state
                    .active
                    .as_ref()
                    .filter(|active| active.kind == "group")
                {
                    network.send(Message {
                        kind: "group_detail".into(),
                        group_id: active.id.clone(),
                        ..Message::default()
                    })?;
                    if !state.histories.contains_key(&active.key()) {
                        network.send(active.history(""))?;
                    }
                }
            }
            "group_detail" => {
                if state
                    .active
                    .as_ref()
                    .is_some_and(|active| active.kind == "group" && active.id == message.group_id)
                    && let Some(group) = message.groups.pop()
                {
                    state.groups.insert(group.id.clone(), group);
                    state.group_members = std::mem::take(&mut message.profiles);
                }
            }
            "groups_changed" => network.send(Message {
                kind: "group_list".into(),
                ..Message::default()
            })?,
            "friends_changed" => network.send(Message {
                kind: "friend_list".into(),
                ..Message::default()
            })?,
            "friend_list" => state.friends = std::mem::take(&mut message.profiles),
            "group_create" => {
                if state.room_commands.remove(&message.command_id) {
                    let group = message.groups.pop().context("服务器未返回新建群聊")?;
                    let reference = Conversation::group(&group.id, &group.name);
                    state.groups.insert(group.id.clone(), group);
                    network.send(Message {
                        kind: "group_detail".into(),
                        group_id: reference.id.clone(),
                        ..Message::default()
                    })?;
                    self.result(&message.command_id, network.send(state.select(reference)));
                }
            }
            "dm_lookup" | "room_join" | "room_create" => {
                let requested = state.room_commands.remove(&message.command_id);
                let reassigned = message.kind == "room_join"
                    && message.command_id.is_empty()
                    && state
                        .session
                        .as_ref()
                        .is_some_and(|session| session.has(LAN_ROOM_ROLES));
                if requested || reassigned {
                    let reference = if message.kind == "dm_lookup" {
                        let item = Conversation::dm_bot(
                            &message.user_code,
                            &message.username,
                            message.is_bot,
                            &message.bot_type,
                        );
                        state.direct.insert(item.id.clone(), item.clone());
                        item
                    } else {
                        Conversation::room(&message.room)
                    };
                    let result = network.send(state.select(reference));
                    if requested {
                        self.result(&message.command_id, result);
                    } else {
                        result?;
                    }
                }
            }
            "group_leave" | "group_dissolve" => {
                if state.room_commands.remove(&message.command_id) {
                    state.groups.remove(&message.group_id);
                    state
                        .histories
                        .remove(&format!("group:{}", message.group_id));
                    let leaving_active = state.active.as_ref().is_some_and(|active| {
                        active.kind == "group" && active.id == message.group_id
                    });
                    if leaving_active {
                        state.active = None;
                        state.group_members.clear();
                    }
                    self.result(&message.command_id, Ok(()));
                }
            }
            "room_action" | "admin_action" | "friend_request" | "friend_respond"
            | "group_invite" | "group_kick" | "group_role" | "group_transfer" | "group_update"
            | "group_announce" => {
                if state.room_commands.remove(&message.command_id) {
                    self.result(&message.command_id, Ok(()));
                }
            }
            "bot_settings_get"
            | "bot_settings_save"
            | "bot_settings_get_with_key"
            | "bot_settings_save_with_key" => {
                if state.room_commands.remove(&message.command_id) {
                    let account = if message.kind.ends_with("_with_key") {
                        serde_json::from_str::<OnlineBotSettingsWithKey>(&message.content).map(|data| {
                            json!({ "revision": message.revision, "settings": data.settings, "openapiKey": data.openapi_key })
                        })
                    } else {
                        serde_json::from_str::<OnlineBotSettings>(&message.content).map(|settings| {
                            json!({ "revision": message.revision, "settings": settings })
                        })
                    };
                    match account {
                        Ok(bot_settings) => self.ui.emit(
                            "chat:result",
                            json!({
                                "id": message.command_id, "ok": true, "botSettings": bot_settings
                            }),
                        ),
                        Err(_) => self.result(
                            &message.command_id,
                            Err(anyhow::anyhow!("账号设置响应格式无效")),
                        ),
                    };
                }
            }
            "bot.list" | "bot.create" | "bot.update" | "bot.rotate_token" | "bot.delete"
            | "bot.confirm.respond" | "bot.stream.cancel" => {
                if state.room_commands.remove(&message.command_id) {
                    let parsed = match message.kind.as_str() {
                        "bot.list" => serde_json::from_str::<Vec<AccountBot>>(&message.content)
                            .map(|bots| json!({ "bots": bots })),
                        "bot.create" | "bot.rotate_token" => {
                            serde_json::from_str::<AccountBotWithToken>(&message.content)
                                .map(|created| json!({ "created": created }))
                        }
                        "bot.update" => serde_json::from_str::<AccountBot>(&message.content)
                            .map(|bot| json!({ "bot": bot })),
                        "bot.delete" => Ok(json!({ "deletedBotId": message.bot_id })),
                        "bot.confirm.respond" => Ok(json!({
                            "messageId": message.message_id,
                            "confirmCard": message.confirm_card,
                        })),
                        "bot.stream.cancel" => Ok(json!({
                            "messageId": message.message_id,
                            "streamState": message.stream_state,
                        })),
                        _ => Ok(json!({})),
                    };
                    match parsed {
                        Ok(bot_platform) => self.ui.emit(
                            "chat:result",
                            json!({
                                "id": message.command_id,
                                "ok": true,
                                "botPlatform": bot_platform
                            }),
                        ),
                        Err(error) => self.result(
                            &message.command_id,
                            Err(anyhow::anyhow!("机器人管理响应格式无效：{error}")),
                        ),
                    }
                }
            }
            "bot.confirm.updated" => {
                if let Some(card) = message.confirm_card.clone() {
                    for rows in state.histories.values_mut() {
                        for row in rows.iter_mut() {
                            if row.message_id == message.message_id {
                                row.confirm_card = Some(card.clone());
                            }
                        }
                    }
                }
            }
            "bot_persona_list" | "bot_persona_get" | "bot_persona_save" | "bot_persona_delete" => {
                if state.room_commands.remove(&message.command_id) {
                    let persona = match message.kind.as_str() {
                        "bot_persona_list" => {
                            serde_json::from_str::<Vec<BotPersonaSummary>>(&message.content)
                                .map(|personas| json!({ "personas": personas }))
                        }
                        "bot_persona_get" => serde_json::from_str::<BotPersona>(&message.content)
                            .map(|persona| json!({ "revision": message.revision, "persona": persona })),
                        _ => Ok(json!({ "revision": message.revision })),
                    };
                    match persona {
                        Ok(bot_persona) => self.ui.emit(
                            "chat:result",
                            json!({
                                "id": message.command_id, "ok": true, "botPersona": bot_persona
                            }),
                        ),
                        Err(error) => self.result(
                            &message.command_id,
                            Err(anyhow::anyhow!("账号人格响应格式无效：{error}")),
                        ),
                    };
                }
            }
            "history_response" => {
                let reference = if !message.group_id.is_empty() {
                    let Some(group) = state.groups.get(&message.group_id) else {
                        return Ok(());
                    };
                    Conversation::group(&group.id, &group.name)
                } else if message.private {
                    Conversation::dm(&message.target_user_code, "")
                } else {
                    Conversation::room(&message.room)
                };
                let key = reference.key();
                let online = state.edition == Edition::Online;
                let mut rows = Vec::new();
                for mut item in std::mem::take(&mut message.messages) {
                    self.decrypt_group_text(network, &mut item);
                    let attachment = self.received_attachment(network, &item);
                    let row = state.row(item, attachment);
                    merge(&mut rows, row, online);
                }
                if message.search_query.is_empty() {
                    if reference.kind == "group" {
                        if let Some(first) = rows.first().filter(|_| message.has_more) {
                            state
                                .group_before
                                .insert(reference.id, first.message_id.clone());
                        } else {
                            state.group_before.remove(&reference.id);
                        }
                    }
                    if let Some(previous) = state.histories.get(&key) {
                        for row in previous {
                            if online
                                || !rows.iter().any(|item| {
                                    item.message_id == row.message_id
                                        && item.user_code.eq_ignore_ascii_case(&row.user_code)
                                })
                            {
                                merge(&mut rows, row.clone(), online);
                            }
                        }
                    }
                    state.histories.insert(key, rows);
                } else if state
                    .active
                    .as_ref()
                    .is_some_and(|active| active.key() == key)
                    && state.query == message.search_query
                {
                    if state.session.as_ref().is_some_and(|session| {
                        session.has(LAN_HISTORY_PAGES) || session.has(ONLINE_HISTORY_PAGES)
                    }) {
                        let Some((request_id, append)) = &state.search_request else {
                            return Ok(());
                        };
                        if request_id != &message.command_id {
                            return Ok(());
                        }
                        state.search_before = message
                            .has_more
                            .then(|| rows.first().map(|row| row.message_id.clone()))
                            .flatten();
                        if *append {
                            for previous in std::mem::take(&mut state.search) {
                                merge(&mut rows, previous, online);
                            }
                        }
                        state.search_request = None;
                    }
                    state.search = rows;
                }
            }
            "connection_approval_request" => {
                state
                    .approvals
                    .insert(message.message_id.clone(), message.clone());
            }
            "connection_approval_result" => {
                state.approvals.remove(&message.message_id);
            }
            "join_code_state" => state.join = Some((message.clone(), std::time::Instant::now())),
            "message_recalled" => {
                state.recall(&message.message_id, &message.user_code);
                if state.room_commands.remove(&message.command_id) {
                    self.result(&message.command_id, Ok(()));
                }
            }
            "error" => {
                if state
                    .search_request
                    .as_ref()
                    .is_some_and(|(id, _)| id == &message.command_id)
                {
                    state.search_request = None;
                }
                if !message.message_id.is_empty() {
                    state.update_delivery(&message.message_id, "failed");
                }
                if state.room_commands.remove(&message.command_id) {
                    self.result(
                        &message.command_id,
                        Err(anyhow::anyhow!("{}", message.content)),
                    );
                }
                self.report(
                    "server_error",
                    &message.content,
                    "server",
                    &message.command_id,
                );
            }
            "mls.group.welcome"
            | "mls.group.proposal"
            | "mls.group.commit"
            | "mls.group.rejoin_request" => self.mls_event(network, message)?,
            _ => (),
        }
        Ok(())
    }

    fn active_session(&self) -> Result<session::Session> {
        let state = self.state.lock().expect("client state");
        ensure!(state.phase == "connected", "聊天室未连接");
        Ok(state.session.as_ref().expect("connected session").clone())
    }

    fn received_attachment(&self, network: &Network, message: &Message) -> Option<Value> {
        match self.attachment_summary(network, message) {
            Ok(attachment) => attachment,
            Err(error) => {
                self.report(
                    "attachment_receive",
                    &format!("{error:#}"),
                    "controller",
                    &message.command_id,
                );
                None
            }
        }
    }

    fn validate_online_scope(&self, target: &str, group: &str) -> Result<()> {
        ensure!(
            self.state
                .lock()
                .expect("client state")
                .active
                .as_ref()
                .is_some_and(|active| if group.is_empty() {
                    active.kind == "dm" && active.user_code.eq_ignore_ascii_case(target)
                } else {
                    active.kind == "group" && active.id == group
                }),
            "请先选择该在线会话"
        );
        Ok(())
    }

    async fn stop_session(&self) -> Result<()> {
        let edition = self.current_edition();
        self.stop_session_for(edition).await
    }

    pub(crate) async fn stop_session_for(&self, next_edition: Edition) -> Result<()> {
        let session = {
            let mut state = self.state.lock().expect("client state");
            let session = state.session.take();
            let next_saved = match next_edition {
                Edition::Online => state.saved_online.clone(),
                Edition::Lan => state.saved_lan.clone(),
            };
            let mut next = State::new(next_edition, next_saved)
                .with_saved_forms(state.saved_online.clone(), state.saved_lan.clone())
                .with_trusted_dir(self.dir.join("trusted-hosts"));
            next.logging = state.logging;
            next.performance.clone_from(&state.performance);
            next.host_port_busy = state.host_port_busy;
            *state = next;
            session
        };
        if let Some(session) = session {
            session.stop().await?;
        }
        Ok(())
    }

    fn snapshot(&self, state: &State) -> Value {
        state.snapshot(state.edition, self.server_file.is_file())
    }

    fn publish(&self, state: &State) {
        self.ui.emit("chat:state", self.snapshot(state));
    }

    fn save_connection(&self, edition: Edition, form: &ConnectionForm) -> Result<()> {
        let filename = match edition {
            Edition::Online => "desktop-connection-online.json",
            Edition::Lan => "desktop-connection-lan.json",
        };
        let path = self.dir.join(filename);
        let temporary = self.dir.join(format!(".connection-{}.tmp", Uuid::new_v4()));
        let body = serde_json::to_vec(form)?;
        fs::write(&temporary, body)?;
        if let Err(error) = fs::rename(&temporary, path) {
            fs::remove_file(&temporary)?;
            return Err(error.into());
        }
        Ok(())
    }

    async fn choose(&self, kind: Pick) -> Result<Vec<PathBuf>> {
        let ui = self.ui.clone();
        tokio::task::spawn_blocking(move || ui.choose(kind)).await?
    }

    async fn save(&self, name: &str) -> Result<Option<PathBuf>> {
        let name = name.to_owned();
        let ui = self.ui.clone();
        tokio::task::spawn_blocking(move || ui.save(&name)).await?
    }

    fn result(&self, id: &str, result: Result<()>) {
        let message = match result {
            Ok(()) => json!({"id":id,"ok":true}),
            Err(error) => {
                let code = if error.downcast_ref::<CertificateChanged>().is_some() {
                    "certificate_changed"
                } else {
                    "command_failed"
                };
                json!({"id":id,"ok":false,"error":error_payload(code,&error.to_string(),"controller",id,false)})
            }
        };
        self.ui.emit("chat:result", message);
    }

    fn report(&self, code: &str, detail: &str, source: &str, id: &str) {
        self.ui
            .emit("chat:error", error_payload(code, detail, source, id, false));
    }

    fn attachment_event(&self, id: &str, payload: Value) {
        self.ui.emit(
            "chat:attachment",
            json!({"type":"attachment.event","id":id,"payload":payload}),
        );
    }

    async fn create_recovery_backup(
        &self,
        network: &Network,
        recovery_code: &str,
    ) -> Result<Value> {
        crate::recovery::validate_recovery_code(recovery_code)?;
        let (user_code, histories) = {
            let state = self.state.lock().expect("client state");
            let user_code = state.identity.user_code.clone();
            let mut histories = std::collections::HashMap::new();
            for (conv_key, rows) in &state.histories {
                let backed: Vec<RecoveryBackupRow> = rows
                    .iter()
                    .filter(|row| !row.content.is_empty() && row.content != transfers::UNDECRYPTABLE_PLACEHOLDER)
                    .map(|row| RecoveryBackupRow {
                        message_id: row.message_id.clone(),
                        display_name: row.display_name.clone(),
                        user_code: row.user_code.clone(),
                        time: row.time.clone(),
                        created_at: row.created_at.clone(),
                        content: row.content.clone(),
                        self_message: row.self_message,
                        system_message: row.system_message,
                    })
                    .collect();
                if !backed.is_empty() {
                    histories.insert(conv_key.clone(), backed);
                }
            }
            (user_code, histories)
        };
        let mls_snapshot_b64 = {
            let mut guard = network.crypto.lock().expect("MLS state");
            match guard.as_mut() {
                Some(crypto) => crypto.export_mls_snapshot_for_backup()?,
                None => None,
            }
        };
        let payload = RecoveryPayloadV1 {
            v: 1,
            mls_snapshot_b64,
            histories,
        };
        let plaintext = serde_json::to_vec(&payload)?;
        let blob = crate::recovery::seal_backup(&user_code, recovery_code, &plaintext)?;
        let blob_json = serde_json::to_string(&blob)?;
        let chunk_size = ONLINE_CHUNK_BYTES as usize;
        let reply = if blob_json.len() <= chunk_size {
            network
                .request(Message {
                    kind: "recovery_backup_put".into(),
                    content: blob_json,
                    ..Message::default()
                })
                .await?
        } else {
            let total = blob_json.len() as i64;
            let mut last = Message::default();
            for (idx, chunk) in blob_json.as_bytes().chunks(chunk_size).enumerate() {
                last = network
                    .request(Message {
                        kind: "recovery_backup_put".into(),
                        chunk_index: Some(idx as i64),
                        logical_size: total,
                        content: String::from_utf8(chunk.to_vec())?,
                        ..Message::default()
                    })
                    .await?;
            }
            last
        };
        Ok(json!({
            "revision": reply.revision,
            "byteSize": reply.logical_size,
            "updatedAt": reply.created_at
        }))
    }

    async fn restore_recovery_backup(
        &self,
        network: &Network,
        recovery_code: &str,
    ) -> Result<Value> {
        crate::recovery::validate_recovery_code(recovery_code)?;
        let user_code = self
            .state
            .lock()
            .expect("client state")
            .identity
            .user_code
            .clone();
        let mut blob_json = String::new();
        let mut chunk_index = 0i64;
        let revision = loop {
            let part = network
                .request(Message {
                    kind: "recovery_backup_get".into(),
                    chunk_index: Some(chunk_index),
                    ..Message::default()
                })
                .await?;
            if part.revision == 0 || part.content.is_empty() {
                bail!("云端尚无聊天记录备份");
            }
            blob_json.push_str(&part.content);
            if !part.has_more {
                break part.revision;
            }
            chunk_index += 1;
        };
        let blob: crate::recovery::RecoveryBackupBlob =
            serde_json::from_str(&blob_json).context("云端聊天记录备份格式损坏")?;
        let plaintext = crate::recovery::open_backup(&user_code, recovery_code, &blob)?;
        let payload: RecoveryPayloadV1 =
            serde_json::from_slice(&plaintext).context("解密后的聊天记录备份格式无效")?;
        ensure!(payload.v == 1, "不支持的聊天记录备份内容版本");

        let mut restored_messages = 0usize;
        let restored_groups = payload.histories.len();
        {
            let mut state = self.state.lock().expect("client state");
            let mut crypto_guard = network.crypto.lock().expect("MLS state");
            let online = state.edition == Edition::Online;
            for (conv_key, rows) in payload.histories {
                let entry = state.histories.entry(conv_key).or_default();
                for item in rows {
                    if let Some(crypto) = crypto_guard.as_mut() {
                        crypto.cache_plaintext(&item.user_code, &item.message_id, &item.content);
                    }
                    let row = state::Row {
                        message_id: item.message_id,
                        display_name: item.display_name,
                        user_code: item.user_code,
                        time: item.time,
                        created_at: item.created_at,
                        content: item.content,
                        self_message: item.self_message,
                        system_message: item.system_message,
                        delivery_state: "delivered".into(),
                        attachment: None,
                        image_size: None,
                        image_peer: String::new(),
                        image_group: String::new(),
                        revision: 0,
                        ..state::Row::default()
                    };
                    merge(entry, row, online);
                    restored_messages += 1;
                }
            }
            self.publish(&state);
        }
        Ok(json!({
            "restoredMessages": restored_messages,
            "restoredGroups": restored_groups,
            "revision": revision
        }))
    }

    async fn reset_e2ee_keys(&self, session: &session::Session, force_reset: bool) -> Result<()> {
        let package = {
            let mut guard = session.connection.crypto.lock().expect("MLS state");
            let crypto = guard.as_mut().context("加密组件未就绪")?;
            crypto.reset_identity()?
        };
        session
            .connection
            .request(Message {
                kind: "mls.key_package.publish".into(),
                protocol_version: "mls-v1".into(),
                key_package: base64::Engine::encode(
                    &base64::engine::general_purpose::STANDARD,
                    package,
                ),
                ..Message::default()
            })
            .await?;
        if session.has(E2EE_GROUP_TEXT) {
            let active = self.state.lock().expect("client state").active.clone();
            if let Some(conv) = active {
                let target = match conv.kind {
                    "room" => Some((transfers::room_mls_group_id(&conv.id), conv.id)),
                    "group" => Some((transfers::online_mls_group_id(&conv.id), conv.id)),
                    _ => None,
                };
                if let Some((mls_gid, scope)) = target {
                    let _ = session
                        .connection
                        .request(Message {
                            kind: "mls.group.rejoin_request".into(),
                            group_id: mls_gid,
                            room: scope,
                            action: if force_reset {
                                "reset".into()
                            } else {
                                String::new()
                            },
                            ..Message::default()
                        })
                        .await;
                }
            }
        }
        Ok(())
    }
}

#[cfg(feature = "desktop")]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryPayloadV1 {
    v: u8,
    mls_snapshot_b64: Option<String>,
    histories: std::collections::HashMap<String, Vec<RecoveryBackupRow>>,
}

#[cfg(feature = "desktop")]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryBackupRow {
    message_id: String,
    display_name: String,
    user_code: String,
    time: String,
    created_at: String,
    content: String,
    self_message: bool,
    system_message: bool,
}

/// 按服务端 `personas.rs` 的相同限制构造账号人格请求，超限在发送前报错。
#[cfg(feature = "desktop")]
fn persona_request(kind: &str, content: &str, revision: i64) -> Result<Message> {
    let mut message = Message::default();
    match kind {
        "botPersona.list" => message.kind = "bot_persona_list".into(),
        "botPersona.get" | "botPersona.delete" => {
            serde_json::from_str::<BotPersonaRef>(content).context("人格请求格式无效")?;
            message.kind = if kind == "botPersona.get" {
                "bot_persona_get"
            } else {
                "bot_persona_delete"
            }
            .into();
            message.content = content.into();
        }
        _ => {
            let persona: BotPersona = serde_json::from_str(content).context("人格内容格式无效")?;
            ensure!(
                !persona.persona_id.is_empty()
                    && persona.persona_id.len() <= BOT_PERSONA_ID_MAX_BYTES
                    && !persona.persona_id.chars().any(char::is_control),
                "人格编号须为 1–256 字节的单行文本"
            );
            ensure!(
                !persona.system_prompt.trim().is_empty()
                    && persona.system_prompt.len() <= BOT_PERSONA_PROMPT_MAX_BYTES,
                "系统提示词须非空且不超过 48 KiB"
            );
            ensure!(
                persona.custom_error_message.len() <= BOT_PERSONA_ERROR_MAX_BYTES,
                "自定义出错回复不超过 1 KiB"
            );
            message.kind = "bot_persona_save".into();
            message.content = content.into();
            message.revision = revision;
            ensure!(
                serde_json::to_vec(&message)?.len() <= MAX_FRAME_BYTES - 1024,
                "人格内容编码后超过单帧长度"
            );
        }
    }
    Ok(message)
}

#[cfg(feature = "desktop")]
fn error_payload(code: &str, detail: &str, source: &str, id: &str, retryable: bool) -> Value {
    json!({"code":code,"message":detail,"source":source,"retryable":retryable,"commandId":id})
}

#[cfg(feature = "desktop")]
fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// The address other machines on the LAN reach this one at: the source address the OS picks
/// for an outbound packet. Connecting a UDP socket sends nothing.
#[cfg(feature = "desktop")]
fn lan_ipv4() -> Option<String> {
    let socket = std::net::UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket
        .connect((std::net::Ipv4Addr::new(192, 0, 2, 1), 9))
        .ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => {
            Some(ip.to_string())
        }
        _ => None,
    }
}

#[cfg(feature = "desktop")]
fn checksum(bytes: &[u8]) -> String {
    digest(&SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 按字节上限截断，退到最近的 UTF-8 字符边界。
/// The name in a join link is only a preview; keeping it short keeps the QR code sparse.
#[cfg(feature = "desktop")]
const INVITE_NAME_BYTES: usize = 24;

#[cfg(feature = "desktop")]
fn truncate(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(feature = "desktop")]
fn filename(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .context("文件名不是有效 UTF-8")
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, TcpListener};

    use base64::{Engine, engine::general_purpose::STANDARD};

    use super::*;
    use crate::trust::certificate_key;

    struct Recorder(Mutex<Vec<(String, Value)>>);

    impl Ui for Recorder {
        fn emit(&self, event: &str, payload: Value) {
            self.0.lock().expect("events").push((event.into(), payload));
        }

        fn choose(&self, _kind: Pick) -> Result<Vec<PathBuf>> {
            bail!("测试不打开文件对话框")
        }

        fn save(&self, _filename: &str) -> Result<Option<PathBuf>> {
            bail!("测试不打开保存对话框")
        }

        fn copy(&self, _text: &str) -> Result<()> {
            bail!("测试不使用剪贴板")
        }
    }

    fn client(edition: Edition) -> (Arc<Client>, Arc<Recorder>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("lan-chat-client-core-{}", Uuid::new_v4()));
        let ui = Arc::new(Recorder(Mutex::default()));
        let client = Client::new(
            edition,
            dir.clone(),
            dir.join("host"),
            dir.join("no-server"),
            ui.clone(),
        )
        .expect("client");
        (Arc::new(client), ui, dir)
    }

    async fn dispatch(client: &Arc<Client>, id: &str, kind: &str, payload: Value) {
        client
            .dispatch(&json!({"id":id,"type":kind,"payload":payload}).to_string())
            .await
            .expect("dispatch");
    }

    fn failure(ui: &Recorder, id: &str) -> String {
        ui.0.lock()
            .expect("events")
            .iter()
            .find(|(event, payload)| {
                event == "chat:result" && payload["id"] == id && payload["ok"] == false
            })
            .and_then(|(_, payload)| payload["error"]["message"].as_str())
            .unwrap_or_else(|| panic!("命令 {id} 应当失败"))
            .to_owned()
    }

    #[test]
    fn persona_request_applies_server_limits_before_sending() {
        let save = |id: &str, prompt: &str, error: &str| {
            let content = json!({
                "persona_id": id, "bot_user_code": "botaa",
                "system_prompt": prompt, "custom_error_message": error
            })
            .to_string();
            persona_request("botPersona.save", &content, 2)
        };
        let message = save("工作助手", "你好", "").expect("valid persona");
        assert_eq!(
            (message.kind.as_str(), message.revision),
            ("bot_persona_save", 2)
        );
        for (id, prompt, error, expected) in [
            ("", "x", "", "人格编号"),
            ("a\nb", "x", "", "人格编号"),
            (&"a".repeat(257), "x", "", "人格编号"),
            ("p", "  ", "", "系统提示词"),
            ("p", &"x".repeat(BOT_PERSONA_PROMPT_MAX_BYTES + 1), "", "系统提示词"),
            ("p", "x", &"x".repeat(1025), "出错回复"),
            // 每个引号经两层 JSON 转义后膨胀到 4 字节，16 KiB 的引号提示词会撑破单帧。
            ("p", &"\"".repeat(16 * 1024), "", "单帧"),
        ] {
            let Err(error) = save(id, prompt, error) else {
                panic!("{expected} 应当被拒绝");
            };
            let error = error.to_string();
            assert!(error.contains(expected), "{error}");
        }
        let unknown = persona_request("botPersona.get", r#"{"persona_id":"p","extra":1}"#, 0);
        assert!(unknown.is_err());
    }

    #[tokio::test]
    async fn drop_upload_accepts_only_a_registered_single_use_id() {
        let (client, ui, dir) = client(Edition::Online);
        let secret = dir.join("device-secret");

        dispatch(
            &client,
            "forged",
            "onlineFile.dropUpload",
            json!({"dropId":"forged","paths":[secret],"targetUserCode":"B002"}),
        )
        .await;
        assert!(failure(&ui, "forged").contains("已失效"));

        let id = client.register_drop(vec![secret]);
        dispatch(
            &client,
            "first",
            "onlineFile.dropUpload",
            json!({"dropId":id,"targetUserCode":"B002"}),
        )
        .await;
        // id 被兑现后才检查连接，所以第一次失败在「未连接」而不是「已失效」。
        assert!(failure(&ui, "first").contains("未连接"));

        dispatch(
            &client,
            "again",
            "onlineFile.dropUpload",
            json!({"dropId":id,"targetUserCode":"B002"}),
        )
        .await;
        assert!(failure(&ui, "again").contains("已失效"));
        fs::remove_dir_all(dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn discovered_host_needs_confirmation_and_is_not_trusted_after_failed_handshake() {
        let (client, ui, dir) = client(Edition::Lan);
        // 接受 TCP 后立即断开，让 TLS 握手失败。
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("listener");
        let port = listener.local_addr().expect("listener address").port();
        std::thread::spawn(move || drop(listener.accept()));
        let pem = rcgen::generate_simple_self_signed(vec!["localhost".into()])
            .expect("测试证书")
            .cert
            .pem();
        let fingerprint = checksum(pem.as_bytes());
        let announce = serde_json::from_value(json!({
            "service":"lan-chat","version":1,"hostName":"Alice PC","port":port,
            "certificateBase64":STANDARD.encode(&pem),"fingerprintSha256":fingerprint
        }))
        .expect("announcement");
        assert!(
            client
                .state
                .lock()
                .expect("client state")
                .discovered
                .accept(announce, IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
        let login = json!({"hostId":fingerprint,"username":"Bob","userCode":"B001"});

        dispatch(
            &client,
            "unconfirmed",
            "session.connectDiscoveredHost",
            login.clone(),
        )
        .await;
        assert!(failure(&ui, "unconfirmed").contains("指纹"));

        let mut confirmed = login;
        confirmed["fingerprintSha256"] = json!(fingerprint);
        dispatch(
            &client,
            "confirmed",
            "session.connectDiscoveredHost",
            confirmed,
        )
        .await;
        for _ in 0..1000 {
            if client.state.lock().expect("client state").phase == "error" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(client.state.lock().expect("client state").phase, "error");
        client.close().await.expect("close");

        let trusted = dir.join("trusted-hosts");
        assert!(!trusted.exists() || fs::read_dir(&trusted).expect("trusted").next().is_none());
        let leftovers = fs::read_dir(&dir)
            .expect("data dir")
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".pending-host-")
            })
            .count();
        assert_eq!(leftovers, 0);
        fs::remove_dir_all(dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn changed_certificate_for_a_remembered_host_is_blocked_until_forgotten() {
        let (client, ui, dir) = client(Edition::Lan);
        let announce = |pem: &str, port: u16| {
            serde_json::from_value(json!({
                "service":"lan-chat","version":1,"hostName":"Alice PC","port":port,
                "certificateBase64":STANDARD.encode(pem),"fingerprintSha256":checksum(pem.as_bytes())
            }))
            .expect("announcement")
        };
        let first = rcgen::generate_simple_self_signed(vec!["localhost".into()]).expect("证书");
        let second = rcgen::generate_simple_self_signed(vec!["localhost".into()]).expect("证书");
        let second_pem = second.cert.pem();
        {
            let mut state = client.state.lock().expect("client state");
            assert!(
                state
                    .discovered
                    .accept(announce(&second_pem, 9), IpAddr::V4(Ipv4Addr::LOCALHOST))
            );
        }
        let host = client
            .state
            .lock()
            .expect("client state")
            .discovered
            .values()
            .next()
            .cloned()
            .expect("discovered");
        // The summary carries the four digit check code of the announced certificate.
        let code = certificate_code_from_pem(second_pem.as_bytes()).expect("code");
        assert_eq!(host.summary()["certificateCode"], json!(code));

        // "Alice PC" was first remembered with the other certificate.
        Pins::load(dir.join(PINS_FILE))
            .expect("pins")
            .remember("Alice PC", &certificate_key(first.cert.der()))
            .expect("remember");
        let connect = json!({"hostId":host.id,"fingerprintSha256":host.id,
            "username":"Bob","userCode":"B001"});
        dispatch(&client, "blocked", "session.connectDiscoveredHost", connect).await;
        assert!(failure(&ui, "blocked").contains("不一致"));
        let code =
            ui.0.lock()
                .expect("events")
                .iter()
                .find(|(event, payload)| event == "chat:result" && payload["id"] == "blocked")
                .map(|(_, payload)| payload["error"]["code"].clone())
                .expect("blocked 应有结果");
        assert_eq!(code, json!("certificate_changed"));
        assert!(!dir.join("trusted-hosts").exists());

        dispatch(
            &client,
            "forget",
            "session.forgetHostPin",
            json!({"hostId":host.id}),
        )
        .await;
        assert_eq!(
            Pins::load(dir.join(PINS_FILE))
                .expect("pins")
                .check("Alice PC", &host.key),
            PinCheck::First
        );
        fs::remove_dir_all(dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn join_invite_needs_the_owner_code_and_uses_the_host_certificate() {
        let (client, ui, dir) = client(Edition::Lan);
        dispatch(
            &client,
            "early",
            "session.joinInvite",
            json!({"serverIp":"192.168.1.9"}),
        )
        .await;
        assert!(failure(&ui, "early").contains("入房码"));

        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).expect("证书");
        fs::create_dir_all(dir.join("host/certs")).expect("证书目录");
        fs::write(dir.join("host/certs/server-lan.crt"), cert.cert.pem()).expect("写证书");
        {
            let mut state = client.state.lock().expect("client state");
            state.identity.username = "Alice".into();
            state.join = Some((
                Message {
                    kind: "join_code_state".into(),
                    join_code: "ab3d".into(),
                    seconds_left: 200,
                    join_open: true,
                    ..Message::default()
                },
                std::time::Instant::now(),
            ));
        }
        dispatch(
            &client,
            "invite",
            "session.joinInvite",
            json!({"serverIp":"192.168.1.9"}),
        )
        .await;
        let result =
            ui.0.lock()
                .expect("events")
                .iter()
                .find(|(event, payload)| event == "chat:result" && payload["id"] == "invite")
                .map(|(_, payload)| payload.clone())
                .expect("命令 invite 应有结果");
        assert_eq!(result["ok"], true, "{result}");
        let expected = lan_chat_protocol::JoinUri {
            host: "192.168.1.9".into(),
            port: 8888,
            code: "AB3D".into(),
            fingerprint: certificate_code(cert.cert.der()),
            name: Some("Alice".into()),
        };
        assert_eq!(result["joinInvite"]["uri"], json!(expected.to_string()));
        assert_eq!(
            result["joinInvite"]["certificateCode"],
            json!(expected.fingerprint)
        );
        fs::remove_dir_all(dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn join_invite_keeps_the_preview_name_short_so_the_qr_stays_sparse() {
        let (client, ui, dir) = client(Edition::Lan);
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).expect("证书");
        fs::create_dir_all(dir.join("host/certs")).expect("证书目录");
        fs::write(dir.join("host/certs/server-lan.crt"), cert.cert.pem()).expect("写证书");
        {
            let mut state = client.state.lock().expect("client state");
            state.identity.username = "名".repeat(20);
            state.join = Some((
                Message {
                    join_code: "AB3D".into(),
                    ..Message::default()
                },
                std::time::Instant::now(),
            ));
        }
        dispatch(
            &client,
            "invite",
            "session.joinInvite",
            json!({"serverIp":"192.168.1.9"}),
        )
        .await;
        let uri = ui
            .0
            .lock()
            .expect("events")
            .iter()
            .find(|(event, payload)| event == "chat:result" && payload["id"] == "invite")
            .and_then(|(_, payload)| payload["joinInvite"]["uri"].as_str().map(str::to_owned))
            .expect("邀请链接");
        let name = uri.parse::<JoinUri>().expect("链接有效").name.expect("有名字");
        assert_eq!(name, "名".repeat(8));
        fs::remove_dir_all(dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn frontend_error_log_keeps_only_bounded_name_and_stack() {
        let (client, _ui, dir) = client(Edition::Lan);
        dispatch(
            &client,
            "logging",
            "settings.setConnectionLogging",
            json!({"enabled":true}),
        )
        .await;
        dispatch(
            &client,
            "error",
            "diagnostics.frontendError",
            json!({"name":"界".repeat(1000),"stack":"x".repeat(10_000),"reason":"聊天内容"}),
        )
        .await;

        let log = fs::read_to_string(dir.join("frontend-errors.log")).expect("log");
        let lines = log.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].len() <= 4 * 1024 + 128);
        let entry: Value = serde_json::from_str(lines[0]).expect("log line");
        let error = entry["error"].as_object().expect("error object");
        assert_eq!(error.keys().collect::<Vec<_>>(), ["name", "stack"]);
        // 「界」占 3 字节，2048 字节内最多 682 个字符。
        assert_eq!(error["name"].as_str().map(str::len), Some(2046));
        assert_eq!(error["stack"].as_str().map(str::len), Some(2048));
        fs::remove_dir_all(dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn no_log_file_receives_chat_text_passwords_keys_or_the_device_secret() {
        let (client, _ui, dir) = client(Edition::Online);
        let device_secret = fs::read_to_string(dir.join("device-secret"))
            .expect("device secret");
        dispatch(
            &client,
            "logging",
            "settings.setConnectionLogging",
            json!({"enabled":true}),
        )
        .await;
        // Each command carries a secret and then fails, because no server answers. That is the
        // everyday case in which widening a log would be most tempting.
        dispatch(
            &client,
            "login",
            "session.connectOnline",
            json!({"serverIp":"127.0.0.1","serverPort":1,"username":"alice",
                "password":"correct-horse-battery","openapiKey":"sk-live-0123456789"}),
        )
        .await;
        dispatch(
            &client,
            "chat",
            "chat.sendRoom",
            json!({"room":"lobby","content":"明天的暗号是蓝鲸-42"}),
        )
        .await;
        // An error report may carry more than its name and stack; the rest must stay out of the log.
        dispatch(
            &client,
            "error",
            "diagnostics.frontendError",
            json!({"name":"TypeError","stack":"at Composer","message":"我邀请了 42 位成员",
                "token":"bot-live-9876543210","reason":"room-password-7788","recoveryCode":"ABCD-EFGH-JKLM-NPQR-STVW-9999"}),
        )
        .await;

        fn logs(directory: &Path) -> Vec<PathBuf> {
            let mut found = Vec::new();
            let mut pending = vec![directory.to_path_buf()];
            while let Some(current) = pending.pop() {
                for entry in fs::read_dir(&current).expect("read directory").flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        pending.push(path);
                    } else if path.extension().is_some_and(|extension| extension == "log") {
                        found.push(path);
                    }
                }
            }
            found
        }
        let logs = logs(&dir);
        assert!(!logs.is_empty(), "logging is on, so an error was written");
        let text = logs
            .iter()
            .map(|path| fs::read_to_string(path).expect("log"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("TypeError"), "the error report itself is logged");
        for secret in [
            "明天的暗号是蓝鲸-42",
            "correct-horse-battery",
            "sk-live-0123456789",
            "我邀请了 42 位成员",
            "bot-live-9876543210",
            "room-password-7788",
            "ABCD-EFGH-JKLM-NPQR-STVW-9999",
            device_secret.trim(),
        ] {
            assert!(!text.contains(secret), "a log file contains {secret}");
        }
        fs::remove_dir_all(dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn recovery_generate_code_returns_valid_high_entropy_code() {
        let (client, ui, dir) = client(Edition::Online);
        dispatch(&client, "gen1", "recovery.backup.generateCode", json!({})).await;
        let result = ui
            .0
            .lock()
            .expect("events")
            .iter()
            .find(|(event, payload)| event == "chat:result" && payload["id"] == "gen1")
            .map(|(_, payload)| payload.clone())
            .expect("generateCode result");
        assert_eq!(result["ok"], true);
        let code = result["recoveryCode"].as_str().expect("recoveryCode string");
        crate::recovery::validate_recovery_code(code).expect("generated code must be valid");
        assert_eq!(code.split('-').count(), 6);
        fs::remove_dir_all(dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn runtime_mode_switch_clears_session_state_and_keeps_saved_profiles_separate() {
        let (client, _ui, dir) = client(Edition::Online);
        {
            let mut state = client.state.lock().expect("client state");
            state.saved_online.server_ip = "online.example.com".into();
            state.saved_online.username = "AliceOnline".into();
            state.saved_lan.server_ip = "192.168.1.50".into();
            state.saved_lan.username = "AliceLan".into();
            state.identity.username = "AliceOnline".into();
            state.identity.user_code = "A001".into();
            state.rooms.push(lan_chat_protocol::RoomInfo {
                name: "stale-room".into(),
                ..Default::default()
            });
            state.histories.insert("dm:b001".into(), vec![state::Row::default()]);
        }

        dispatch(&client, "sw-lan", "session.setMode", json!({"mode":"lan"})).await;
        let lan_snap = client.state();
        assert_eq!(lan_snap["edition"], json!("lan"));
        assert_eq!(lan_snap["dualMode"], json!(true));
        assert_eq!(lan_snap["savedConnection"]["serverIp"], json!("192.168.1.50"));
        assert_eq!(lan_snap["savedConnections"]["online"]["serverIp"], json!("online.example.com"));
        assert_eq!(lan_snap["savedConnections"]["lan"]["serverIp"], json!("192.168.1.50"));
        assert_eq!(lan_snap["rooms"], json!([]));
        assert_eq!(lan_snap["activeMessages"], json!([]));
        assert_eq!(lan_snap["identity"]["userCode"], json!(""));

        dispatch(&client, "sw-online", "session.setMode", json!({"mode":"online"})).await;
        let online_snap = client.state();
        assert_eq!(online_snap["edition"], json!("online"));
        assert_eq!(online_snap["savedConnection"]["serverIp"], json!("online.example.com"));
        assert_eq!(online_snap["savedConnection"]["username"], json!("AliceOnline"));

        fs::remove_dir_all(dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn missing_host_binary_disables_only_local_host_creation() {
        let (client, ui, dir) = client(Edition::Online);
        let snap = client.state();
        assert_eq!(snap["hostDefaults"]["available"], json!(false));
        assert_eq!(snap["hostDefaults"]["serverMissing"], json!(true));
        assert!(
            snap["hostDefaults"]["reason"]
                .as_str()
                .unwrap_or("")
                .contains("lan-chat-server.exe")
        );

        dispatch(
            &client,
            "host-missing",
            "session.connectLocalHost",
            json!({"username":"Alice","userCode":"A001","password":"secret-password"}),
        )
        .await;
        assert!(failure(&ui, "host-missing").contains("lan-chat-server.exe"));

        // Mode switch to LAN & LAN discovery still work without the local host binary.
        dispatch(&client, "to-lan", "session.setMode", json!({"mode":"lan"})).await;
        assert_eq!(client.state()["edition"], json!("lan"));

        fs::remove_dir_all(dir).expect("清理临时目录");
    }
}
