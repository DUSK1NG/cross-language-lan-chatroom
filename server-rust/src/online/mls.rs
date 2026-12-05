use anyhow::{Result, ensure};
use lan_chat_protocol::Message;
use uuid::Uuid;

use super::Online;
use crate::{
    mls_store::{
        Control, CreateOutcome, DM_GROUP_PREFIX, MAX_ID_BYTES, PROPOSAL_ACTION_MISSING,
        RejoinOutcome, WELCOME_GROUP_MISSING, account_of_member, actor_member_id, create_group,
        dm_group_participants, fetch_account_key_packages, fetch_key_package, group, hash,
        mls_member_id, publish_key_package, rejoin_or_reset, sync_group,
    },
    store::{Identity, Rejected, pair},
};

const ONLINE_GROUP_PREFIX: &str = "lan-chat-group/";

enum OnlineMlsTarget {
    Group(String),
    Dm {
        first: String,
        second: String,
        scope: String,
    },
}

fn parse_online_mls_target(group_id: &str) -> Result<OnlineMlsTarget> {
    if let Some(scope) = group_id
        .strip_prefix(ONLINE_GROUP_PREFIX)
        .filter(|rest| !rest.is_empty() && !rest.contains('/'))
    {
        return Ok(OnlineMlsTarget::Group(scope.to_owned()));
    }
    if group_id.starts_with(DM_GROUP_PREFIX) {
        let (first, second) = dm_group_participants(group_id)?;
        let scope = format!("dm:{first}:{second}");
        return Ok(OnlineMlsTarget::Dm {
            first,
            second,
            scope,
        });
    }
    Err(Rejected("无效的在线 MLS 群组标识").into())
}

impl Online {
    pub(super) fn mls(
        &mut self,
        id: Uuid,
        identity: &Identity,
        command: &Message,
    ) -> Result<()> {
        let author = identity.code.clone();
        let actor = actor_member_id(&author, &command.user_code)?;
        let mut response = Message {
            kind: command.kind.clone(),
            command_id: command.command_id.clone(),
            ..Message::default()
        };

        match command.kind.as_str() {
            "mls.key_package.publish" => {
                publish_key_package(&self.store, &actor, &command.key_package)?;
                response.user_code = if actor == author {
                    identity.display_code.clone()
                } else {
                    actor
                };
                response.content = "stored".into();
                self.deliver(id, response);
                return Ok(());
            }
            "mls.key_package.fetch" => {
                let (target_account, target_member) = mls_member_id(&command.target_user_code)?;
                ensure!(
                    self.online_mls_access(&author, &target_account, &command.group_id, &command.room)?,
                    Rejected("MLS key package access denied")
                );
                response.key_package = fetch_key_package(&self.store, &target_member)?;
                if !target_member.contains('#') {
                    let all = fetch_account_key_packages(&self.store, &target_account)?;
                    if all.len() > 1 || all.iter().any(|(m, _)| m.contains('#')) {
                        response.users = all
                            .into_iter()
                            .map(|(member, kp)| format!("{member} {kp}"))
                            .collect();
                    }
                }
                response.group_id = command.group_id.clone();
                response.room = command.room.clone();
                response.target_user_code = target_member;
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
        let target_kind = parse_online_mls_target(&command.group_id)?;
        let (scope, is_owner) = match &target_kind {
            OnlineMlsTarget::Group(gid) => {
                let online_group = self.store.group_for(&author, gid)?;
                (gid.clone(), online_group.role == "owner")
            }
            OnlineMlsTarget::Dm {
                first,
                second,
                scope,
            } => {
                ensure!(
                    author == *first || author == *second,
                    Rejected("MLS 私聊群组访问被拒绝")
                );
                let peer = if author == *first { second } else { first };
                self.store.account(peer)?;
                (scope.clone(), true)
            }
        };

        response.group_id = command.group_id.clone();
        response.room = match &target_kind {
            OnlineMlsTarget::Group(_) => scope.clone(),
            OnlineMlsTarget::Dm { .. } => String::new(),
        };
        response.epoch = command.epoch;
        response.proposal_id = command.proposal_id.clone();

        match command.kind.as_str() {
            "mls.group.create" => match create_group(&mut self.store, &command.group_id, &scope, &actor)? {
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
                let synced = sync_group(&self.store, &command.group_id, &scope, &actor, command.epoch)?;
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
                    &actor,
                    reset_requested,
                    is_owner,
                )? {
                    RejoinOutcome::Reset => {
                        response.content = "reset".into();
                        let notice = Message {
                            kind: "mls.group.rejoin_request".into(),
                            group_id: command.group_id.clone(),
                            room: response.room.clone(),
                            action: "reset".into(),
                            target_user_code: actor.clone(),
                            ..Message::default()
                        };
                        let notify_accounts: Vec<String> = match &target_kind {
                            OnlineMlsTarget::Group(gid) => self.store.group_codes(gid)?,
                            OnlineMlsTarget::Dm { first, second, .. } => {
                                if first == second {
                                    vec![first.clone()]
                                } else {
                                    vec![first.clone(), second.clone()]
                                }
                            }
                        };
                        self.mls_broadcast_sessions(id, &notify_accounts, &notice);
                    }
                    RejoinOutcome::NotifyMembers(active_members) => {
                        let notice = Message {
                            kind: "mls.group.rejoin_request".into(),
                            group_id: command.group_id.clone(),
                            room: response.room.clone(),
                            target_user_code: actor.clone(),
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
                let (target_account, target) =
                    if action == "update" && command.target_user_code.is_empty() {
                        (author.clone(), actor.clone())
                    } else {
                        mls_member_id(&command.target_user_code)?
                    };
                if action == "add" {
                    let allowed = match &target_kind {
                        OnlineMlsTarget::Group(gid) => self.store.group_for(&target_account, gid).is_ok(),
                        OnlineMlsTarget::Dm { first, second, .. } => {
                            target_account == *first || target_account == *second
                        }
                    };
                    ensure!(allowed, Rejected("MLS group proposal access denied"));
                }
                let control = Control {
                    command,
                    scope: &scope,
                    epoch,
                };
                if let Some(members) = control.propose(&mut self.store, &actor, &action, &target)? {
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
                if let Some(members) = control.commit(&mut self.store, &actor)? {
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
                let (target_account, target) = mls_member_id(&command.target_user_code)?;
                ensure!(
                    group(&self.store.0, &command.group_id)?.is_some(),
                    WELCOME_GROUP_MISSING
                );
                let allowed = match &target_kind {
                    OnlineMlsTarget::Group(gid) => self.store.group_for(&target_account, gid).is_ok(),
                    OnlineMlsTarget::Dm { first, second, .. } => {
                        target_account == *first || target_account == *second
                    }
                };
                ensure!(allowed, Rejected("MLS group welcome access denied"));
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
                let inserted = control.welcome(&mut self.store, &actor, &target, &digest)?;
                response.target_user_code = target.clone();
                response.welcome_digest = command.welcome_digest.clone();
                let event = Message {
                    command_id: String::new(),
                    welcome: command.welcome.clone(),
                    welcome_digest: digest,
                    ..response.clone()
                };
                self.mls_broadcast_sessions(id, std::slice::from_ref(&target_account), &event);
                response.content = if inserted { "stored" } else { "duplicate" }.into();
            }
            "mls.group.welcome.accept" => {
                let epoch =
                    i64::try_from(command.epoch).map_err(|_| Rejected("MLS epoch is too large"))?;
                let (target_account, target) = mls_member_id(&command.target_user_code)?;
                ensure!(
                    target_account == author && target == actor,
                    Rejected("MLS welcome accept identity denied")
                );
                let control = Control {
                    command,
                    scope: &scope,
                    epoch,
                };
                let accepted = control.accept(&mut self.store, &actor)?;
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
        if group_id.starts_with(DM_GROUP_PREFIX)
            && let Ok((first, second)) = dm_group_participants(group_id)
            && (requester == first || requester == second)
            && (target == first || target == second)
            && self.store.account(target).is_ok()
        {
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
        let mut delivered_sessions = std::collections::HashSet::new();
        for member in members {
            let account = account_of_member(member);
            let Some(sessions) = self.accounts.get(account).cloned() else {
                continue;
            };
            for session_id in sessions {
                if session_id == sender || !delivered_sessions.insert(session_id) {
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

    #[test]
    fn online_dm_e2ee_multi_device_mls_and_self_file_helper() -> Result<()> {
        use mls_rs::{
            CipherSuite, CipherSuiteProvider, CryptoProvider,
            identity::{
                SigningIdentity,
                basic::{BasicCredential, BasicIdentityProvider},
            },
        };

        let make_kp = |member_id: &str| -> Result<String> {
            let provider = mls_rs_crypto_rustcrypto::RustCryptoProvider::default();
            let (secret, public) = provider
                .cipher_suite_provider(CipherSuite::P256_AES128)
                .unwrap()
                .signature_key_generate()?;
            let client = mls_rs::Client::builder()
                .crypto_provider(provider)
                .identity_provider(BasicIdentityProvider)
                .signing_identity(
                    SigningIdentity::new(
                        BasicCredential::new(member_id.as_bytes().to_vec()).into_credential(),
                        public,
                    ),
                    secret,
                    CipherSuite::P256_AES128,
                )
                .build();
            let raw = client
                .generate_key_package_message(Default::default(), Default::default(), None)?
                .to_bytes()?[4..]
                .to_vec();
            Ok(base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                raw,
            ))
        };

        let dir = std::env::temp_dir().join(format!("online-dm-mls-{}", Uuid::new_v4()));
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
                user_code: "B002".into(),
                account_password: "password123".into(),
                ..Message::default()
            },
        )?;
        let carol = Store::authenticate(
            &db,
            Message {
                kind: "account_register".into(),
                username: "carol".into(),
                user_code: "C003".into(),
                account_password: "password123".into(),
                ..Message::default()
            },
        )?;

        let mut online = Online::new(store, None, None);
        let (a_pc, mut a_pc_rx) = (Uuid::new_v4(), mpsc::channel(32));
        let (a_phone, mut a_phone_rx) = (Uuid::new_v4(), mpsc::channel(32));
        let (b_id, _b_rx) = (Uuid::new_v4(), mpsc::channel(32));
        let (c_id, _c_rx) = (Uuid::new_v4(), mpsc::channel(32));
        online.register(a_pc, alice.clone(), a_pc_rx.0, true, true)?;
        online.register(a_phone, alice.clone(), a_phone_rx.0, true, true)?;
        online.register(b_id, bob.clone(), _b_rx.0, true, true)?;
        online.register(c_id, carol.clone(), _c_rx.0, true, true)?;

        // Alice publishes two device-scoped key packages under her own account A001.
        let kp_pc = make_kp("a001#pc1")?;
        let kp_phone = make_kp("a001#phone1")?;
        online.mls(
            a_pc,
            &alice,
            &Message {
                kind: "mls.key_package.publish".into(),
                command_id: "kp-1".into(),
                user_code: "a001#pc1".into(),
                key_package: kp_pc.clone(),
                ..Message::default()
            },
        )?;
        online.mls(
            a_phone,
            &alice,
            &Message {
                kind: "mls.key_package.publish".into(),
                command_id: "kp-2".into(),
                user_code: "a001#phone1".into(),
                key_package: kp_phone.clone(),
                ..Message::default()
            },
        )?;
        // Impersonating another account's device leaf must be rejected!
        assert!(
            online
                .mls(
                    b_id,
                    &bob,
                    &Message {
                        kind: "mls.key_package.publish".into(),
                        command_id: "kp-bad".into(),
                        user_code: "a001#pc1".into(),
                        key_package: kp_pc,
                        ..Message::default()
                    },
                )
                .is_err()
        );

        // Self-chat MLS group (File Transfer Helper) between Alice's PC and Phone.
        let self_gid = "lan-chat-dm/a001:a001";
        online.mls(
            a_pc,
            &alice,
            &Message {
                kind: "mls.group.create".into(),
                command_id: "self-create".into(),
                user_code: "a001#pc1".into(),
                group_id: self_gid.into(),
                ..Message::default()
            },
        )?;
        // Carol cannot access Alice's self-chat or Alice-Bob DM MLS group!
        assert!(
            online
                .mls(
                    c_id,
                    &carol,
                    &Message {
                        kind: "mls.group.sync".into(),
                        command_id: "c-snoop".into(),
                        group_id: self_gid.into(),
                        ..Message::default()
                    },
                )
                .is_err()
        );

        // Drain queues, send encrypted private_chat to self -> both PC and Phone receive it once, ciphertext-only in DB.
        while a_pc_rx.1.try_recv().is_ok() {}
        while a_phone_rx.1.try_recv().is_ok() {}
        online.command(
            a_pc,
            Message {
                kind: "private_chat".into(),
                message_id: "self-e2ee-1".into(),
                target_user_code: "A001".into(),
                content: "plaintext-must-be-cleared".into(),
                crypto: Some(json!({
                    "v": 1,
                    "alg": "mls-text-v1",
                    "group_id": self_gid,
                    "epoch": 0,
                    "ciphertext": "c2VsZi1lMmVl"
                })),
                ..Message::default()
            },
        );
        let mut pc_msgs = Vec::new();
        while let Ok(msg) = a_pc_rx.1.try_recv() {
            if msg.kind == "private_chat" {
                pc_msgs.push(msg);
            }
        }
        let mut phone_msgs = Vec::new();
        while let Ok(msg) = a_phone_rx.1.try_recv() {
            if msg.kind == "private_chat" {
                phone_msgs.push(msg);
            }
        }
        assert_eq!(pc_msgs.len(), 1);
        assert_eq!(phone_msgs.len(), 1);
        assert!(phone_msgs[0].content.is_empty());
        assert_eq!(
            phone_msgs[0].crypto.as_ref().unwrap()["ciphertext"],
            "c2VsZi1lMmVl"
        );

        let (stored_content, stored_crypto): (String, Option<String>) = online.store.0.query_row(
            "SELECT content, crypto_json FROM chat_messages WHERE kind='private' AND message_id='self-e2ee-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert!(stored_content.is_empty());
        assert!(stored_crypto.unwrap().contains("c2VsZi1lMmVl"));

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
