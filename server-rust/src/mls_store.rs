use std::fmt;

use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use lan_chat_protocol::{MAX_FRAME_BYTES, Message};
use ring::digest::{SHA256, digest};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::store::{Rejected, Store, now, user_code};

pub(crate) const MEMBER_REQUIRED: Rejected = Rejected("MLS group member authorization required");
pub(crate) const PENDING: Rejected = Rejected("MLS group has pending welcome");
pub(crate) const EPOCH_ROLLBACK: Rejected = Rejected("MLS group epoch rollback");
pub(crate) const PROPOSAL_MISSING: Rejected =
    Rejected("MLS group commit requires an accepted proposal");
pub(crate) const PROPOSAL_CONFLICT: Rejected = Rejected("MLS group proposal conflict");
pub(crate) const COMMIT_CONFLICT: Rejected = Rejected("MLS group commit conflict");
pub(crate) const WELCOME_CONFLICT: Rejected = Rejected("MLS group welcome conflict");
pub(crate) const STORAGE_FULL: Rejected = Rejected("MLS control frame storage limit reached");
pub(crate) const GROUP_LIMIT: Rejected = Rejected("MLS group limit reached");
pub(crate) const PROPOSAL_ACTION_MISSING: Rejected =
    Rejected("MLS group proposal requires an action");
pub(crate) const WELCOME_GROUP_MISSING: Rejected =
    Rejected("MLS group welcome requires an existing group");

pub(crate) const MAX_ID_BYTES: usize = 128;
const RETENTION_HOURS: i64 = 24;
pub(crate) const MAX_BYTES_PER_CREATOR: i64 = 4 * 1024 * 1024;
pub(crate) const MAX_BYTES_PER_ROOM: i64 = 16 * 1024 * 1024;
pub(crate) const MAX_GROUPS_PER_CREATOR: i64 = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StaleEpoch {
    pub(crate) current: u64,
}

impl fmt::Display for StaleEpoch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "MLS group epoch rollback / stale epoch (current={}); sync required",
            self.current
        )
    }
}

impl std::error::Error for StaleEpoch {}

pub(crate) enum CreateOutcome {
    Created { epoch: u64, members: Vec<String> },
    Exists { epoch: u64, members: Vec<String> },
}

pub(crate) struct SyncResult {
    pub(crate) exists: bool,
    pub(crate) current_epoch: u64,
    pub(crate) members: Vec<String>,
    pub(crate) pending_welcome: Option<Message>,
    pub(crate) epochs: Vec<(Message, Message)>,
}

pub(crate) enum RejoinOutcome {
    Reset,
    NotifyMembers(Vec<String>),
}

pub(crate) const DM_GROUP_PREFIX: &str = "lan-chat-dm/";

pub(crate) fn is_persistent_group(group_id: &str) -> bool {
    group_id.starts_with("lan-chat-room/")
        || group_id.starts_with("lan-chat-group/")
        || group_id.starts_with(DM_GROUP_PREFIX)
}

/// Validates and extracts the canonical participant pair from `lan-chat-dm/<first>:<second>`.
/// Allows `first == second` for multi-device self-chat (文件传输助手).
pub(crate) fn dm_group_participants(group_id: &str) -> Result<(String, String)> {
    let rest = group_id
        .strip_prefix(DM_GROUP_PREFIX)
        .ok_or(Rejected("无效的私聊 MLS 群组标识"))?;
    let (raw_a, raw_b) = rest
        .split_once(':')
        .filter(|(_, b)| !b.contains(':') && !b.contains('/'))
        .ok_or(Rejected("无效的私聊 MLS 群组标识"))?;
    let first = user_code(raw_a)?;
    let second = user_code(raw_b)?;
    ensure!(first <= second, Rejected("私聊 MLS 群组标识须按用户代码字典序排列"));
    Ok((first, second))
}

/// Parses an MLS leaf member ID: either a bare `<user_code>` or a device-scoped
/// `<user_code>#<device_id>` (for multi-device accounts joining the same MLS group).
pub(crate) fn mls_member_id(raw: &str) -> Result<(String, String)> {
    if let Some((code_part, dev_part)) = raw.split_once('#') {
        let account = user_code(code_part)?;
        let dev = dev_part.trim().to_ascii_lowercase();
        ensure!(
            !dev.is_empty()
                && dev.len() <= 32
                && dev
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
            Rejected("无效的 MLS 设备标识")
        );
        Ok((account.clone(), format!("{account}#{dev}")))
    } else {
        let account = user_code(raw)?;
        Ok((account.clone(), account))
    }
}

pub(crate) fn account_of_member(member_id: &str) -> &str {
    member_id
        .split_once('#')
        .map_or(member_id, |(account, _)| account)
}

/// Resolves the caller's MLS leaf member ID from `command.user_code`, ensuring it belongs
/// to `account`. Empty `requested` defaults to bare `account` for backward compatibility.
pub(crate) fn actor_member_id(account: &str, requested: &str) -> Result<String> {
    if requested.trim().is_empty() {
        return Ok(account.to_owned());
    }
    let (parsed_account, member) = mls_member_id(requested)?;
    ensure!(
        parsed_account == account,
        Rejected("MLS 成员身份与当前登录账号不匹配")
    );
    Ok(member)
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub(crate) fn hash(text: &str) -> String {
    hex_lower(digest(&SHA256, text.as_bytes()).as_ref())
}

pub(crate) fn opaque(value: &str, reason: &'static str) -> Result<()> {
    ensure!(
        !value.is_empty() && value.len() <= MAX_FRAME_BYTES && STANDARD.decode(value).is_ok(),
        Rejected(reason)
    );
    Ok(())
}

pub(crate) fn validate_package_identity(encoded: &str, author: &str) -> Result<()> {
    let bytes = STANDARD.decode(encoded)?;
    let message = mls_rs::MlsMessage::from_bytes(&[&[0, 1, 0, 5], bytes.as_slice()].concat())?;
    let verifier = mls_rs::external_client::ExternalClient::builder()
        .crypto_provider(mls_rs_crypto_rustcrypto::RustCryptoProvider::default())
        .identity_provider(mls_rs::identity::basic::BasicIdentityProvider)
        .build();
    let package = verifier.validate_key_package(message, None)?;
    ensure!(
        package
            .signing_identity()
            .credential
            .as_basic()
            .is_some_and(|credential| {
                credential
                    .identifier()
                    .eq_ignore_ascii_case(author.as_bytes())
            }),
        Rejected("MLS key package identity mismatch")
    );
    Ok(())
}

pub(crate) fn publish_key_package(store: &Store, member_id: &str, encoded: &str) -> Result<()> {
    opaque(encoded, "Invalid MLS key package")?;
    validate_package_identity(encoded, member_id)?;
    store.0.execute(
        "INSERT INTO mls_key_packages (user_code,key_package,updated_at) VALUES (?,?,?)
         ON CONFLICT(user_code) DO UPDATE SET key_package=excluded.key_package,updated_at=excluded.updated_at",
        params![member_id, encoded, now()],
    )?;
    Ok(())
}

pub(crate) fn fetch_key_package(store: &Store, target: &str) -> Result<String> {
    if let Some(exact) = store
        .0
        .query_row(
            "SELECT key_package FROM mls_key_packages WHERE user_code=?",
            [target],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(exact);
    }
    if !target.contains('#') {
        let prefix = format!("{target}#%");
        if let Some(latest_device) = store
            .0
            .query_row(
                "SELECT key_package FROM mls_key_packages WHERE user_code LIKE ? ORDER BY updated_at DESC LIMIT 1",
                [prefix],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            return Ok(latest_device);
        }
    }
    Err(Rejected("MLS key package not found").into())
}

pub(crate) fn fetch_account_key_packages(
    store: &Store,
    target_account: &str,
) -> Result<Vec<(String, String)>> {
    let prefix = format!("{target_account}#%");
    let mut stmt = store.0.prepare(
        "SELECT user_code, key_package FROM mls_key_packages
         WHERE user_code=?1 OR user_code LIKE ?2
         ORDER BY updated_at DESC LIMIT 8",
    )?;
    let rows = stmt
        .query_map(params![target_account, prefix], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub(crate) fn group(db: &Connection, id: &str) -> Result<Option<(String, i64)>> {
    Ok(db
        .query_row(
            "SELECT room,current_epoch FROM mls_groups WHERE group_id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

pub(crate) fn members(db: &Connection, id: &str) -> Result<Vec<String>> {
    let mut statement = db.prepare(
        "SELECT user_code FROM mls_group_members WHERE group_id=? AND active=1 ORDER BY user_code",
    )?;
    Ok(statement
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

fn open_group(db: &Connection, id: &str, scope: &str, conflict: Rejected) -> Result<i64> {
    if let Some((old_scope, current)) = group(db, id)? {
        ensure!(old_scope == scope || old_scope.is_empty(), conflict);
        if old_scope.is_empty() {
            db.execute(
                "UPDATE mls_groups SET room=? WHERE group_id=?",
                params![scope, id],
            )?;
        }
        return Ok(current);
    }
    db.execute(
        "INSERT INTO mls_groups (group_id,room,current_epoch) VALUES (?,?,-1)",
        params![id, scope],
    )?;
    Ok(-1)
}

fn pending(db: &Connection, id: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM mls_group_welcomes w
         JOIN mls_group_proposals p ON p.group_id=w.group_id AND p.epoch=w.epoch AND p.proposal_id=w.proposal_id
         WHERE w.group_id=? AND w.accepted=0 AND p.action='add')",
        [id],
        |row| row.get(0),
    )?)
}

fn stored_bytes(db: &Connection, scope: &str, key: &str) -> Result<i64> {
    Ok(db.query_row(
        &format!(
            "WITH frames(group_id,n) AS (
                SELECT group_id,length(proposal_data) FROM mls_group_proposals
                UNION ALL SELECT group_id,length(commit_data) FROM mls_group_epochs
                UNION ALL SELECT group_id,length(welcome) FROM mls_group_welcomes)
             SELECT COALESCE(SUM(n),0) FROM frames WHERE group_id IN ({scope})"
        ),
        [key],
        |row| row.get(0),
    )?)
}

fn reserve(db: &Connection, group_id: &str, scope: &str, bytes: usize) -> Result<()> {
    let bytes = bytes as i64;
    ensure!(
        stored_bytes(db, "SELECT group_id FROM mls_groups WHERE room=?", scope)? + bytes
            <= MAX_BYTES_PER_ROOM,
        STORAGE_FULL
    );
    let creator: Option<String> = db
        .query_row(
            "SELECT user_code FROM mls_group_members WHERE group_id=? AND joined_epoch=0",
            [group_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(creator) = creator {
        ensure!(
            stored_bytes(
                db,
                "SELECT group_id FROM mls_group_members WHERE user_code=? AND joined_epoch=0",
                &creator
            )? + bytes
                <= MAX_BYTES_PER_CREATOR,
            STORAGE_FULL
        );
    }
    Ok(())
}

/// Deletes temporary (non-persistent) groups whose last frame is older than 24h and that have
/// no pending welcome. Persistent room/group E2EE groups (`lan-chat-room/%`, `lan-chat-group/%`)
/// are exempt so long-lived group chats never lose their MLS tree.
fn purge_expired(db: &Connection, keep: &str) -> Result<()> {
    let cutoff = (chrono::Utc::now() - chrono::Duration::hours(RETENTION_HOURS))
        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true);
    let expired = "SELECT group_id FROM mls_groups g WHERE g.group_id<>?1
        AND g.group_id NOT LIKE 'lan-chat-room/%'
        AND g.group_id NOT LIKE 'lan-chat-group/%'
        AND g.group_id NOT LIKE 'lan-chat-dm/%'
        AND NOT EXISTS (SELECT 1 FROM mls_group_welcomes WHERE group_id=g.group_id AND (accepted=0 OR created_at>?2))
        AND NOT EXISTS (SELECT 1 FROM mls_group_proposals WHERE group_id=g.group_id AND created_at>?2)
        AND NOT EXISTS (SELECT 1 FROM mls_group_epochs WHERE group_id=g.group_id AND created_at>?2)";
    for table in [
        "mls_group_epochs",
        "mls_group_proposals",
        "mls_group_welcomes",
        "mls_group_members",
        "mls_groups",
    ] {
        db.execute(
            &format!("DELETE FROM {table} WHERE group_id IN ({expired})"),
            params![keep, cutoff],
        )?;
    }
    Ok(())
}

pub(crate) fn create_group(
    store: &mut Store,
    group_id: &str,
    scope: &str,
    author: &str,
) -> Result<CreateOutcome> {
    ensure!(
        !group_id.is_empty() && group_id.len() <= MAX_ID_BYTES,
        Rejected("Invalid MLS group ID")
    );
    let tx = store
        .0
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some((existing_scope, current)) = group(&tx, group_id)? {
        ensure!(
            existing_scope == scope || existing_scope.is_empty(),
            COMMIT_CONFLICT
        );
        let active = members(&tx, group_id)?;
        return Ok(CreateOutcome::Exists {
            epoch: current.max(0) as u64,
            members: active,
        });
    }
    purge_expired(&tx, group_id)?;
    let groups: i64 = tx.query_row(
        "SELECT COUNT(*) FROM mls_group_members WHERE user_code=? AND joined_epoch=0",
        [author],
        |row| row.get(0),
    )?;
    ensure!(groups < MAX_GROUPS_PER_CREATOR, GROUP_LIMIT);
    tx.execute(
        "INSERT INTO mls_groups (group_id,room,current_epoch) VALUES (?,?,0)",
        params![group_id, scope],
    )?;
    tx.execute(
        "INSERT INTO mls_group_members (group_id,user_code,active,joined_epoch) VALUES (?,?,1,0)",
        params![group_id, author],
    )?;
    tx.commit()?;
    Ok(CreateOutcome::Created {
        epoch: 0,
        members: vec![author.to_owned()],
    })
}

pub(crate) struct Control<'a> {
    pub(crate) command: &'a Message,
    pub(crate) scope: &'a str,
    pub(crate) epoch: i64,
}

impl Control<'_> {
    pub(crate) fn propose(
        &self,
        store: &mut Store,
        author: &str,
        action: &str,
        target: &str,
    ) -> Result<Option<Vec<String>>> {
        let cmd = self.command;
        ensure!(
            !cmd.proposal_id.is_empty(),
            Rejected("Invalid MLS proposal ID")
        );
        opaque(&cmd.proposal, "Invalid MLS group proposal")?;
        let digest = hash(&cmd.proposal);
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = open_group(&tx, &cmd.group_id, self.scope, PROPOSAL_CONFLICT)?;
        let mut active_members = members(&tx, &cmd.group_id)?;
        if action == "add" && active_members.is_empty() && current < 0 {
            purge_expired(&tx, &cmd.group_id)?;
            let groups: i64 = tx.query_row(
                "SELECT COUNT(*) FROM mls_group_members WHERE user_code=? AND joined_epoch=0",
                [author],
                |row| row.get(0),
            )?;
            ensure!(groups < MAX_GROUPS_PER_CREATOR, GROUP_LIMIT);
            tx.execute(
                "INSERT INTO mls_group_members (group_id,user_code,active,joined_epoch) VALUES (?,?,1,0)
                 ON CONFLICT(group_id,user_code) DO UPDATE SET active=1,removed_epoch=NULL",
                params![cmd.group_id, author],
            )?;
            active_members.push(author.into());
        }
        ensure!(
            active_members.iter().any(|member| member == author),
            MEMBER_REQUIRED
        );
        let existing: Option<(String, String, String)> = tx
            .query_row(
                "SELECT proposal_data,action,target_code FROM mls_group_proposals WHERE group_id=? AND epoch=? AND proposal_id=?",
                params![cmd.group_id, self.epoch, cmd.proposal_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((data, old_action, old_target)) = existing {
            ensure!(
                data == cmd.proposal && old_action == action && old_target == target,
                PROPOSAL_CONFLICT
            );
            return Ok(None);
        }
        let same_payload: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM mls_group_proposals WHERE group_id=? AND epoch=? AND proposal_digest=?)",
            params![cmd.group_id, self.epoch, digest],
            |row| row.get(0),
        )?;
        if same_payload {
            return Ok(None);
        }
        if current >= 0 && self.epoch <= current {
            if is_persistent_group(&cmd.group_id) {
                return Err(StaleEpoch {
                    current: current as u64,
                }
                .into());
            }
            ensure!(self.epoch >= current, EPOCH_ROLLBACK);
        }
        if current >= 0 && is_persistent_group(&cmd.group_id) && current.checked_add(1) != Some(self.epoch) {
            return Err(StaleEpoch {
                current: current as u64,
            }
            .into());
        }
        ensure!(self.epoch >= current, EPOCH_ROLLBACK);
        ensure!(!pending(&tx, &cmd.group_id)?, PENDING);
        let target_active = active_members.iter().any(|member| member == target);
        match action {
            "add" => ensure!(!target_active, PROPOSAL_CONFLICT),
            "remove" => ensure!(target_active, MEMBER_REQUIRED),
            "update" => ensure!(target == author && target_active, MEMBER_REQUIRED),
            _ => ensure!(false, Rejected("Invalid MLS group proposal")),
        }
        reserve(&tx, &cmd.group_id, self.scope, cmd.proposal.len())?;
        tx.execute(
            "INSERT INTO mls_group_proposals
             (group_id,epoch,proposal_id,proposal_data,proposal_digest,action,target_code,member_snapshot,created_at)
             VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                cmd.group_id,
                self.epoch,
                cmd.proposal_id,
                cmd.proposal,
                digest,
                action,
                target,
                serde_json::to_string(&active_members)?,
                now()
            ],
        )?;
        tx.commit()?;
        Ok(Some(active_members))
    }

    pub(crate) fn commit(&self, store: &mut Store, author: &str) -> Result<Option<Vec<String>>> {
        let cmd = self.command;
        opaque(&cmd.commit, "Invalid MLS group commit")?;
        let strict = !cmd.proposal_id.is_empty();
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (scope, current) = group(&tx, &cmd.group_id)?.ok_or(PROPOSAL_MISSING)?;
        ensure!(
            scope == self.scope || (!strict && scope.is_empty()),
            COMMIT_CONFLICT
        );

        let active = members(&tx, &cmd.group_id)?;
        ensure!(
            if strict {
                active.iter().any(|member| member == author)
            } else {
                active.is_empty()
            },
            MEMBER_REQUIRED
        );
        let existing: Option<(String, String)> = tx
            .query_row(
                "SELECT commit_data,proposal_id FROM mls_group_epochs WHERE group_id=? AND epoch=?",
                params![cmd.group_id, self.epoch],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((data, proposal_id)) = existing {
            if data == cmd.commit && proposal_id == cmd.proposal_id {
                return Ok(None);
            }
            if is_persistent_group(&cmd.group_id) {
                return Err(StaleEpoch {
                    current: current.max(0) as u64,
                }
                .into());
            }
            return Err(COMMIT_CONFLICT.into());
        }
        ensure!(!pending(&tx, &cmd.group_id)?, PENDING);
        if self.epoch < current || (strict && current >= 0 && current.checked_add(1) != Some(self.epoch))
        {
            if is_persistent_group(&cmd.group_id) {
                return Err(StaleEpoch {
                    current: current.max(0) as u64,
                }
                .into());
            }
            ensure!(self.epoch >= current, EPOCH_ROLLBACK);
            return Err(COMMIT_CONFLICT.into());
        }
        let (action, target, snapshot): (String, String, String) = tx
            .query_row(
                "SELECT action,target_code,member_snapshot FROM mls_group_proposals
                 WHERE group_id=?1 AND epoch=?2 AND (?3='' OR proposal_id=?3) ORDER BY proposal_id LIMIT 1",
                params![cmd.group_id, self.epoch, cmd.proposal_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or(PROPOSAL_MISSING)?;
        let snapshot_members: Vec<String> = serde_json::from_str(&snapshot)?;
        ensure!(
            !strict || snapshot_members.iter().all(|member| user_code(member).is_ok()),
            PROPOSAL_CONFLICT
        );
        reserve(&tx, &cmd.group_id, self.scope, cmd.commit.len())?;
        tx.execute(
            "INSERT INTO mls_group_epochs (group_id,epoch,proposal_id,commit_data,created_at) VALUES (?,?,?,?,?)",
            params![cmd.group_id, self.epoch, cmd.proposal_id, cmd.commit, now()],
        )?;
        tx.execute(
            "UPDATE mls_groups SET current_epoch=?,room=? WHERE group_id=?",
            params![self.epoch, self.scope, cmd.group_id],
        )?;
        if strict && action == "remove" {
            tx.execute(
                "UPDATE mls_group_members SET active=0,removed_epoch=? WHERE group_id=? AND user_code=? AND active=1",
                params![self.epoch, cmd.group_id, target],
            )?;
        }
        tx.commit()?;
        Ok(Some(snapshot_members))
    }

    pub(crate) fn welcome(
        &self,
        store: &mut Store,
        author: &str,
        target: &str,
        digest: &str,
    ) -> Result<bool> {
        let cmd = self.command;
        opaque(&cmd.welcome, "Invalid MLS group welcome")?;
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = open_group(&tx, &cmd.group_id, self.scope, WELCOME_CONFLICT)?;
        ensure!(current == self.epoch, WELCOME_CONFLICT);
        ensure!(
            members(&tx, &cmd.group_id)?
                .iter()
                .any(|member| member == author),
            MEMBER_REQUIRED
        );
        let committed = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM mls_group_epochs e
             JOIN mls_group_proposals p ON e.group_id=p.group_id AND e.epoch=p.epoch AND e.proposal_id=p.proposal_id
             WHERE e.group_id=? AND e.epoch=? AND e.proposal_id=? AND p.action='add' AND p.target_code=?)",
            params![cmd.group_id, self.epoch, cmd.proposal_id, target],
            |row| row.get::<_, bool>(0),
        )?;
        ensure!(
            committed,
            Rejected("MLS group welcome requires a matching add commit")
        );
        let proposal = cmd.proposal_id.as_str();
        let existing: Option<(String, String, String)> = tx
            .query_row(
                "SELECT welcome,proposal_id,welcome_digest FROM mls_group_welcomes WHERE group_id=? AND epoch=? AND target_code=?",
                params![cmd.group_id, self.epoch, target],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((body, id, sha)) = existing {
            ensure!(
                body == cmd.welcome && id == proposal && sha == digest,
                WELCOME_CONFLICT
            );
            return Ok(false);
        }
        reserve(&tx, &cmd.group_id, self.scope, cmd.welcome.len())?;
        tx.execute(
            "INSERT INTO mls_group_welcomes (group_id,epoch,target_code,welcome,proposal_id,welcome_digest,accepted,created_at)
             VALUES (?,?,?,?,?,?,?,?)",
            params![
                cmd.group_id,
                self.epoch,
                target,
                cmd.welcome,
                proposal,
                digest,
                false,
                now()
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn accept(&self, store: &mut Store, target: &str) -> Result<bool> {
        let cmd = self.command;
        ensure!(
            !cmd.proposal_id.is_empty() && cmd.welcome_digest.len() == 64,
            WELCOME_CONFLICT
        );
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let welcome = params![
            cmd.group_id,
            self.epoch,
            target,
            cmd.proposal_id,
            cmd.welcome_digest
        ];
        let accepted: bool = tx
            .query_row(
                "SELECT accepted FROM mls_group_welcomes WHERE group_id=? AND epoch=? AND target_code=? AND proposal_id=? AND welcome_digest=?",
                welcome,
                |row| row.get(0),
            )
            .optional()?
            .ok_or(WELCOME_CONFLICT)?;
        if accepted {
            return Ok(false);
        }
        ensure!(
            group(&tx, &cmd.group_id)? == Some((self.scope.into(), self.epoch)),
            WELCOME_CONFLICT
        );
        tx.execute(
            "UPDATE mls_group_welcomes SET accepted=1 WHERE group_id=? AND epoch=? AND target_code=?",
            params![cmd.group_id, self.epoch, target],
        )?;
        tx.execute(
            "INSERT INTO mls_group_members (group_id,user_code,active,joined_epoch,removed_epoch) VALUES (?,?,1,?,NULL)
             ON CONFLICT(group_id,user_code) DO UPDATE SET active=1,removed_epoch=NULL",
            params![cmd.group_id, target, self.epoch],
        )?;
        tx.commit()?;
        Ok(true)
    }
}

pub(crate) fn sync_group(
    store: &Store,
    group_id: &str,
    scope: &str,
    requester: &str,
    from_epoch: u64,
) -> Result<SyncResult> {
    let Some((stored_scope, current)) = group(&store.0, group_id)? else {
        return Ok(SyncResult {
            exists: false,
            current_epoch: 0,
            members: Vec::new(),
            pending_welcome: None,
            epochs: Vec::new(),
        });
    };
    ensure!(
        stored_scope == scope || stored_scope.is_empty(),
        COMMIT_CONFLICT
    );
    let active_members = members(&store.0, group_id)?;
    let pending_welcome = store
        .0
        .query_row(
            "SELECT epoch,proposal_id,welcome,welcome_digest
             FROM mls_group_welcomes
             WHERE group_id=? AND target_code=? AND accepted=0 AND epoch=?",
            params![group_id, requester, current],
            |row| {
                let epoch: i64 = row.get(0)?;
                Ok(Message {
                    kind: "mls.group.welcome".into(),
                    group_id: group_id.to_owned(),
                    room: scope.to_owned(),
                    epoch: epoch.max(0) as u64,
                    target_user_code: requester.to_owned(),
                    proposal_id: row.get(1)?,
                    welcome: row.get(2)?,
                    welcome_digest: row.get(3)?,
                    ..Message::default()
                })
            },
        )
        .optional()?;

    let mut epochs = Vec::new();
    let is_active = active_members.iter().any(|m| m == requester);
    if is_active {
        let from_i64 = i64::try_from(from_epoch).unwrap_or(i64::MAX);
        let mut stmt = store.0.prepare(
            "SELECT e.epoch, e.proposal_id, e.commit_data,
                    COALESCE(p.proposal_data, ''), COALESCE(p.action, ''), COALESCE(p.target_code, '')
             FROM mls_group_epochs e
             LEFT JOIN mls_group_proposals p
               ON p.group_id=e.group_id AND p.epoch=e.epoch AND p.proposal_id=e.proposal_id
             WHERE e.group_id=? AND e.epoch>?
             ORDER BY e.epoch ASC
             LIMIT 256",
        )?;
        let mut rows = stmt.query(params![group_id, from_i64])?;
        while let Some(row) = rows.next()? {
            let ep = row.get::<_, i64>(0)?.max(0) as u64;
            let proposal_id: String = row.get(1)?;
            let commit_data: String = row.get(2)?;
            let proposal_data: String = row.get(3)?;
            let action: String = row.get(4)?;
            let target_code: String = row.get(5)?;
            let proposal_msg = Message {
                kind: "mls.group.proposal".into(),
                group_id: group_id.to_owned(),
                room: scope.to_owned(),
                epoch: ep,
                proposal_id: proposal_id.clone(),
                proposal: proposal_data,
                target_user_code: target_code,
                content: action,
                ..Message::default()
            };
            let commit_msg = Message {
                kind: "mls.group.commit".into(),
                group_id: group_id.to_owned(),
                room: scope.to_owned(),
                epoch: ep,
                proposal_id,
                commit: commit_data,
                ..Message::default()
            };
            epochs.push((proposal_msg, commit_msg));
        }
    }

    Ok(SyncResult {
        exists: true,
        current_epoch: current.max(0) as u64,
        members: active_members,
        pending_welcome,
        epochs,
    })
}

pub(crate) fn rejoin_or_reset(
    store: &mut Store,
    group_id: &str,
    scope: &str,
    requester: &str,
    reset_requested: bool,
    allow_owner_reset: bool,
) -> Result<RejoinOutcome> {
    let tx = store
        .0
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some((stored_scope, _current)) = group(&tx, group_id)? else {
        return Ok(RejoinOutcome::Reset);
    };
    ensure!(
        stored_scope == scope || stored_scope.is_empty(),
        COMMIT_CONFLICT
    );
    let active = members(&tx, group_id)?;
    let sole_member = active.is_empty() || (active.len() == 1 && active[0] == requester);
    if reset_requested && (sole_member || allow_owner_reset) {
        for table in [
            "mls_group_epochs",
            "mls_group_proposals",
            "mls_group_welcomes",
            "mls_group_members",
            "mls_groups",
        ] {
            tx.execute(&format!("DELETE FROM {table} WHERE group_id=?"), [group_id])?;
        }
        tx.commit()?;
        return Ok(RejoinOutcome::Reset);
    }
    tx.commit()?;
    let others = active
        .into_iter()
        .filter(|member| member != requester)
        .collect();
    Ok(RejoinOutcome::NotifyMembers(others))
}

pub(crate) fn pending_welcomes(store: &Store, target_account: &str) -> Result<Vec<Message>> {
    let prefix = format!("{target_account}#%");
    let mut statement = store.0.prepare(
        "SELECT w.group_id,g.room,w.epoch,w.target_code,w.proposal_id,w.welcome,w.welcome_digest,g.current_epoch
         FROM mls_group_welcomes w LEFT JOIN mls_groups g ON g.group_id=w.group_id
         WHERE (w.target_code=?1 OR w.target_code LIKE ?2) AND w.accepted=0 ORDER BY w.group_id,w.epoch",
    )?;
    let mut rows = statement.query(params![target_account, prefix])?;
    let mut messages = Vec::new();
    while let Some(row) = rows.next()? {
        let group_id: String = row.get(0)?;
        let epoch: i64 = row.get(2)?;
        let current: Option<i64> = row.get(7)?;
        ensure!(
            current == Some(epoch),
            "MLS pending welcome is stale: group={group_id}"
        );
        messages.push(Message {
            kind: "mls.group.welcome".into(),
            group_id,
            epoch: epoch as u64,
            room: row.get(1)?,
            target_user_code: row.get(3)?,
            proposal_id: row.get(4)?,
            welcome: row.get(5)?,
            welcome_digest: row.get(6)?,
            ..Message::default()
        });
    }
    Ok(messages)
}
