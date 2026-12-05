use std::collections::{HashMap, HashSet};

use anyhow::{Result, ensure};
use lan_chat_protocol::{
    LAN_DIRECTORY_PAGE, MAX_FRAME_BYTES, Message, ROOM_PASSWORD_MAX_BYTES, RoomInfo,
};
use uuid::Uuid;

#[cfg(test)]
use super::RoomLimits;
use super::{Hub, LOBBY, Peer, Room, store::password_hash, validate_room_name};
use crate::store::{Rejected, user_code};

/// Page size for `rooms_response` when the client asks for the paged directory and does not
/// specify a limit of its own.
const DEFAULT_DIRECTORY_PAGE: i64 = 100;

/// Returns the page of a legacy (unpaged) `rooms_response` that still fits one wire frame.
///
/// Serializing an oversized frame would fail and end the connection, so the directory is
/// truncated to the largest prefix that fits, always keeping at least one room. A client that
/// understands `has_more` can then page with `rooms_offset`; one that does not still gets a
/// usable directory instead of a dropped connection.
fn legacy_directory_page(mut details: Vec<RoomInfo>, room: &str) -> (Vec<RoomInfo>, bool) {
    let total = details.len();
    let fits = |page: &[RoomInfo]| {
        serde_json::to_vec(&Message {
            kind: "rooms_response".into(),
            room: room.into(),
            rooms: page.iter().map(|info| info.name.clone()).collect(),
            room_details: page.to_vec(),
            has_more: page.len() < total,
            ..Message::default()
        })
        .map(|frame| frame.len() <= MAX_FRAME_BYTES)
        .unwrap_or(false)
    };
    if total == 0 {
        return (details, false);
    }
    // Binary search the largest fitting prefix: the frame size grows with the page.
    let mut low = 1usize;
    let mut high = total;
    let mut best = 1usize;
    while low <= high {
        let middle = low + (high - low) / 2;
        if fits(&details[..middle]) {
            best = middle;
            low = middle + 1;
        } else {
            high = middle - 1;
        }
    }
    details.truncate(best);
    (details, best < total)
}

impl Room {
    pub(super) fn can_join(&self, peer: &Peer) -> bool {
        !self.private
            || peer.admin
            || self.owner == peer.identity.code
            || self.allowed.get(&peer.identity.code) == Some(&true)
    }

    pub(super) fn can_read(&self, name: &str, peer: &Peer) -> bool {
        self.can_join(peer)
            && (self.password_hash.is_none()
                || self.owner == peer.identity.code
                || peer.room == name)
    }

    fn can_administer(&self, peer: &Peer) -> bool {
        peer.admin || self.owner == peer.identity.code
    }

    pub(super) fn can_manage(&self, peer: &Peer) -> bool {
        self.can_administer(peer) || (peer.room_roles && self.admins.contains(&peer.identity.code))
    }
}

impl Hub {
    /// Whether this connection asked for the paged directory in the login handshake. Old clients
    /// never advertise it, so they keep getting the legacy one-shot frame.
    fn client_supports_directory_page(&self, id: Uuid) -> bool {
        self.clients
            .get(&id)
            .is_some_and(|peer| peer.capabilities.contains(LAN_DIRECTORY_PAGE))
    }

    pub(super) fn rooms(&mut self, id: Uuid, request: &Message) {
        let Some(peer) = self.clients.get(&id) else {
            return;
        };
        let mut details = self
            .rooms
            .iter()
            .filter(|(_, room)| room.can_join(peer))
            .map(|(name, room)| RoomInfo {
                name: name.clone(),
                owner_code: room.owner.clone(),
                private: room.private,
                can_manage: room.can_manage(peer),
                password_required: room.password_hash.is_some() && room.owner != peer.identity.code,
            })
            .collect::<Vec<_>>();
        details.sort_by(|first, second| first.name.cmp(&second.name));
        let total = details.len();
        let paged = peer.room_roles && self.client_supports_directory_page(id);
        let room = peer.room.clone();
        let wanted = if request.limit > 0 {
            request.limit
        } else {
            DEFAULT_DIRECTORY_PAGE
        };
        let (page, has_more) = if paged {
            let limit = wanted.clamp(1, DEFAULT_DIRECTORY_PAGE) as usize;
            let offset = (request.rooms_offset.max(0) as usize).min(total);
            let end = offset.saturating_add(limit).min(total);
            (details[offset..end].to_vec(), end < total)
        } else {
            // Legacy clients get one frame, and it must fit the wire limit or the write kills
            // the connection. Degrade to the largest prefix that fits and set `has_more`.
            legacy_directory_page(details, &room)
        };
        self.deliver(
            id,
            Message {
                kind: "rooms_response".into(),
                room,
                rooms: page.iter().map(|room| room.name.clone()).collect(),
                room_details: page,
                rooms_offset: request.rooms_offset.max(0),
                has_more,
                ..Message::default()
            },
        );
    }

    pub(super) fn create_room(&mut self, id: Uuid, request: &Message) -> Result<()> {
        validate_room_name(&request.room)?;
        ensure!(
            !self.rooms.contains_key(&request.room),
            Rejected("A channel with this name already exists")
        );
        // Bounds only block new rooms; an already over-quota directory keeps working.
        ensure!(
            self.rooms.len() < self.limits.max_rooms,
            Rejected("频道数量已达上限")
        );
        let owned = self
            .rooms
            .values()
            .filter(|room| room.owner == self.clients[&id].identity.code)
            .count();
        ensure!(
            owned < self.limits.max_rooms_per_user,
            Rejected("你创建的频道过多")
        );
        validate_password(&request.room_password)?;
        ensure!(
            request.room_password.is_empty() || request.private,
            Rejected("只有私有频道可以设置密码")
        );
        let owner = self.clients[&id].identity.code.clone();
        let hash = if request.room_password.is_empty() {
            None
        } else {
            Some(password_hash(&request.room_password)?)
        };
        let room = Room {
            owner: owner.clone(),
            private: request.private,
            allowed: HashMap::from([(owner, true)]),
            admins: HashSet::new(),
            password_hash: hash,
            generation: Uuid::new_v4(),
        };
        self.store.save_lan_room(&request.room, &room)?;
        self.rooms.insert(request.room.clone(), room);
        self.system(id, "", &format!("Channel #{} created", request.room));
        self.move_room(id, &request.room);
        self.confirm_room(id, request);
        Ok(())
    }

    pub(super) fn join_room(&mut self, id: Uuid, request: &Message) -> Result<()> {
        validate_room_name(&request.room)?;
        validate_password(&request.room_password)?;
        let room = self
            .rooms
            .get(&request.room)
            .ok_or(Rejected("Room not found. Create it first."))?;
        let peer = &self.clients[&id];
        ensure!(
            room.can_join(peer),
            Rejected("This is a private channel. Ask the owner for an invitation.")
        );
        if peer.room == request.room {
            if request.command_id.is_empty() {
                self.system(id, "", &format!("Already in room {}", request.room));
            }
        } else {
            if let Some(hash) = &room.password_hash
                && room.owner != peer.identity.code
            {
                ensure!(
                    bcrypt::verify(&request.room_password, hash)?,
                    Rejected("频道密码缺失或不正确")
                );
            }
            self.move_room(id, &request.room);
        }
        self.confirm_room(id, request);
        Ok(())
    }

    pub(super) fn leave_room(&mut self, id: Uuid) {
        if self.clients[&id].room == LOBBY {
            self.system(id, "", "Already in room lobby");
        } else {
            self.move_room(id, LOBBY);
        }
    }

    pub(super) fn room_action(&mut self, id: Uuid, request: &Message) -> Result<()> {
        let missing = Rejected("Channel not found or cannot be changed");
        ensure!(request.room != LOBBY, missing);
        let room = self.rooms.get(&request.room).ok_or(missing)?;
        let actor = &self.clients[&id];
        let administrator = room.can_administer(actor);
        let roles = actor.room_roles;
        ensure!(
            room.can_manage(actor),
            Rejected("Channel owner or administrator permission required")
        );

        if request.content == "delete" {
            ensure!(
                administrator,
                Rejected("Only the channel owner or host can delete this channel")
            );
            self.store.delete_lan_room(&request.room)?;
            let members = self.room_clients(&request.room);
            self.rooms.remove(&request.room);
            for member in members {
                self.evict_room_member(member);
                self.system(
                    member,
                    "",
                    &format!("Channel #{} was deleted", request.room),
                );
            }
            self.refresh_room_directories();
            if roles {
                self.confirm_room(id, request);
            }
            return Ok(());
        }

        let mut updated = room.clone();
        let mut target = None;
        let feedback = match request.content.as_str() {
            "set_password" => {
                ensure!(
                    roles && administrator && room.private,
                    Rejected("Only the channel owner or host can set a private channel password")
                );
                validate_password(&request.room_password)?;
                updated.password_hash = if request.room_password.is_empty() {
                    None
                } else {
                    Some(password_hash(&request.room_password)?)
                };
                "Channel password updated"
            }
            action @ ("invite" | "remove_member" | "grant_admin" | "revoke_admin") => {
                let code = user_code(&request.target_user_code)?;
                target = self.codes.get(&code).copied();
                match action {
                    "invite" => {
                        updated.allowed.insert(code, true);
                        "Member invited to"
                    }
                    "remove_member" => {
                        ensure!(
                            code != room.owner
                                && (administrator || !room.admins.contains(&code))
                                && !target.is_some_and(|target| self.clients[&target].admin),
                            Rejected("Cannot remove that channel member")
                        );
                        updated.allowed.remove(&code);
                        updated.admins.remove(&code);
                        "Member removed from"
                    }
                    "grant_admin" => {
                        ensure!(
                            roles
                                && administrator
                                && code != room.owner
                                && (!room.private || room.allowed.get(&code) == Some(&true)),
                            Rejected(
                                "Invite the member before granting channel administrator permissions"
                            )
                        );
                        updated.admins.insert(code);
                        "Channel administrator appointed in"
                    }
                    "revoke_admin" => {
                        ensure!(
                            roles && administrator,
                            Rejected(
                                "Only the channel owner or host can revoke channel administrator permissions"
                            )
                        );
                        updated.admins.remove(&code);
                        "Channel administrator revoked in"
                    }
                    _ => unreachable!("room action"),
                }
            }
            _ => return Err(Rejected("Unsupported room action").into()),
        };
        self.store.save_lan_room(&request.room, &updated)?;
        self.rooms.insert(request.room.clone(), updated);
        if let Some(target) = target {
            if request.content == "remove_member" && self.clients[&target].room == request.room {
                self.evict_room_member(target);
                self.system(
                    target,
                    "",
                    &format!("You were removed from #{}", request.room),
                );
            }
            if self.clients.contains_key(&target) {
                self.rooms(target, &Message::default());
            }
        }
        if request.content == "set_password" {
            self.refresh_room_directories();
        }
        self.system(id, "", &format!("{feedback} #{}", request.room));
        if roles {
            self.confirm_room(id, request);
        }
        Ok(())
    }

    fn refresh_room_directories(&mut self) {
        let clients: Vec<_> = self
            .clients
            .iter()
            .filter_map(|(id, peer)| peer.room_roles.then_some(*id))
            .collect();
        for id in clients {
            self.rooms(id, &Message::default());
        }
    }

    fn evict_room_member(&mut self, id: Uuid) {
        let Some(code) = self.clients.get(&id).map(|peer| peer.identity.code.clone()) else {
            return;
        };
        // Removal from a room invalidates that room's in-flight uploads, same as a leave.
        self.request_attachment_release(&code);
        let Some(peer) = self.clients.get_mut(&id) else {
            return;
        };
        peer.room = LOBBY.into();
        peer.attachment_session = Uuid::new_v4();
        if peer.room_roles {
            self.deliver(
                id,
                Message {
                    kind: "room_join".into(),
                    room: LOBBY.into(),
                    ..Message::default()
                },
            );
        }
    }

    fn move_room(&mut self, id: Uuid, room: &str) {
        let Some(peer) = self.clients.get(&id) else {
            return;
        };
        let old = peer.room.clone();
        let code = peer.identity.code.clone();
        let name = format!("{}#{}", peer.identity.username, peer.identity.display_code);
        self.room_system(&old, &format!("{name} left room {old}"));
        // Uploads are bound to one room and session; anything still in flight for the old room
        // is unusable after the move, so release the reservation instead of holding it for 24h.
        self.request_attachment_release(&code);
        if let Some(peer) = self.clients.get_mut(&id) {
            peer.room = room.into();
            peer.attachment_session = Uuid::new_v4();
            self.room_system(room, &format!("{name} joined room {room}"));
        }
    }

    #[cfg(test)]
    pub(super) fn evict_room_member_for_test(&mut self, id: Uuid) {
        self.evict_room_member(id);
    }

    #[cfg(test)]
    pub(super) fn move_room_for_test(&mut self, id: Uuid, room: &str) {
        self.move_room(id, room);
    }

    fn confirm_room(&mut self, id: Uuid, request: &Message) {
        if !request.command_id.is_empty() {
            self.deliver(
                id,
                Message {
                    kind: request.kind.clone(),
                    room: request.room.clone(),
                    command_id: request.command_id.clone(),
                    ..Message::default()
                },
            );
        }
    }
}

fn validate_password(password: &str) -> Result<()> {
    ensure!(
        password.is_empty()
            || (!password.trim().is_empty() && password.len() <= ROOM_PASSWORD_MAX_BYTES),
        Rejected("频道密码不能仅含空白，且最多 72 字节")
    );
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_peer(
    username: &str,
    display_code: &str,
    code: &str,
    room: &str,
    send: tokio::sync::mpsc::Sender<Message>,
    close: tokio::sync::oneshot::Sender<()>,
    admin: bool,
) -> Peer {
    Peer {
        identity: crate::store::Identity {
            username: username.into(),
            display_code: display_code.into(),
            code: code.into(),
        },
        room: room.into(),
        admin,
        room_roles: true,
        muted: false,
        device_bound: true,
        login_floor: 0,
        attachment_session: Uuid::new_v4(),
        send,
        close,
        capabilities: HashSet::new(),
    }
}

#[cfg(test)]
pub(crate) fn test_hub(root: &std::path::Path) -> Result<Hub> {
    let store = crate::store::Store::open_lan(&root.join("chat.db"))?;
    let (history, _jobs) = tokio::sync::mpsc::channel(64);
    let (attachments, _attachment_jobs) = tokio::sync::mpsc::channel(64);
    let mut rooms = store.lan_rooms()?;
    rooms.insert(
        LOBBY.into(),
        Room {
            owner: String::new(),
            private: false,
            allowed: HashMap::new(),
            admins: HashSet::new(),
            password_hash: None,
            generation: Uuid::new_v4(),
        },
    );
    Ok(Hub {
        store,
        attachments,
        clients: HashMap::new(),
        codes: HashMap::new(),
        rooms,
        pending: HashMap::new(),
        join: super::approval::JoinPolicy::new(std::time::Instant::now(), true),
        last_message: 0,
        history,
        limits: RoomLimits::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admission::{AdmissionControl, AdmissionLimits};
    use crate::lan::Server;
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };
    use tokio::sync::Semaphore;

    #[test]
    fn poisoned_hub_lock_recovers() {
        let root = std::env::temp_dir().join(format!("lan-hub-lock-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let hub = test_hub(&root).unwrap();
        let server = Arc::new(Server {
            hub: Mutex::new(hub),
            admin_code: String::new(),
            host_token: None,
            admission: Arc::new(AdmissionControl::new(AdmissionLimits {
                global: 1,
                per_source: 1,
                ipv6_prefix: 64,
            })),
            device_auth: crate::lan::connection::DeviceAuth::new(Default::default()),
            join_failures: crate::lan::join_limiter(64),
            sessions: Arc::new(Semaphore::new(1)),
            tls_handshake_timeout: Duration::from_secs(5),
            login_frame_timeout: Duration::from_secs(8),
        });

        let poisoned = std::panic::catch_unwind(|| {
            let _guard = server.hub.lock().unwrap();
            panic!("intentional test poison");
        });
        assert!(poisoned.is_err());
        assert!(server.lock_hub().clients.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn lan_directory_paginates_and_legacy_frame_stays_bounded() {
        let root = std::env::temp_dir().join(format!("lan-room-page-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut hub = test_hub(&root).unwrap();
        let id = Uuid::new_v4();
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        let (close_tx, _close_rx) = tokio::sync::oneshot::channel();
        let mut peer = test_peer("Owner", "OWNER1", "owner", LOBBY, tx, close_tx, true);
        peer.capabilities.insert(LAN_DIRECTORY_PAGE.into());
        hub.clients.insert(id, peer);
        for index in 0..250 {
            let name = format!("room-{index:03}");
            hub.rooms.insert(
                name,
                Room {
                    owner: "owner".into(),
                    private: false,
                    allowed: HashMap::from([("owner".into(), true)]),
                    admins: HashSet::new(),
                    password_hash: None,
                    generation: Uuid::new_v4(),
                },
            );
        }

        hub.rooms(
            id,
            &Message {
                limit: 100,
                rooms_offset: 0,
                ..Message::default()
            },
        );
        let first = rx.try_recv().unwrap();
        assert_eq!(first.room_details.len(), 100);
        assert!(first.has_more);

        hub.rooms(
            id,
            &Message {
                limit: 100,
                rooms_offset: 100,
                ..Message::default()
            },
        );
        let second = rx.try_recv().unwrap();
        assert_eq!(second.room_details.len(), 100);
        assert!(second.has_more);

        hub.rooms(
            id,
            &Message {
                limit: 100,
                rooms_offset: 200,
                ..Message::default()
            },
        );
        // 250 created rooms plus the lobby itself: offset 200 leaves 51.
        let third = rx.try_recv().unwrap();
        assert_eq!(third.room_details.len(), 51);
        assert!(!third.has_more);

        // A legacy client (no capability) still gets a frame within the wire limit and is told
        // there is more, instead of an oversized frame that would end the connection.
        for index in 0..600 {
            let name = format!("long-room-{index:04}-padded-name-x");
            hub.rooms.insert(
                name,
                Room {
                    owner: "owner".into(),
                    private: false,
                    allowed: HashMap::from([("owner".into(), true)]),
                    admins: HashSet::new(),
                    password_hash: None,
                    generation: Uuid::new_v4(),
                },
            );
        }
        hub.clients.get_mut(&id).unwrap().capabilities.clear();
        hub.rooms(id, &Message::default());
        let legacy = rx.try_recv().unwrap();
        assert!(serde_json::to_vec(&legacy).unwrap().len() <= MAX_FRAME_BYTES);
        assert!(legacy.has_more, "a truncated legacy directory must say so");
        assert!(!legacy.room_details.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn lan_room_creation_respects_global_and_per_user_limits() {
        let root = std::env::temp_dir().join(format!("lan-room-limits-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut hub = test_hub(&root).unwrap();
        hub.limits = RoomLimits {
            max_rooms: 10,
            max_rooms_per_user: 1,
        };
        let id = Uuid::new_v4();
        let (tx, _rx) = tokio::sync::mpsc::channel(16);
        let (close_tx, _close_rx) = tokio::sync::oneshot::channel();
        hub.clients.insert(
            id,
            test_peer("Owner", "OWNER1", "owner", LOBBY, tx, close_tx, true),
        );

        let create = |room: &str| Message {
            kind: "room_create".into(),
            room: room.into(),
            command_id: Uuid::new_v4().to_string(),
            ..Message::default()
        };
        // First room is allowed; a second by the same user trips the per-user cap (lobby
        // itself is not owned by this user).
        hub.create_room(id, &create("alpha")).unwrap();
        let error = hub.create_room(id, &create("beta")).unwrap_err();
        assert!(
            format!("{error:#}").contains("你创建的频道过多"),
            "unexpected rejection: {error:#}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn queue_full_remove_member_does_not_panic_or_poison_hub() {
        let root = std::env::temp_dir().join(format!("lan-hub-remove-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut hub = test_hub(&root).unwrap();
        let owner_id = Uuid::new_v4();
        let target_id = Uuid::new_v4();
        let (target_tx, _target_rx) = tokio::sync::mpsc::channel(256);
        for _ in 0..256 {
            target_tx.try_send(Message::default()).unwrap();
        }
        let (owner_tx, _owner_rx) = tokio::sync::mpsc::channel(256);
        let (close_tx, _close_rx) = tokio::sync::oneshot::channel();
        let (target_close_tx, _target_close_rx) = tokio::sync::oneshot::channel();
        hub.clients.insert(
            owner_id,
            test_peer("Owner", "OWNER1", "owner", LOBBY, owner_tx, close_tx, true),
        );
        hub.clients.insert(
            target_id,
            test_peer(
                "Target",
                "TARGET1",
                "target",
                LOBBY,
                target_tx,
                target_close_tx,
                false,
            ),
        );
        hub.codes.insert("owner".into(), owner_id);
        hub.codes.insert("target".into(), target_id);
        hub.rooms.insert(
            "room".into(),
            Room {
                owner: "owner".into(),
                private: false,
                allowed: HashMap::from([("owner".into(), true), ("target".into(), true)]),
                admins: HashSet::new(),
                password_hash: None,
                generation: Uuid::new_v4(),
            },
        );
        hub.clients.get_mut(&target_id).unwrap().room = "room".into();

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            hub.room_action(
                owner_id,
                &Message {
                    kind: "room_action".into(),
                    room: "room".into(),
                    target_user_code: "target".into(),
                    content: "remove_member".into(),
                    ..Message::default()
                },
            )
        }));
        let result = result.expect("room action panicked");
        assert!(result.is_ok(), "room action failed: {result:?}");
        assert!(!hub.clients.contains_key(&target_id));
        assert!(hub.clients.contains_key(&owner_id));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn chinese_and_unicode_room_names_are_validated_safely() {
        let root = std::env::temp_dir().join(format!("lan-hub-cn-room-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut hub = test_hub(&root).unwrap();
        let id = Uuid::new_v4();
        let (tx, _rx) = tokio::sync::mpsc::channel(32);
        let (close_tx, _close_rx) = tokio::sync::oneshot::channel();
        hub.clients.insert(
            id,
            test_peer("Owner", "OWNER1", "owner", LOBBY, tx, close_tx, true),
        );

        let create = |room: &str| Message {
            kind: "room_create".into(),
            room: room.into(),
            command_id: Uuid::new_v4().to_string(),
            ..Message::default()
        };

        for valid in ["产品讨论", "设计-1组", "release_2026"] {
            hub.create_room(id, &create(valid))
                .unwrap_or_else(|error| panic!("expected '{valid}' to succeed: {error:#}"));
            assert!(hub.rooms.contains_key(valid));
        }

        let too_many_chars = "中".repeat(33);
        let too_many_bytes = "😀".repeat(25); // 25 chars, 100 UTF-8 bytes (> 96)
        for invalid in [
            "",
            "   ",
            "产品 讨论",
            "a/b",
            "a\\b",
            "a:b",
            "a*b",
            "a?b",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "room\nname",
            " leading",
            too_many_chars.as_str(),
            too_many_bytes.as_str(),
        ] {
            let err = hub.create_room(id, &create(invalid)).unwrap_err();
            assert!(
                format!("{err:#}").contains("Invalid room name"),
                "expected '{invalid}' to fail with Invalid room name, got {err:#}"
            );
        }

        let _ = std::fs::remove_dir_all(root);
    }
}
