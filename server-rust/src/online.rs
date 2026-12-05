pub(crate) mod auth;
pub(crate) mod bots;
pub(crate) mod files;
mod io;
mod mls;
mod personas;
mod recovery;
mod social;
pub(crate) mod storage;
mod transfer;

pub use auth::{AuthConfig, AuthControl};
#[allow(unused_imports)]
pub use bots::{BotEventSink, BotRuntimeEvent};
pub(crate) use auth::{
    INVALID_CREDENTIALS_MSG, is_invalid_credentials_error, login_error_code, validate_credentials,
};
pub(crate) use files::{migrate_schema, migrate_storage};
pub(crate) use io::{
    DEFAULT_FILE_IO_CONCURRENCY, FileIoService, FileReadOutcome, FileWriteOutcome,
    PreparedFileRead, PreparedFileWrite,
};
pub use transfer::cleanup_maintenance;

use std::{collections::HashMap, path::Path};

use anyhow::{Context, Result, anyhow, bail, ensure};
use lan_chat_protocol::{
    MAX_FRAME_BYTES, Message, OnlineBotSettings, OnlineBotSettingsWithKey,
    is_valid_client_message_id,
};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use tokio::sync::mpsc::Sender;
use uuid::Uuid;

use crate::{
    push::Push,
    reason,
    store::{Identity, Rejected, Store, conversation, now, user_code},
};

struct Peer {
    identity: Identity,
    sender: Sender<Message>,
    backlog_end: Option<i64>,
    image: Option<transfer::ImageUpload>,
    recovery_upload: Option<recovery::RecoveryUpload>,
    group_management: bool,
    group_attachments: bool,
}

pub(super) fn parse_slash_command(content: &str) -> Option<String> {
    let trimmed = content.trim();
    let token = trimmed.split_whitespace().next()?;
    match token.to_ascii_lowercase().as_str() {
        "/new" | "/reset" | "/status" | "/cancel" | "/bot-ping" => {
            Some(token.to_ascii_lowercase())
        }
        _ => None,
    }
}

fn hide_group_attachment(message: &mut Message) {
    message.image_size = 0;
    message.attachment_id.clear();
    message.file_name.clear();
    message.logical_size = 0;
}

#[derive(Clone, Copy, Debug)]
pub struct OnlineLimits {
    pub undelivered_per_target: usize,
    pub undelivered_bytes_per_target: usize,
    pub undelivered_ttl_days: u32,
    pub delivered_ttl_days: u32,
    pub image_budget_bytes: usize,
    pub file_budget_bytes: u64,
    pub file_max_count: usize,
    /// 单账号未完成上传的上限，防止一个账号占满全局文件行数预算。
    pub file_max_pending_per_owner: usize,
    pub storage_budget_bytes: u64,
    pub group_sender_budget_bytes: u64,
    pub min_disk_free_bytes: u64,
    pub max_sessions_per_account: usize,
}

impl OnlineLimits {
    fn undelivered_quota(&self) -> transfer::Quota {
        transfer::Quota {
            limit: self.undelivered_per_target,
            bytes: self.undelivered_bytes_per_target,
        }
    }
}

impl Default for OnlineLimits {
    fn default() -> Self {
        Self {
            undelivered_per_target: 200,
            undelivered_bytes_per_target: 64 * 1024 * 1024,
            undelivered_ttl_days: 14,
            delivered_ttl_days: 30,
            image_budget_bytes: 2 * 1024 * 1024 * 1024,
            file_budget_bytes: 2 * 1024 * 1024 * 1024,
            file_max_count: 20000,
            file_max_pending_per_owner: 4,
            storage_budget_bytes: 8 * 1024 * 1024 * 1024,
            group_sender_budget_bytes: 1024 * 1024 * 1024,
            min_disk_free_bytes: 2 * 1024 * 1024 * 1024,
            max_sessions_per_account: 8,
        }
    }
}

pub struct Online {
    pub(crate) store: Store,
    push: Option<Push>,
    bot_key: Option<BotKey>,
    bot_user_code: Option<String>,
    bot_events: Option<BotEventSink>,
    peers: HashMap<Uuid, Peer>,
    accounts: HashMap<String, Vec<Uuid>>,
    limits: OnlineLimits,
    pub(crate) io: FileIoService,
}

impl Online {
    #[cfg(test)]
    pub fn new(store: Store, push: Option<Push>, bot_key: Option<BotKey>) -> Self {
        Self::with_limits(store, push, bot_key, OnlineLimits::default())
    }

    // Test fixtures use the default pool; production supplies it explicitly below.
    #[allow(dead_code)]
    pub fn with_limits(
        store: Store,
        push: Option<Push>,
        bot_key: Option<BotKey>,
        limits: OnlineLimits,
    ) -> Self {
        Self::with_file_io(
            store,
            push,
            bot_key,
            limits,
            FileIoService::new(DEFAULT_FILE_IO_CONCURRENCY),
        )
    }

    pub(crate) fn with_file_io(
        store: Store,
        push: Option<Push>,
        bot_key: Option<BotKey>,
        limits: OnlineLimits,
        io: FileIoService,
    ) -> Self {
        Self {
            store,
            push,
            bot_key,
            bot_user_code: None,
            bot_events: None,
            peers: HashMap::new(),
            accounts: HashMap::new(),
            limits,
            io,
        }
    }

    pub fn supports_bot_key_sync(&self) -> bool {
        self.bot_key.is_some()
    }

    pub fn set_bot_user_code(&mut self, code: Option<String>) {
        self.bot_user_code = code;
    }

    pub fn active_image_references(&self) -> Vec<String> {
        self.peers
            .values()
            .filter_map(|peer| peer.image.as_ref().map(|image| image.reference.clone()))
            .collect()
    }

    #[cfg(test)]
    fn account_sessions(&self, code: &str) -> &[Uuid] {
        self.accounts.get(code).map_or(&[], Vec::as_slice)
    }

    pub fn register(
        &mut self,
        id: Uuid,
        identity: Identity,
        sender: Sender<Message>,
        group_management: bool,
        group_attachments: bool,
    ) -> Result<()> {
        let active_sessions = self.accounts.get(&identity.code).map_or(0, Vec::len);
        ensure!(
            active_sessions < self.limits.max_sessions_per_account,
            Rejected("该账号同时在线设备数已达上限")
        );
        let code = identity.code.clone();
        self.peers.insert(
            id,
            Peer {
                identity,
                sender,
                backlog_end: None,
                image: None,
                recovery_upload: None,
                group_management,
                group_attachments,
            },
        );
        self.accounts.entry(code).or_default().push(id);
        if let Err(error) = self.send_backlog(id) {
            self.remove(id);
            return Err(error);
        }
        Ok(())
    }

    fn remove_image_partial(&self, upload: &transfer::ImageUpload) {
        if let Ok(root) = files::root(&self.store.0)
            && let Ok(path) = files::image_path(&root, &upload.reference)
        {
            let _ = std::fs::remove_file(path.with_extension("partial"));
        }
    }

    pub fn remove(&mut self, id: Uuid) {
        if let Some(mut peer) = self.peers.remove(&id) {
            if let Some(sessions) = self.accounts.get_mut(&peer.identity.code) {
                sessions.retain(|session| *session != id);
                if sessions.is_empty() {
                    self.accounts.remove(&peer.identity.code);
                }
            }
            if let Some(upload) = peer.image.take() {
                self.remove_image_partial(&upload);
            }
        }
    }

    fn deliver(&mut self, id: Uuid, message: Message) {
        if let Some(peer) = self.peers.get(&id)
            && let Err(error) = peer.sender.try_send(message)
        {
            eprintln!("client {id}: {error}");
            self.remove(id);
        }
    }

    fn deliver_account(&mut self, code: &str, message: &Message) {
        let Some(sessions) = self.accounts.get(code).cloned() else {
            return;
        };
        let mut failed = Vec::new();
        for id in sessions {
            if let Some(peer) = self.peers.get(&id)
                && let Err(error) = peer.sender.try_send(message.clone())
            {
                eprintln!("client {id}: {error}");
                failed.push(id);
            }
        }
        for id in failed {
            self.remove(id);
        }
    }

    /// Clears a connection's in-progress image upload after any failed write phase.
    ///
    /// `peer.image` is connection state, so a failure that leaves it set wedges the client:
    /// index zero is refused ("已有进行中的图片上传") and every later index fails the offset
    /// check, with no way back short of reconnecting. Dropping the reservation and removing
    /// its `.partial` staging file immediately lets the client restart from index zero without
    /// waiting for the periodic orphan sweep.
    pub(super) fn fail_file_put(&mut self, id: Uuid, request: &Message) {
        if request.kind != "dm_image_chunk" {
            return;
        }
        if let Some(upload) = self.peers.get_mut(&id).and_then(|peer| peer.image.take()) {
            self.remove_image_partial(&upload);
        }
    }

    pub fn reply_error(&mut self, id: Uuid, request: &Message, content: &str) {
        self.deliver(
            id,
            Message {
                kind: "error".into(),
                message_id: request.message_id.clone(),
                command_id: request.command_id.clone(),
                content: content.into(),
                ..Message::default()
            },
        );
    }

    /// Phase one of `dm_file_get`: authorize under the state lock and return the disk read to
    /// run outside it.
    pub(crate) fn begin_file_get(
        &mut self,
        id: Uuid,
        request: &Message,
    ) -> Result<PreparedFileRead> {
        let identity = self
            .peers
            .get(&id)
            .map(|peer| peer.identity.clone())
            .ok_or(Rejected("连接已关闭"))?;
        if request.kind == "dm_image_get" {
            return self.prepare_image_read(id, &identity, request);
        }
        self.prepare_file_read(&identity, request)
    }

    pub(crate) fn finish_file_get(
        &mut self,
        id: Uuid,
        request: &Message,
        outcome: io::FileReadOutcome,
        reply: Message,
    ) -> Result<()> {
        let identity = self
            .peers
            .get(&id)
            .map(|peer| peer.identity.clone())
            .ok_or(Rejected("连接已关闭"))?;
        if request.kind == "dm_image_get" {
            return self.finish_image_read(id, &identity, request, outcome, reply);
        }
        self.finish_file_read(id, &identity, request, outcome, reply)
    }

    /// Phase one of `dm_file_chunk` / `dm_file_commit`; see `prepare_file_write`.
    pub(crate) fn begin_file_put(
        &mut self,
        id: Uuid,
        request: &Message,
    ) -> Result<PreparedFileWrite> {
        let identity = self
            .peers
            .get(&id)
            .map(|peer| peer.identity.clone())
            .ok_or(Rejected("连接已关闭"))?;
        if request.kind == "dm_image_chunk" {
            return self.prepare_image_write(id, &identity, request);
        }
        self.prepare_file_write(id, &identity, request)
    }

    pub(crate) fn finish_file_put(
        &mut self,
        id: Uuid,
        request: &Message,
        outcome: FileWriteOutcome,
    ) -> Result<()> {
        let identity = self
            .peers
            .get(&id)
            .map(|peer| peer.identity.clone())
            .ok_or(Rejected("连接已关闭"))?;
        if request.kind == "dm_image_chunk" {
            return self.finish_image_write(id, &identity, request, outcome);
        }
        self.finish_file_write(id, &identity, request, outcome)
    }

    pub fn command(&mut self, id: Uuid, request: Message) {
        let Some(peer) = self.peers.get(&id) else {
            return;
        };
        let identity = peer.identity.clone();
        if let Err(error) = self.handle_command(id, &identity, &request) {
            self.fail_file_put(id, &request);
            if let Some(stale) = error.downcast_ref::<crate::mls_store::StaleEpoch>() {
                self.deliver(
                    id,
                    Message {
                        kind: "error".into(),
                        message_id: request.message_id.clone(),
                        command_id: request.command_id.clone(),
                        error_code: lan_chat_protocol::MLS_EPOCH_STALE.into(),
                        group_id: request.group_id.clone(),
                        room: request.room.clone(),
                        epoch: stale.current,
                        content: "MLS group epoch is stale; sync required".into(),
                        ..Message::default()
                    },
                );
            } else {
                self.reply_error(id, &request, reason(&error, "在线命令处理失败"));
            }
        }
    }

    fn handle_command(&mut self, id: Uuid, identity: &Identity, request: &Message) -> Result<()> {
        match request.kind.as_str() {
            "dm_contacts" => {
                let mut users = self.store.contacts(&identity.code)?;
                if let Some(legacy_bot) = self.bot_user_code.as_deref() {
                    for user in &mut users {
                        if user.user_code.eq_ignore_ascii_case(legacy_bot) {
                            user.is_bot = true;
                            if user.bot_type.is_empty() {
                                user.bot_type = "astrbot".into();
                            }
                        }
                    }
                }
                self.deliver(
                    id,
                    Message {
                        kind: request.kind.clone(),
                        user_details: users,
                        ..Message::default()
                    },
                );
            }
            "dm_lookup" => {
                let target = private_target(identity, request)?;
                let mut user = self.store.resolve_dm_target(&identity.code, &target)?;
                if self.bot_user_code.as_deref() == Some(target.as_str()) {
                    user.is_bot = true;
                    if user.bot_type.is_empty() {
                        user.bot_type = "astrbot".into();
                    }
                }
                self.deliver(
                    id,
                    Message {
                        kind: request.kind.clone(),
                        username: user.username,
                        user_code: user.user_code,
                        is_bot: user.is_bot,
                        bot_id: user.bot_id,
                        bot_type: user.bot_type,
                        command_id: request.command_id.clone(),
                        ..Message::default()
                    },
                );
            }
            "private_chat" => self.private_chat(id, identity, request, None).map(|_| ())?,
            "dm_image_chunk" => {
                let prepared = self.prepare_image_write(id, identity, request)?;
                let outcome = self.io.write_blocking(prepared)?;
                self.finish_image_write(id, identity, request, outcome)?;
            }
            "dm_image_get" => {
                let prepared = self.prepare_image_read(id, identity, request)?;
                let (outcome, reply) = self.io.read_blocking(prepared)?;
                self.finish_image_read(id, identity, request, outcome, reply)?;
            }
            "dm_file_init" | "dm_file_chunk" | "dm_file_commit" | "dm_file_get"
            | "dm_file_cancel" => {
                self.transfer_file(id, identity, request)?;
            }
            "dm_edit" => self.edit(identity, request)?,
            "message_recall" => self.recall(id, identity, request)?,
            "dm_received" => self.receipt(identity, request)?,
            "dm_push_register" => {
                ensure!(self.push.is_some(), Rejected("服务器尚未配置系统推送"));
                Push::register(&self.store.0, &identity.code, request)?;
                self.deliver(
                    id,
                    Message {
                        kind: "dm_push_registration".into(),
                        command_id: request.command_id.clone(),
                        ..Message::default()
                    },
                );
            }
            "dm_ack_batch" => self.confirm_batch(id, identity, &request.message_id)?,
            "friend_list" | "friend_request" | "friend_respond" | "profile_get"
            | "profile_save" => {
                self.social(id, identity, request)?;
            }
            "bot_settings_get"
            | "bot_settings_save"
            | "bot_settings_get_with_key"
            | "bot_settings_save_with_key" => {
                let (revision, content) =
                    self.store
                        .bot_settings(&identity.code, request, self.bot_key.as_ref())?;
                self.deliver(
                    id,
                    Message {
                        kind: request.kind.clone(),
                        command_id: request.command_id.clone(),
                        revision,
                        content,
                        ..Message::default()
                    },
                );
            }
            "bot_persona_save" | "bot_persona_get" | "bot_persona_list" | "bot_persona_delete"
            | "bot_persona_index" | "bot_persona_fetch" => self.persona(id, identity, request)?,
            "bot.list" | "bot.create" | "bot.update" | "bot.rotate_token" | "bot.delete"
            | "bot.confirm.respond" | "bot.stream.cancel" => {
                self.bot_command(id, identity, request)?;
            }
            "group_list" | "group_create" | "group_detail" | "group_send" | "group_history"
            | "group_leave" | "group_invite" | "group_kick" | "group_role" | "group_transfer"
            | "group_update" | "group_announce" | "group_dissolve" => {
                self.group(id, identity, request)?;
            }
            "mls.key_package.publish"
            | "mls.key_package.fetch"
            | "mls.group.create"
            | "mls.group.proposal"
            | "mls.group.commit"
            | "mls.group.welcome"
            | "mls.group.welcome.accept"
            | "mls.group.sync"
            | "mls.group.rejoin_request" => {
                self.mls(id, identity, request)?;
            }
            "recovery_backup_put" | "recovery_backup_get" | "recovery_backup_delete" => {
                self.recovery_backup(id, identity, request)?;
            }
            "history_request" if request.private => {
                let target = private_target(identity, request)?;
                let key = conversation(&identity.code, &target);
                self.history(id, "private", &key, request, 0)?;
            }
            "history_request" => bail!(Rejected("在线版仅提供私信")),
            _ => bail!(Rejected("在线版不支持此命令")),
        }
        Ok(())
    }

    fn private_chat(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
        image: Option<&transfer::PublishedImage>,
    ) -> Result<bool> {
        let target = private_target(identity, request)?;
        let is_mls_text = request
            .crypto
            .as_ref()
            .and_then(|v| v.get("alg"))
            .and_then(|v| v.as_str())
            == Some("mls-text-v1");
        ensure!(
            match &request.crypto {
                Some(value) => value
                    .as_object()
                    .is_some_and(|envelope| !envelope.is_empty()),
                None => !request.content.is_empty(),
            },
            Rejected("Invalid private chat content")
        );
        ensure!(
            is_valid_client_message_id(&request.message_id),
            Rejected("私信缺少有效的消息编号")
        );
        let target_user = self.store.resolve_dm_target(&identity.code, &target)?;
        let target_is_bot = target_user.is_bot
            || self.bot_user_code.as_deref() == Some(target.as_str());
        ensure!(
            !(target_is_bot && request.crypto.is_some()),
            Rejected("AI 机器人会话不支持端到端加密")
        );
        let message = Message {
            kind: "private_chat".into(),
            message_id: request.message_id.clone(),
            username: identity.username.clone(),
            user_code: identity.display_code.clone(),
            target_user_code: target.clone(),
            content: if is_mls_text {
                String::new()
            } else {
                request.content.clone()
            },
            crypto: request.crypto.clone(),
            image_size: image.map_or(0, |image| image.size),
            reply_to_message_id: request.reply_to_message_id.clone(),
            created_at: now(),
            delivery_state: "sent".into(),
            ..Message::default()
        };
        ensure!(
            serde_json::to_vec(&message)?.len() <= MAX_FRAME_BYTES - 1024,
            Rejected("私信超过服务器允许的长度")
        );
        let key = conversation(&identity.code, &target);
        let limits = self.limits;
        match self.store.insert_online_message(
            transfer::OnlineMessage {
                message: &message,
                kind: "private",
                key: &key,
                author: &identity.code,
                target: &target,
                image,
                file_size: 0,
                undelivered: self.limits.undelivered_quota(),
            },
            &limits,
        )? {
            transfer::InsertOutcome::Inserted => {
                self.publish_private(&identity.code, &message);
                Ok(true)
            }
            transfer::InsertOutcome::Duplicate { delivery_state } => {
                self.deliver(id, delivery_receipt(message.message_id, &delivery_state));
                Ok(false)
            }
        }
    }

    fn publish_private(&mut self, sender: &str, message: &Message) {
        self.deliver_account(sender, message);
        if message.target_user_code == sender {
            // Self-chat (文件传输助手): already delivered to every active device of `sender`.
            return;
        }
        if let Ok(Some(bot)) = self.store.get_account_bot(&message.target_user_code) {
            if bot.enabled && bot.owner_code == sender {
                let slash = parse_slash_command(&message.content);
                let event_type = if slash.is_some() {
                    "command.slash"
                } else {
                    "message.dm"
                };
                self.emit_bot_event(
                    &bot.bot_id,
                    event_type,
                    serde_json::json!({
                        "message_id": message.message_id,
                        "sender_code": sender,
                        "sender_name": message.username,
                        "content": message.content,
                        "slash_command": slash,
                        "image_size": message.image_size,
                        "attachment_id": message.attachment_id,
                        "file_name": message.file_name,
                        "reply_to_message_id": message.reply_to_message_id,
                        "created_at": message.created_at,
                    }),
                );
            }
            return;
        }
        if self.bot_user_code.as_deref() == Some(message.target_user_code.as_str()) {
            let mut forwarded = message.clone();
            self.attach_bot_persona(sender, &mut forwarded);
            self.deliver_account(&message.target_user_code, &forwarded);
        } else {
            self.deliver_account(&message.target_user_code, message);
        }
        if let Some(push) = &self.push {
            push.notify(&message.target_user_code, sender, &message.message_id);
        }
    }

    fn attach_bot_persona(&self, sender: &str, message: &mut Message) {
        if message.image_size != 0 || !message.attachment_id.is_empty() || message.crypto.is_some()
        {
            return;
        }
        match self
            .store
            .0
            .query_row(
                "SELECT COALESCE(json_extract(settings, '$.persona_id'), '')
             FROM online_bot_settings WHERE user_code=?",
                [sender],
                |row| row.get::<_, String>(0),
            )
            .optional()
        {
            Ok(Some(persona)) => message.bot_persona_id = persona.trim().to_owned(),
            Ok(None) => {}
            Err(error) => eprintln!("读取私信的 AstrBot 人格设置失败: {error}"),
        }
    }

    fn edit(&mut self, identity: &Identity, request: &Message) -> Result<()> {
        let target = private_target(identity, request)?;
        ensure!(
            !request.message_id.is_empty()
                && (0..i64::MAX).contains(&request.revision)
                && !request.content.trim().is_empty(),
            Rejected("私信编辑请求无效")
        );
        let mut edited = Message {
            kind: "dm_edited".into(),
            message_id: request.message_id.clone(),
            command_id: request.command_id.clone(),
            username: identity.username.clone(),
            user_code: identity.code.clone(),
            target_user_code: target.clone(),
            content: request.content.clone(),
            created_at: now(),
            delivery_state: "delivered".into(),
            revision: request.revision + 1,
            ..Message::default()
        };
        ensure!(
            serde_json::to_vec(&edited)?.len() <= MAX_FRAME_BYTES - 1024,
            Rejected("编辑后的私信超过服务器允许的长度")
        );
        (edited.username, edited.created_at, edited.delivery_state, edited.revision) = self.store.0.query_row(
            "UPDATE chat_messages SET content=?,revision=revision+1
             WHERE kind='private' AND conversation_key=? AND sender_code=? AND target_code=?
               AND message_id=? AND revision=? AND recalled=0 AND COALESCE(online_image_size,length(online_image),0)=0 AND crypto_json IS NULL
               AND NOT EXISTS (SELECT 1 FROM online_files WHERE chat_id=chat_messages.id)
             RETURNING sender_username,created_at,delivery_state,revision",
            params![request.content, conversation(&identity.code, &target), identity.code, target, request.message_id, request.revision],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        ).optional()?.ok_or(Rejected("这条消息无法编辑或已被更新，请刷新后重试"))?;
        self.deliver_account(&identity.code, &edited);
        if target != identity.code {
            edited.command_id.clear();
            self.deliver_account(&target, &edited);
        }
        Ok(())
    }

    /// 撤回自己发出的私信或群消息：只允许作者本人，且只允许撤回一次。
    fn recall(&mut self, id: Uuid, identity: &Identity, request: &Message) -> Result<()> {
        ensure!(
            !request.message_id.is_empty(),
            Rejected("撤回请求缺少消息编号")
        );
        let rejected = || Rejected("只能撤回自己发送且尚未撤回的消息");
        let tx = self
            .store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (kind, key, target) = tx
            .query_row(
                "SELECT kind,conversation_key,COALESCE(target_code,'') FROM chat_messages
                 WHERE message_id=? AND sender_code=? AND recalled=0
                   AND kind IN ('private','online_group')",
                params![request.message_id, identity.code],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(rejected)?;
        let changed = tx.execute(
            "UPDATE chat_messages SET recalled=1
             WHERE kind=? AND conversation_key=? AND message_id=? AND sender_code=? AND recalled=0",
            params![kind, key, request.message_id, identity.code],
        )?;
        ensure!(changed != 0, rejected());
        tx.commit()?;
        let audience = if kind == "online_group" {
            self.store.group_codes(&key)?
        } else {
            vec![identity.code.clone(), target.clone()]
        };
        let event = Message {
            kind: "message_recalled".into(),
            message_id: request.message_id.clone(),
            group_id: if kind == "online_group" {
                key.clone()
            } else {
                String::new()
            },
            target_user_code: target.clone(),
            user_code: identity.code.clone(),
            ..Message::default()
        };
        for code in audience {
            self.deliver_account(&code, &event);
        }
        self.deliver(
            id,
            Message {
                command_id: request.command_id.clone(),
                ..event
            },
        );
        Ok(())
    }

    fn receipt(&mut self, identity: &Identity, request: &Message) -> Result<()> {
        let author = private_target(identity, request)?;
        ensure!(!request.message_id.is_empty(), Rejected("无效的私信回执"));
        let changed = self.store.0.execute(
            "UPDATE chat_messages SET delivery_state='delivered'
             WHERE kind='private' AND sender_code=? AND target_code=? AND message_id=? AND delivery_state='sent'",
            params![author, identity.code, request.message_id],
        )?;
        if changed != 0 {
            self.deliver_account(
                &author,
                &delivery_receipt(request.message_id.clone(), "delivered"),
            );
        }
        Ok(())
    }

    fn send_backlog(&mut self, id: Uuid) -> Result<()> {
        let Some(peer) = self.peers.get(&id) else {
            return Ok(());
        };
        let code = peer.identity.code.clone();
        let messages = self.store.backlog(&code)?;
        let for_bot = self.bot_user_code.as_deref() == Some(code.as_str());
        let end = messages.last().map(|(end, _)| *end);
        self.peers
            .get_mut(&id)
            .expect("registered client")
            .backlog_end = end;
        for (_, mut message) in messages {
            if for_bot {
                // Stored private messages already use normalized sender codes.
                let sender = message.user_code.clone();
                self.attach_bot_persona(&sender, &mut message);
            }
            self.deliver(id, message);
        }
        if let Some(end) = end {
            self.deliver(
                id,
                Message {
                    kind: "dm_backlog_end".into(),
                    message_id: end.to_string(),
                    ..Message::default()
                },
            );
        }
        for welcome in crate::mls_store::pending_welcomes(&self.store, &code)? {
            self.deliver(id, welcome);
        }
        Ok(())
    }

    fn confirm_batch(&mut self, id: Uuid, identity: &Identity, batch_id: &str) -> Result<()> {
        let end = self.peers[&id]
            .backlog_end
            .filter(|end| end.to_string() == batch_id)
            .ok_or(Rejected("无效的离线消息回执"))?;
        let receipts = {
            let mut statement = self.store.0.prepare(
                "UPDATE chat_messages SET delivery_state='delivered'
                 WHERE kind='private' AND target_code=? AND id<=? AND delivery_state='sent' AND recalled=0
                 RETURNING message_id,sender_code",
            )?;
            statement
                .query_map(params![identity.code, end], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (message_id, author) in receipts {
            self.deliver_account(&author, &delivery_receipt(message_id, "delivered"));
        }
        self.send_backlog(id)
    }

    fn history(
        &mut self,
        id: Uuid,
        kind: &str,
        key: &str,
        request: &Message,
        after_id: i64,
    ) -> Result<()> {
        let (mut messages, has_more) = self.store.history(kind, key, request, after_id)?;
        if kind == "online_group" && !self.peers[&id].group_attachments {
            for message in &mut messages {
                hide_group_attachment(message);
            }
        }
        let mut reply = Message {
            kind: "history_response".into(),
            command_id: request.command_id.clone(),
            private: request.private,
            room: request.room.clone(),
            group_id: request.group_id.clone(),
            target_user_code: request.target_user_code.clone(),
            search_query: request.search_query.trim().into(),
            has_more,
            ..Message::default()
        };
        let mut remaining = MAX_FRAME_BYTES
            .checked_sub(serde_json::to_vec(&reply)?.len() + 64)
            .ok_or(Rejected("无法编码私信历史"))?;
        let mut start = messages.len();
        for message in messages.iter().rev() {
            let size = serde_json::to_vec(message)?.len() + 1;
            if size > remaining {
                reply.has_more = true;
                break;
            }
            remaining -= size;
            start -= 1;
        }
        reply.messages = messages.into_iter().skip(start).collect();
        self.deliver(id, reply);
        Ok(())
    }
}

pub struct BotKey(LessSafeKey);

impl BotKey {
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).context("读取 AstrBot 同步加密密钥文件")?;
        Self::new(&bytes)
    }

    fn new(bytes: &[u8]) -> Result<Self> {
        let key = UnboundKey::new(&AES_256_GCM, bytes)
            .map_err(|_| anyhow!("AstrBot 同步加密密钥须为 32 字节"))?;
        Ok(Self(LessSafeKey::new(key)))
    }

    fn seal(&self, owner: &str, endpoint: &str, key: &str) -> Result<Vec<u8>> {
        self.seal_with_aad(
            &format!("lan-chat-astrbot-key-v1\0{owner}\0{endpoint}"),
            key,
        )
    }

    fn open(&self, owner: &str, endpoint: &str, ciphertext: Vec<u8>) -> Result<String> {
        self.open_with_aad(
            &format!("lan-chat-astrbot-key-v1\0{owner}\0{endpoint}"),
            ciphertext,
        )
    }

    fn seal_with_aad(&self, aad: &str, plaintext: &str) -> Result<Vec<u8>> {
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| anyhow!("无法生成 AstrBot 同步加密随机数"))?;
        let mut ciphertext = plaintext.as_bytes().to_vec();
        self.0
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad),
                &mut ciphertext,
            )
            .map_err(|_| anyhow!("无法加密 AstrBot 同步数据"))?;
        Ok([nonce.as_slice(), &ciphertext].concat())
    }

    fn open_with_aad(&self, aad: &str, mut ciphertext: Vec<u8>) -> Result<String> {
        let (nonce, data) = ciphertext
            .split_at_mut_checked(NONCE_LEN)
            .context("AstrBot 同步密文格式无效")?;
        let plaintext = self
            .0
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce)
                    .map_err(|_| anyhow!("AstrBot 同步随机数无效"))?,
                Aad::from(aad),
                data,
            )
            .map_err(|_| anyhow!("无法验证 AstrBot 同步密文"))?;
        Ok(std::str::from_utf8(plaintext)
            .context("AstrBot 同步数据格式无效")?
            .into())
    }
}

impl Store {
    fn bot_settings(
        &self,
        owner: &str,
        request: &Message,
        bot_key: Option<&BotKey>,
    ) -> Result<(i64, String)> {
        ensure!(
            request.target_user_code.is_empty(),
            Rejected("只能同步自己的机器人设置")
        );
        let cipher = match request.kind.as_str() {
            "bot_settings_get_with_key" | "bot_settings_save_with_key" => {
                Some(bot_key.ok_or(Rejected("服务器未启用 AstrBot 密钥同步"))?)
            }
            _ => None,
        };
        if matches!(
            request.kind.as_str(),
            "bot_settings_save" | "bot_settings_save_with_key"
        ) {
            let (settings, key) = if cipher.is_some() {
                let data: OnlineBotSettingsWithKey = serde_json::from_str(&request.content)
                    .map_err(|_| Rejected("机器人设置或 OpenAPI Key 格式无效"))?;
                (data.settings, Some(data.openapi_key))
            } else {
                let settings = serde_json::from_str(&request.content).map_err(|_| {
                    Rejected("机器人设置只接受 AstrBot 地址、模型源、模型和人格编号")
                })?;
                (settings, None)
            };
            if !settings.endpoint.is_empty() {
                let url = url::Url::parse(&settings.endpoint)
                    .map_err(|_| Rejected("AstrBot 地址格式无效"))?;
                ensure!(
                    settings.endpoint.len() <= 512
                        && url.host().is_some()
                        && url.scheme() == "https"
                        && url.path() == "/"
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none()
                        && !settings.endpoint.contains('\\')
                        && !settings.endpoint.chars().any(char::is_whitespace),
                    Rejected("AstrBot 地址须为 HTTPS 根地址")
                );
            }
            ensure!(
                [
                    &settings.source_id,
                    &settings.provider_id,
                    &settings.persona_id
                ]
                .into_iter()
                .all(|id| id.len() <= 256 && !id.chars().any(char::is_control)),
                Rejected("模型源、模型和人格编号须为不超过 256 字节的单行文字")
            );
            let encrypted = if let Some((cipher, key)) = cipher.zip(key.as_deref()) {
                ensure!(
                    key.len() <= 1024
                        && key.bytes().all(|byte| byte.is_ascii_graphic())
                        && (key.is_empty() || !settings.endpoint.is_empty()),
                    Rejected("OpenAPI Key 须为不超过 1024 字节的单行字符，并填写 AstrBot 地址")
                );
                Some(if key.is_empty() {
                    Vec::new()
                } else {
                    cipher.seal(owner, &settings.endpoint, key)?
                })
            } else {
                None
            };
            let content = serde_json::to_string(&settings)?;
            let changed = self.0.execute(
                "INSERT INTO online_bot_settings(user_code,revision,settings,openapi_key)
                 SELECT ?1, 1, ?3, NULLIF(?4, X'') WHERE ?2 = 0 OR EXISTS
                     (SELECT 1 FROM online_bot_settings WHERE user_code=?1 AND revision=?2)
                 ON CONFLICT(user_code) DO UPDATE SET revision=online_bot_settings.revision+1,
                     settings=excluded.settings,
                     openapi_key=CASE WHEN ?4 IS NOT NULL THEN excluded.openapi_key
                         WHEN json_extract(online_bot_settings.settings,'$.endpoint')=?5
                         THEN online_bot_settings.openapi_key END
                 WHERE online_bot_settings.revision=?2",
                params![
                    owner,
                    request.revision,
                    content,
                    encrypted,
                    settings.endpoint
                ],
            )?;
            ensure!(
                changed == 1,
                Rejected("机器人设置已在其他设备更新，请重新读取账号设置")
            );
            let content = match key {
                Some(openapi_key) => serde_json::to_string(&OnlineBotSettingsWithKey {
                    settings,
                    openapi_key,
                })?,
                None => content,
            };
            return Ok((request.revision + 1, content));
        }
        let saved = self
            .0
            .query_row(
                "SELECT revision, settings, openapi_key FROM online_bot_settings WHERE user_code=?",
                [owner],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<Vec<u8>>>(2)?,
                    ))
                },
            )
            .optional()?;
        let (revision, content, encrypted) = match saved {
            Some(saved) => saved,
            None => (
                0,
                serde_json::to_string(&OnlineBotSettings::default())?,
                None,
            ),
        };
        let Some(cipher) = cipher else {
            return Ok((revision, content));
        };
        let settings: OnlineBotSettings = serde_json::from_str(&content)?;
        let openapi_key = match encrypted {
            Some(bytes) => cipher.open(owner, &settings.endpoint, bytes)?,
            None => String::new(),
        };
        Ok((
            revision,
            serde_json::to_string(&OnlineBotSettingsWithKey {
                settings,
                openapi_key,
            })?,
        ))
    }
}

fn private_target(_identity: &Identity, request: &Message) -> Result<String> {
    user_code(&request.target_user_code).map_err(|_| Rejected("请输入有效的用户代码").into())
}

fn delivery_receipt(message_id: String, state: &str) -> Message {
    Message {
        kind: "delivery_receipt".into(),
        message_id,
        delivery_state: state.into(),
        content: state.into(),
        ..Message::default()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use base64::{Engine, engine::general_purpose::STANDARD};
    use tokio::sync::mpsc;

    use super::*;

    #[test]
    fn saved_bot_persona_reaches_live_private_message() -> Result<()> {
        let store = Store::open(Path::new(":memory:"))?;
        for code in ["alice", "bobby", "bot001"] {
            store.0.execute(
                "INSERT INTO accounts (username,normalized_username,user_code,normalized_code,password_hash,created_at) VALUES (?1,?1,?1,?1,'fixture','')",
                [code],
            )?;
        }
        let mut online = Online::with_limits(
            store,
            None,
            None,
            OnlineLimits {
                min_disk_free_bytes: 0,
                ..OnlineLimits::default()
            },
        );
        online.set_bot_user_code(Some("bot001".into()));
        let connect = |online: &mut Online, code: &str| -> Result<_> {
            let id = Uuid::new_v4();
            let (sender, receiver) = mpsc::channel(8);
            online.register(
                id,
                Identity {
                    code: code.into(),
                    username: code.into(),
                    display_code: code.into(),
                },
                sender,
                false,
                false,
            )?;
            Ok((id, receiver))
        };
        let (alice, mut alice_rx) = connect(&mut online, "alice")?;
        let (bob, mut bob_rx) = connect(&mut online, "bobby")?;
        let (bot, mut bot_rx) = connect(&mut online, "bot001")?;
        let save = |revision, persona: &str| Message {
            kind: "bot_settings_save".into(),
            revision,
            content: serde_json::json!({"endpoint":"https://bot.example.com", "source_id":"",
                "provider_id":"", "persona_id":persona})
            .to_string(),
            ..Message::default()
        };
        let dm = |target: &str, id: &str| Message {
            kind: "private_chat".into(),
            target_user_code: target.into(),
            message_id: id.into(),
            content: "hello".into(),
            bot_persona_id: "ignored client field".into(),
            ..Message::default()
        };
        online.command(alice, save(0, "工作助手"));
        assert_eq!(alice_rx.try_recv()?.revision, 1);
        online.command(alice, dm("BOT001", "persona-dm"));
        let forwarded = serde_json::to_value(bot_rx.try_recv()?)?;
        assert_eq!(forwarded["content"], "hello");
        assert_eq!(forwarded["bot_persona_id"], "工作助手");
        assert!(alice_rx.try_recv()?.bot_persona_id.is_empty());

        online.command(alice, dm("bobby", "normal-dm"));
        assert!(bob_rx.try_recv()?.bot_persona_id.is_empty());
        online.command(bob, dm("bot001", "unsaved-dm"));
        assert!(bot_rx.try_recv()?.bot_persona_id.is_empty());

        online.command(alice, save(1, "新设定"));
        online.remove(bot);
        online.command(alice, dm("bot001", "queued-dm"));
        let (_, mut backlog) = connect(&mut online, "bot001")?;
        assert_eq!(backlog.try_recv()?.kind, "offline_message");
        assert!(backlog.try_recv()?.bot_persona_id.is_empty()); // Bobby has no selection.
        let queued = backlog.try_recv()?;
        assert_eq!(queued.message_id, "queued-dm");
        assert_eq!(queued.bot_persona_id, "新设定");

        online.command(alice, save(2, ""));
        assert_eq!(backlog.try_recv()?.kind, "dm_backlog_end");
        online.command(alice, dm("bot001", "cleared-dm"));
        assert!(backlog.try_recv()?.bot_persona_id.is_empty());
        Ok(())
    }

    #[test]
    fn bot_settings_follow_account_and_reject_stale_writes() -> Result<()> {
        let database = std::env::temp_dir().join(format!("lan-chat-bot-{}.db", Uuid::new_v4()));
        let store = Store::open(&database)?;
        store
            .0
            .execute_batch(
                "DROP TABLE online_bot_settings; DROP TABLE online_bot_personas; PRAGMA user_version=3;",
            )?;
        for code in ["alice", "bobby"] {
            store.0.execute(
                "INSERT INTO accounts (username,normalized_username,user_code,normalized_code,password_hash,created_at) VALUES (?1,?1,?1,?1,'fixture','')",
                [code],
            )?;
        }
        drop(store);

        let mut online = Online::new(Store::open(&database)?, None, Some(BotKey::new(&[42; 32])?));
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let other = Uuid::new_v4();
        let connect = |online: &mut Online, id, code: &str| -> Result<_> {
            let (sender, mut receiver) = mpsc::channel(8);
            online.register(
                id,
                Identity {
                    code: code.into(),
                    username: code.into(),
                    display_code: code.into(),
                },
                sender,
                false,
                false,
            )?;
            while receiver.try_recv().is_ok() {}
            Ok(receiver)
        };
        let mut first_reply = connect(&mut online, first, "alice")?;
        let mut second_reply = connect(&mut online, second, "alice")?;
        let mut other_reply = connect(&mut online, other, "bobby")?;
        let get = Message {
            kind: "bot_settings_get".into(),
            command_id: "get".into(),
            ..Message::default()
        };
        online.command(second, get.clone());
        assert_eq!(second_reply.try_recv()?.revision, 0);

        let data = serde_json::json!({"endpoint":"https://bot.example.com", "source_id":"自定义源",
            "provider_id":"my/model", "persona_id":"工作助手"});
        let save = Message {
            kind: "bot_settings_save".into(),
            command_id: "save".into(),
            content: data.to_string(),
            ..Message::default()
        };
        online.command(first, save.clone());
        assert_eq!(first_reply.try_recv()?.revision, 1);
        online.command(second, get.clone());
        let synced = second_reply.try_recv()?;
        assert_eq!(synced.command_id, "get");
        assert_eq!(synced.revision, 1);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&synced.content)?,
            data
        );

        online.command(second, save.clone());
        assert_eq!(second_reply.try_recv()?.kind, "error");
        online.command(other, get.clone());
        assert_eq!(other_reply.try_recv()?.revision, 0);
        online.command(
            other,
            Message {
                target_user_code: "alice".into(),
                ..get
            },
        );
        assert_eq!(other_reply.try_recv()?.kind, "error");
        let mut secret = data.clone();
        secret["api_key"] = serde_json::json!("test-secret");
        online.command(
            second,
            Message {
                revision: 1,
                content: secret.to_string(),
                ..save.clone()
            },
        );
        assert_eq!(second_reply.try_recv()?.kind, "error");
        online.command(
            second,
            Message {
                revision: 1,
                ..save.clone()
            },
        );
        assert_eq!(second_reply.try_recv()?.revision, 2);

        let key = "abk_account_test_fixture";
        let save_key = Message {
            kind: "bot_settings_save_with_key".into(),
            revision: 2,
            content: serde_json::json!({"settings": data, "openapi_key": key}).to_string(),
            ..save.clone()
        };
        online.command(first, save_key.clone());
        assert_eq!(first_reply.try_recv()?.revision, 3);
        let (settings_json, ciphertext): (String, Vec<u8>) = online.store.0.query_row(
            "SELECT settings,openapi_key FROM online_bot_settings WHERE user_code='alice'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert!(!settings_json.contains(key));
        assert!(
            !ciphertext
                .windows(key.len())
                .any(|part| part == key.as_bytes())
        );

        let get_key = Message {
            kind: "bot_settings_get_with_key".into(),
            ..Message::default()
        };
        online.command(second, get_key.clone());
        assert_eq!(
            serde_json::from_str::<OnlineBotSettingsWithKey>(&second_reply.try_recv()?.content)?
                .openapi_key,
            key
        );
        online.command(other, get_key.clone());
        assert!(
            serde_json::from_str::<OnlineBotSettingsWithKey>(&other_reply.try_recv()?.content)?
                .openapi_key
                .is_empty()
        );
        online.command(second, save_key);
        assert_eq!(second_reply.try_recv()?.kind, "error");

        online.command(
            second,
            Message {
                kind: "bot_settings_get".into(),
                ..Message::default()
            },
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&second_reply.try_recv()?.content)?,
            data
        );
        let mut changed_endpoint = data;
        changed_endpoint["endpoint"] = serde_json::json!("https://other.example.com");
        online.command(
            second,
            Message {
                revision: 3,
                content: changed_endpoint.to_string(),
                ..save
            },
        );
        assert_eq!(second_reply.try_recv()?.revision, 4);
        online.command(first, get_key);
        assert!(
            serde_json::from_str::<OnlineBotSettingsWithKey>(&first_reply.try_recv()?.content)?
                .openapi_key
                .is_empty()
        );
        drop(online);
        let reopened = Store::open(&database)?;
        assert_eq!(
            reopened.bot_settings("alice", &Message::default(), None)?.0,
            4
        );
        drop(reopened);
        fs::remove_file(database)?;
        Ok(())
    }

    #[test]
    fn migration_to_v7_adds_personas_and_keeps_bot_settings() -> Result<()> {
        let database =
            std::env::temp_dir().join(format!("lan-chat-persona-migrate-{}.db", Uuid::new_v4()));
        let store = Store::open(&database)?;
        store.0.execute(
            "INSERT INTO online_bot_settings(user_code,revision,settings) VALUES ('alice',3,'{\"endpoint\":\"\"}')",
            [],
        )?;
        store
            .0
            .execute_batch("DROP TABLE online_bot_personas; PRAGMA user_version=6;")?;
        drop(store);

        let store = Store::open(&database)?;
        assert_eq!(
            store
                .0
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
            7
        );
        assert_eq!(
            store.0.query_row(
                "SELECT revision,settings FROM online_bot_settings WHERE user_code='alice'",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )?,
            (3, "{\"endpoint\":\"\"}".to_string())
        );
        assert_eq!(
            store
                .0
                .query_row("SELECT COUNT(*) FROM online_bot_personas", [], |row| row
                    .get::<_, i64>(0))?,
            0
        );
        drop(store);
        fs::remove_file(database)?;
        Ok(())
    }

    #[test]
    fn online_recall_allows_only_the_author() -> Result<()> {
        let database = std::env::temp_dir().join(format!("lan-chat-recall-{}.db", Uuid::new_v4()));
        let store = Store::open(&database)?;
        for code in ["alice", "bobby"] {
            store.0.execute(
                "INSERT INTO accounts (username,normalized_username,user_code,normalized_code,password_hash,created_at) VALUES (?1,?1,?1,?1,'fixture','')",
                [code],
            )?;
        }
        store.0.execute(
            "INSERT INTO online_friendships VALUES ('alice','bobby','alice',1)",
            [],
        )?;
        drop(store);
        let mut online = Online::new(Store::open(&database)?, None, None);
        let connect =
            |online: &mut Online, code: &str| -> Result<(Uuid, mpsc::Receiver<Message>)> {
                let id = Uuid::new_v4();
                let (sender, receiver) = mpsc::channel(16);
                online.register(
                    id,
                    Identity {
                        code: code.into(),
                        username: code.into(),
                        display_code: code.into(),
                    },
                    sender,
                    true,
                    true,
                )?;
                Ok((id, receiver))
            };
        let (alice_id, mut alice) = connect(&mut online, "alice")?;
        let (bobby_id, mut bobby) = connect(&mut online, "bobby")?;
        while alice.try_recv().is_ok() {}
        while bobby.try_recv().is_ok() {}

        online.command(
            alice_id,
            Message {
                kind: "group_create".into(),
                room: "撤回测试群".into(),
                users: vec!["bobby".into()],
                command_id: "create".into(),
                ..Message::default()
            },
        );
        let group = loop {
            let mut reply = alice.try_recv()?;
            if reply.kind == "group_create" {
                break reply.groups.remove(0).id;
            }
        };
        while bobby.try_recv().is_ok() {}

        let message_id = Uuid::new_v4().to_string();
        online.command(
            alice_id,
            Message {
                kind: "group_send".into(),
                group_id: group,
                message_id: message_id.clone(),
                content: "这条会被撤回".into(),
                ..Message::default()
            },
        );
        let delivered = loop {
            let reply = bobby.try_recv()?;
            if reply.kind == "group_message" {
                break reply;
            }
        };
        assert_eq!(delivered.message_id, message_id);

        online.command(
            bobby_id,
            Message {
                kind: "message_recall".into(),
                message_id: message_id.clone(),
                command_id: "recall-other".into(),
                ..Message::default()
            },
        );
        let denied = loop {
            let reply = bobby.try_recv()?;
            if reply.command_id == "recall-other" {
                break reply;
            }
        };
        assert_eq!(denied.kind, "error");

        online.command(
            alice_id,
            Message {
                kind: "message_recall".into(),
                message_id: message_id.clone(),
                command_id: "recall-own".into(),
                ..Message::default()
            },
        );
        let recalled = loop {
            let reply = bobby.try_recv()?;
            if reply.kind == "message_recalled" {
                break reply;
            }
        };
        assert_eq!(recalled.message_id, message_id);
        let recalled: i64 = online.store.0.query_row(
            "SELECT recalled FROM chat_messages WHERE message_id=?",
            [message_id.as_str()],
            |row| row.get(0),
        )?;
        assert_eq!(recalled, 1);
        Ok(())
    }

    #[test]
    fn online_migration_group_visibility_and_legacy_transfer() -> Result<()> {
        let directory = std::env::temp_dir().join(format!("lan-chat-online-{}", Uuid::new_v4()));
        fs::create_dir(&directory)?;
        let database = directory.join("chat.db");
        let store = Store::open(&database)?;
        for code in ["alice", "bobby", "carol"] {
            store.0.execute(
                "INSERT INTO accounts (username,normalized_username,user_code,normalized_code,password_hash,created_at) VALUES (?1,?1,?1,?1,'fixture','')",
                [code],
            )?;
        }
        store.0.execute("INSERT INTO online_friendships VALUES ('alice','bobby','alice',1),('alice','carol','alice',1)", [])?;
        let legacy_id = Uuid::new_v4().to_string();
        let original = b"old sqlite attachment";
        let photo = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jR1sAAAAASUVORK5CYII=";
        let legacy_photo = STANDARD.decode(photo)?;
        let chat_id: i64 = store.0.query_row(
            "INSERT INTO chat_messages(message_id,kind,conversation_key,sender_username,sender_code,target_code,content,created_at,online_image)
             VALUES (?,'private','alice:bobby','alice','alice','bobby','旧版附件搜索','',?) RETURNING id",
            params![legacy_id, legacy_photo], |row| row.get(0),
        )?;
        store.0.execute(
            "INSERT INTO online_files(id,owner,recipient,name,size,received,expires,chat_id)
                 VALUES (?1,'alice','bobby','fixture.txt',?2,?2,0,?3)",
            params![legacy_id, original.len() as i64, chat_id],
        )?;
        store.0.execute(
            "INSERT INTO online_file_chunks VALUES (?,0,?)",
            params![legacy_id, original],
        )?;
        drop(store);
        migrate_storage(&database, true, false)?;
        assert!(!directory.join("chat.db.files").exists());
        migrate_storage(&database, false, false)?;
        migrate_storage(&database, false, false)?;
        migrate_storage(&database, false, true)?;

        let store = Store::open(&database)?;
        assert_eq!(
            store
                .0
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
            7
        );
        assert_eq!(
            store
                .0
                .query_row("SELECT COUNT(*) FROM online_file_chunks", [], |row| row
                    .get::<_, i64>(0))?,
            0
        );
        assert_eq!(
            store
                .history(
                    "private",
                    "alice:bobby",
                    &Message {
                        search_query: "附件搜索".into(),
                        ..Message::default()
                    },
                    0
                )?
                .0[0]
                .image_size,
            legacy_photo.len() as i64
        );
        let mut online = Online::new(store, None, None);
        let mut connect = |code: &str, modern| -> Result<_> {
            let id = Uuid::new_v4();
            let identity = Identity {
                username: code.into(),
                display_code: code.into(),
                code: code.into(),
            };
            let (sender, receiver) = mpsc::channel(128);
            online.register(id, identity.clone(), sender, modern, modern)?;
            Ok((id, identity, receiver))
        };
        let (a, alice, mut ar) = connect("alice", true)?;
        let (b, bobby, mut br) = connect("bobby", true)?;
        let (_, _, mut legacy) = connect("bobby", false)?;
        let (c, carol, mut cr) = connect("carol", true)?;
        let pop = |rx: &mut mpsc::Receiver<Message>, kind: &str| -> Result<Message> {
            while let Ok(message) = rx.try_recv() {
                if message.kind == kind {
                    return Ok(message);
                }
            }
            bail!("missing {kind}")
        };

        let get = Message {
            kind: "dm_file_get".into(),
            attachment_id: legacy_id.clone(),
            ..Message::default()
        };
        assert!(online.handle_command(c, &carol, &get).is_err());
        online.handle_command(b, &bobby, &get)?;
        assert_eq!(
            STANDARD.decode(pop(&mut br, "dm_file_get")?.file_data)?,
            original
        );
        online.handle_command(
            b,
            &bobby,
            &Message {
                kind: "dm_image_get".into(),
                user_code: "alice".into(),
                target_user_code: "alice".into(),
                message_id: legacy_id,
                ..Message::default()
            },
        )?;
        assert_eq!(
            STANDARD.decode(pop(&mut br, "dm_image_get")?.image_data)?,
            legacy_photo
        );

        online.handle_command(
            a,
            &alice,
            &Message {
                kind: "group_create".into(),
                room: "迁移测试群".into(),
                users: vec!["bobby".into()],
                ..Message::default()
            },
        )?;
        let group = pop(&mut ar, "group_create")?.groups.remove(0).id;
        let request = |kind: &str, target: &str, content: &str| Message {
            kind: kind.into(),
            group_id: group.clone(),
            target_user_code: target.into(),
            content: content.into(),
            ..Message::default()
        };
        online.handle_command(
            a,
            &alice,
            &Message {
                message_id: Uuid::new_v4().to_string(),
                ..request("group_send", "", "邀请前的消息")
            },
        )?;
        assert!(
            online
                .handle_command(b, &bobby, &request("group_invite", "carol", ""))
                .is_err()
        );
        online.handle_command(a, &alice, &request("group_invite", "carol", ""))?;
        online.handle_command(c, &carol, &request("group_history", "", ""))?;
        assert!(pop(&mut cr, "history_response")?.messages.is_empty());

        online.handle_command(
            a,
            &alice,
            &Message {
                file_name: "group.txt".into(),
                logical_size: original.len() as i64,
                ..request("dm_file_init", "", "")
            },
        )?;
        let file = pop(&mut ar, "dm_file_init")?.attachment_id;
        online.handle_command(
            a,
            &alice,
            &Message {
                attachment_id: file.clone(),
                file_data: STANDARD.encode(original),
                ..request("dm_file_chunk", "", "")
            },
        )?;
        online.handle_command(
            a,
            &alice,
            &Message {
                attachment_id: file.clone(),
                ..request("dm_file_commit", "", "")
            },
        )?;
        let _ = pop(&mut legacy, "group_message")?;
        let old_view = pop(&mut legacy, "group_message")?;
        assert_eq!(old_view.content, "[文件] group.txt");
        assert!(old_view.attachment_id.is_empty());
        let get = Message {
            attachment_id: file,
            ..request("dm_file_get", "", "")
        };
        online.handle_command(c, &carol, &get)?;
        assert_eq!(
            STANDARD.decode(pop(&mut cr, "dm_file_get")?.file_data)?,
            original
        );
        online.handle_command(
            a,
            &alice,
            &Message {
                message_id: Uuid::new_v4().to_string(),
                image_size: legacy_photo.len() as i64,
                image_data: photo.into(),
                ..request("dm_image_chunk", "", "")
            },
        )?;
        assert_eq!(pop(&mut legacy, "group_message")?.image_size, 0);
        online.handle_command(a, &alice, &request("group_kick", "carol", ""))?;
        assert!(online.handle_command(c, &carol, &get).is_err());
        online.handle_command(a, &alice, &request("group_invite", "carol", ""))?;
        assert!(online.handle_command(c, &carol, &get).is_err());
        online.handle_command(a, &alice, &request("group_transfer", "bobby", ""))?;
        assert!(
            online
                .handle_command(b, &bobby, &request("group_leave", "", ""))
                .is_err()
        );
        online.handle_command(a, &alice, &request("group_leave", "", ""))?;
        drop(online);
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn online_group_dissolve_removes_group_and_history() -> Result<()> {
        let database =
            std::env::temp_dir().join(format!("lan-chat-dissolve-{}.db", Uuid::new_v4()));
        let store = Store::open(&database)?;
        for code in ["alice", "bobby"] {
            store.0.execute(
                "INSERT INTO accounts (username,normalized_username,user_code,normalized_code,password_hash,created_at) VALUES (?1,?1,?1,?1,'fixture','')",
                [code],
            )?;
        }
        store.0.execute(
            "INSERT INTO online_friendships VALUES ('alice','bobby','alice',1)",
            [],
        )?;
        drop(store);
        let mut online = Online::new(Store::open(&database)?, None, None);
        let connect =
            |online: &mut Online, code: &str| -> Result<(Uuid, mpsc::Receiver<Message>)> {
                let id = Uuid::new_v4();
                let (sender, receiver) = mpsc::channel(16);
                online.register(
                    id,
                    Identity {
                        code: code.into(),
                        username: code.into(),
                        display_code: code.into(),
                    },
                    sender,
                    true,
                    true,
                )?;
                Ok((id, receiver))
            };
        let (alice_id, mut alice) = connect(&mut online, "alice")?;
        let (bobby_id, mut bobby) = connect(&mut online, "bobby")?;
        while alice.try_recv().is_ok() {}
        while bobby.try_recv().is_ok() {}
        online.command(
            alice_id,
            Message {
                kind: "group_create".into(),
                room: "解散测试群".into(),
                users: vec!["bobby".into()],
                command_id: "create".into(),
                ..Message::default()
            },
        );
        let group = loop {
            let mut reply = alice.try_recv()?;
            if reply.kind == "group_create" {
                break reply.groups.remove(0).id;
            }
        };
        while bobby.try_recv().is_ok() {}
        online.command(
            alice_id,
            Message {
                kind: "group_send".into(),
                group_id: group.clone(),
                message_id: Uuid::new_v4().to_string(),
                content: "解散后应当消失".into(),
                ..Message::default()
            },
        );
        while bobby.try_recv().is_ok() {}
        online.command(
            bobby_id,
            Message {
                kind: "group_dissolve".into(),
                group_id: group.clone(),
                command_id: "dissolve-member".into(),
                ..Message::default()
            },
        );
        let denied = loop {
            let reply = bobby.try_recv()?;
            if reply.command_id == "dissolve-member" {
                break reply;
            }
        };
        assert_eq!(denied.kind, "error");
        online.command(
            alice_id,
            Message {
                kind: "group_dissolve".into(),
                group_id: group.clone(),
                command_id: "dissolve-owner".into(),
                ..Message::default()
            },
        );
        let dissolved = loop {
            let reply = alice.try_recv()?;
            if reply.command_id == "dissolve-owner" {
                break reply;
            }
        };
        assert_eq!(dissolved.kind, "group_dissolve");
        let changed = loop {
            let reply = bobby.try_recv()?;
            if reply.kind == "groups_changed" {
                break reply;
            }
        };
        assert_eq!(changed.group_id, group);
        online.command(
            bobby_id,
            Message {
                kind: "group_list".into(),
                command_id: "list".into(),
                ..Message::default()
            },
        );
        let listing = loop {
            let reply = bobby.try_recv()?;
            if reply.kind == "group_list" {
                break reply;
            }
        };
        assert!(listing.groups.is_empty());
        let counts: (i64, i64, i64) = online.store.0.query_row(
            "SELECT (SELECT COUNT(*) FROM online_groups),
                    (SELECT COUNT(*) FROM online_group_members),
                    (SELECT COUNT(*) FROM chat_messages WHERE conversation_key=?)",
            [group.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        assert_eq!(counts, (0, 0, 0));
        drop(online);
        fs::remove_file(database)?;
        Ok(())
    }

    #[test]
    fn account_index_tracks_sessions_and_eviction_cleans_partial_files() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lan-chat-online-index-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let database = dir.join("online.db");
        let store = Store::open(&database)?;
        for (name, code) in [("Alice", "ALICE1"), ("Bobby", "BOBBY1")] {
            Store::authenticate(
                &database,
                Message {
                    kind: "account_register".into(),
                    username: name.into(),
                    user_code: code.into(),
                    account_password: "password123".into(),
                    ..Message::default()
                },
            )?;
        }
        store.0.execute(
            "INSERT INTO online_friendships(first_code,second_code,requested_by,accepted) VALUES ('alice1','bobby1','alice1',1)",
            [],
        )?;
        let mut online = Online::new(store, None, None);
        let connect = |online: &mut Online, code: &str, name: &str| -> Result<(Uuid, tokio::sync::mpsc::Receiver<Message>)> {
            let id = Uuid::new_v4();
            let (sender, receiver) = tokio::sync::mpsc::channel(4);
            online.register(
                id,
                Identity {
                    code: code.into(),
                    username: name.into(),
                    display_code: code.to_ascii_uppercase(),
                },
                sender,
                true,
                true,
            )?;
            Ok((id, receiver))
        };
        let (alice1, rx1) = connect(&mut online, "alice1", "Alice")?;
        let (alice2, mut rx2) = connect(&mut online, "alice1", "Alice")?;
        let (bobby1, mut rx_bob) = connect(&mut online, "bobby1", "Bobby")?;
        assert_eq!(online.account_sessions("alice1").len(), 2);
        assert_eq!(online.account_sessions("bobby1").len(), 1);

        let chunk = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            vec![0xAB; lan_chat_protocol::ONLINE_CHUNK_BYTES as usize],
        );
        let total = lan_chat_protocol::ONLINE_CHUNK_BYTES + 16;

        // 1. Evicting a dead session during deliver_account removes its in-flight .partial file.
        online.command(
            alice1,
            Message {
                kind: "dm_image_chunk".into(),
                message_id: Uuid::new_v4().to_string(),
                target_user_code: "BOBBY1".into(),
                image_size: total,
                chunk_index: Some(0),
                image_data: chunk.clone(),
                ..Message::default()
            },
        );
        let ref1 = online.peers[&alice1]
            .image
            .as_ref()
            .expect("alice1 in-flight image")
            .reference
            .clone();
        let partial1 = files::image_path(&files::root(&online.store.0)?, &ref1)?
            .with_extension("partial");
        assert!(partial1.exists(), "partial staging file must exist before eviction");
        drop(rx1);
        online.deliver_account(
            "alice1",
            &Message {
                kind: "friends_changed".into(),
                ..Message::default()
            },
        );
        assert!(
            !partial1.exists(),
            "evicted session's .partial image file must be cleaned up immediately"
        );
        assert_eq!(online.account_sessions("alice1"), &[alice2]);
        assert!(rx2.try_recv().is_ok());

        // 2. A failed image write on alice2 cleans up its in-flight .partial file too.
        let bad_msg = Uuid::new_v4().to_string();
        online.command(
            alice2,
            Message {
                kind: "dm_image_chunk".into(),
                message_id: bad_msg.clone(),
                target_user_code: "BOBBY1".into(),
                image_size: total,
                chunk_index: Some(0),
                image_data: chunk.clone(),
                ..Message::default()
            },
        );
        let ref2 = online.peers[&alice2]
            .image
            .as_ref()
            .expect("alice2 in-flight image")
            .reference
            .clone();
        let partial2 = files::image_path(&files::root(&online.store.0)?, &ref2)?
            .with_extension("partial");
        assert!(partial2.exists());
        online.command(
            alice2,
            Message {
                kind: "dm_image_chunk".into(),
                message_id: bad_msg,
                target_user_code: "BOBBY1".into(),
                image_size: total,
                chunk_index: Some(1),
                image_data: "not-valid-base64!!!".into(),
                ..Message::default()
            },
        );
        assert!(
            !partial2.exists(),
            "failed image upload must immediately remove its .partial staging file"
        );
        assert!(online.peers[&alice2].image.is_none());

        // 3. Leaving a group cleans up any in-flight group image .partial file.
        online.command(
            alice2,
            Message {
                kind: "group_create".into(),
                room: "清理群".into(),
                users: vec!["BOBBY1".into()],
                command_id: "gcreate".into(),
                ..Message::default()
            },
        );
        let group_id = loop {
            let mut reply = rx2.try_recv()?;
            if reply.kind == "group_create" {
                break reply.groups.remove(0).id;
            }
        };
        while rx_bob.try_recv().is_ok() {}
        online.command(
            bobby1,
            Message {
                kind: "dm_image_chunk".into(),
                message_id: Uuid::new_v4().to_string(),
                group_id: group_id.clone(),
                image_size: total,
                chunk_index: Some(0),
                image_data: chunk,
                ..Message::default()
            },
        );
        let ref3 = online.peers[&bobby1]
            .image
            .as_ref()
            .expect("bobby1 in-flight group image")
            .reference
            .clone();
        let partial3 = files::image_path(&files::root(&online.store.0)?, &ref3)?
            .with_extension("partial");
        assert!(partial3.exists());
        online.command(
            bobby1,
            Message {
                kind: "group_leave".into(),
                group_id,
                command_id: "gleave".into(),
                ..Message::default()
            },
        );
        assert!(
            !partial3.exists(),
            "leaving a group must immediately remove its in-flight .partial image file"
        );
        assert!(online.peers[&bobby1].image.is_none());

        drop(online);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn online_private_and_group_resend_deduplicates_without_rebroadcast() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lan-chat-online-dedup-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let database = dir.join("online.db");
        let store = Store::open(&database)?;
        for (name, code) in [("Alice", "ALICE1"), ("Bobby", "BOBBY1")] {
            Store::authenticate(
                &database,
                Message {
                    kind: "account_register".into(),
                    username: name.into(),
                    user_code: code.into(),
                    account_password: "password123".into(),
                    ..Message::default()
                },
            )?;
        }
        store.0.execute(
            "INSERT INTO online_friendships(first_code,second_code,requested_by,accepted) VALUES ('alice1','bobby1','alice1',1)",
            [],
        )?;
        let mut online = Online::new(store, None, None);
        let (alice_id, mut alice_rx) = {
            let id = Uuid::new_v4();
            let (tx, rx) = tokio::sync::mpsc::channel(16);
            online.register(
                id,
                Identity {
                    code: "alice1".into(),
                    username: "Alice".into(),
                    display_code: "ALICE1".into(),
                },
                tx,
                true,
                true,
            )?;
            (id, rx)
        };
        let (_bobby_id, mut bobby_rx) = {
            let id = Uuid::new_v4();
            let (tx, rx) = tokio::sync::mpsc::channel(16);
            online.register(
                id,
                Identity {
                    code: "bobby1".into(),
                    username: "Bobby".into(),
                    display_code: "BOBBY1".into(),
                },
                tx,
                true,
                true,
            )?;
            (id, rx)
        };

        let dm_id = Uuid::new_v4().to_string();
        let dm = Message {
            kind: "private_chat".into(),
            message_id: dm_id.clone(),
            target_user_code: "BOBBY1".into(),
            content: "私信去重".into(),
            ..Message::default()
        };
        online.command(alice_id, dm.clone());
        assert_eq!(bobby_rx.try_recv()?.message_id, dm_id);
        while alice_rx.try_recv().is_ok() {}
        online.command(alice_id, dm);
        assert!(
            bobby_rx.try_recv().is_err(),
            "duplicate DM must not rebroadcast"
        );
        let receipt = alice_rx.try_recv()?;
        assert_eq!(receipt.kind, "delivery_receipt");
        assert_eq!(receipt.message_id, dm_id);

        online.command(
            alice_id,
            Message {
                kind: "group_create".into(),
                room: "去重群".into(),
                users: vec!["BOBBY1".into()],
                command_id: "g1".into(),
                ..Message::default()
            },
        );
        let group_id = loop {
            let mut reply = alice_rx.try_recv()?;
            if reply.kind == "group_create" {
                break reply.groups.remove(0).id;
            }
        };
        while bobby_rx.try_recv().is_ok() {}

        let bot_msg_id = format!("bot-{}", Uuid::new_v4().simple());
        let group_msg = Message {
            kind: "group_send".into(),
            group_id: group_id.clone(),
            message_id: bot_msg_id.clone(),
            content: "群消息去重".into(),
            ..Message::default()
        };
        online.command(alice_id, group_msg.clone());
        assert_eq!(bobby_rx.try_recv()?.message_id, bot_msg_id);
        while alice_rx.try_recv().is_ok() {}
        online.command(alice_id, group_msg);
        assert!(
            bobby_rx.try_recv().is_err(),
            "duplicate group message must not rebroadcast"
        );
        assert_eq!(alice_rx.try_recv()?.message_id, bot_msg_id);

        let rows: i64 = online.store.0.query_row(
            "SELECT COUNT(*) FROM chat_messages WHERE message_id IN (?1, ?2)",
            params![dm_id, bot_msg_id],
            |row| row.get(0),
        )?;
        assert_eq!(rows, 2);

        online.command(
            alice_id,
            Message {
                kind: "private_chat".into(),
                message_id: "x".repeat(lan_chat_protocol::MAX_MESSAGE_ID_BYTES + 1),
                target_user_code: "BOBBY1".into(),
                content: "bad id".into(),
                ..Message::default()
            },
        );
        assert_eq!(alice_rx.try_recv()?.kind, "error");

        drop(online);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
