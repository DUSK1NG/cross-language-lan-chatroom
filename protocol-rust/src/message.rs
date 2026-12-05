use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalHostCredentials {
    pub password: String,
    pub session_token: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct OnlineUser {
    pub username: String,
    pub user_code: String,
    pub room: String,
    pub is_admin: bool,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct OnlineProfile {
    pub user_code: String,
    pub display_name: String,
    pub bio: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub friendship: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub role: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub joined_at: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OnlineBotSettings {
    pub endpoint: String,
    pub source_id: String,
    pub provider_id: String,
    pub persona_id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OnlineBotSettingsWithKey {
    pub settings: OnlineBotSettings,
    pub openapi_key: String,
}

/// `bot_persona_save` 的 `content`，也是 `bot_persona_get` / `bot_persona_fetch` 的回复内容。
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BotPersona {
    pub persona_id: String,
    pub bot_user_code: String,
    pub system_prompt: String,
    pub custom_error_message: String,
}

/// `bot_persona_get` / `bot_persona_delete` / `bot_persona_fetch` 的请求 `content`。
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BotPersonaRef {
    pub persona_id: String,
}

/// `bot_persona_list` 回复 `content` 的数组元素。
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BotPersonaSummary {
    pub persona_id: String,
    pub bot_user_code: String,
    pub revision: i64,
}

/// `bot_persona_index` 回复 `content` 的数组元素。
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BotPersonaRevision {
    pub persona_id: String,
    pub revision: i64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct OnlineGroup {
    pub id: String,
    pub name: String,
    pub member_count: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner_user_code: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub announcement: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub created_at: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub role: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub invited_by_user_code: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub joined_after: i64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct RoomInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub owner_code: String,
    pub private: bool,
    pub can_manage: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub password_required: bool,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Message {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub username: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_code: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account_password: String,
    /// 首次登录时绑定到账号的设备密钥，之后每次登录必须一致。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device_secret: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host_session_token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_user_code: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub room: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub room_password: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub private: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub users: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rooms: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_details: Vec<OnlineUser>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<OnlineProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<OnlineProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<OnlineGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub room_details: Vec<RoomInfo>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content: String,
    /// Server-supplied persona selection for an online bot's incoming private message.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bot_persona_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub delivery_state: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub image_size: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_data: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file_data: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created_at: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub revision: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub before_message_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub search_query: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub limit: i64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_more: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub recalled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<Message>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub protocol_version: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crypto: Option<Value>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group_id: String,
    #[serde(default, skip_serializing_if = "is_zero_epoch")]
    pub epoch: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proposal_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub action: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key_package: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proposal: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub commit: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub welcome: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub welcome_digest: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub attachment_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub upload_id: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub logical_size: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub chunk_size: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_index: Option<i64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ciphertext: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cipher_sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub whole_sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub received_indexes: Vec<i64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub received_bitmap: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_admin: bool,
    /// 房间目录分页起点；旧客户端不带此字段，缺省为 0 且序列化时省略。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rooms_offset: i64,
    /// 登录时客户端提交的入房码；房主收到的 `join_code_state` 里是当前入房码。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub join_code: String,
    /// `login_error` 因入房码错误而拒绝时，该来源在锁定前还能再试的次数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub attempts_left: i64,
    /// 审批请求或入房码距离过期的剩余秒数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub seconds_left: i64,
    /// `join_code_state`：入房码入口是否开启。
    #[serde(default, skip_serializing_if = "is_false")]
    pub join_open: bool,
    /// `join_code_state`：没带入房码的连接是否走房主手动审批。
    #[serde(default, skip_serializing_if = "is_false")]
    pub manual_approval: bool,
    /// 结构化错误码（如 `invalid_credentials`、`rate_limited`、`server_full`）；旧客户端可安全忽略。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error_code: String,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

fn is_zero_epoch(value: &u64) -> bool {
    *value == 0
}

pub fn is_legacy_generated_message_id(id: &str) -> bool {
    id.bytes().all(|byte| byte.is_ascii_digit()) && id.parse::<u64>().is_ok()
}

/// 客户端（桌面、Android、Bot）自生成的去重消息编号：1–64 字节可见 ASCII，不能是纯数字旧编号。
pub fn is_valid_client_message_id(id: &str) -> bool {
    (1..=crate::MAX_MESSAGE_ID_BYTES).contains(&id.len())
        && !is_legacy_generated_message_id(id)
        && id.bytes().all(|byte| byte.is_ascii_graphic())
}
