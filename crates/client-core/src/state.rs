use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
};

use chrono::{DateTime, Local};
use lan_chat_protocol::{
    Message, OnlineGroup, OnlineProfile, OnlineUser, RECALLED_MESSAGE, RoomInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{Edition, discovery::Discovered, session::Session, transfers::is_bot_peer};

pub const FILE_HELPER_TITLE: &str = "我的设备 · 文件传输助手";

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConnectionForm {
    pub server_ip: String,
    pub server_port: u16,
    pub username: String,
    pub user_code: String,
    pub ca_file: PathBuf,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tls_server_name: String,
}

impl Default for ConnectionForm {
    fn default() -> Self {
        Self {
            server_ip: "127.0.0.1".into(),
            server_port: 8888,
            username: String::new(),
            user_code: String::new(),
            ca_file: PathBuf::new(),
            tls_server_name: String::new(),
        }
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub kind: &'static str,
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub user_code: String,
    #[serde(skip_serializing_if = "is_false")]
    pub is_bot: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub bot_type: String,
}

impl Conversation {
    pub fn room(room: &str) -> Self {
        Self {
            kind: "room",
            id: room.into(),
            title: room.into(),
            user_code: String::new(),
            is_bot: false,
            bot_type: String::new(),
        }
    }

    pub fn dm(code: &str, name: &str) -> Self {
        Self {
            kind: "dm",
            id: code.to_ascii_lowercase(),
            title: name.into(),
            user_code: code.into(),
            is_bot: false,
            bot_type: String::new(),
        }
    }

    pub fn dm_bot(code: &str, name: &str, is_bot: bool, bot_type: &str) -> Self {
        Self {
            kind: "dm",
            id: code.to_ascii_lowercase(),
            title: name.into(),
            user_code: code.into(),
            is_bot,
            bot_type: bot_type.into(),
        }
    }

    pub fn group(id: &str, name: &str) -> Self {
        Self {
            kind: "group",
            id: id.into(),
            title: name.into(),
            user_code: String::new(),
            is_bot: false,
            bot_type: String::new(),
        }
    }

    pub fn key(&self) -> String {
        format!("{}:{}", self.kind, self.id)
    }

    pub fn history(&self, query: &str) -> Message {
        Message {
            kind: if self.kind == "group" {
                "group_history"
            } else {
                "history_request"
            }
            .into(),
            search_query: query.into(),
            limit: 100,
            private: self.kind == "dm",
            room: if self.kind == "room" {
                self.id.clone()
            } else {
                String::new()
            },
            target_user_code: self.user_code.clone(),
            group_id: if self.kind == "group" {
                self.id.clone()
            } else {
                String::new()
            },
            ..Message::default()
        }
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub message_id: String,
    pub display_name: String,
    pub user_code: String,
    pub time: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub created_at: String,
    pub content: String,
    pub self_message: bool,
    pub system_message: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub delivery_state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_size: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub image_peer: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub image_group: String,
    #[serde(skip_serializing_if = "is_false")]
    pub is_bot: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub bot_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub bot_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reasoning_content: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stream_state: String,
    #[serde(skip_serializing_if = "is_false")]
    pub ephemeral: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm_card: Option<Value>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reply_to_message_id: String,
    #[serde(skip)]
    pub revision: i64,
}

pub struct State {
    pub edition: Edition,
    pub is_local_host: bool,
    pub host_port_busy: bool,
    pub saved: ConnectionForm,
    pub saved_online: ConnectionForm,
    pub saved_lan: ConnectionForm,
    pub session: Option<Session>,
    pub generation: Option<Uuid>,
    pub phase: &'static str,
    pub status: &'static str,
    pub last_error: Option<Value>,
    pub reconnect: u32,
    pub identity: Message,
    pub active: Option<Conversation>,
    pub rooms: Vec<RoomInfo>,
    /// 已加载的频道目录条数，同时作为下一页请求的 `rooms_offset`。
    pub rooms_offset: i64,
    /// 服务端还有下一页频道目录；旧服务端一次给全，恒为 false。
    pub rooms_has_more: bool,
    /// 频道目录下一页正在请求中。
    pub rooms_loading: bool,
    pub members: Vec<OnlineUser>,
    pub direct: BTreeMap<String, Conversation>,
    pub groups: BTreeMap<String, OnlineGroup>,
    pub group_members: Vec<OnlineProfile>,
    pub friends: Vec<OnlineProfile>,
    pub group_before: HashMap<String, String>,
    pub histories: HashMap<String, Vec<Row>>,
    pub unread: HashMap<String, usize>,
    pub approvals: HashMap<String, Message>,
    /// 房主最近一次收到的 `join_code_state` 和收到的时刻；非房主永远为空。
    pub join: Option<(Message, std::time::Instant)>,
    pub hidden: HashSet<String>,
    pub outgoing: HashMap<String, Message>,
    pub room_commands: HashSet<String>,
    pub query: String,
    pub search: Vec<Row>,
    pub search_before: Option<String>,
    pub search_request: Option<(String, bool)>,
    pub logging: bool,
    pub performance: String,
    pub scan: Option<Uuid>,
    pub discovered: crate::discovery::DiscoveryState,
}

impl State {
    pub fn new(edition: Edition, saved: ConnectionForm) -> Self {
        let mut saved_online = ConnectionForm::default();
        saved_online.server_ip.clear();
        let mut saved_lan = ConnectionForm::default();
        match edition {
            Edition::Online => saved_online = saved.clone(),
            Edition::Lan => saved_lan = saved.clone(),
        }
        Self {
            edition,
            is_local_host: false,
            host_port_busy: false,
            saved,
            saved_online,
            saved_lan,
            session: None,
            generation: None,
            phase: "idle",
            status: "未连接",
            last_error: None,
            reconnect: 0,
            identity: Message::default(),
            active: (edition == Edition::Lan).then(|| Conversation::room("lobby")),
            rooms: Vec::new(),
            rooms_offset: 0,
            rooms_has_more: false,
            rooms_loading: false,
            members: Vec::new(),
            direct: BTreeMap::new(),
            groups: BTreeMap::new(),
            group_members: Vec::new(),
            friends: Vec::new(),
            group_before: HashMap::new(),
            histories: HashMap::new(),
            unread: HashMap::new(),
            approvals: HashMap::new(),
            join: None,
            hidden: HashSet::new(),
            outgoing: HashMap::new(),
            room_commands: HashSet::new(),
            query: String::new(),
            search: Vec::new(),
            search_before: None,
            search_request: None,
            logging: false,
            performance: "Automatic".into(),
            scan: None,
            discovered: crate::discovery::DiscoveryState::default(),
        }
    }

    /// 指定信任证书目录；发现得到的房主证书就写在这里。
    pub fn with_trusted_dir(mut self, dir: std::path::PathBuf) -> Self {
        self.discovered = self.discovered.with_trusted_dir(dir);
        self
    }

    pub fn with_saved_forms(mut self, online: ConnectionForm, lan: ConnectionForm) -> Self {
        self.saved = match self.edition {
            Edition::Online => online.clone(),
            Edition::Lan => lan.clone(),
        };
        self.saved_online = online;
        self.saved_lan = lan;
        self
    }

    pub fn select(&mut self, conversation: Conversation) -> Message {
        self.unread.remove(&conversation.key());
        self.group_members.clear();
        self.query.clear();
        self.search.clear();
        self.search_before = None;
        self.search_request = None;
        let request = conversation.history("");
        self.active = Some(conversation);
        request
    }

    /// 合并一页频道目录。用**响应回显的** `rooms_offset` 判断：0 表示这是第一页
    /// （服务端主动推送的刷新也走这里），整体替换；否则按房间名去重追加。
    ///
    /// 不能用客户端自己的 `self.rooms_offset` 判断：首页加载后它恒大于 0，
    /// 那样「刷新列表」和服务端推送的 `can_manage` / `password_required` 变更
    /// 都会被去重丢弃，频道删除也不会反映到 UI。
    pub fn apply_room_page(&mut self, page: Vec<RoomInfo>, has_more: bool, offset: i64) {
        if offset <= 0 {
            self.rooms = page;
        } else {
            for room in page {
                if !self.rooms.iter().any(|loaded| loaded.name == room.name) {
                    self.rooms.push(room);
                }
            }
        }
        self.rooms_offset = self.rooms.len() as i64;
        self.rooms_has_more = has_more;
        self.rooms_loading = false;
    }

    pub fn replace_groups(&mut self, incoming: Vec<OnlineGroup>) {
        let groups: BTreeMap<_, _> = incoming
            .into_iter()
            .map(|group| (group.id.clone(), group))
            .collect();
        for (id, old) in &self.groups {
            if groups
                .get(id)
                .is_none_or(|group| group.joined_after != old.joined_after)
            {
                let key = format!("group:{id}");
                self.histories.remove(&key);
                self.unread.remove(&key);
                self.group_before.remove(id);
                self.outgoing.retain(|_, message| message.group_id != *id);
                if self
                    .active
                    .as_ref()
                    .is_some_and(|active| active.key() == key)
                {
                    self.active = None;
                    self.group_members.clear();
                    self.query.clear();
                    self.search.clear();
                    self.search_before = None;
                    self.search_request = None;
                }
            }
        }
        if let Some(active) = self.active.as_mut().filter(|active| active.kind == "group")
            && let Some(next) = groups.get(&active.id)
        {
            active.title.clone_from(&next.name);
        }
        self.groups = groups;
    }

    pub fn snapshot(&self, edition: Edition, host_available: bool) -> Value {
        let connected = self.phase == "connected";
        let e2ee_group_text = connected
            && self
                .session
                .as_ref()
                .is_some_and(|session| session.has(lan_chat_protocol::E2EE_GROUP_TEXT));
        let e2ee_dm_text = connected
            && self
                .session
                .as_ref()
                .is_some_and(|session| session.has(lan_chat_protocol::E2EE_DM_TEXT));
        let recovery_backup = connected
            && self
                .session
                .as_ref()
                .is_some_and(|session| session.has(lan_chat_protocol::RECOVERY_BACKUP));
        let rooms = self.rooms.iter().map(|room| json!({
            "roomName":room.name, "memberCount":self.members.iter().filter(|member| member.room == room.name).count(),
            "unreadCount":self.unread.get(&format!("room:{}",room.name)).copied().unwrap_or(0),
            "ownerCode":room.owner_code,"private":room.private,"canManage":room.can_manage,"passwordRequired":room.password_required,
            "mls": e2ee_group_text
        })).collect::<Vec<_>>();
        let bot_platform = connected
            && self
                .session
                .as_ref()
                .is_some_and(|session| session.has(lan_chat_protocol::BOT_PLATFORM));
        let mut direct = Vec::new();
        let own_code = self.identity.user_code.as_str();
        if connected && !own_code.is_empty() {
            let self_key = format!("dm:{}", own_code.to_ascii_lowercase());
            direct.push(json!({
                "displayName": FILE_HELPER_TITLE,
                "userCode": own_code,
                "unreadCount": self.unread.get(&self_key).copied().unwrap_or(0),
                "selfDevice": true,
                "mls": e2ee_dm_text,
            }));
        }
        for item in self.direct.values() {
            if !own_code.is_empty() && item.user_code.eq_ignore_ascii_case(own_code) {
                continue;
            }
            let item_is_bot = if bot_platform {
                item.is_bot
            } else {
                item.is_bot || is_bot_peer(&item.user_code, &item.title)
            };
            let mut entry = json!({
                "displayName": item.title,
                "userCode": item.user_code,
                "unreadCount": self.unread.get(&item.key()).copied().unwrap_or(0),
                "mls": e2ee_dm_text && !item_is_bot,
            });
            if item_is_bot {
                entry["isBot"] = json!(true);
                if !item.bot_type.is_empty() {
                    entry["botType"] = json!(item.bot_type);
                }
            }
            direct.push(entry);
        }
        let members = self.members.iter().map(|member| json!({
            "displayName":member.username,"userCode":member.user_code,"online":true,"admin":member.is_admin
        })).collect::<Vec<_>>();
        let groups: Vec<_> = self.groups.values().map(|group| json!({
            "id":group.id,"name":group.name,"role":group.role,"memberCount":group.member_count,
            "announcement":group.announcement,"ownerUserCode":group.owner_user_code,"invitedByUserCode":group.invited_by_user_code,
            "unreadCount":self.unread.get(&format!("group:{}", group.id)).copied().unwrap_or(0),
            "mls": e2ee_group_text
        })).collect();
        let profile = |member: &OnlineProfile| {
            json!({
                "displayName":member.display_name,"userCode":member.user_code,"role":member.role,"friendship":member.friendship,
            })
        };
        let mut approvals = self.approvals.values().collect::<Vec<_>>();
        approvals.sort_by(|left, right| {
            (&left.content, &left.message_id).cmp(&(&right.content, &right.message_id))
        });
        let approvals = approvals.into_iter().map(|request| json!({
            "id":request.message_id,"displayName":request.username,"userCode":request.user_code,"requestedAt":request.content,
            "secondsLeft":request.seconds_left
        })).collect::<Vec<_>>();
        // 入房码的剩余秒数是收到时的值，这里按收到后过去的时间折算，页面倒计时才不会跳回去。
        let join_code = self.join.as_ref().map(|(state, received)| json!({
            "code":state.join_code,"open":state.join_open,"manualApproval":state.manual_approval,
            "secondsLeft":state.seconds_left.saturating_sub(received.elapsed().as_secs() as i64)
        }));
        let active_rows = if self.query.is_empty() {
            self.active
                .as_ref()
                .and_then(|item| self.histories.get(&item.key()))
                .map_or(&[][..], Vec::as_slice)
        } else {
            self.search.as_slice()
        };
        let visible = active_rows
            .iter()
            .filter(|row| !self.hidden.contains(&row.message_id))
            .collect::<Vec<_>>();
        let mut conn = json!({
            "phase":self.phase,"statusText":self.status,"retryable":self.phase == "error","reconnectAttempt":self.reconnect,
        });
        if let Some(error) = &self.last_error {
            conn["lastError"] = error.clone();
        }
        let mut navigation = json!({"page": if connected {"workspace"} else {"mode"}});
        if let Some(active) = &self.active {
            let mut active_val = json!(active);
            if e2ee_group_text && matches!(active.kind, "room" | "group") {
                active_val["mls"] = json!(true);
            } else if active.kind == "dm" {
                let is_self = !own_code.is_empty() && active.user_code.eq_ignore_ascii_case(own_code);
                let direct_item = self.direct.get(&active.id);
                let formal_bot = active.is_bot || direct_item.is_some_and(|c| c.is_bot);
                let active_is_bot = !is_self
                    && if bot_platform {
                        formal_bot
                    } else {
                        formal_bot || is_bot_peer(&active.user_code, &active.title)
                    };
                if is_self {
                    active_val["selfDevice"] = json!(true);
                    active_val["title"] = json!(FILE_HELPER_TITLE);
                }
                if active_is_bot {
                    active_val["isBot"] = json!(true);
                    let btype = if !active.bot_type.is_empty() {
                        active.bot_type.as_str()
                    } else {
                        direct_item.map_or("", |c| c.bot_type.as_str())
                    };
                    if !btype.is_empty() {
                        active_val["botType"] = json!(btype);
                    }
                }
                if e2ee_dm_text && (is_self || !active_is_bot) {
                    active_val["mls"] = json!(true);
                }
            }
            navigation["activeConversation"] = active_val;
        }
        let mut discovered = self.discovered.values().collect::<Vec<_>>();
        discovered.sort_by(|left, right| left.name.cmp(&right.name));
        let discovered = discovered
            .into_iter()
            .map(Discovered::summary)
            .collect::<Vec<_>>();
        let effects = self.performance != "Power Saving";
        let host_ready = host_available && !self.host_port_busy;
        let host_reason = if !host_available {
            "未找到本地房主引擎 lan-chat-server.exe，仅禁用创建本地聊天室，可正常加入局域网或登录在线账号"
        } else if self.host_port_busy {
            "本地 8888 端口已被占用，仅禁用创建本地聊天室，可正常加入局域网或登录在线账号"
        } else {
            ""
        };
        let session_role = if !connected {
            ""
        } else if edition == Edition::Online {
            "online"
        } else if self.is_local_host {
            "lan-host"
        } else {
            "lan-member"
        };
        let mut snapshot = json!({
            "schemaVersion": 1, "edition":edition.as_str(),"connection":conn,
            "onlineFiles":connected && self.session.as_ref().is_some_and(|session| session.has(lan_chat_protocol::ONLINE_FILES)),
            "onlineGroups":connected && self.session.as_ref().is_some_and(|session| session.has(lan_chat_protocol::ONLINE_GROUPS)),
            "groupManagement":connected && self.session.as_ref().is_some_and(|session| session.has(lan_chat_protocol::ONLINE_GROUP_MANAGEMENT)),
            "groupAttachments":connected && self.session.as_ref().is_some_and(|session| session.has(lan_chat_protocol::ONLINE_GROUP_ATTACHMENTS)),
            "botPersonaSync":connected && self.session.as_ref().is_some_and(|session| session.has(lan_chat_protocol::ONLINE_BOT_PERSONA_SYNC)),
            "lanRoomRoles":connected && self.session.as_ref().is_some_and(|session| session.has(lan_chat_protocol::LAN_ROOM_ROLES)),
            "identity": {"displayName":self.identity.username,"userCode":self.identity.user_code,"admin":self.identity.is_admin},
            "navigation": navigation, "rooms":rooms,"directMessages":direct,"activeMessages":visible,"members":members,
            "groups":groups,"groupMembers":self.group_members.iter().map(profile).collect::<Vec<_>>(),"friends":self.friends.iter().map(profile).collect::<Vec<_>>(),
            "groupHasMore":self.active.as_ref().is_some_and(|active| active.kind=="group" && self.group_before.contains_key(&active.id)),
            "searchHasMore":self.search_before.is_some(), "searchLoading":self.search_request.is_some(),
            "roomsHasMore":self.rooms_has_more, "roomsLoading":self.rooms_loading,
            "permissions":{"activeRoomCanManage": self.active.as_ref().is_some_and(|active| active.kind=="room"
                && self.rooms.iter().any(|room| room.name == active.id && room.can_manage))},
            "connectionApprovals":approvals,"savedConnection":self.saved,
            "hostDefaults":{"available":host_ready,"serverMissing":!host_available,"portBusy":self.host_port_busy,"reason":host_reason},
            "lanDiscovery":{"scanning":self.scan.is_some(),"hosts":discovered},
            "diagnostics":{"enabled":self.logging},
            "performance":{"mode":self.performance,"effectiveMode":self.performance,"effectsEnabled":effects,
                "animationsEnabled":effects,"gradientsEnabled":effects,"animationDurationScale":1,"observedFrameCount":0,
                "observedFps":0,"observedP95FrameMs":0,"observedMaxFrameMs":0,"automaticReason":""},
        });
        // Added outside the macro call: json! hits its recursion limit with one more key.
        snapshot["joinCode"] = join_code.unwrap_or(Value::Null);
        snapshot["e2eeGroupText"] = json!(e2ee_group_text);
        snapshot["e2eeDmText"] = json!(e2ee_dm_text);
        snapshot["recoveryBackup"] = json!(recovery_backup);
        snapshot["botPlatform"] = json!(bot_platform);
        snapshot["dualMode"] = json!(true);
        snapshot["sessionRole"] = json!(session_role);
        snapshot["savedConnections"] = json!({
            "online": self.saved_online,
            "lan": self.saved_lan,
        });
        snapshot
    }

    pub fn add(
        &mut self,
        message: Message,
        edition: Edition,
        attachment: Option<Value>,
        unread: bool,
    ) {
        let conversation = match message.kind.as_str() {
            "group_message" | "group_send" => Conversation::group(&message.group_id, &message.room),
            "chat" => Conversation::room(if message.room.is_empty() {
                "lobby"
            } else {
                &message.room
            }),
            "private_chat" | "offline_message" | "dm_edited" | "dm_edit" => {
                if !message.group_id.is_empty() {
                    Conversation::group(&message.group_id, &message.room)
                } else {
                    let is_self = !self.identity.user_code.is_empty()
                        && self
                            .identity
                            .user_code
                            .eq_ignore_ascii_case(&message.user_code)
                        && self
                            .identity
                            .user_code
                            .eq_ignore_ascii_case(&message.target_user_code);
                    let side = if is_self {
                        Conversation::dm(&self.identity.user_code, FILE_HELPER_TITLE)
                    } else if self
                        .identity
                        .user_code
                        .eq_ignore_ascii_case(&message.user_code)
                    {
                        Conversation::dm(&message.target_user_code, &message.target_user_code)
                    } else {
                        Conversation::dm_bot(
                            &message.user_code,
                            &message.username,
                            message.is_bot,
                            &message.bot_type,
                        )
                    };
                    let entry = self.direct.entry(side.id.clone()).or_insert_with(|| side.clone());
                    if message.is_bot && !entry.is_bot {
                        entry.is_bot = true;
                    }
                    if !message.bot_type.is_empty() && entry.bot_type.is_empty() {
                        entry.bot_type = message.bot_type.clone();
                    }
                    entry.clone()
                }
            }
            _ => {
                let Some(active) = &self.active else { return };
                active.clone()
            }
        };
        let key = conversation.key();
        let online = edition == Edition::Online;
        let row = self.row(message, attachment);
        let increase = unread
            && !row.self_message
            && !row.system_message
            && self.active.as_ref().is_none_or(|r| r.key() != key);
        if merge(self.histories.entry(key.clone()).or_default(), row, online) && increase {
            *self.unread.entry(key).or_default() += 1;
        }
    }

    pub fn row(&self, message: Message, attachment: Option<Value>) -> Row {
        let time = DateTime::parse_from_rfc3339(&message.created_at)
            .map(|date| date.with_timezone(&Local).format("%H:%M").to_string())
            .unwrap_or_default();
        let own = !message.user_code.is_empty()
            && message
                .user_code
                .eq_ignore_ascii_case(&self.identity.user_code);
        let attachment = if !message.recalled && !message.file_name.is_empty() {
            Some(
                json!({"attachmentId":message.attachment_id,"fileName":message.file_name,"logicalSize":message.logical_size,
                "status":"available","transport":"tls"}),
            )
        } else {
            attachment
        };
        let content = if message.recalled {
            recalled_notice(&message.username, message.group_id.is_empty() || own)
        } else if message.crypto.is_some() && attachment.is_none() && message.content.is_empty() {
            "加密内容暂不可读取".into()
        } else {
            message.content
        };
        Row {
            message_id: if message.message_id.is_empty() {
                format!("event-{}", Uuid::new_v4())
            } else {
                message.message_id
            },
            display_name: message.username,
            user_code: message.user_code.clone(),
            time,
            created_at: message.created_at,
            content,
            self_message: own,
            system_message: message.recalled || message.kind == "system",
            delivery_state: message.delivery_state,
            attachment,
            image_size: (message.image_size > 0).then_some(message.image_size),
            image_group: if message.image_size > 0 {
                message.group_id
            } else {
                String::new()
            },
            image_peer: if message.image_size <= 0 {
                String::new()
            } else if own {
                message.target_user_code
            } else {
                message.user_code
            },
            is_bot: message.is_bot,
            bot_id: message.bot_id,
            bot_type: message.bot_type,
            reasoning_content: message.reasoning_content,
            stream_state: message.stream_state,
            ephemeral: message.ephemeral,
            confirm_card: message.confirm_card,
            reply_to_message_id: message.reply_to_message_id,
            revision: message.revision,
        }
    }

    /// Live recall: the stored row is rewritten in place instead of hidden — the thread keeps a
    /// centred notice where the message was. Servers that name the author only recall that
    /// author's row; an older server sends no author and the message id alone decides.
    pub fn recall(&mut self, id: &str, author: &str) {
        for (key, rows) in self.histories.iter_mut() {
            let group = key.starts_with("group:");
            for row in rows.iter_mut().filter(|row| recalls(row, id, author)) {
                if row.system_message {
                    continue;
                }
                let name = row.display_name.clone();
                row.content = recalled_notice(&name, !group || row.self_message);
                row.system_message = true;
                row.attachment = None;
                row.image_size = None;
                row.image_group.clear();
                row.delivery_state.clear();
            }
        }
        for row in self
            .search
            .iter_mut()
            .filter(|row| recalls(row, id, author))
        {
            if row.system_message {
                continue;
            }
            row.content = RECALLED_MESSAGE.into();
            row.system_message = true;
            row.attachment = None;
            row.image_size = None;
            row.image_group.clear();
            row.delivery_state.clear();
        }
    }

    pub fn update_delivery(&mut self, id: &str, delivery: &str) {
        for rows in self.histories.values_mut() {
            for row in rows {
                if row.message_id == id && row.self_message {
                    row.delivery_state = delivery.into();
                }
            }
        }
    }
}

fn recalls(row: &Row, id: &str, author: &str) -> bool {
    row.message_id == id && (author.is_empty() || row.user_code.eq_ignore_ascii_case(author))
}

/// Recalled messages keep their slot in the thread as a centred notice (Android parity):
/// "X 撤回了一条消息" for somebody else's group message, the bare notice everywhere else.
fn recalled_notice(name: &str, bare: bool) -> String {
    if bare || name.is_empty() {
        RECALLED_MESSAGE.into()
    } else {
        format!("{name} 撤回了一条消息")
    }
}

pub fn merge(rows: &mut Vec<Row>, mut row: Row, online: bool) -> bool {
    if let Some(prior) = rows.iter_mut().find(|prior| {
        prior.message_id == row.message_id && prior.user_code.eq_ignore_ascii_case(&row.user_code)
    }) {
        if row.created_at.is_empty() {
            row.created_at.clone_from(&prior.created_at);
            row.time.clone_from(&prior.time);
        }
        if row.display_name.is_empty() {
            row.display_name.clone_from(&prior.display_name);
        }
        if row.confirm_card.is_none() && prior.confirm_card.is_some() {
            row.confirm_card.clone_from(&prior.confirm_card);
        }
        if row.delivery_state.is_empty() || (online && prior.delivery_state == "delivered") {
            row.delivery_state.clone_from(&prior.delivery_state);
        }
        if !online
            || row.system_message
            || (!prior.system_message && row.revision >= prior.revision)
        {
            *prior = row;
        } else if row.delivery_state == "delivered" {
            prior.delivery_state = row.delivery_state;
        }
        return false;
    }
    rows.push(row);
    if online {
        rows.sort_by(|left, right| {
            let stamp = |row: &Row| DateTime::parse_from_rfc3339(&row.created_at).ok();
            stamp(left).cmp(&stamp(right)).then_with(|| {
                (&left.user_code, &left.message_id).cmp(&(&right.user_code, &right.message_id))
            })
        });
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(name: &str) -> RoomInfo {
        RoomInfo {
            name: name.into(),
            ..Default::default()
        }
    }

    fn names(state: &State) -> Vec<&str> {
        state.rooms.iter().map(|room| room.name.as_str()).collect()
    }

    #[test]
    fn owner_snapshot_carries_the_join_code_and_approval_countdown() {
        let mut state = State::new(Edition::Lan, ConnectionForm::default());
        assert!(state.snapshot(Edition::Lan, false)["joinCode"].is_null());

        let received = std::time::Instant::now() - std::time::Duration::from_secs(40);
        state.join = Some((
            Message {
                kind: "join_code_state".into(),
                join_code: "AB3D".into(),
                seconds_left: 240,
                join_open: true,
                manual_approval: true,
                ..Message::default()
            },
            received,
        ));
        state.approvals.insert(
            "connection-1".into(),
            Message {
                kind: "connection_approval_request".into(),
                message_id: "connection-1".into(),
                username: "Bob".into(),
                seconds_left: 60,
                ..Message::default()
            },
        );
        let snapshot = state.snapshot(Edition::Lan, false);
        assert_eq!(
            snapshot["joinCode"],
            json!({"code":"AB3D","secondsLeft":200,"open":true,"manualApproval":true})
        );
        assert_eq!(snapshot["connectionApprovals"][0]["secondsLeft"], 60);
    }

    #[test]
    fn room_pages_append_without_dropping_loaded_rooms() {
        let mut state = State::new(Edition::Lan, ConnectionForm::default());
        state.rooms = vec![room("a"), room("b")];
        state.rooms_offset = 2;
        state.rooms_has_more = true;
        state.apply_room_page(vec![room("c"), room("d")], false, 2);
        assert_eq!(names(&state), vec!["a", "b", "c", "d"]);
        assert_eq!(state.rooms_offset, 4);
        assert!(!state.rooms_has_more);
    }

    #[test]
    fn first_room_page_replaces_and_duplicates_are_skipped() {
        let mut state = State::new(Edition::Lan, ConnectionForm::default());
        state.rooms = vec![room("stale")];
        state.rooms_offset = 0;
        state.rooms_loading = true;
        state.apply_room_page(vec![room("a"), room("b")], true, 0);
        assert_eq!(names(&state), vec!["a", "b"]);
        assert_eq!(state.rooms_offset, 2);
        assert!(state.rooms_has_more);
        assert!(!state.rooms_loading);

        // 第二页里重复的房间名不会覆盖已加载的条目，也不会让 offset 虚增。
        state.apply_room_page(vec![room("b"), room("c")], false, 2);
        assert_eq!(names(&state), vec!["a", "b", "c"]);
        assert_eq!(state.rooms_offset, 3);
        assert!(!state.rooms_has_more);
    }

    #[test]
    fn same_message_id_from_two_senders_stays_two_rows_and_recall_names_the_author() {
        let mut state = State::new(Edition::Lan, ConnectionForm::default());
        for (code, content) in [("ALICE1", "alice text"), ("BOB001", "bob text")] {
            let message = Message {
                kind: "chat".into(),
                room: "lobby".into(),
                message_id: "shared-id".into(),
                user_code: code.into(),
                username: code.into(),
                content: content.into(),
                ..Message::default()
            };
            state.add(message, Edition::Lan, None, false);
        }
        let key = Conversation::room("lobby").key();
        assert_eq!(state.histories[&key].len(), 2);

        state.recall("shared-id", "bob001");
        let rows = &state.histories[&key];
        assert!(!rows[0].system_message && rows[0].content == "alice text");
        assert!(rows[1].system_message);

        // A server that sends no author still recalls by message id alone.
        state.recall("shared-id", "");
        assert!(state.histories[&key].iter().all(|row| row.system_message));
    }

    /// 首页加载完成后，服务端主动推送的 offset=0 刷新必须整体替换，否则
    /// `can_manage`、`password_required` 的变更和被删除的频道永远到不了 UI。
    #[test]
    fn a_refresh_after_the_first_page_still_replaces_the_directory() {
        let mut state = State::new(Edition::Lan, ConnectionForm::default());
        state.apply_room_page(vec![room("a"), room("b")], false, 0);
        assert_eq!(state.rooms_offset, 2);

        state.apply_room_page(vec![room("b")], false, 0);
        assert_eq!(names(&state), vec!["b"]);
        assert_eq!(state.rooms_offset, 1);
    }
}
