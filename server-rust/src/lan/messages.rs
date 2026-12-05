use anyhow::{Context, Result, bail, ensure};
use lan_chat_protocol::{
    MAX_COMMAND_ID_BYTES, MAX_FRAME_BYTES, MAX_MESSAGE_ID_BYTES, Message,
    is_legacy_generated_message_id,
};
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::Hub;
use crate::store::{Rejected, conversation, now, user_code};

impl Hub {
    pub(super) fn command(&mut self, id: Uuid, request: &Message) -> Result<()> {
        if !self.clients.contains_key(&id) {
            return Ok(());
        }
        ensure!(
            request.command_id.len() <= MAX_COMMAND_ID_BYTES,
            Rejected("Command ID is too large")
        );
        match request.kind.as_str() {
            "chat" | "private_chat" => self.chat(id, request)?,
            "users_request" => self.users(id),
            "rooms_request" => self.rooms(id, request),
            "room_create" => self.create_room(id, request)?,
            "room_join" => self.join_room(id, request)?,
            "room_leave" => self.leave_room(id),
            "room_action" => self.room_action(id, request)?,
            "admin_action" => self.admin_action(id, request)?,
            "history_request" => self.history(id, request)?,
            "attachment.init"
            | "attachment.chunk"
            | "attachment.resume"
            | "attachment.commit"
            | "attachment.download" => {
                self.attachment(id, request)?;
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
                self.mls(id, request)?;
            }
            "dm_contacts" | "dm_lookup" | "dm_received" | "dm_ack_batch" | "dm_image_chunk"
            | "dm_image_get" | "dm_push_register" | "dm_edit" | "dm_file_init"
            | "dm_file_chunk" | "dm_file_commit" | "dm_file_get" | "friend_list"
            | "friend_request" | "friend_respond" | "profile_get" | "profile_save"
            | "group_list" | "group_create" | "group_detail" | "group_send" | "group_history"
            | "group_leave" | "group_dissolve" => bail!(Rejected("此命令需要在线版服务器")),
            _ => bail!(Rejected("Unsupported message type")),
        }
        Ok(())
    }

    fn admin_action(&mut self, id: Uuid, request: &Message) -> Result<()> {
        if request.content == "recall" {
            return self.recall(id, request);
        }
        ensure!(
            self.clients[&id].admin,
            Rejected("Administrator permission required")
        );
        if matches!(
            request.content.as_str(),
            "approve_connection" | "deny_connection"
        ) {
            let approval = self
                .pending
                .remove(&request.message_id)
                .ok_or(Rejected("Connection request is no longer pending"))?;
            let approved = request.content == "approve_connection";
            self.approval_result(
                approval.display,
                if approved { "approved" } else { "denied" },
                &request.command_id,
            );
            let _ = approval.decision.send(approved);
            return Ok(());
        }
        if self.join_action(id, request)? {
            return Ok(());
        }

        let target = self
            .codes
            .get(&user_code(&request.target_user_code)?)
            .copied()
            .filter(|target| *target != id)
            .ok_or(Rejected("Target user not found"))?;
        let peer = self.clients.get_mut(&target).expect("active client");
        let name = format!("{}#{}", peer.identity.username, peer.identity.display_code);
        match request.content.as_str() {
            "kick" => {
                self.store.reset_lan_device(&peer.identity.code)?;
                self.system(target, "", "You were kicked by the administrator");
                self.remove(target, false);
                self.system(id, "", &format!("{name} was kicked"));
            }
            "mute" => {
                let muted = !peer.muted;
                self.store.set_lan_muted(&peer.identity.code, muted)?;
                peer.muted = muted;
                let status = if muted { "muted" } else { "unmuted" };
                self.system(
                    target,
                    "",
                    &format!("You were {status} by the administrator"),
                );
                self.system(id, "", &format!("{name} is {status}"));
                if self.clients.get(&id).is_some_and(|peer| peer.room_roles)
                    && !request.command_id.is_empty()
                {
                    self.deliver(
                        id,
                        Message {
                            kind: "admin_action".into(),
                            command_id: request.command_id.clone(),
                            ..Message::default()
                        },
                    );
                }
            }
            _ => bail!(Rejected("Unsupported administrator action")),
        }
        Ok(())
    }

    fn chat(&mut self, id: Uuid, request: &Message) -> Result<()> {
        let sender = &self.clients[&id];
        let private = request.kind == "private_chat";
        // Mute is a property of the sender, not of the channel: a muted member must not be able
        // to keep talking in private to the very people they were muted away from.
        ensure!(!sender.muted, Rejected("You are muted"));
        ensure!(
            match &request.crypto {
                Some(value) => value
                    .as_object()
                    .is_some_and(|envelope| !envelope.is_empty()),
                None => !request.content.is_empty(),
            },
            if private {
                Rejected("Invalid private chat content")
            } else {
                Rejected("Invalid chat content")
            }
        );
        let author = sender.identity.code.clone();
        let (kind, key, target, target_code, room) = if private {
            let code = user_code(&request.target_user_code)?;
            let target = self.codes.get(&code).copied();
            if target.is_none() && code != author {
                let known: bool = self.store.0.query_row(
                    "SELECT EXISTS(SELECT 1 FROM accounts WHERE normalized_code=?)",
                    [&code],
                    |row| row.get(0),
                )?;
                ensure!(known, Rejected("Target user not found"));
            }
            (
                "private",
                conversation(&author, &code),
                target,
                code,
                String::new(),
            )
        } else {
            (
                "room",
                sender.room.clone(),
                None,
                String::new(),
                sender.room.clone(),
            )
        };
        let supplied = !request.message_id.is_empty();
        if supplied {
            ensure!(
                request.message_id.len() <= MAX_MESSAGE_ID_BYTES
                    && request.message_id.bytes().all(|byte| byte.is_ascii_graphic()),
                Rejected("Invalid message ID")
            );
        }
        let tracked = supplied && !is_legacy_generated_message_id(&request.message_id);
        let message_id = if supplied {
            request.message_id.clone()
        } else {
            self.last_message = self
                .last_message
                .checked_add(1)
                .context("消息编号超出范围")?;
            self.last_message.to_string()
        };
        let mut message = Message {
            kind: request.kind.clone(),
            message_id,
            command_id: if private {
                String::new()
            } else {
                request.command_id.clone()
            },
            username: sender.identity.username.clone(),
            user_code: sender.identity.display_code.clone(),
            room,
            target_user_code: target_code.clone(),
            content: if request
                .crypto
                .as_ref()
                .and_then(|v| v.get("alg"))
                .and_then(|v| v.as_str())
                == Some("mls-text-v1")
            {
                String::new()
            } else {
                request.content.clone()
            },
            crypto: request.crypto.clone(),
            created_at: now(),
            delivery_state: "sent".into(),
            ..Message::default()
        };
        ensure!(
            serde_json::to_vec(&message)?.len() <= MAX_FRAME_BYTES,
            Rejected("Message is too large")
        );
        if !self.store.insert_lan_chat(
            &message,
            kind,
            &key,
            &author,
            &target_code,
            private && target.is_none(),
        )? {
            if tracked {
                let delivery: String = self.store.0.query_row(
                    "SELECT delivery_state FROM chat_messages WHERE sender_code=? AND conversation_key=? AND message_id=?",
                    params![author, key, message.message_id],
                    |row| row.get(0),
                )?;
                self.receipt(id, &message.message_id, &delivery);
            }
            return Ok(());
        }

        if !tracked {
            message.created_at.clear();
            message.delivery_state.clear();
        }
        let delivered = if private {
            if let Some(target) = target {
                message.target_user_code = self.clients[&target].identity.display_code.clone();
            } else if target_code == author {
                message.target_user_code = self.clients[&id].identity.display_code.clone();
            }
            if self.deliver(id, message.clone()) {
                if target_code == author || target == Some(id) {
                    true
                } else if let Some(target) = target {
                    self.deliver(target, message.clone())
                } else {
                    self.system(id, "", "Private message saved for offline user");
                    false
                }
            } else {
                false
            }
        } else {
            let mut delivered = false;
            for peer in self.room_clients(&message.room) {
                if self.deliver(peer, message.clone()) && peer != id {
                    delivered = true;
                }
            }
            delivered
        };

        if delivered && (tracked || private) {
            self.store.0.execute(
                "UPDATE chat_messages SET delivery_state='delivered'
                 WHERE sender_code=? AND conversation_key=? AND message_id=?",
                params![author, key, message.message_id],
            )?;
        }
        if tracked {
            self.receipt(
                id,
                &message.message_id,
                if delivered { "delivered" } else { "sent" },
            );
        }
        Ok(())
    }

    fn receipt(&mut self, id: Uuid, message_id: &str, state: &str) {
        self.deliver(
            id,
            Message {
                kind: "delivery_receipt".into(),
                message_id: message_id.into(),
                delivery_state: state.into(),
                content: state.into(),
                ..Message::default()
            },
        );
    }

    fn recall(&mut self, id: Uuid, request: &Message) -> Result<()> {
        let sender = &self.clients[&id];
        let tx = self.store.0.transaction()?;
        let (row, author, room, target, recalled): (i64, String, String, String, bool) = tx.query_row(
            "SELECT id,sender_code,COALESCE(room,''),COALESCE(target_code,''),recalled FROM chat_messages
             WHERE message_id=?1 ORDER BY sender_code=?2 DESC, conversation_key=?3 DESC, id DESC LIMIT 1",
            params![request.message_id, sender.identity.code, sender.room],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        ).optional()?.ok_or(Rejected("Message not found"))?;
        ensure!(!recalled, Rejected("Message already recalled"));
        ensure!(
            sender.admin
                || sender.identity.code == author
                || (sender.room_roles
                    && target.is_empty()
                    && sender.room == room
                    && self
                        .rooms
                        .get(&room)
                        .is_some_and(|channel| channel.can_manage(sender))),
            Rejected("Only the message author or an administrator can recall this message")
        );
        tx.execute("UPDATE chat_messages SET recalled=1 WHERE id=?", [row])?;
        tx.execute(
            "DELETE FROM offline_messages WHERE message_id=? AND lower(sender_code)=? AND target_code=?",
            params![request.message_id, author, target],
        )?;
        tx.commit()?;
        let peers = if target.is_empty() {
            self.room_clients(&room)
        } else if author == target {
            self.codes.get(&author).copied().into_iter().collect()
        } else {
            [&author, &target]
                .into_iter()
                .filter_map(|code| self.codes.get(code).copied())
                .collect()
        };
        let recalled = Message {
            kind: "message_recalled".into(),
            message_id: request.message_id.clone(),
            command_id: request.command_id.clone(),
            user_code: author.clone(),
            ..Message::default()
        };
        for peer in peers {
            self.deliver(peer, recalled.clone());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        LOBBY,
        rooms::{test_hub, test_peer},
    };
    use super::*;
    use tokio::sync::mpsc::{Receiver, channel};

    fn join(hub: &mut Hub, name: &str, code: &str, room: &str) -> (Uuid, Receiver<Message>) {
        let id = Uuid::new_v4();
        let (tx, rx) = channel(16);
        let (close, _closed) = tokio::sync::oneshot::channel();
        let peer = test_peer(
            name,
            code,
            &code.to_ascii_lowercase(),
            room,
            tx,
            close,
            false,
        );
        hub.clients.insert(id, peer);
        (id, rx)
    }

    fn chat(message_id: &str, content: &str) -> Message {
        Message {
            kind: "chat".into(),
            message_id: message_id.into(),
            content: content.into(),
            ..Message::default()
        }
    }

    fn recall(message_id: &str) -> Message {
        Message {
            kind: "admin_action".into(),
            content: "recall".into(),
            message_id: message_id.into(),
            ..Message::default()
        }
    }

    fn stored(hub: &Hub, message_id: &str) -> Vec<(String, String, bool)> {
        let mut statement = hub
            .store
            .0
            .prepare("SELECT sender_code,content,recalled FROM chat_messages WHERE message_id=? ORDER BY id")
            .unwrap();
        statement
            .query_map([message_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn another_sender_cannot_reuse_a_message_id() {
        let root = std::env::temp_dir().join(format!("lan-s1-reuse-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut hub = test_hub(&root).unwrap();
        let (alice, _alice_rx) = join(&mut hub, "Alice", "ALICE1", LOBBY);
        let (bob, _bob_rx) = join(&mut hub, "Bob", "BOB001", LOBBY);

        hub.command(alice, &chat("shared-id", "original")).unwrap();
        let error = hub
            .command(bob, &chat("shared-id", "overwrite"))
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<Rejected>().unwrap().0,
            "Message ID is already used by another sender"
        );
        assert_eq!(
            stored(&hub, "shared-id"),
            [("alice1".into(), "original".into(), false)]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn recall_only_matches_the_requesters_own_message() {
        let root = std::env::temp_dir().join(format!("lan-s1-recall-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut hub = test_hub(&root).unwrap();
        let (alice, mut alice_rx) = join(&mut hub, "Alice", "ALICE1", LOBBY);
        let (bob, _bob_rx) = join(&mut hub, "Bob", "BOB001", "side");
        let (carol, _carol_rx) = join(&mut hub, "Carol", "CAROL1", LOBBY);

        // The same ID in two different rooms is allowed; each author owns their own row.
        hub.command(alice, &chat("shared-id", "alice text"))
            .unwrap();
        hub.command(bob, &chat("shared-id", "bob text")).unwrap();
        while alice_rx.try_recv().is_ok() {}

        let error = hub.command(carol, &recall("shared-id")).unwrap_err();
        assert!(error.downcast_ref::<Rejected>().is_some());
        assert!(stored(&hub, "shared-id").iter().all(|row| !row.2));

        hub.command(bob, &recall("shared-id")).unwrap();
        assert_eq!(
            stored(&hub, "shared-id"),
            [
                ("alice1".into(), "alice text".into(), false),
                ("bob001".into(), "bob text".into(), true)
            ]
        );

        hub.command(alice, &recall("shared-id")).unwrap();
        assert!(stored(&hub, "shared-id").iter().all(|row| row.2));
        let event = alice_rx.try_recv().unwrap();
        assert_eq!(event.kind, "message_recalled");
        assert_eq!(event.user_code, "alice1");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_muted_member_cannot_private_chat_either() {
        let root = std::env::temp_dir().join(format!("lan-s1-mute-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut hub = test_hub(&root).unwrap();
        let (alice, _alice_rx) = join(&mut hub, "Alice", "ALICE1", LOBBY);
        let (_bob, mut bob_rx) = join(&mut hub, "Bob", "BOB001", LOBBY);
        hub.clients.get_mut(&alice).unwrap().muted = true;

        let private = Message {
            kind: "private_chat".into(),
            target_user_code: "BOB001".into(),
            content: "mute does not apply to private chat".into(),
            ..Message::default()
        };
        let error = hub.command(alice, &private).unwrap_err();
        assert_eq!(error.downcast_ref::<Rejected>().unwrap().0, "You are muted");
        assert!(bob_rx.try_recv().is_err(), "a muted sender reached Bob");
        assert!(stored(&hub, &private.message_id).is_empty());

        let room = hub
            .command(alice, &chat("room-message", "hello"))
            .unwrap_err();
        assert_eq!(room.downcast_ref::<Rejected>().unwrap().0, "You are muted");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn duplicate_client_message_id_is_stored_and_broadcast_once_on_lan() {
        let root = std::env::temp_dir().join(format!("lan-dedup-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut hub = test_hub(&root).unwrap();
        let (alice, mut alice_rx) = join(&mut hub, "Alice", "ALICE1", LOBBY);
        let (_bob, mut bob_rx) = join(&mut hub, "Bob", "BOB001", LOBBY);

        let id = Uuid::new_v4().to_string();
        hub.command(alice, &chat(&id, "弱网重发测试")).unwrap();
        let mut bob_messages = Vec::new();
        while let Ok(msg) = bob_rx.try_recv() {
            if msg.kind == "chat" {
                bob_messages.push(msg);
            }
        }
        assert_eq!(bob_messages.len(), 1);
        while alice_rx.try_recv().is_ok() {}

        // Resending the exact same client message_id must not double-store or double-broadcast.
        hub.command(alice, &chat(&id, "弱网重发测试")).unwrap();
        assert!(
            bob_rx.try_recv().is_err(),
            "resent message_id must not be broadcast a second time"
        );
        let receipt = alice_rx
            .try_recv()
            .expect("sender still receives idempotent delivery receipt");
        assert_eq!(receipt.kind, "delivery_receipt");
        assert_eq!(receipt.message_id, id);
        assert_eq!(stored(&hub, &id).len(), 1);

        // Overlong or whitespace message_id is rejected cleanly.
        let bad_id = "x".repeat(MAX_MESSAGE_ID_BYTES + 1);
        assert!(hub.command(alice, &chat(&bad_id, "too long id")).is_err());
        assert!(hub.command(alice, &chat("bad id", "whitespace")).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn private_chat_passes_through_mls_crypto_and_supports_self_file_helper() {
        let root = std::env::temp_dir().join(format!("lan-dm-e2ee-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut hub = test_hub(&root).unwrap();
        let (alice, mut alice_rx) = join(&mut hub, "Alice", "ALICE1", LOBBY);
        let (bob, mut bob_rx) = join(&mut hub, "Bob", "BOB001", "other-room");
        hub.codes.insert("alice1".into(), alice);
        hub.codes.insert("bob001".into(), bob);

        let e2ee_dm = Message {
            kind: "private_chat".into(),
            message_id: "dm-e2ee-1".into(),
            target_user_code: "BOB001".into(),
            content: "should-be-cleared-by-server".into(),
            crypto: Some(serde_json::json!({
                "v": 1,
                "alg": "mls-text-v1",
                "group_id": "lan-chat-dm/alice1:bob001",
                "epoch": 1,
                "ciphertext": "ZW5jcnlwdGVkLWRt"
            })),
            ..Message::default()
        };
        hub.command(alice, &e2ee_dm).unwrap();

        let received = bob_rx.try_recv().expect("Bob must receive encrypted DM");
        assert_eq!(received.kind, "private_chat");
        assert!(
            received.content.is_empty(),
            "mls-text-v1 private_chat must strip plaintext content"
        );
        let crypto = received.crypto.expect("crypto envelope must pass through");
        assert_eq!(crypto["alg"], "mls-text-v1");
        assert_eq!(crypto["ciphertext"], "ZW5jcnlwdGVkLWRt");

        let (stored_content, stored_crypto): (String, Option<String>) = hub
            .store
            .0
            .query_row(
                "SELECT content, crypto_json FROM chat_messages WHERE kind='private' AND message_id='dm-e2ee-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(stored_content.is_empty());
        assert!(stored_crypto.unwrap().contains("ZW5jcnlwdGVkLWRt"));

        // Drain Alice's queue, then send a self-chat message (文件传输助手).
        while alice_rx.try_recv().is_ok() {}
        let self_dm = Message {
            kind: "private_chat".into(),
            message_id: "dm-self-1".into(),
            target_user_code: "ALICE1".into(),
            content: "备忘录与文件传输助手".into(),
            ..Message::default()
        };
        hub.command(alice, &self_dm).unwrap();
        let mut self_msgs = Vec::new();
        while let Ok(msg) = alice_rx.try_recv() {
            if msg.kind == "private_chat" {
                self_msgs.push(msg);
            }
        }
        assert_eq!(
            self_msgs.len(),
            1,
            "self-chat must be delivered exactly once to the sender"
        );
        assert_eq!(self_msgs[0].content, "备忘录与文件传输助手");

        let _ = std::fs::remove_dir_all(root);
    }
}
