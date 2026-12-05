use anyhow::{Result, ensure};
use lan_chat_protocol::Message;
use uuid::Uuid;

use super::{Hub, Peer, validate_room_name};
use crate::{
    mls_store::{
        Control, CreateOutcome, DM_GROUP_PREFIX, MAX_ID_BYTES, PROPOSAL_ACTION_MISSING,
        RejoinOutcome, WELCOME_GROUP_MISSING, account_of_member, actor_member_id, create_group,
        dm_group_participants, fetch_account_key_packages, fetch_key_package, group, hash,
        mls_member_id, publish_key_package, rejoin_or_reset, sync_group,
    },
    store::{Rejected, Store},
};

#[cfg(test)]
use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(test)]
use crate::mls_store::{
    GROUP_LIMIT, MAX_BYTES_PER_ROOM, MAX_GROUPS_PER_CREATOR, MEMBER_REQUIRED, STORAGE_FULL,
    members, validate_package_identity,
};

const ROOM_DENIED: Rejected = Rejected("MLS control frame must be sent from its own room");

impl Hub {
    pub(super) fn mls(&mut self, id: Uuid, command: &Message) -> Result<()> {
        let peer = &self.clients[&id];
        let author = peer.identity.code.clone();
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
                    peer.identity.display_code.clone()
                } else {
                    actor
                };
                response.content = "stored".into();
                self.deliver(id, response);
                return Ok(());
            }
            "mls.key_package.fetch" => {
                let (target_account, target_member) = mls_member_id(&command.target_user_code)?;
                let dm_allowed = if command.group_id.starts_with(DM_GROUP_PREFIX) {
                    let (first, second) = dm_group_participants(&command.group_id)?;
                    (author == first || author == second)
                        && (target_account == first || target_account == second)
                } else {
                    false
                };
                let room = if command.room.is_empty() && target_account != author && !dm_allowed {
                    &peer.room
                } else {
                    &command.room
                };
                ensure!(
                    dm_allowed || self.mls_access(peer, &target_account, room)?,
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
                response.room = room.clone();
                response.target_user_code = target_member;
                self.deliver(id, response);
                return Ok(());
            }
            _ => (),
        }

        ensure!(
            !command.group_id.is_empty() && command.group_id.len() <= MAX_ID_BYTES,
            Rejected("Invalid MLS group ID")
        );
        ensure!(
            command.proposal_id.len() <= MAX_ID_BYTES,
            Rejected("Invalid MLS proposal ID")
        );

        let dm_pair = if command.group_id.starts_with(DM_GROUP_PREFIX) {
            let (first, second) = dm_group_participants(&command.group_id)?;
            ensure!(
                author == first || author == second,
                Rejected("MLS DM group access denied")
            );
            Some((first, second))
        } else {
            None
        };

        let (scope, is_owner) = if let Some((ref first, ref second)) = dm_pair {
            (format!("dm:{first}:{second}"), true)
        } else {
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
            let is_owner = peer.admin
                || self
                    .rooms
                    .get(&room)
                    .is_some_and(|def| def.owner == author);
            (room, is_owner)
        };
        let room = scope;
        response.room = if dm_pair.is_some() {
            String::new()
        } else {
            room.clone()
        };
        response.group_id = command.group_id.clone();
        response.epoch = command.epoch;
        response.proposal_id = command.proposal_id.clone();

        match command.kind.as_str() {
            "mls.group.create" => match create_group(&mut self.store, &command.group_id, &room, &actor)? {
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
                let synced = sync_group(&self.store, &command.group_id, &room, &actor, command.epoch)?;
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
                    &room,
                    &actor,
                    reset_requested,
                    is_owner,
                )? {
                    RejoinOutcome::Reset => {
                        response.content = "reset".into();
                        let targets = dm_pair
                            .as_ref()
                            .map(|(first, second)| vec![first.clone(), second.clone()]);
                        self.mls_broadcast(
                            id,
                            &room,
                            targets,
                            Message {
                                kind: "mls.group.rejoin_request".into(),
                                command_id: String::new(),
                                group_id: command.group_id.clone(),
                                room: response.room.clone(),
                                action: "reset".into(),
                                target_user_code: actor.clone(),
                                ..Message::default()
                            },
                        );
                    }
                    RejoinOutcome::NotifyMembers(active_members) => {
                        self.mls_broadcast(
                            id,
                            &room,
                            Some(active_members),
                            Message {
                                kind: "mls.group.rejoin_request".into(),
                                command_id: String::new(),
                                group_id: command.group_id.clone(),
                                room: response.room.clone(),
                                target_user_code: actor.clone(),
                                ..Message::default()
                            },
                        );
                        response.content = "requested".into();
                    }
                }
            }
            "mls.group.proposal" => {
                let epoch =
                    i64::try_from(command.epoch).map_err(|_| Rejected("MLS epoch is too large"))?;
                let control = Control {
                    command,
                    scope: &room,
                    epoch,
                };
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
                let add_allowed = if let Some((ref first, ref second)) = dm_pair {
                    target_account == *first || target_account == *second
                } else {
                    self.mls_access(peer, &target_account, &room)?
                };
                ensure!(
                    action != "add" || add_allowed,
                    Rejected("MLS group proposal access denied")
                );
                if let Some(members) = control.propose(&mut self.store, &actor, &action, &target)? {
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
                let epoch =
                    i64::try_from(command.epoch).map_err(|_| Rejected("MLS epoch is too large"))?;
                let control = Control {
                    command,
                    scope: &room,
                    epoch,
                };
                let strict = !command.proposal_id.is_empty() || dm_pair.is_some();
                if let Some(members) = control.commit(&mut self.store, &actor)? {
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
                let epoch =
                    i64::try_from(command.epoch).map_err(|_| Rejected("MLS epoch is too large"))?;
                let control = Control {
                    command,
                    scope: &room,
                    epoch,
                };
                let (target_account, target) = mls_member_id(&command.target_user_code)?;
                ensure!(
                    group(&self.store.0, &command.group_id)?.is_some(),
                    WELCOME_GROUP_MISSING
                );
                let welcome_allowed = if let Some((ref first, ref second)) = dm_pair {
                    target_account == *first || target_account == *second
                } else {
                    self.mls_access(peer, &target_account, &room)?
                };
                ensure!(welcome_allowed, Rejected("MLS group welcome access denied"));
                let digest = hash(&command.welcome);
                ensure!(
                    !command.proposal_id.is_empty()
                        && command.welcome_digest.eq_ignore_ascii_case(&digest),
                    Rejected("MLS group welcome access denied")
                );
                let inserted = control.welcome(&mut self.store, &actor, &target, &digest)?;
                response.target_user_code = target.clone();
                response.welcome_digest = command.welcome_digest.clone();
                if let Some(target_session) = self.codes.get(&target_account).copied() {
                    self.deliver(
                        target_session,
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
                let epoch =
                    i64::try_from(command.epoch).map_err(|_| Rejected("MLS epoch is too large"))?;
                let control = Control {
                    command,
                    scope: &room,
                    epoch,
                };
                let (target_account, target) = mls_member_id(&command.target_user_code)?;
                ensure!(
                    target_account == author && target == actor,
                    Rejected("MLS welcome accept identity denied")
                );
                let accepted = control.accept(&mut self.store, &actor)?;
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
        let peers: Vec<Uuid> = if let Some(members) = members {
            let mut seen = std::collections::HashSet::new();
            members
                .iter()
                .filter_map(|member| self.codes.get(account_of_member(member)).copied())
                .filter(|peer| seen.insert(*peer))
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

impl Store {
    pub(super) fn pending_lan_welcomes(&self, target: &str) -> Result<Vec<Message>> {
        crate::mls_store::pending_welcomes(self, target)
    }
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

    #[test]
    fn persistent_room_group_survives_purge_linearizes_commits_and_syncs_epochs() {
        let mut f = fixture();
        let room_group = "lan-chat-room/alpha-persistent";

        // Alice creates epoch 0; Bob racing to create gets "exists".
        f.hub
            .mls(
                f.alice,
                &Message {
                    kind: "mls.group.create".into(),
                    command_id: "c1".into(),
                    room: "alpha".into(),
                    group_id: room_group.into(),
                    ..Message::default()
                },
            )
            .unwrap();
        let c1 = f._inbox[0].try_recv().unwrap();
        assert_eq!(c1.content, "created");
        assert_eq!(c1.epoch, 0);

        f.hub
            .mls(
                f.bob,
                &Message {
                    kind: "mls.group.create".into(),
                    command_id: "c2".into(),
                    room: "alpha".into(),
                    group_id: room_group.into(),
                    ..Message::default()
                },
            )
            .unwrap();
        let c2 = f._inbox[1].try_recv().unwrap();
        assert_eq!(c2.content, "exists");
        assert_eq!(c2.epoch, 0);

        // Add Bob at epoch 1, then Alice updates self at epoch 2.
        f.hub
            .mls(f.alice, &add_bob("alpha", room_group, "AAAA"))
            .unwrap();
        f.hub
            .mls(
                f.alice,
                &Message {
                    commit: "BBBB".into(),
                    ..frame("mls.group.commit", "alpha", room_group)
                },
            )
            .unwrap();
        let welcome = Message {
            target_user_code: "bob".into(),
            welcome: "CCCC".into(),
            welcome_digest: hash("CCCC"),
            ..frame("mls.group.welcome", "alpha", room_group)
        };
        f.hub.mls(f.alice, &welcome).unwrap();
        f.hub
            .mls(
                f.bob,
                &Message {
                    target_user_code: "bob".into(),
                    welcome_digest: hash("CCCC"),
                    ..frame("mls.group.welcome.accept", "alpha", room_group)
                },
            )
            .unwrap();

        // Update action at epoch 2.
        f.hub
            .mls(
                f.alice,
                &Message {
                    kind: "mls.group.proposal".into(),
                    room: "alpha".into(),
                    group_id: room_group.into(),
                    epoch: 2,
                    proposal_id: "p2".into(),
                    action: "update".into(),
                    target_user_code: "alice".into(),
                    proposal: "DDDD".into(),
                    ..Message::default()
                },
            )
            .unwrap();
        f.hub
            .mls(
                f.alice,
                &Message {
                    kind: "mls.group.commit".into(),
                    room: "alpha".into(),
                    group_id: room_group.into(),
                    epoch: 2,
                    proposal_id: "p2".into(),
                    commit: "EEEE".into(),
                    ..Message::default()
                },
            )
            .unwrap();

        // Stale commit at epoch 2 is rejected with StaleEpoch(2).
        let stale_err = f
            .hub
            .mls(
                f.bob,
                &Message {
                    kind: "mls.group.commit".into(),
                    room: "alpha".into(),
                    group_id: room_group.into(),
                    epoch: 2,
                    proposal_id: "p2-stale".into(),
                    commit: "FFFF".into(),
                    ..Message::default()
                },
            )
            .expect_err("stale commit must be rejected");
        let stale = stale_err
            .downcast_ref::<crate::mls_store::StaleEpoch>()
            .expect("must downcast to StaleEpoch");
        assert_eq!(stale.current, 2);

        // Drain inbox before sync.
        while f._inbox[1].try_recv().is_ok() {}
        // Bob syncs from epoch 1 -> receives epoch 2 proposal + commit + sync ack.
        f.hub
            .mls(
                f.bob,
                &Message {
                    kind: "mls.group.sync".into(),
                    command_id: "s1".into(),
                    room: "alpha".into(),
                    group_id: room_group.into(),
                    epoch: 1,
                    ..Message::default()
                },
            )
            .unwrap();
        let mut received = Vec::new();
        while let Ok(msg) = f._inbox[1].try_recv() {
            received.push(msg);
        }
        assert!(received.iter().any(|m| m.kind == "mls.group.proposal" && m.epoch == 2));
        assert!(received.iter().any(|m| m.kind == "mls.group.commit" && m.epoch == 2));
        assert!(received.iter().any(|m| m.kind == "mls.group.sync" && m.epoch == 2));

        // Age timestamps to year 2000 and trigger purge_expired -> persistent room group MUST survive!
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
            .mls(f.alice, &add_bob("alpha", "lan-chat-attachment/temp", "AAAA"))
            .unwrap();
        assert!(group(&f.hub.store.0, room_group).unwrap().is_some());
    }

    #[test]
    fn lan_dm_mls_group_works_across_rooms_persists_and_blocks_third_party() {
        let mut f = fixture();
        // Move Bob to a different room; DM MLS must still work across rooms!
        f.hub.clients.get_mut(&f.bob).unwrap().room = "beta".into();
        let (carol_tx, _carol_rx) = tokio::sync::mpsc::channel(8);
        let (carol_close, _carol_closed) = tokio::sync::oneshot::channel();
        let carol = Uuid::new_v4();
        f.hub.clients.insert(
            carol,
            test_peer("Carol", "C003", "c003", "alpha", carol_tx, carol_close, false),
        );
        f.hub.codes.insert("c003".into(), carol);

        let dm_group = "lan-chat-dm/alice:bob";
        f.hub
            .mls(
                f.alice,
                &Message {
                    kind: "mls.group.create".into(),
                    command_id: "dm-create".into(),
                    group_id: dm_group.into(),
                    ..Message::default()
                },
            )
            .unwrap();

        // Carol is not in alice:bob -> must be rejected!
        assert!(
            f.hub
                .mls(
                    carol,
                    &Message {
                        kind: "mls.group.sync".into(),
                        command_id: "dm-carol".into(),
                        group_id: dm_group.into(),
                        ..Message::default()
                    },
                )
                .is_err()
        );

        // Alice adds Bob to DM group even though Bob is in room "beta".
        f.hub
            .mls(
                f.alice,
                &Message {
                    kind: "mls.group.proposal".into(),
                    command_id: "dm-p1".into(),
                    group_id: dm_group.into(),
                    epoch: 1,
                    proposal_id: "dm-prop-1".into(),
                    action: "add".into(),
                    target_user_code: "bob".into(),
                    proposal: "AAAA".into(),
                    ..Message::default()
                },
            )
            .unwrap();
        f.hub
            .mls(
                f.alice,
                &Message {
                    kind: "mls.group.commit".into(),
                    command_id: "dm-c1".into(),
                    group_id: dm_group.into(),
                    epoch: 1,
                    proposal_id: "dm-prop-1".into(),
                    commit: "BBBB".into(),
                    ..Message::default()
                },
            )
            .unwrap();
        let welcome = "CCCC";
        f.hub
            .mls(
                f.alice,
                &Message {
                    kind: "mls.group.welcome".into(),
                    command_id: "dm-w1".into(),
                    group_id: dm_group.into(),
                    epoch: 1,
                    proposal_id: "dm-prop-1".into(),
                    target_user_code: "bob".into(),
                    welcome: welcome.into(),
                    welcome_digest: hash(welcome),
                    ..Message::default()
                },
            )
            .unwrap();

        // Age timestamps and run purge_expired -> persistent lan-chat-dm/% MUST survive!
        for table in ["mls_group_proposals", "mls_group_epochs", "mls_group_welcomes"] {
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
            .mls(f.alice, &add_bob("alpha", "lan-chat-attachment/temp2", "AAAA"))
            .unwrap();
        assert!(group(&f.hub.store.0, dm_group).unwrap().is_some());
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
