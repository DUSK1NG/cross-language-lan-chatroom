use anyhow::{Result, ensure};
use lan_chat_protocol::Message;
use uuid::Uuid;

use super::Online;
use crate::{
    mls_store::{
        Control, CreateOutcome, MAX_ID_BYTES, PROPOSAL_ACTION_MISSING, RejoinOutcome,
        WELCOME_GROUP_MISSING, create_group, fetch_key_package, group, hash, publish_key_package,
        rejoin_or_reset, sync_group,
    },
    store::{Identity, Rejected, pair, user_code},
};

const ONLINE_GROUP_PREFIX: &str = "lan-chat-group/";

fn online_group_scope(group_id: &str) -> Result<&str> {
    let scope = group_id
        .strip_prefix(ONLINE_GROUP_PREFIX)
        .filter(|rest| !rest.is_empty() && !rest.contains('/'))
        .ok_or(Rejected("无效的在线群 MLS 群组标识"))?;
    Ok(scope)
}

impl Online {
    pub(super) fn mls(
        &mut self,
        id: Uuid,
        identity: &Identity,
        command: &Message,
    ) -> Result<()> {
        let author = identity.code.clone();
        let mut response = Message {
            kind: command.kind.clone(),
            command_id: command.command_id.clone(),
            ..Message::default()
        };

        match command.kind.as_str() {
            "mls.key_package.publish" => {
                publish_key_package(&self.store, &author, &command.key_package)?;
                response.user_code = identity.display_code.clone();
                response.content = "stored".into();
                self.deliver(id, response);
                return Ok(());
            }
            "mls.key_package.fetch" => {
                let target = user_code(&command.target_user_code)?;
                ensure!(
                    self.online_mls_access(&author, &target, &command.group_id, &command.room)?,
                    Rejected("MLS key package access denied")
                );
                response.key_package = fetch_key_package(&self.store, &target)?;
                response.group_id = command.group_id.clone();
                response.room = command.room.clone();
                response.target_user_code = target;
                self.deliver(id, response);
                return Ok(());
            }
            _ => {}
        }

        ensure!(
            !command.group_id.is_empty() && command.group_id.len() <= MAX_ID_BYTES,
            Rejected("Invalid MLS group ID")
        );
        ensure!(
            command.proposal_id.len() <= MAX_ID_BYTES,
            Rejected("Invalid MLS proposal ID")
        );
        let scope = online_group_scope(&command.group_id)?.to_owned();
        let online_group = self.store.group_for(&author, &scope)?;
        let is_owner = online_group.role == "owner";

        response.group_id = command.group_id.clone();
        response.room = scope.clone();
        response.epoch = command.epoch;
        response.proposal_id = command.proposal_id.clone();

        match command.kind.as_str() {
            "mls.group.create" => match create_group(&mut self.store, &command.group_id, &scope, &author)? {
                CreateOutcome::Created { epoch, members } => {
                    response.epoch = epoch;
                    response.users = members;
                    response.content = "created".into();
                }
                CreateOutcome::Exists { epoch, members } => {
                    response.epoch = epoch;
                    response.users = members;
                    response.content = "exists".into();
                }
            },
            "mls.group.sync" => {
                let synced = sync_group(&self.store, &command.group_id, &scope, &author, command.epoch)?;
                if !synced.exists {
                    response.epoch = 0;
                    response.content = "not_found".into();
                } else {
                    if let Some(welcome) = synced.pending_welcome {
                        self.deliver(id, welcome);
                    }
                    for (proposal_msg, commit_msg) in synced.epochs {
                        if !proposal_msg.proposal.is_empty() {
                            self.deliver(id, proposal_msg);
                        }
                        self.deliver(id, commit_msg);
                    }
                    response.epoch = synced.current_epoch;
                    response.users = synced.members;
                    response.content = "synced".into();
                }
            }
            "mls.group.rejoin_request" => {
                let reset_requested = command.action.eq_ignore_ascii_case("reset");
                match rejoin_or_reset(
                    &mut self.store,
                    &command.group_id,
                    &scope,
                    &author,
                    reset_requested,
                    is_owner,
                )? {
                    RejoinOutcome::Reset => {
                        response.content = "reset".into();
                        let notice = Message {
                            kind: "mls.group.rejoin_request".into(),
                            group_id: command.group_id.clone(),
                            room: scope.clone(),
                            action: "reset".into(),
                            target_user_code: author.clone(),
                            ..Message::default()
                        };
                        for member in self.store.group_codes(&scope)? {
                            if member != author {
                                self.deliver_account(&member, &notice);
                            }
                        }
                    }
                    RejoinOutcome::NotifyMembers(active_members) => {
                        let notice = Message {
                            kind: "mls.group.rejoin_request".into(),
                            group_id: command.group_id.clone(),
                            room: scope.clone(),
                            target_user_code: author.clone(),
                            ..Message::default()
                        };
                        self.mls_broadcast_sessions(id, &active_members, &notice);
                        response.content = "requested".into();
                    }
                }
            }
            "mls.group.proposal" => {
                let epoch =
                    i64::try_from(command.epoch).map_err(|_| Rejected("MLS epoch is too large"))?;
                let action = command.action.trim().to_ascii_lowercase();
                ensure!(!action.is_empty(), PROPOSAL_ACTION_MISSING);
                ensure!(
                    matches!(action.as_str(), "add" | "remove" | "update"),
                    Rejected("Invalid MLS group proposal")
                );
                let target = if action == "update" && command.target_user_code.is_empty() {
                    author.clone()
                } else {
                    user_code(&command.target_user_code)?
                };
                if action == "add" {
                    ensure!(
                        self.store.group_for(&target, &scope).is_ok(),
                        Rejected("MLS group proposal access denied")
                    );
                }
                let control = Control {
                    command,
                    scope: &scope,
                    epoch,
                };
                if let Some(members) = control.propose(&mut self.store, &author, &action, &target)? {
                    let event = Message {
                        command_id: String::new(),
                        proposal: command.proposal.clone(),
                        target_user_code: target,
                        content: action,
                        ..response.clone()
                    };
                    self.mls_broadcast_sessions(id, &members, &event);
                    response.content = "stored".into();
                } else {
                    response.content = "duplicate".into();
                }
            }
            "mls.group.commit" => {
                let epoch =
                    i64::try_from(command.epoch).map_err(|_| Rejected("MLS epoch is too large"))?;
                let control = Control {
                    command,
                    scope: &scope,
                    epoch,
                };
                if let Some(members) = control.commit(&mut self.store, &author)? {
                    let event = Message {
                        command_id: String::new(),
                        commit: command.commit.clone(),
                        ..response.clone()
                    };
                    self.mls_broadcast_sessions(id, &members, &event);
                    response.content = "stored".into();
                } else {
                    response.content = "duplicate".into();
                }
            }
            "mls.group.welcome" => {
                let epoch =
                    i64::try_from(command.epoch).map_err(|_| Rejected("MLS epoch is too large"))?;
                let target = user_code(&command.target_user_code)?;
                ensure!(
                    group(&self.store.0, &command.group_id)?.is_some(),
                    WELCOME_GROUP_MISSING
                );
                ensure!(
                    self.store.group_for(&target, &scope).is_ok(),
                    Rejected("MLS group welcome access denied")
                );
                let digest = hash(&command.welcome);
                ensure!(
                    !command.proposal_id.is_empty()
                        && command.welcome_digest.eq_ignore_ascii_case(&digest),
                    Rejected("MLS group welcome access denied")
                );
                let control = Control {
                    command,
                    scope: &scope,
                    epoch,
                };
                let inserted = control.welcome(&mut self.store, &author, &target, &digest)?;
                response.target_user_code = target.clone();
                response.welcome_digest = command.welcome_digest.clone();
                let event = Message {
                    command_id: String::new(),
                    welcome: command.welcome.clone(),
                    welcome_digest: digest,
                    ..response.clone()
                };
                self.deliver_account(&target, &event);
                response.content = if inserted { "stored" } else { "duplicate" }.into();
            }
            "mls.group.welcome.accept" => {
                let epoch =
                    i64::try_from(command.epoch).map_err(|_| Rejected("MLS epoch is too large"))?;
                ensure!(
                    user_code(&command.target_user_code)? == author,
                    Rejected("MLS welcome accept identity denied")
                );
                let control = Control {
                    command,
                    scope: &scope,
                    epoch,
                };
                let accepted = control.accept(&mut self.store, &author)?;
                response.welcome_digest = command.welcome_digest.clone();
                response.content = if accepted { "activated" } else { "duplicate" }.into();
            }
            _ => unreachable!("online MLS dispatch"),
        }

        self.deliver(id, response);
        Ok(())
    }

    fn online_mls_access(
        &self,
        requester: &str,
        target: &str,
        group_id: &str,
        room: &str,
    ) -> Result<bool> {
        if requester == target {
            return Ok(true);
        }
        let scope = if !group_id.is_empty() {
            group_id.strip_prefix(ONLINE_GROUP_PREFIX).unwrap_or(group_id)
        } else {
            room
        };
        if !scope.is_empty()
            && self.store.group_for(requester, scope).is_ok()
            && self.store.group_for(target, scope).is_ok()
        {
            return Ok(true);
        }
        // Fallback: confirmed friendship or any shared online group.
        let (first, second) = pair(requester, target);
        let friends: bool = self.store.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM online_friendships WHERE first_code=? AND second_code=? AND accepted=1)",
            rusqlite::params![first, second],
            |row| row.get(0),
        )?;
        if friends {
            return Ok(true);
        }
        Ok(self.store.0.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM online_group_members a
                JOIN online_group_members b ON a.group_id=b.group_id
                WHERE a.user_code=? AND b.user_code=?
             )",
            rusqlite::params![requester, target],
            |row| row.get(0),
        )?)
    }

    fn mls_broadcast_sessions(&mut self, sender: Uuid, members: &[String], event: &Message) {
        let mut failed = Vec::new();
        for code in members {
            let Some(sessions) = self.accounts.get(code).cloned() else {
                continue;
            };
            for session_id in sessions {
                if session_id == sender {
                    continue;
                }
                if let Some(peer) = self.peers.get(&session_id)
                    && let Err(error) = peer.sender.try_send(event.clone())
                {
                    eprintln!("client {session_id}: {error}");
                    failed.push(session_id);
                }
            }
        }
        for session_id in failed {
            self.remove(session_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mls_store::StaleEpoch, store::Store};
    use serde_json::json;
    use tokio::sync::mpsc;

    #[test]
    fn online_group_e2ee_commit_linearizability_sync_and_ciphertext_only_storage() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("online-mls-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir)?;
        let db = dir.join("chat.db");
        let store = Store::open(&db)?;
        let alice = Store::authenticate(
            &db,
            Message {
                kind: "account_register".into(),
                username: "alice".into(),
                user_code: "A001".into(),
                account_password: "password123".into(),
                ..Message::default()
            },
        )?;
        let bob = Store::authenticate(
            &db,
            Message {
                kind: "account_register".into(),
                username: "bob".into(),
                user_code: "B001".into(),
                account_password: "password123".into(),
                ..Message::default()
            },
        )?;
        let carol = Store::authenticate(
            &db,
            Message {
                kind: "account_register".into(),
                username: "carol".into(),
                user_code: "C001".into(),
                account_password: "password123".into(),
                ..Message::default()
            },
        )?;
        // Make Alice & Bob friends so they can form a group.
        store.0.execute(
            "INSERT INTO online_friendships(first_code,second_code,requested_by,accepted) VALUES ('a001','b001','a001',1)",
            [],
        )?;
        let mut online = Online::new(store, None, None);

        let (a_tx, mut a_rx) = mpsc::channel(64);
        let (b_tx, mut b_rx) = mpsc::channel(64);
        let (c_tx, _c_rx) = mpsc::channel(64);
        let a_id = Uuid::new_v4();
        let b_id = Uuid::new_v4();
        let c_id = Uuid::new_v4();
        online.register(a_id, alice.clone(), a_tx, true, true)?;
        online.register(b_id, bob.clone(), b_tx, true, true)?;
        online.register(c_id, carol.clone(), c_tx, true, true)?;

        // Create Online group with Alice & Bob.
        online.group(
            a_id,
            &alice,
            &Message {
                kind: "group_create".into(),
                command_id: "gc1".into(),
                room: "秘密群".into(),
                users: vec!["b001".into()],
                ..Message::default()
            },
        )?;
        let created = a_rx.try_recv()?;
        let online_gid = created.groups[0].id.clone();
        let mls_gid = format!("lan-chat-group/{online_gid}");
        // Drain groups_changed notifications.
        while a_rx.try_recv().is_ok() {}
        while b_rx.try_recv().is_ok() {}

        // Carol (not a member) cannot create or access the MLS group.
        assert!(
            online
                .mls(
                    c_id,
                    &carol,
                    &Message {
                        kind: "mls.group.create".into(),
                        group_id: mls_gid.clone(),
                        ..Message::default()
                    }
                )
                .is_err()
        );

        // Alice creates epoch 0; Bob racing to create gets "exists" (no split-brain).
        online.mls(
            a_id,
            &alice,
            &Message {
                kind: "mls.group.create".into(),
                command_id: "mc1".into(),
                group_id: mls_gid.clone(),
                ..Message::default()
            },
        )?;
        let create_reply = a_rx.try_recv()?;
        assert_eq!(create_reply.content, "created");
        assert_eq!(create_reply.epoch, 0);

        online.mls(
            b_id,
            &bob,
            &Message {
                kind: "mls.group.create".into(),
                command_id: "mc2".into(),
                group_id: mls_gid.clone(),
                ..Message::default()
            },
        )?;
        let race_reply = b_rx.try_recv()?;
        assert_eq!(race_reply.content, "exists");
        assert_eq!(race_reply.epoch, 0);

        // Alice proposes + commits epoch 1 adding Bob; a stale commit at epoch 1 is rejected with StaleEpoch.
        online.mls(
            a_id,
            &alice,
            &Message {
                kind: "mls.group.proposal".into(),
                command_id: "mp1".into(),
                group_id: mls_gid.clone(),
                epoch: 1,
                proposal_id: "p1".into(),
                action: "add".into(),
                target_user_code: "b001".into(),
                proposal: "AAAA".into(),
                ..Message::default()
            },
        )?;
        while a_rx.try_recv().is_ok() {}
        online.mls(
            a_id,
            &alice,
            &Message {
                kind: "mls.group.commit".into(),
                command_id: "mcom1".into(),
                group_id: mls_gid.clone(),
                epoch: 1,
                proposal_id: "p1".into(),
                commit: "BBBB".into(),
                ..Message::default()
            },
        )?;
        while a_rx.try_recv().is_ok() {}

        let stale_err = online
            .mls(
                a_id,
                &alice,
                &Message {
                    kind: "mls.group.commit".into(),
                    command_id: "mcom-stale".into(),
                    group_id: mls_gid.clone(),
                    epoch: 1,
                    proposal_id: "p-conflict".into(),
                    commit: "CCCC".into(),
                    ..Message::default()
                },
            )
            .expect_err("conflicting commit at same epoch must be rejected");
        let stale = stale_err
            .downcast_ref::<StaleEpoch>()
            .expect("must return structured StaleEpoch");
        assert_eq!(stale.current, 1);

        // Send E2EE group_send with crypto envelope and empty content -> server stores ONLY ciphertext.
        online.group(
            a_id,
            &alice,
            &Message {
                kind: "group_send".into(),
                group_id: online_gid.clone(),
                message_id: "msg-e2ee-1".into(),
                content: String::new(),
                crypto: Some(json!({
                    "v": 1,
                    "alg": "mls-text-v1",
                    "group_id": mls_gid,
                    "epoch": 1,
                    "ciphertext": "ZW5jcnlwdGVkLXNlY3JldA=="
                })),
                ..Message::default()
            },
        )?;
        let (stored_content, stored_crypto): (String, Option<String>) = online.store.0.query_row(
            "SELECT content, crypto_json FROM chat_messages WHERE kind='online_group' AND message_id='msg-e2ee-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert!(stored_content.is_empty());
        let crypto_json = stored_crypto.expect("crypto_json must be persisted");
        assert!(crypto_json.contains("mls-text-v1"));
        assert!(crypto_json.contains("ZW5jcnlwdGVkLXNlY3JldA=="));

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
