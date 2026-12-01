use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use lan_chat_protocol::{MAX_FRAME_BYTES, Message};
use ring::digest::{SHA256, digest};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use uuid::Uuid;

use super::{Hub, Peer, attachments::hex, validate_room_name};
use crate::store::{Rejected, Store, now, user_code};

const MEMBER_REQUIRED: Rejected = Rejected("MLS group member authorization required");
const PENDING: Rejected = Rejected("MLS group has pending welcome");
const EPOCH_ROLLBACK: Rejected = Rejected("MLS group epoch rollback");
const PROPOSAL_MISSING: Rejected = Rejected("MLS group commit requires an accepted proposal");
const PROPOSAL_CONFLICT: Rejected = Rejected("MLS group proposal conflict");
const COMMIT_CONFLICT: Rejected = Rejected("MLS group commit conflict");
const WELCOME_CONFLICT: Rejected = Rejected("MLS group welcome conflict");
const ROOM_DENIED: Rejected = Rejected("MLS control frame must be sent from its own room");
const STORAGE_FULL: Rejected = Rejected("MLS control frame storage limit reached");
const GROUP_LIMIT: Rejected = Rejected("MLS group limit reached");
const PROPOSAL_ACTION_MISSING: Rejected = Rejected("MLS group proposal requires an action");
const WELCOME_GROUP_MISSING: Rejected = Rejected("MLS group welcome requires an existing group");

// The client opens one MLS group per attachment upload ("lan-chat-attachment/" + 64 hex
// characters, proposal ids "<uuid>-m<n>"), so these ids stay under 100 bytes.
const MAX_ID_BYTES: usize = 128;
// A group is dropped 24 hours after its last frame once no welcome is waiting to be accepted.
const RETENTION_HOURS: i64 = 24;
// Payload bytes. An upload for 5 recipients stores about 40 KiB (estimated, not measured), so
// 4 MiB per group creator covers roughly 100 such uploads per day, and 16 MiB per room takes at
// least four users to fill. Without a cap, 64 KiB frames at the rate limit write about 0.5 MB/s.
// The group count bounds the per-group id overhead that the byte count does not include.
// shortcut: fixed constants, not CLI flags; add flags when a deployment needs other values.
const MAX_BYTES_PER_CREATOR: i64 = 4 * 1024 * 1024;
const MAX_BYTES_PER_ROOM: i64 = 16 * 1024 * 1024;
const MAX_GROUPS_PER_CREATOR: i64 = 512;

fn validate_package_identity(encoded: &str, author: &str) -> Result<()> {
    let bytes = STANDARD.decode(encoded)?;
    let message = mls_rs::MlsMessage::from_bytes(&[&[0, 1, 0, 5], bytes.as_slice()].concat())?;
    let verifier = mls_rs::external_client::ExternalClient::builder()
        .crypto_provider(mls_rs_crypto_rustcrypto::RustCryptoProvider::default())
        .identity_provider(mls_rs::identity::basic::BasicIdentityProvider)
        .build();
    let package = verifier.validate_key_package(message, None)?;
    ensure!(package.signing_identity().credential.as_basic().is_some_and(|credential|
        credential.identifier().eq_ignore_ascii_case(author.as_bytes())),
        Rejected("MLS key package identity mismatch"));
    Ok(())
}

impl Hub {
    pub(super) fn mls(&mut self, id: Uuid, command: &Message) -> Result<()> {
        let peer = &self.clients[&id];
        let author = peer.identity.code.clone();
        let mut response = Message {
            kind: command.kind.clone(),
            command_id: command.command_id.clone(),
            ..Message::default()
        };
        match command.kind.as_str() {
            "mls.key_package.publish" => {
                opaque(&command.key_package, "Invalid MLS key package")?;
                validate_package_identity(&command.key_package, &author)?;
                self.store.0.execute(
                    "INSERT INTO mls_key_packages (user_code,key_package,updated_at) VALUES (?,?,?)
                     ON CONFLICT(user_code) DO UPDATE SET key_package=excluded.key_package,updated_at=excluded.updated_at",
                    params![author, command.key_package, now()],
                )?;
                response.user_code = peer.identity.display_code.clone();
                response.content = "stored".into();
                self.deliver(id, response);
                return Ok(());
            }
            "mls.key_package.fetch" => {
                let target = user_code(&command.target_user_code)?;
                let room = if command.room.is_empty() && target != author {
                    &peer.room
                } else {
                    &command.room
                };
                ensure!(
                    self.mls_access(peer, &target, room)?,
                    Rejected("MLS key package access denied")
                );
                response.key_package = self
                    .store
                    .0
                    .query_row(
                        "SELECT key_package FROM mls_key_packages WHERE user_code=?",
                        [&target],
                        |row| row.get(0),
                    )
                    .optional()?
                    .ok_or(Rejected("MLS key package not found"))?;
                response.room = room.clone();
                response.target_user_code = target;
                self.deliver(id, response);
                return Ok(());
            }
            _ => (),
        }

        let room = if command.room.is_empty() {
            peer.room.clone()
        } else {
            command.room.clone()
        };
        validate_room_name(&room)?;
        // Accepting a welcome only activates the sender's own pending welcome, and the user
        // may be in another room by then. Every frame that stores data needs the sender in
        // the room, which already implies the sender may join it.
        ensure!(
            command.kind == "mls.group.welcome.accept" || peer.room == room,
            ROOM_DENIED
        );
        ensure!(
            !command.group_id.is_empty() && command.group_id.len() <= MAX_ID_BYTES,
            Rejected("Invalid MLS group ID")
        );
        ensure!(
            command.proposal_id.len() <= MAX_ID_BYTES,
            Rejected("Invalid MLS proposal ID")
        );
        let epoch = i64::try_from(command.epoch).map_err(|_| Rejected("MLS epoch is too large"))?;
        let control = Control {
            command,
            room: &room,
            epoch,
        };
        response.room = room.clone();
        response.group_id = command.group_id.clone();
        response.epoch = command.epoch;
        response.proposal_id = command.proposal_id.clone();

        match command.kind.as_str() {
            "mls.group.proposal" => {
                let action = command.action.trim().to_ascii_lowercase();
                ensure!(!action.is_empty(), PROPOSAL_ACTION_MISSING);
                ensure!(
                    matches!(action.as_str(), "add" | "remove"),
                    Rejected("Invalid MLS group proposal")
                );
                let target = user_code(&command.target_user_code)?;
                ensure!(
                    action != "add" || self.mls_access(peer, &target, &room)?,
                    Rejected("MLS group proposal access denied")
                );
                if let Some(members) =
                    control.propose(&mut self.store, &author, &action, &target)?
                {
                    self.mls_broadcast(
                        id,
                        &room,
                        Some(members),
                        Message {
                            command_id: String::new(),
                            proposal: command.proposal.clone(),
                            target_user_code: target,
                            content: action,
                            ..response.clone()
                        },
                    );
                    response.content = "stored".into();
                } else {
                    response.content = "duplicate".into();
                }
            }
            "mls.group.commit" => {
                let strict = !command.proposal_id.is_empty();
                if let Some(members) = control.commit(&mut self.store, &author)? {
                    self.mls_broadcast(
                        id,
                        &room,
                        strict.then_some(members),
                        Message {
                            command_id: String::new(),
                            commit: command.commit.clone(),
                            ..response.clone()
                        },
                    );
                    response.content = "stored".into();
                } else {
                    response.content = "duplicate".into();
                }
            }
            "mls.group.welcome" => {
                let target = user_code(&command.target_user_code)?;
                ensure!(
                    group(&self.store.0, &command.group_id)?.is_some(),
                    WELCOME_GROUP_MISSING
                );
                ensure!(
                    self.mls_access(peer, &target, &room)?,
                    Rejected("MLS group welcome access denied")
                );
                let digest = hash(&command.welcome);
                ensure!(
                    !command.proposal_id.is_empty()
                        && command.welcome_digest.eq_ignore_ascii_case(&digest),
                    Rejected("MLS group welcome access denied")
                );
                let inserted = control.welcome(&mut self.store, &author, &target, &digest)?;
                response.target_user_code = target.clone();
                response.welcome_digest = command.welcome_digest.clone();
                if let Some(target) = self.codes.get(&target).copied() {
                    self.deliver(
                        target,
                        Message {
                            command_id: String::new(),
                            welcome: command.welcome.clone(),
                            welcome_digest: digest,
                            ..response.clone()
                        },
                    );
                }
                response.content = if inserted { "stored" } else { "duplicate" }.into();
            }
            "mls.group.welcome.accept" => {
                ensure!(
                    user_code(&command.target_user_code)? == author,
                    Rejected("MLS welcome accept identity denied")
                );
                let accepted = control.accept(&mut self.store, &author)?;
                response.welcome_digest = command.welcome_digest.clone();
                response.content = if accepted { "activated" } else { "duplicate" }.into();
            }
            _ => unreachable!("MLS dispatch"),
        }
        self.deliver(id, response);
        Ok(())
    }

    fn mls_access(&self, peer: &Peer, target: &str, room: &str) -> Result<bool> {
        if peer.identity.code == target {
            return Ok(true);
        }
        let Some(definition) = self.rooms.get(room) else {
            return Ok(false);
        };
        if peer.room != room {
            return Ok(false);
        }
        if definition.allowed.get(target) == Some(&true)
            || self
                .codes
                .get(target)
                .is_some_and(|id| self.clients[id].room == room)
        {
            return Ok(true);
        }
        if definition.private {
            return Ok(false);
        }
        Ok(self.store.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM accounts WHERE normalized_code=?)",
            [target],
            |row| row.get(0),
        )?)
    }

    fn mls_broadcast(
        &mut self,
        sender: Uuid,
        room: &str,
        members: Option<Vec<String>>,
        message: Message,
    ) {
        let peers = if let Some(members) = members {
            members
                .iter()
                .filter_map(|code| self.codes.get(code).copied())
                .collect()
        } else {
            self.room_clients(room)
        };
        for peer in peers {
            if peer != sender {
                self.deliver(peer, message.clone());
            }
        }
    }
}

struct Control<'a> {
    command: &'a Message,
    room: &'a str,
    epoch: i64,
}

impl Control<'_> {
    fn propose(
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
        let current = open_group(&tx, &cmd.group_id, self.room, PROPOSAL_CONFLICT)?;
        let mut members = members(&tx, &cmd.group_id)?;
        if action == "add" && members.is_empty() && current < 0 {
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
            members.push(author.into());
        }
        ensure!(
            members.iter().any(|member| member == author),
            MEMBER_REQUIRED
        );
        let existing: Option<(String, String, String)> = tx.query_row(
            "SELECT proposal_data,action,target_code FROM mls_group_proposals WHERE group_id=? AND epoch=? AND proposal_id=?",
            params![cmd.group_id, self.epoch, cmd.proposal_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?;
        if let Some((data, old_action, old_target)) = existing {
            ensure!(
                data == cmd.proposal && old_action == action && old_target == target,
                PROPOSAL_CONFLICT
            );
            return Ok(None);
        }
        let same_payload: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM mls_group_proposals WHERE group_id=? AND epoch=? AND proposal_digest=?)",
            params![cmd.group_id, self.epoch, digest], |row| row.get(0),
        )?;
        if same_payload {
            return Ok(None);
        }
        ensure!(self.epoch >= current, EPOCH_ROLLBACK);
        ensure!(!pending(&tx, &cmd.group_id)?, PENDING);
        let target_active = members.iter().any(|member| member == target);
        ensure!(action != "add" || !target_active, PROPOSAL_CONFLICT);
        ensure!(action != "remove" || target_active, MEMBER_REQUIRED);
        reserve(&tx, &cmd.group_id, self.room, cmd.proposal.len())?;
        tx.execute(
            "INSERT INTO mls_group_proposals
             (group_id,epoch,proposal_id,proposal_data,proposal_digest,action,target_code,member_snapshot,created_at)
             VALUES (?,?,?,?,?,?,?,?,?)",
            params![cmd.group_id, self.epoch, cmd.proposal_id, cmd.proposal, digest,
                action, target, serde_json::to_string(&members)?, now()],
        )?;
        tx.commit()?;
        Ok(Some(members))
    }

    fn commit(&self, store: &mut Store, author: &str) -> Result<Option<Vec<String>>> {
        let cmd = self.command;
        opaque(&cmd.commit, "Invalid MLS group commit")?;
        let strict = !cmd.proposal_id.is_empty();
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (room, current) = group(&tx, &cmd.group_id)?.ok_or(PROPOSAL_MISSING)?;
        ensure!(
            room == self.room || (!strict && room.is_empty()),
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
            ensure!(
                data == cmd.commit && proposal_id == cmd.proposal_id,
                COMMIT_CONFLICT
            );
            return Ok(None);
        }
        ensure!(!pending(&tx, &cmd.group_id)?, PENDING);
        ensure!(self.epoch >= current, EPOCH_ROLLBACK);
        ensure!(
            !strict || current < 0 || current.checked_add(1) == Some(self.epoch),
            COMMIT_CONFLICT
        );
        let (action, target, snapshot): (String, String, String) = tx.query_row(
            "SELECT action,target_code,member_snapshot FROM mls_group_proposals
             WHERE group_id=?1 AND epoch=?2 AND (?3='' OR proposal_id=?3) ORDER BY proposal_id LIMIT 1",
            params![cmd.group_id, self.epoch, cmd.proposal_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?.ok_or(PROPOSAL_MISSING)?;
        let members: Vec<String> = serde_json::from_str(&snapshot)?;
        ensure!(
            !strict || members.iter().all(|member| user_code(member).is_ok()),
            PROPOSAL_CONFLICT
        );
        reserve(&tx, &cmd.group_id, self.room, cmd.commit.len())?;
        tx.execute(
            "INSERT INTO mls_group_epochs (group_id,epoch,proposal_id,commit_data,created_at) VALUES (?,?,?,?,?)",
            params![cmd.group_id, self.epoch, cmd.proposal_id, cmd.commit, now()],
        )?;
        tx.execute(
            "UPDATE mls_groups SET current_epoch=?,room=? WHERE group_id=?",
            params![self.epoch, self.room, cmd.group_id],
        )?;
        if strict && action == "remove" {
            tx.execute(
                "UPDATE mls_group_members SET active=0,removed_epoch=? WHERE group_id=? AND user_code=? AND active=1",
                params![self.epoch, cmd.group_id, target],
            )?;
        }
        tx.commit()?;
        Ok(Some(members))
    }

    fn welcome(&self, store: &mut Store, author: &str, target: &str, digest: &str) -> Result<bool> {
        let cmd = self.command;
        opaque(&cmd.welcome, "Invalid MLS group welcome")?;
        let tx = store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = open_group(&tx, &cmd.group_id, self.room, WELCOME_CONFLICT)?;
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
        let existing: Option<(String, String, String)> = tx.query_row(
            "SELECT welcome,proposal_id,welcome_digest FROM mls_group_welcomes WHERE group_id=? AND epoch=? AND target_code=?",
            params![cmd.group_id, self.epoch, target],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?;
        if let Some((body, id, sha)) = existing {
            ensure!(
                body == cmd.welcome && id == proposal && sha == digest,
                WELCOME_CONFLICT
            );
            return Ok(false);
        }
        reserve(&tx, &cmd.group_id, self.room, cmd.welcome.len())?;
        tx.execute(
            "INSERT INTO mls_group_welcomes (group_id,epoch,target_code,welcome,proposal_id,welcome_digest,accepted,created_at)
             VALUES (?,?,?,?,?,?,?,?)",
            params![cmd.group_id, self.epoch, target, cmd.welcome, proposal, digest, false, now()],
        )?;
        tx.commit()?;
        Ok(true)
    }

    fn accept(&self, store: &mut Store, target: &str) -> Result<bool> {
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
        let accepted: bool = tx.query_row(
            "SELECT accepted FROM mls_group_welcomes WHERE group_id=? AND epoch=? AND target_code=? AND proposal_id=? AND welcome_digest=?",
            welcome, |row| row.get(0),
        ).optional()?.ok_or(WELCOME_CONFLICT)?;
        if accepted {
            return Ok(false);
        }
        ensure!(
            group(&tx, &cmd.group_id)? == Some((self.room.into(), self.epoch)),
            WELCOME_CONFLICT
        );
        tx.execute("UPDATE mls_group_welcomes SET accepted=1 WHERE group_id=? AND epoch=? AND target_code=?",
            params![cmd.group_id, self.epoch, target])?;
        tx.execute(
            "INSERT INTO mls_group_members (group_id,user_code,active,joined_epoch,removed_epoch) VALUES (?,?,1,?,NULL)
             ON CONFLICT(group_id,user_code) DO UPDATE SET active=1,removed_epoch=NULL",
            params![cmd.group_id, target, self.epoch],
        )?;
        tx.commit()?;
        Ok(true)
    }
}

impl Store {
    pub(super) fn pending_lan_welcomes(&self, target: &str) -> Result<Vec<Message>> {
        let mut statement = self.0.prepare(
            "SELECT w.group_id,g.room,w.epoch,w.target_code,w.proposal_id,w.welcome,w.welcome_digest,g.current_epoch
             FROM mls_group_welcomes w LEFT JOIN mls_groups g ON g.group_id=w.group_id
             WHERE w.target_code=? AND w.accepted=0 ORDER BY w.group_id,w.epoch",
        )?;
        let mut rows = statement.query([target])?;
        let mut messages = Vec::new();
        while let Some(row) = rows.next()? {
            let group_id: String = row.get(0)?;
            let epoch: i64 = row.get(2)?;
            let current: Option<i64> = row.get(7)?;
            ensure!(
                current == Some(epoch),
                "MLS pending welcome is stale: group={group_id}"
            );
            let epoch = epoch as u64;
            messages.push(Message {
                kind: "mls.group.welcome".into(),
                group_id,
                epoch,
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
}

fn group(db: &Connection, id: &str) -> Result<Option<(String, i64)>> {
    Ok(db
        .query_row(
            "SELECT room,current_epoch FROM mls_groups WHERE group_id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

fn open_group(db: &Connection, id: &str, room: &str, conflict: Rejected) -> Result<i64> {
    if let Some((old_room, current)) = group(db, id)? {
        ensure!(old_room == room || old_room.is_empty(), conflict);
        if old_room.is_empty() {
            db.execute(
                "UPDATE mls_groups SET room=? WHERE group_id=?",
                params![room, id],
            )?;
        }
        return Ok(current);
    }
    db.execute(
        "INSERT INTO mls_groups (group_id,room,current_epoch) VALUES (?,?,-1)",
        params![id, room],
    )?;
    Ok(-1)
}

fn members(db: &Connection, id: &str) -> Result<Vec<String>> {
    let mut statement = db.prepare(
        "SELECT user_code FROM mls_group_members WHERE group_id=? AND active=1 ORDER BY user_code",
    )?;
    Ok(statement
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

fn pending(db: &Connection, id: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM mls_group_welcomes w
         JOIN mls_group_proposals p ON p.group_id=w.group_id AND p.epoch=w.epoch AND p.proposal_id=w.proposal_id
         WHERE w.group_id=? AND w.accepted=0 AND p.action='add')",
        [id], |row| row.get(0),
    )?)
}

fn hash(text: &str) -> String {
    hex(digest(&SHA256, text.as_bytes()).as_ref())
}

/// Payload bytes of every stored proposal, commit and welcome, for the groups `scope` selects.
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

/// Fails when storing `bytes` more would exceed the room cap or the cap of the group's creator.
/// The creator is the member that opened the group (joined_epoch 0): frames from other members
/// count against the creator, so one member cannot use up the room through someone else's group.
fn reserve(db: &Connection, group_id: &str, room: &str, bytes: usize) -> Result<()> {
    let bytes = bytes as i64;
    ensure!(
        stored_bytes(db, "SELECT group_id FROM mls_groups WHERE room=?", room)? + bytes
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

/// Deletes groups whose last frame is older than the retention time and that have no welcome
/// waiting to be accepted. `keep` is the group being created in the same transaction.
fn purge_expired(db: &Connection, keep: &str) -> Result<()> {
    let cutoff = (chrono::Utc::now() - chrono::Duration::hours(RETENTION_HOURS))
        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true);
    let expired = "SELECT group_id FROM mls_groups g WHERE g.group_id<>?1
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

fn opaque(value: &str, reason: &'static str) -> Result<()> {
    ensure!(
        !value.is_empty() && value.len() <= MAX_FRAME_BYTES && STANDARD.decode(value).is_ok(),
        Rejected(reason)
    );
    Ok(())
}

#[cfg(test)]
mod scope_tests {
    use super::super::rooms::{test_hub, test_peer};
    use super::super::{Hub, Room};
    use super::*;
    use std::collections::{HashMap, HashSet};

    const GROUP: &str = "lan-chat-attachment/group";

    struct Fixture {
        hub: Hub,
        root: std::path::PathBuf,
        alice: Uuid,
        bob: Uuid,
        _inbox: Vec<tokio::sync::mpsc::Receiver<Message>>,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// Alice and Bob are in the public room "alpha". "secret" is a private room of Carol.
    fn fixture() -> Fixture {
        let root = std::env::temp_dir().join(format!("lan-mls-scope-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut hub = test_hub(&root).unwrap();
        for (name, private, owner) in [("alpha", false, "alice"), ("secret", true, "carol")] {
            hub.rooms.insert(
                name.into(),
                Room {
                    owner: owner.into(),
                    private,
                    allowed: HashMap::from([(owner.into(), true), ("bob".into(), !private)]),
                    admins: HashSet::new(),
                    password_hash: None,
                    generation: Uuid::new_v4(),
                },
            );
        }
        let mut inbox = Vec::new();
        let mut ids = Vec::new();
        for code in ["alice", "bob"] {
            let (send, receive) = tokio::sync::mpsc::channel(4096);
            let (close, _closed) = tokio::sync::oneshot::channel();
            let id = Uuid::new_v4();
            hub.clients.insert(
                id,
                test_peer(
                    code,
                    &code.to_uppercase(),
                    code,
                    "alpha",
                    send,
                    close,
                    false,
                ),
            );
            hub.codes.insert(code.into(), id);
            inbox.push(receive);
            ids.push(id);
        }
        Fixture {
            hub,
            root,
            alice: ids[0],
            bob: ids[1],
            _inbox: inbox,
        }
    }

    fn frame(kind: &str, room: &str, group: &str) -> Message {
        Message {
            kind: kind.into(),
            room: room.into(),
            group_id: group.into(),
            epoch: 1,
            proposal_id: "p1".into(),
            ..Message::default()
        }
    }

    fn add_bob(room: &str, group: &str, proposal: &str) -> Message {
        Message {
            action: "add".into(),
            target_user_code: "bob".into(),
            proposal: proposal.into(),
            ..frame("mls.group.proposal", room, group)
        }
    }

    fn count(hub: &Hub, table: &str) -> i64 {
        hub.store
            .0
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    fn rejected(result: Result<()>, reason: Rejected) {
        let error = format!("{:#}", result.expect_err("frame must be rejected"));
        assert!(error.contains(reason.0), "unexpected rejection: {error}");
    }

    #[test]
    fn frames_for_another_room_are_rejected() {
        let mut f = fixture();
        // Alice is in "alpha" and sends every control frame for Carol's private room.
        let proposal = add_bob("secret", GROUP, "AAAA");
        rejected(f.hub.mls(f.alice, &proposal), ROOM_DENIED);
        let commit = Message {
            commit: "BBBB".into(),
            ..frame("mls.group.commit", "secret", GROUP)
        };
        rejected(f.hub.mls(f.alice, &commit), ROOM_DENIED);
        let welcome = Message {
            target_user_code: "bob".into(),
            welcome: "CCCC".into(),
            ..frame("mls.group.welcome", "secret", GROUP)
        };
        rejected(f.hub.mls(f.alice, &welcome), ROOM_DENIED);
        // A group cannot be opened by a proposal that only removes a member.
        let remove = Message {
            action: "remove".into(),
            target_user_code: "alice".into(),
            proposal: "AAAA".into(),
            ..frame("mls.group.proposal", "alpha", GROUP)
        };
        rejected(f.hub.mls(f.alice, &remove), MEMBER_REQUIRED);
        assert_eq!(count(&f.hub, "mls_groups"), 0);
        assert_eq!(count(&f.hub, "mls_group_members"), 0);
    }

    #[test]
    fn same_room_add_flow_still_works() {
        let mut f = fixture();
        f.hub
            .mls(f.alice, &add_bob("alpha", GROUP, "AAAA"))
            .unwrap();
        let commit = Message {
            commit: "BBBB".into(),
            ..frame("mls.group.commit", "alpha", GROUP)
        };
        f.hub.mls(f.alice, &commit).unwrap();
        let welcome = Message {
            target_user_code: "bob".into(),
            welcome: "CCCC".into(),
            welcome_digest: hash("CCCC"),
            ..frame("mls.group.welcome", "alpha", GROUP)
        };
        f.hub.mls(f.alice, &welcome).unwrap();
        // Bob may accept while he is in a different room.
        f.hub.clients.get_mut(&f.bob).unwrap().room = "lobby".into();
        let accept = Message {
            target_user_code: "bob".into(),
            welcome_digest: hash("CCCC"),
            ..frame("mls.group.welcome.accept", "alpha", GROUP)
        };
        f.hub.mls(f.bob, &accept).unwrap();
        assert_eq!(members(&f.hub.store.0, GROUP).unwrap(), ["alice", "bob"]);
    }

    #[test]
    fn creator_limits_are_enforced() {
        let mut f = fixture();
        for index in 0..MAX_GROUPS_PER_CREATOR {
            let message = add_bob("alpha", &format!("group-{index}"), "AAAA");
            f.hub.mls(f.alice, &message).unwrap();
        }
        let message = add_bob("alpha", "one-too-many", "AAAA");
        rejected(f.hub.mls(f.alice, &message), GROUP_LIMIT);

        // Distinct 60 KB proposals in one group until the creator's byte cap is reached.
        let mut stored = 0;
        let error = loop {
            let payload = format!("{stored:04}{}", "A".repeat(60_000));
            let message = Message {
                proposal_id: format!("big-{stored}"),
                ..add_bob("alpha", "group-0", &payload)
            };
            match f.hub.mls(f.alice, &message) {
                Ok(()) => stored += 1,
                Err(error) => break error,
            }
        };
        assert!(format!("{error:#}").contains(STORAGE_FULL.0), "{error:#}");
        assert!((60..=70).contains(&stored), "stored {stored} proposals");
    }

    #[test]
    fn expired_groups_are_purged_unless_a_welcome_is_waiting() {
        let mut f = fixture();
        let commit = |group| Message {
            commit: "BBBB".into(),
            ..frame("mls.group.commit", "alpha", group)
        };
        // "waiting" has a committed add and an unaccepted welcome, "idle" only a proposal.
        for group in ["waiting", "idle"] {
            f.hub
                .mls(f.alice, &add_bob("alpha", group, "AAAA"))
                .unwrap();
        }
        f.hub.mls(f.alice, &commit("waiting")).unwrap();
        let welcome = Message {
            target_user_code: "bob".into(),
            welcome: "CCCC".into(),
            welcome_digest: hash("CCCC"),
            ..frame("mls.group.welcome", "alpha", "waiting")
        };
        f.hub.mls(f.alice, &welcome).unwrap();
        for table in [
            "mls_group_proposals",
            "mls_group_epochs",
            "mls_group_welcomes",
        ] {
            f.hub
                .store
                .0
                .execute(
                    &format!("UPDATE {table} SET created_at='2000-01-01T00:00:00Z'"),
                    [],
                )
                .unwrap();
        }
        f.hub
            .mls(f.alice, &add_bob("alpha", "fresh", "AAAA"))
            .unwrap();
        let left: Vec<String> = f
            .hub
            .store
            .0
            .prepare("SELECT group_id FROM mls_groups ORDER BY group_id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(left, ["fresh", "waiting"]);
        assert_eq!(count(&f.hub, "mls_group_proposals"), 2);
    }

    #[test]
    fn frames_without_an_owning_group_creator_are_rejected() {
        let mut f = fixture();
        let legacy_proposal = Message {
            proposal: "AAAA".into(),
            ..frame("mls.group.proposal", "alpha", GROUP)
        };
        rejected(
            f.hub.mls(f.alice, &legacy_proposal),
            PROPOSAL_ACTION_MISSING,
        );
        let legacy_welcome = Message {
            target_user_code: "bob".into(),
            welcome: "CCCC".into(),
            welcome_digest: hash("CCCC"),
            ..frame("mls.group.welcome", "alpha", GROUP)
        };
        rejected(f.hub.mls(f.alice, &legacy_welcome), WELCOME_GROUP_MISSING);
        assert_eq!(count(&f.hub, "mls_groups"), 0);
    }

    #[test]
    fn creator_keeps_the_quota_after_being_removed_and_added_again() {
        let mut f = fixture();
        let (alice, bob) = (f.alice, f.bob);
        let proposal = |action: &str, target: &str, epoch: u64| Message {
            action: action.into(),
            target_user_code: target.into(),
            proposal: "AAAA".into(),
            epoch,
            proposal_id: format!("p{epoch}"),
            ..frame("mls.group.proposal", "alpha", GROUP)
        };
        let commit = |epoch: u64| Message {
            commit: "BBBB".into(),
            epoch,
            proposal_id: format!("p{epoch}"),
            ..frame("mls.group.commit", "alpha", GROUP)
        };
        let welcome = |target: &str, epoch: u64| Message {
            target_user_code: target.into(),
            welcome: "CCCC".into(),
            welcome_digest: hash("CCCC"),
            epoch,
            proposal_id: format!("p{epoch}"),
            ..frame("mls.group.welcome", "alpha", GROUP)
        };
        let accept = |target: &str, epoch: u64| Message {
            target_user_code: target.into(),
            welcome_digest: hash("CCCC"),
            epoch,
            proposal_id: format!("p{epoch}"),
            ..frame("mls.group.welcome.accept", "alpha", GROUP)
        };
        // Alice opens the group and adds Bob; Bob removes Alice and adds her again.
        f.hub.mls(alice, &proposal("add", "bob", 1)).unwrap();
        f.hub.mls(alice, &commit(1)).unwrap();
        f.hub.mls(alice, &welcome("bob", 1)).unwrap();
        f.hub.mls(bob, &accept("bob", 1)).unwrap();
        f.hub.mls(bob, &proposal("remove", "alice", 2)).unwrap();
        f.hub.mls(bob, &commit(2)).unwrap();
        f.hub.mls(bob, &proposal("add", "alice", 3)).unwrap();
        f.hub.mls(bob, &commit(3)).unwrap();
        f.hub.mls(bob, &welcome("alice", 3)).unwrap();
        f.hub.mls(alice, &accept("alice", 3)).unwrap();
        let creators: i64 = f
            .hub
            .store
            .0
            .query_row(
                "SELECT COUNT(*) FROM mls_group_members WHERE group_id=? AND joined_epoch=0",
                [GROUP],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(creators, 1);

        // Bob's frames in the group are still counted against Alice's 4 MiB.
        let mut stored = 0;
        let error = loop {
            let payload = format!("{stored:04}{}", "A".repeat(60_000));
            let message = Message {
                proposal: payload,
                proposal_id: format!("big-{stored}"),
                ..proposal("remove", "alice", 4)
            };
            match f.hub.mls(bob, &message) {
                Ok(()) => stored += 1,
                Err(error) => break error,
            }
        };
        assert!(format!("{error:#}").contains(STORAGE_FULL.0), "{error:#}");
        assert!((60..=70).contains(&stored), "stored {stored} proposals");
    }

    #[test]
    fn room_limit_rejects_a_user_with_no_stored_frames() {
        let mut f = fixture();
        f.hub
            .mls(f.alice, &add_bob("alpha", GROUP, "AAAA"))
            .unwrap();
        // Another group in the room, with no member, holds all but 1000 bytes of the room cap.
        f.hub
            .store
            .0
            .execute_batch(&format!(
                "INSERT INTO mls_groups (group_id,room,current_epoch) VALUES ('filler','alpha',0);
                 INSERT INTO mls_group_epochs (group_id,epoch,proposal_id,commit_data,created_at)
                 VALUES ('filler',0,'p',zeroblob({}),'2999-01-01T00:00:00Z');",
                MAX_BYTES_PER_ROOM - 1000 - 4
            ))
            .unwrap();
        let message = Message {
            action: "add".into(),
            target_user_code: "alice".into(),
            proposal: "A".repeat(2000),
            ..frame("mls.group.proposal", "alpha", "bob-group")
        };
        rejected(f.hub.mls(f.bob, &message), STORAGE_FULL);
        let message = Message {
            proposal: "A".repeat(900),
            ..message
        };
        f.hub.mls(f.bob, &message).unwrap();
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    use mls_rs::{CipherSuite, CipherSuiteProvider, CryptoProvider, identity::{SigningIdentity, basic::{BasicCredential, BasicIdentityProvider}}};

    #[test]
    fn rejects_impersonated_and_corrupted_key_packages() -> Result<()> {
        let provider = mls_rs_crypto_rustcrypto::RustCryptoProvider::default();
        let (secret, public) = provider.cipher_suite_provider(CipherSuite::P256_AES128).unwrap().signature_key_generate()?;
        let client = mls_rs::Client::builder().crypto_provider(provider).identity_provider(BasicIdentityProvider)
            .signing_identity(SigningIdentity::new(BasicCredential::new(b"a001".to_vec()).into_credential(), public), secret, CipherSuite::P256_AES128).build();
        let mut bytes = client.generate_key_package_message(Default::default(), Default::default(), None)?.to_bytes()?[4..].to_vec();
        assert!(validate_package_identity(&STANDARD.encode(&bytes), "A001").is_ok());
        assert!(validate_package_identity(&STANDARD.encode(&bytes), "b001").is_err());
        *bytes.last_mut().unwrap() ^= 1;
        assert!(validate_package_identity(&STANDARD.encode(&bytes), "a001").is_err());
        Ok(())
    }
}
