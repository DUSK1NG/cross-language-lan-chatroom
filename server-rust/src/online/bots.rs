use anyhow::{Result, bail, ensure};
use lan_chat_protocol::{
    ACCOUNT_BOT_MAX_COUNT, AccountBot, AccountBotCreateRequest, AccountBotRef,
    AccountBotUpdateRequest, AccountBotWithToken, BotConfirmCard, BotConfirmRespondRequest,
    BotPermissions, Message, OnlineProfile,
};
use ring::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{OptionalExtension, Row, params};
use subtle::ConstantTimeEq;
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use super::Online;
use crate::store::{Identity, Rejected, Store, now};

const BOT_TYPES: &[&str] = &["dsh", "astrbot", "open"];
const VISIBILITY_SCOPES: &[&str] = &["self_dm", "selected_groups"];
const TRIGGER_MODES: &[&str] = &["mention", "all"];

/// Outbound server-to-Bot real-time event hook (consumed by `/bot/v1/ws` in PR 2).
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct BotRuntimeEvent {
    pub bot_id: String,
    pub event_type: String,
    pub payload: serde_json::Value,
}

pub type BotEventSink = UnboundedSender<BotRuntimeEvent>;

fn valid_bot_text(text: &str, min_chars: usize, max_chars: usize) -> bool {
    (min_chars..=max_chars).contains(&text.chars().count()) && !text.chars().any(char::is_control)
}

fn sha256_hex(input: &[u8]) -> String {
    let hash = digest(&SHA256, input);
    let mut out = String::with_capacity(hash.as_ref().len() * 2);
    for byte in hash.as_ref() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn random_hex(bytes_len: usize) -> Result<String> {
    let mut bytes = vec![0u8; bytes_len];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("无法生成安全随机数"))?;
    let mut out = String::with_capacity(bytes_len * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
}

fn generate_bot_token() -> Result<(String, String)> {
    let raw = format!("lcb_{}", random_hex(24)?);
    let hash = sha256_hex(raw.as_bytes());
    Ok((raw, hash))
}

fn validate_bot_type(bot_type: &str) -> Result<&'static str> {
    let normalized = bot_type.trim().to_ascii_lowercase();
    for allowed in BOT_TYPES {
        if normalized == *allowed {
            return Ok(*allowed);
        }
    }
    bail!(Rejected("机器人类型须为 dsh、astrbot 或 open"))
}

fn validate_visibility(scope: &str) -> Result<&'static str> {
    let normalized = if scope.trim().is_empty() {
        "self_dm".to_owned()
    } else {
        scope.trim().to_ascii_lowercase()
    };
    for allowed in VISIBILITY_SCOPES {
        if normalized == *allowed {
            return Ok(*allowed);
        }
    }
    bail!(Rejected("可见范围须为 self_dm 或 selected_groups"))
}

fn validate_trigger_mode(mode: &str) -> Result<&'static str> {
    let normalized = if mode.trim().is_empty() {
        "mention".to_owned()
    } else {
        mode.trim().to_ascii_lowercase()
    };
    for allowed in TRIGGER_MODES {
        if normalized == *allowed {
            return Ok(*allowed);
        }
    }
    bail!(Rejected("群聊触发方式须为 mention 或 all"))
}

fn bot_from_row(row: &Row<'_>) -> rusqlite::Result<AccountBot> {
    let groups_raw: String = row.get(6)?;
    let allowed_group_ids: Vec<String> = serde_json::from_str(&groups_raw).unwrap_or_default();
    Ok(AccountBot {
        bot_id: row.get(0)?,
        owner_code: row.get(1)?,
        bot_type: row.get(2)?,
        display_name: row.get(3)?,
        avatar: row.get(4)?,
        visibility_scope: row.get(5)?,
        allowed_group_ids,
        trigger_mode: row.get(7)?,
        permissions: BotPermissions {
            basic_chat: row.get::<_, i64>(8)? != 0,
            rich_media: row.get::<_, i64>(9)? != 0,
            room_actions: row.get::<_, i64>(10)? != 0,
        },
        enabled: row.get::<_, i64>(11)? != 0,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

const BOT_COLUMNS: &str = "bot_id,owner_code,bot_type,display_name,avatar,visibility_scope,\
    allowed_group_ids_json,trigger_mode,perm_basic_chat,perm_rich_media,perm_room_actions,\
    enabled,created_at,updated_at";

impl Online {
    #[allow(dead_code)]
    pub fn set_bot_event_sink(&mut self, sink: Option<BotEventSink>) {
        self.bot_events = sink;
    }

    pub(crate) fn emit_bot_event(
        &self,
        bot_id: &str,
        event_type: &str,
        payload: serde_json::Value,
    ) {
        if let Some(sink) = &self.bot_events {
            let _ = sink.send(BotRuntimeEvent {
                bot_id: bot_id.to_owned(),
                event_type: event_type.to_owned(),
                payload,
            });
        }
    }

    pub(super) fn bot_command(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
    ) -> Result<()> {
        let owner = &identity.code;
        match request.kind.as_str() {
            "bot.list" => {
                let bots = self.store.list_account_bots(owner)?;
                self.deliver(
                    id,
                    Message {
                        kind: request.kind.clone(),
                        command_id: request.command_id.clone(),
                        content: serde_json::to_string(&bots)?,
                        ..Message::default()
                    },
                );
            }
            "bot.create" => {
                let payload: AccountBotCreateRequest = serde_json::from_str(&request.content)
                    .map_err(|_| Rejected("机器人创建参数格式无效"))?;
                let created = self.store.create_account_bot(owner, payload)?;
                self.deliver(
                    id,
                    Message {
                        kind: request.kind.clone(),
                        command_id: request.command_id.clone(),
                        bot_id: created.bot.bot_id.clone(),
                        bot_type: created.bot.bot_type.clone(),
                        is_bot: true,
                        content: serde_json::to_string(&created)?,
                        ..Message::default()
                    },
                );
                self.notify_contacts_changed(owner);
            }
            "bot.update" => {
                let payload: AccountBotUpdateRequest = serde_json::from_str(&request.content)
                    .map_err(|_| Rejected("机器人更新参数格式无效"))?;
                let updated = self.store.update_account_bot(owner, payload)?;
                self.deliver(
                    id,
                    Message {
                        kind: request.kind.clone(),
                        command_id: request.command_id.clone(),
                        bot_id: updated.bot_id.clone(),
                        bot_type: updated.bot_type.clone(),
                        is_bot: true,
                        content: serde_json::to_string(&updated)?,
                        ..Message::default()
                    },
                );
                self.notify_contacts_changed(owner);
            }
            "bot.rotate_token" => {
                let target: AccountBotRef = serde_json::from_str(&request.content)
                    .map_err(|_| Rejected("机器人编号格式无效"))?;
                let rotated = self.store.rotate_bot_token(owner, &target.bot_id)?;
                self.deliver(
                    id,
                    Message {
                        kind: request.kind.clone(),
                        command_id: request.command_id.clone(),
                        bot_id: rotated.bot.bot_id.clone(),
                        bot_type: rotated.bot.bot_type.clone(),
                        is_bot: true,
                        content: serde_json::to_string(&rotated)?,
                        ..Message::default()
                    },
                );
            }
            "bot.delete" => {
                let target: AccountBotRef = serde_json::from_str(&request.content)
                    .map_err(|_| Rejected("机器人编号格式无效"))?;
                self.store.delete_account_bot(owner, &target.bot_id)?;
                self.deliver(
                    id,
                    Message {
                        kind: request.kind.clone(),
                        command_id: request.command_id.clone(),
                        bot_id: target.bot_id,
                        ..Message::default()
                    },
                );
                self.notify_contacts_changed(owner);
            }
            "bot.confirm.respond" => {
                let req: BotConfirmRespondRequest = serde_json::from_str(&request.content)
                    .map_err(|_| Rejected("确认卡片回应格式无效"))?;
                let outcome = self
                    .store
                    .respond_confirm_card(owner, &req.card_id, &req.decision)?;
                self.deliver(
                    id,
                    Message {
                        kind: request.kind.clone(),
                        command_id: request.command_id.clone(),
                        bot_id: outcome.bot_id.clone(),
                        message_id: outcome.message_id.clone(),
                        confirm_card: Some(serde_json::to_value(&outcome.card)?),
                        ..Message::default()
                    },
                );
                // Broadcast card state update to conversation participants.
                let update_event = Message {
                    kind: "bot.confirm.updated".into(),
                    message_id: outcome.message_id.clone(),
                    bot_id: outcome.bot_id.clone(),
                    is_bot: true,
                    group_id: if outcome.conversation_kind == "online_group" {
                        outcome.conversation_key.clone()
                    } else {
                        String::new()
                    },
                    target_user_code: if outcome.conversation_kind == "private" {
                        outcome.bot_id.clone()
                    } else {
                        String::new()
                    },
                    confirm_card: Some(serde_json::to_value(&outcome.card)?),
                    ..Message::default()
                };
                if outcome.conversation_kind == "online_group" {
                    for member in self.store.group_member_codes(&outcome.conversation_key)? {
                        self.deliver_account(&member, &update_event);
                    }
                } else {
                    self.deliver_account(&outcome.owner_code, &update_event);
                }
                self.emit_bot_event(
                    &outcome.bot_id,
                    "confirm.responded",
                    serde_json::json!({
                        "card_id": outcome.card.card_id,
                        "message_id": outcome.message_id,
                        "decision": outcome.card.status,
                        "decided_by": owner,
                        "conversation_kind": outcome.conversation_kind,
                        "conversation_key": outcome.conversation_key,
                    }),
                );
            }
            "bot.stream.cancel" => {
                ensure!(!request.message_id.is_empty(), Rejected("缺少要停止的消息编号"));
                let cancelled = self.store.cancel_bot_stream(owner, &request.message_id)?;
                self.deliver(
                    id,
                    Message {
                        kind: request.kind.clone(),
                        command_id: request.command_id.clone(),
                        message_id: cancelled.message_id.clone(),
                        bot_id: cancelled.bot_id.clone(),
                        stream_state: "interrupted".into(),
                        ..Message::default()
                    },
                );
                let update = Message {
                    kind: "dm_edit".into(),
                    message_id: cancelled.message_id.clone(),
                    user_code: cancelled.bot_id.clone(),
                    bot_id: cancelled.bot_id.clone(),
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
                    for member in self.store.group_member_codes(&cancelled.conversation_key)? {
                        self.deliver_account(&member, &update);
                    }
                } else {
                    self.deliver_account(&cancelled.owner_code, &update);
                }
                self.emit_bot_event(
                    &cancelled.bot_id,
                    "stream.cancel",
                    serde_json::json!({
                        "message_id": cancelled.message_id,
                        "cancelled_by": owner,
                    }),
                );
            }
            _ => bail!(Rejected("在线版不支持此命令")),
        }
        Ok(())
    }

    fn notify_contacts_changed(&mut self, owner: &str) {
        if let Ok(users) = self.store.contacts(owner) {
            self.deliver_account(
                owner,
                &Message {
                    kind: "dm_contacts".into(),
                    user_details: users,
                    ..Message::default()
                },
            );
        }
    }
}

pub(crate) struct ConfirmRespondOutcome {
    pub bot_id: String,
    pub owner_code: String,
    pub conversation_kind: String,
    pub conversation_key: String,
    pub message_id: String,
    pub card: BotConfirmCard,
}

pub(crate) struct CancelledStream {
    pub bot_id: String,
    pub owner_code: String,
    pub conversation_kind: String,
    pub conversation_key: String,
    pub message_id: String,
    pub content: String,
    pub reasoning_content: String,
    pub revision: i64,
}

impl Store {
    pub fn list_account_bots(&self, owner: &str) -> Result<Vec<AccountBot>> {
        let mut stmt = self.0.prepare(&format!(
            "SELECT {BOT_COLUMNS} FROM account_bots WHERE owner_code=?1 ORDER BY created_at DESC"
        ))?;
        Ok(stmt
            .query_map([owner], bot_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_account_bot(&self, bot_id: &str) -> Result<Option<AccountBot>> {
        Ok(self
            .0
            .query_row(
                &format!("SELECT {BOT_COLUMNS} FROM account_bots WHERE bot_id=?1"),
                [bot_id],
                bot_from_row,
            )
            .optional()?)
    }

    pub fn bot_profile_for(&self, requester: &str, bot_id: &str) -> Result<Option<OnlineProfile>> {
        let Some(bot) = self.get_account_bot(bot_id)? else {
            return Ok(None);
        };
        if bot.owner_code != requester && bot.visibility_scope != "selected_groups" {
            return Ok(None);
        }
        Ok(Some(OnlineProfile {
            user_code: bot.bot_id.clone(),
            display_name: bot.display_name,
            bio: format!("{} 机器人", bot.bot_type.to_uppercase()),
            friendship: if bot.owner_code == requester {
                "friend".into()
            } else {
                "none".into()
            },
            is_bot: true,
            bot_id: bot.bot_id,
            bot_type: bot.bot_type,
            ..OnlineProfile::default()
        }))
    }

    /// Authenticate a raw Bearer `bot_token` using SHA-256 + constant-time hash comparison.
    #[allow(dead_code)]
    pub fn authenticate_bot_token(&self, raw_token: &str) -> Result<AccountBot> {
        let trimmed = raw_token.trim();
        ensure!(
            trimmed.starts_with("lcb_") && trimmed.len() >= 20,
            Rejected("无效的机器人令牌")
        );
        let candidate_hash = sha256_hex(trimmed.as_bytes());
        let found: Option<(String, AccountBot)> = self
            .0
            .query_row(
                &format!(
                    "SELECT token_hash,{BOT_COLUMNS} FROM account_bots WHERE token_hash=?1 AND enabled=1"
                ),
                [&candidate_hash],
                |row| {
                    let stored_hash: String = row.get(0)?;
                    let groups_raw: String = row.get(7)?;
                    let allowed_group_ids: Vec<String> =
                        serde_json::from_str(&groups_raw).unwrap_or_default();
                    let bot = AccountBot {
                        bot_id: row.get(1)?,
                        owner_code: row.get(2)?,
                        bot_type: row.get(3)?,
                        display_name: row.get(4)?,
                        avatar: row.get(5)?,
                        visibility_scope: row.get(6)?,
                        allowed_group_ids,
                        trigger_mode: row.get(8)?,
                        permissions: BotPermissions {
                            basic_chat: row.get::<_, i64>(9)? != 0,
                            rich_media: row.get::<_, i64>(10)? != 0,
                            room_actions: row.get::<_, i64>(11)? != 0,
                        },
                        enabled: row.get::<_, i64>(12)? != 0,
                        created_at: row.get(13)?,
                        updated_at: row.get(14)?,
                    };
                    Ok((stored_hash, bot))
                },
            )
            .optional()?;
        let Some((stored_hash, bot)) = found else {
            bail!(Rejected("机器人令牌无效或已停用"));
        };
        let eq: bool = stored_hash.as_bytes().ct_eq(candidate_hash.as_bytes()).into();
        ensure!(eq, Rejected("机器人令牌无效或已停用"));
        Ok(bot)
    }

    pub fn bots_for_group(&self, group_id: &str) -> Result<Vec<AccountBot>> {
        let mut stmt = self.0.prepare(&format!(
            "SELECT {BOT_COLUMNS} FROM account_bots WHERE enabled=1 AND visibility_scope='selected_groups'"
        ))?;
        let all = stmt
            .query_map([], bot_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(all
            .into_iter()
            .filter(|bot| bot.allowed_group_ids.iter().any(|g| g == group_id))
            .collect())
    }

    pub(crate) fn group_member_codes(&self, group_id: &str) -> Result<Vec<String>> {
        let mut stmt = self
            .0
            .prepare("SELECT user_code FROM online_group_members WHERE group_id=?")?;
        Ok(stmt
            .query_map([group_id], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn normalize_allowed_groups(
        &self,
        owner: &str,
        visibility: &str,
        groups: Vec<String>,
    ) -> Result<Vec<String>> {
        if visibility == "self_dm" {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for raw in groups {
            let gid = raw.trim().to_owned();
            if gid.is_empty() || out.contains(&gid) {
                continue;
            }
            let is_member: bool = self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM online_group_members WHERE group_id=?1 AND user_code=?2)",
                params![gid, owner],
                |row| row.get(0),
            )?;
            ensure!(is_member, Rejected("只能将机器人添加到你已加入的群聊"));
            out.push(gid);
        }
        ensure!(out.len() <= 50, Rejected("单个机器人最多绑定 50 个群聊"));
        Ok(out)
    }

    fn allocate_bot_id(&self) -> Result<String> {
        for _ in 0..8 {
            // `bot` + 10 lowercase hex chars = 13 ASCII alphanumerics (compatible with `user_code`).
            let candidate = format!("bot{}", random_hex(5)?);
            let taken: bool = self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM accounts WHERE normalized_code=?1)
                     OR EXISTS(SELECT 1 FROM account_bots WHERE bot_id=?1)",
                [&candidate],
                |row| row.get(0),
            )?;
            if !taken {
                return Ok(candidate);
            }
        }
        bail!("无法分配唯一机器人编号")
    }

    pub fn create_account_bot(
        &self,
        owner: &str,
        req: AccountBotCreateRequest,
    ) -> Result<AccountBotWithToken> {
        let bot_type = validate_bot_type(&req.bot_type)?;
        let display_name = req.display_name.trim().to_owned();
        ensure!(
            valid_bot_text(&display_name, 1, 32),
            Rejected("机器人昵称需要 1–32 字且不含控制字符")
        );
        let avatar = req.avatar.trim().to_owned();
        ensure!(
            avatar.len() <= 64 && !avatar.chars().any(char::is_control),
            Rejected("机器人头像标识最多 64 字节")
        );
        let visibility_scope = validate_visibility(&req.visibility_scope)?;
        let trigger_mode = validate_trigger_mode(&req.trigger_mode)?;
        let allowed_group_ids =
            self.normalize_allowed_groups(owner, visibility_scope, req.allowed_group_ids)?;
        let count: i64 = self.0.query_row(
            "SELECT COUNT(*) FROM account_bots WHERE owner_code=?1",
            [owner],
            |row| row.get(0),
        )?;
        ensure!(
            count < ACCOUNT_BOT_MAX_COUNT,
            Rejected("每个账号最多创建 20 个独立机器人")
        );

        let bot_id = self.allocate_bot_id()?;
        let (bot_token, token_hash) = generate_bot_token()?;
        let timestamp = now();
        let groups_json = serde_json::to_string(&allowed_group_ids)?;
        self.0.execute(
            "INSERT INTO account_bots
                (bot_id,owner_code,bot_type,display_name,avatar,token_hash,visibility_scope,
                 allowed_group_ids_json,trigger_mode,perm_basic_chat,perm_rich_media,
                 perm_room_actions,enabled,created_at,updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,1,?13,?13)",
            params![
                bot_id,
                owner,
                bot_type,
                display_name,
                avatar,
                token_hash,
                visibility_scope,
                groups_json,
                trigger_mode,
                i64::from(req.permissions.basic_chat),
                i64::from(req.permissions.rich_media),
                i64::from(req.permissions.room_actions),
                timestamp
            ],
        )?;
        let bot = AccountBot {
            bot_id,
            owner_code: owner.to_owned(),
            bot_type: bot_type.to_owned(),
            display_name,
            avatar,
            visibility_scope: visibility_scope.to_owned(),
            allowed_group_ids,
            trigger_mode: trigger_mode.to_owned(),
            permissions: req.permissions,
            enabled: true,
            created_at: timestamp.clone(),
            updated_at: timestamp,
        };
        Ok(AccountBotWithToken { bot, bot_token })
    }

    pub fn update_account_bot(
        &self,
        owner: &str,
        req: AccountBotUpdateRequest,
    ) -> Result<AccountBot> {
        let display_name = req.display_name.trim().to_owned();
        ensure!(
            valid_bot_text(&display_name, 1, 32),
            Rejected("机器人昵称需要 1–32 字且不含控制字符")
        );
        let avatar = req.avatar.trim().to_owned();
        ensure!(
            avatar.len() <= 64 && !avatar.chars().any(char::is_control),
            Rejected("机器人头像标识最多 64 字节")
        );
        let visibility_scope = validate_visibility(&req.visibility_scope)?;
        let trigger_mode = validate_trigger_mode(&req.trigger_mode)?;
        let allowed_group_ids =
            self.normalize_allowed_groups(owner, visibility_scope, req.allowed_group_ids)?;
        let groups_json = serde_json::to_string(&allowed_group_ids)?;
        let updated_at = now();
        let changed = self.0.execute(
            "UPDATE account_bots
             SET display_name=?3,avatar=?4,visibility_scope=?5,allowed_group_ids_json=?6,
                 trigger_mode=?7,perm_basic_chat=?8,perm_rich_media=?9,perm_room_actions=?10,
                 enabled=?11,updated_at=?12
             WHERE bot_id=?1 AND owner_code=?2",
            params![
                req.bot_id,
                owner,
                display_name,
                avatar,
                visibility_scope,
                groups_json,
                trigger_mode,
                i64::from(req.permissions.basic_chat),
                i64::from(req.permissions.rich_media),
                i64::from(req.permissions.room_actions),
                i64::from(req.enabled),
                updated_at
            ],
        )?;
        ensure!(changed == 1, Rejected("找不到该机器人或无权修改"));
        self.get_account_bot(&req.bot_id)?
            .ok_or_else(|| Rejected("找不到该机器人").into())
    }

    pub fn rotate_bot_token(&self, owner: &str, bot_id: &str) -> Result<AccountBotWithToken> {
        let (bot_token, token_hash) = generate_bot_token()?;
        let updated_at = now();
        let changed = self.0.execute(
            "UPDATE account_bots SET token_hash=?3,updated_at=?4 WHERE bot_id=?1 AND owner_code=?2",
            params![bot_id, owner, token_hash, updated_at],
        )?;
        ensure!(changed == 1, Rejected("找不到该机器人或无权轮换令牌"));
        let bot = self
            .get_account_bot(bot_id)?
            .ok_or(Rejected("找不到该机器人"))?;
        Ok(AccountBotWithToken { bot, bot_token })
    }

    pub fn delete_account_bot(&self, owner: &str, bot_id: &str) -> Result<()> {
        let changed = self.0.execute(
            "DELETE FROM account_bots WHERE bot_id=?1 AND owner_code=?2",
            params![bot_id, owner],
        )?;
        ensure!(changed == 1, Rejected("找不到该机器人或无权删除"));
        self.0
            .execute("DELETE FROM bot_idempotency WHERE bot_id=?1", [bot_id])?;
        self.0
            .execute("DELETE FROM bot_confirm_cards WHERE bot_id=?1", [bot_id])?;
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn insert_confirm_card(
        &self,
        bot_id: &str,
        owner_code: &str,
        conversation_kind: &str,
        conversation_key: &str,
        message_id: &str,
        card: &BotConfirmCard,
    ) -> Result<()> {
        self.0.execute(
            "INSERT INTO bot_confirm_cards
                (card_id,bot_id,owner_code,conversation_kind,conversation_key,message_id,
                 title,description,allow_label,deny_label,status,created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'pending',?11)",
            params![
                card.card_id,
                bot_id,
                owner_code,
                conversation_kind,
                conversation_key,
                message_id,
                card.title,
                card.description,
                if card.allow_label.is_empty() {
                    "允许一次"
                } else {
                    card.allow_label.as_str()
                },
                if card.deny_label.is_empty() {
                    "拒绝"
                } else {
                    card.deny_label.as_str()
                },
                now()
            ],
        )?;
        Ok(())
    }

    pub(crate) fn respond_confirm_card(
        &self,
        actor: &str,
        card_id: &str,
        decision: &str,
    ) -> Result<ConfirmRespondOutcome> {
        let status = match decision {
            "approve" | "approved" | "allow" => "approved",
            "reject" | "rejected" | "deny" => "rejected",
            _ => bail!(Rejected("确认结果须为 approve 或 reject")),
        };
        struct ConfirmCardRow {
            bot_id: String,
            owner_code: String,
            conversation_kind: String,
            conversation_key: String,
            message_id: String,
            title: String,
            description: String,
            allow_label: String,
            deny_label: String,
            status: String,
        }
        let found: Option<ConfirmCardRow> = self
            .0
            .query_row(
                "SELECT bot_id,owner_code,conversation_kind,conversation_key,message_id,
                        title,description,allow_label,deny_label,status
                 FROM bot_confirm_cards WHERE card_id=?1",
                [card_id],
                |row| {
                    Ok(ConfirmCardRow {
                        bot_id: row.get(0)?,
                        owner_code: row.get(1)?,
                        conversation_kind: row.get(2)?,
                        conversation_key: row.get(3)?,
                        message_id: row.get(4)?,
                        title: row.get(5)?,
                        description: row.get(6)?,
                        allow_label: row.get(7)?,
                        deny_label: row.get(8)?,
                        status: row.get(9)?,
                    })
                },
            )
            .optional()?;
        let Some(ConfirmCardRow {
            bot_id,
            owner_code,
            conversation_kind,
            conversation_key,
            message_id,
            title,
            description,
            allow_label,
            deny_label,
            status: current_status,
        }) = found
        else {
            bail!(Rejected("找不到该确认卡片"));
        };
        // Only the bot owner (or a group member for group cards) may respond.
        let allowed = if conversation_kind == "online_group" {
            self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM online_group_members WHERE group_id=?1 AND user_code=?2)",
                params![conversation_key, actor],
                |row| row.get::<_, bool>(0),
            )?
        } else {
            owner_code == actor
        };
        ensure!(allowed, Rejected("你无权操作此确认卡片"));
        ensure!(current_status == "pending", Rejected("该确认卡片已处理"));

        let decided_at = now();
        let changed = self.0.execute(
            "UPDATE bot_confirm_cards SET status=?2,decided_by=?3,decided_at=?4
             WHERE card_id=?1 AND status='pending'",
            params![card_id, status, actor, decided_at],
        )?;
        ensure!(changed == 1, Rejected("该确认卡片已被处理"));

        let card = BotConfirmCard {
            card_id: card_id.to_owned(),
            title,
            description,
            status: status.to_owned(),
            allow_label,
            deny_label,
        };
        let card_json = serde_json::to_string(&card)?;
        self.0.execute(
            "UPDATE chat_messages SET confirm_card_json=?1
             WHERE kind=?2 AND conversation_key=?3 AND message_id=?4",
            params![card_json, conversation_kind, conversation_key, message_id],
        )?;
        Ok(ConfirmRespondOutcome {
            bot_id,
            owner_code,
            conversation_kind,
            conversation_key,
            message_id,
            card,
        })
    }

    pub(crate) fn cancel_bot_stream(
        &self,
        actor: &str,
        message_id: &str,
    ) -> Result<CancelledStream> {
        let found: Option<(String, String, String, String, String, i64, String)> = self
            .0
            .query_row(
                "SELECT kind,conversation_key,bot_id,content,reasoning_content,revision,stream_state
                 FROM chat_messages WHERE message_id=?1 AND is_bot=1 AND bot_id<>'' ORDER BY id DESC LIMIT 1",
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
            .optional()?;
        let Some((
            conversation_kind,
            conversation_key,
            bot_id,
            mut content,
            reasoning_content,
            revision,
            stream_state,
        )) = found
        else {
            bail!(Rejected("找不到进行中的机器人回复"));
        };
        let bot = self
            .get_account_bot(&bot_id)?
            .ok_or(Rejected("找不到对应机器人"))?;
        let allowed = if conversation_kind == "online_group" {
            self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM online_group_members WHERE group_id=?1 AND user_code=?2)",
                params![conversation_key, actor],
                |row| row.get::<_, bool>(0),
            )?
        } else {
            bot.owner_code == actor
        };
        ensure!(allowed, Rejected("你无权停止该机器人回复"));
        ensure!(stream_state == "streaming", Rejected("该回复已结束"));
        if content.trim().is_empty() {
            content = "回复中断，点击重试".into();
        }
        let next_revision = revision + 1;
        self.0.execute(
            "UPDATE chat_messages SET content=?1,stream_state='interrupted',revision=?2
             WHERE kind=?3 AND conversation_key=?4 AND message_id=?5 AND stream_state='streaming'",
            params![
                content,
                next_revision,
                conversation_kind,
                conversation_key,
                message_id
            ],
        )?;
        Ok(CancelledStream {
            bot_id,
            owner_code: bot.owner_code,
            conversation_kind,
            conversation_key,
            message_id: message_id.to_owned(),
            content,
            reasoning_content,
            revision: next_revision,
        })
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc;

    use super::*;
    use crate::store::AuthPool;

    fn setup_online() -> (Online, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("lanchat-bots-{}.db", Uuid::new_v4()));
        let store = Store::open(&path).unwrap();
        let online = Online::new(store, None, None);
        (online, path)
    }

    fn register_user(path: &std::path::Path, username: &str, code: &str) -> Identity {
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

    #[test]
    fn account_bots_crud_token_rotation_and_owner_isolation() {
        let (mut online, path) = setup_online();
        let alice = register_user(&path, "Alice", "a001");
        let bob = register_user(&path, "Bob", "b002");

        let (tx_a, mut rx_a) = mpsc::channel(32);
        let (tx_b, mut rx_b) = mpsc::channel(32);
        let id_a = Uuid::new_v4();
        let id_b = Uuid::new_v4();
        online.register(id_a, alice.clone(), tx_a, true, true).unwrap();
        online.register(id_b, bob.clone(), tx_b, true, true).unwrap();

        // Alice creates two bots: DSH + AstrBot.
        online.command(
            id_a,
            Message {
                kind: "bot.create".into(),
                command_id: "c1".into(),
                content: serde_json::to_string(&AccountBotCreateRequest {
                    bot_type: "dsh".into(),
                    display_name: "大肥鱼工作助手".into(),
                    avatar: "🐟".into(),
                    visibility_scope: "self_dm".into(),
                    allowed_group_ids: vec![],
                    trigger_mode: "mention".into(),
                    permissions: BotPermissions {
                        basic_chat: true,
                        rich_media: true,
                        room_actions: false,
                    },
                })
                .unwrap(),
                ..Message::default()
            },
        );
        let created_msg = rx_a.try_recv().unwrap();
        assert_eq!(created_msg.kind, "bot.create");
        assert!(created_msg.is_bot);
        let created: AccountBotWithToken = serde_json::from_str(&created_msg.content).unwrap();
        assert!(created.bot.bot_id.starts_with("bot"));
        assert!(created.bot_token.starts_with("lcb_"));
        assert_eq!(created.bot.owner_code, "a001");
        assert!(created.bot.permissions.rich_media);
        assert!(!created.bot.permissions.room_actions);

        // Token authenticates; DB never stores raw token.
        let authed = online
            .store
            .authenticate_bot_token(&created.bot_token)
            .unwrap();
        assert_eq!(authed.bot_id, created.bot.bot_id);
        let stored_hash: String = online
            .store
            .0
            .query_row(
                "SELECT token_hash FROM account_bots WHERE bot_id=?",
                [&created.bot.bot_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_ne!(stored_hash, created.bot_token);
        assert_eq!(stored_hash.len(), 64);

        // Contacts for Alice include her bot with formal `is_bot: true`, while Bob does not see it.
        let alice_contacts = online.store.contacts("a001").unwrap();
        assert!(alice_contacts
            .iter()
            .any(|u| u.user_code == created.bot.bot_id && u.is_bot && u.bot_type == "dsh"));
        let bob_contacts = online.store.contacts("b002").unwrap();
        assert!(!bob_contacts
            .iter()
            .any(|u| u.user_code == created.bot.bot_id));

        // Bob cannot update, rotate token, delete, or DM Alice's self_dm bot.
        online.command(
            id_b,
            Message {
                kind: "bot.delete".into(),
                command_id: "b-del".into(),
                content: serde_json::to_string(&AccountBotRef {
                    bot_id: created.bot.bot_id.clone(),
                })
                .unwrap(),
                ..Message::default()
            },
        );
        let bob_err = rx_b.try_recv().unwrap();
        assert_eq!(bob_err.kind, "error");
        assert!(online.store.resolve_dm_target("b002", &created.bot.bot_id).is_err());

        // Alice can DM her own bot in plaintext, but E2EE crypto envelope to a bot is rejected.
        while rx_a.try_recv().is_ok() {}
        online.command(
            id_a,
            Message {
                kind: "private_chat".into(),
                message_id: "dm-bot-e2ee".into(),
                target_user_code: created.bot.bot_id.clone(),
                crypto: Some(serde_json::json!({"v":1,"alg":"mls-text-v1","ciphertext":"AA=="})),
                ..Message::default()
            },
        );
        let e2ee_err = rx_a.try_recv().unwrap();
        assert_eq!(e2ee_err.kind, "error");
        assert!(e2ee_err.content.contains("端到端加密"));

        online.command(
            id_a,
            Message {
                kind: "private_chat".into(),
                message_id: "dm-bot-plain".into(),
                target_user_code: created.bot.bot_id.clone(),
                content: "你好大肥鱼".into(),
                ..Message::default()
            },
        );
        let dm_ok = rx_a.try_recv().unwrap();
        assert_eq!(dm_ok.kind, "private_chat");
        assert_eq!(dm_ok.target_user_code, created.bot.bot_id);
        assert_eq!(dm_ok.content, "你好大肥鱼");

        // Rotating token immediately invalidates the old token.
        online.command(
            id_a,
            Message {
                kind: "bot.rotate_token".into(),
                command_id: "c-rot".into(),
                content: serde_json::to_string(&AccountBotRef {
                    bot_id: created.bot.bot_id.clone(),
                })
                .unwrap(),
                ..Message::default()
            },
        );
        let rot_msg = rx_a.try_recv().unwrap();
        let rotated: AccountBotWithToken = serde_json::from_str(&rot_msg.content).unwrap();
        assert_ne!(rotated.bot_token, created.bot_token);
        assert!(online
            .store
            .authenticate_bot_token(&created.bot_token)
            .is_err());
        assert!(online
            .store
            .authenticate_bot_token(&rotated.bot_token)
            .is_ok());

        // Cannot bind bot to a group the owner is not a member of.
        online.command(
            id_a,
            Message {
                kind: "bot.update".into(),
                command_id: "c-bad-grp".into(),
                content: serde_json::to_string(&AccountBotUpdateRequest {
                    bot_id: created.bot.bot_id.clone(),
                    display_name: "大肥鱼".into(),
                    avatar: "🐟".into(),
                    visibility_scope: "selected_groups".into(),
                    allowed_group_ids: vec!["nonexistent-group".into()],
                    trigger_mode: "mention".into(),
                    permissions: BotPermissions::default(),
                    enabled: true,
                })
                .unwrap(),
                ..Message::default()
            },
        );
        let bad_grp = rx_a.try_recv().unwrap();
        assert_eq!(bad_grp.kind, "error");

        // Deleting removes bot cleanly.
        online.command(
            id_a,
            Message {
                kind: "bot.delete".into(),
                command_id: "c-del".into(),
                content: serde_json::to_string(&AccountBotRef {
                    bot_id: created.bot.bot_id.clone(),
                })
                .unwrap(),
                ..Message::default()
            },
        );
        let del_msg = rx_a.try_recv().unwrap();
        assert_eq!(del_msg.kind, "bot.delete");
        assert!(online.store.list_account_bots("a001").unwrap().is_empty());

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }

    #[test]
    fn confirm_card_and_stream_cancel_enforce_owner_and_single_decision() {
        let (online, path) = setup_online();
        let alice = register_user(&path, "Alice", "a001");
        let bob = register_user(&path, "Bob", "b002");

        let created = online
            .store
            .create_account_bot(
                "a001",
                AccountBotCreateRequest {
                    bot_type: "open".into(),
                    display_name: "运维助手".into(),
                    ..AccountBotCreateRequest::default()
                },
            )
            .unwrap();
        let key = crate::store::conversation("a001", &created.bot.bot_id);
        let card = BotConfirmCard {
            card_id: "card-1".into(),
            title: "重启服务".into(),
            description: "将重启测试节点".into(),
            status: "pending".into(),
            allow_label: "允许一次".into(),
            deny_label: "拒绝".into(),
        };
        let bot_msg = Message {
            kind: "private_chat".into(),
            message_id: "stream-1".into(),
            username: created.bot.display_name.clone(),
            user_code: created.bot.bot_id.clone(),
            target_user_code: "a001".into(),
            content: "正在处理".into(),
            is_bot: true,
            bot_id: created.bot.bot_id.clone(),
            bot_type: "open".into(),
            reasoning_content: "先检查节点状态".into(),
            stream_state: "streaming".into(),
            confirm_card: Some(serde_json::to_value(&card).unwrap()),
            created_at: now(),
            delivery_state: "sent".into(),
            ..Message::default()
        };
        Store::persist_chat(
            &online.store.0,
            &bot_msg,
            "private",
            &key,
            &created.bot.bot_id,
            "a001",
            None,
        )
        .unwrap();
        online
            .store
            .insert_confirm_card(
                &created.bot.bot_id,
                "a001",
                "private",
                &key,
                "stream-1",
                &card,
            )
            .unwrap();

        // Bob cannot approve Alice's card or cancel Alice's bot stream.
        assert!(online
            .store
            .respond_confirm_card(&bob.code, "card-1", "approve")
            .is_err());
        assert!(online
            .store
            .cancel_bot_stream(&bob.code, "stream-1")
            .is_err());

        // Alice approves once; second attempt rejected.
        let res = online
            .store
            .respond_confirm_card(&alice.code, "card-1", "approve")
            .unwrap();
        assert_eq!(res.card.status, "approved");
        assert!(online
            .store
            .respond_confirm_card(&alice.code, "card-1", "reject")
            .is_err());

        // Alice cancels the active stream cleanly.
        let cancelled = online
            .store
            .cancel_bot_stream(&alice.code, "stream-1")
            .unwrap();
        assert_eq!(cancelled.bot_id, created.bot.bot_id);
        assert!(online
            .store
            .cancel_bot_stream(&alice.code, "stream-1")
            .is_err());

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }
}
