mod join_uri;
mod message;

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub use join_uri::*;
pub use message::*;

pub const MAX_FRAME_BYTES: usize = 64 * 1024;
pub const MAX_COMMAND_ID_BYTES: usize = 64;
pub const MAX_MESSAGE_ID_BYTES: usize = 64;
pub const LOCAL_HOST_PASSWORD_MAX_BYTES: usize = 72;
pub const ROOM_PASSWORD_MAX_BYTES: usize = 72;
pub const ROOM_PASSWORD: &str = "room-password-v1";
pub const LAN_HISTORY_PAGES: &str = "lan-history-pages-v1";
pub const LAN_ROOM_ROLES: &str = "lan-room-roles-v1";
pub const LAN_DIRECTORY_PAGE: &str = "lan-directory-page-v1";
pub const LAN_JOIN_CODE: &str = "lan-join-code-v1";
pub const ACCOUNT_PASSWORD_MIN_BYTES: usize = 8;
pub const ACCOUNT_PASSWORD_MAX_BYTES: usize = 72;
pub const ONLINE_ACCOUNTS: &str = "online-accounts-v1";
pub const ONLINE_MESSAGE_EDIT: &str = "online-message-edit-v1";
pub const ONLINE_SOCIAL: &str = "online-social-v1";
pub const ONLINE_BOT_SETTINGS: &str = "online-bot-settings-v1";
pub const ONLINE_BOT_KEY_SYNC: &str = "online-bot-key-sync-v1";
pub const ONLINE_BOT_PERSONA_SYNC: &str = "online-bot-persona-sync-v1";
pub const BOT_PLATFORM: &str = "bot-platform-v1";
pub const ACCOUNT_BOT_MAX_COUNT: i64 = 20;
pub const BOT_PERSONA_MAX_COUNT: i64 = 20;
pub const BOT_PERSONA_ID_MAX_BYTES: usize = 256;
pub const BOT_PERSONA_PROMPT_MAX_BYTES: usize = 48 * 1024;
pub const BOT_PERSONA_ERROR_MAX_BYTES: usize = 1024;
pub const ONLINE_GROUPS: &str = "online-groups-v1";
pub const ONLINE_GROUP_MANAGEMENT: &str = "online-group-management-v1";
pub const ONLINE_GROUP_ATTACHMENTS: &str = "online-group-attachments-v1";
pub const ONLINE_HISTORY_PAGES: &str = "online-history-pages-v1";
pub const ONLINE_IMAGES: &str = "online-images-v1";
pub const ONLINE_FILES: &str = "online-files-v1";
pub const E2EE_GROUP_TEXT: &str = "e2ee-group-text-v1";
pub const E2EE_DM_TEXT: &str = "e2ee-dm-text-v1";
pub const RECOVERY_BACKUP: &str = "recovery-backup-v1";
pub const MLS_EPOCH_STALE: &str = "mls_epoch_stale";
pub const MAX_RECOVERY_BACKUP_BYTES: usize = 4 * 1024 * 1024;
pub const ONLINE_CHUNK_BYTES: i64 = 40 * 1024;
pub const MAX_ONLINE_IMAGE_BYTES: i64 = 4 * 1024 * 1024;
pub const MAX_ONLINE_FILE_BYTES: i64 = 32 * 1024 * 1024;
pub const ATTACHMENT_CHUNK_BYTES: i64 = 47 * 1024;
pub const ATTACHMENT_CIPHER_OVERHEAD: i64 = 64;
pub const ATTACHMENT_TAG_BYTES: i64 = 16;
pub const MAX_ATTACHMENT_BYTES: i64 = 5 * 1024 * 1024 * 1024;
pub const MAX_ROOM_ATTACHMENT_BYTES: i64 = 20 * 1024 * 1024 * 1024;
pub const RECALLED_MESSAGE: &str = "消息已撤回";

/// 应用层心跳能力。客户端在登录消息的 `capabilities` 中声明，服务端在
/// `login_ok.capabilities` 中回显后才启用；未协商的连接行为完全不变。
///
/// 启用后客户端每 [`HEARTBEAT_INTERVAL_SECS`] 秒发送 `{"type":"ping"}`，
/// 服务端立即回复 `{"type":"pong"}`。任一方超过 [`HEARTBEAT_TIMEOUT_SECS`]
/// 秒未收到任何入站帧即判定连接已断开。ping/pong 不计入限流，也不写库。
pub const HEARTBEAT: &str = "heartbeat-v1";
pub const HEARTBEAT_INTERVAL_SECS: u64 = 20;
pub const HEARTBEAT_TIMEOUT_SECS: u64 = 60;

// 超时必须覆盖至少两个心跳周期，避免单个丢失的 ping 误判断线。
const _: () = assert!(HEARTBEAT_INTERVAL_SECS * 2 < HEARTBEAT_TIMEOUT_SECS);

fn check_frame_length(length: usize, kind: io::ErrorKind) -> io::Result<()> {
    if !(1..=MAX_FRAME_BYTES).contains(&length) {
        return Err(io::Error::new(
            kind,
            format!("消息帧长度须在 1–{MAX_FRAME_BYTES} 字节，实际为 {length}"),
        ));
    }
    Ok(())
}

pub async fn read_frame(reader: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let mut header = [0; 4];
    if reader.read(&mut header[..1]).await? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    reader
        .read_exact(&mut header[1..])
        .await
        .map_err(|error| incomplete_frame("消息帧头", error))?;
    let length = u32::from_be_bytes(header) as usize;
    check_frame_length(length, io::ErrorKind::InvalidData)?;
    let mut payload = vec![0; length];
    reader
        .read_exact(&mut payload)
        .await
        .map_err(|error| incomplete_frame("消息载荷", error))?;
    Ok(payload)
}

fn incomplete_frame(field: &str, error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::UnexpectedEof {
        return io::Error::new(io::ErrorKind::InvalidData, format!("{field}未读完"));
    }
    error
}

pub async fn read_message(reader: &mut (impl AsyncRead + Unpin)) -> io::Result<Message> {
    decode_message(&read_frame(reader).await?)
}

fn decode_message(payload: &[u8]) -> io::Result<Message> {
    let message: Message = serde_json::from_slice(payload)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if message.kind.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "消息缺少 type"));
    }
    Ok(message)
}

pub async fn read_lan_command(reader: &mut (impl AsyncRead + Unpin)) -> io::Result<Message> {
    let payload = read_frame(reader).await?;
    let message = decode_message(&payload)?;
    let fields: &[&str] = match message.kind.as_str() {
        "attachment.init" => &["room", "logical_size"],
        "attachment.chunk" => &["upload_id", "chunk_index", "ciphertext", "cipher_sha256"],
        "attachment.resume" | "attachment.commit" => &["upload_id"],
        "attachment.download" => &["attachment_id", "chunk_index"],
        _ => return Ok(message),
    };
    let object: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&payload)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if let Some(name) = object.keys().find(|name| {
        !matches!(name.as_str(), "type" | "command_id") && !fields.contains(&name.as_str())
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} 包含不支持的字段 {name}", message.kind),
        ));
    }
    Ok(message)
}

pub async fn write_message(
    writer: &mut (impl AsyncWrite + Unpin),
    message: &Message,
) -> io::Result<()> {
    let payload = serde_json::to_vec(message).map_err(io::Error::other)?;
    write_frame(writer, &payload).await
}

pub async fn write_frame(writer: &mut (impl AsyncWrite + Unpin), payload: &[u8]) -> io::Result<()> {
    check_frame_length(payload.len(), io::ErrorKind::InvalidInput)?;
    writer.write_u32(payload.len() as u32).await?;
    writer.write_all(payload).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn round_trips_go_wire_fields_and_explicit_chunk_zero() {
        let payload = r#"{"type":"dm_image_chunk","message_id":"image-1","image_data":"AAE=","created_at":"2026-11-21T04:10:00Z","chunk_index":0}"#.as_bytes();
        let mut frame = Vec::new();
        write_frame(&mut frame, payload).await.unwrap();
        assert_eq!(&frame[..4], &(payload.len() as u32).to_be_bytes());
        let message = read_message(&mut frame.as_slice()).await.unwrap();
        assert_eq!(message.chunk_index, Some(0));
        assert_eq!(message.image_data, "AAE=");
        assert_eq!(message.created_at, "2026-11-21T04:10:00Z");
        let mut encoded = Vec::new();
        write_message(&mut encoded, &message).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&encoded[4..]).unwrap();
        assert_eq!(value["chunk_index"], 0);
    }

    #[tokio::test]
    async fn heartbeat_frames_are_minimal_and_pass_lan_command_validation() {
        for kind in ["ping", "pong"] {
            let message = Message {
                kind: kind.into(),
                ..Message::default()
            };
            let mut frame = Vec::new();
            write_message(&mut frame, &message).await.unwrap();
            assert_eq!(&frame[4..], format!(r#"{{"type":"{kind}"}}"#).as_bytes());
            assert_eq!(
                read_lan_command(&mut frame.as_slice()).await.unwrap().kind,
                kind
            );
        }
    }

    #[test]
    fn rooms_offset_defaults_to_zero_and_round_trips() {
        let legacy: Message = serde_json::from_str(r#"{"type":"rooms_request"}"#).unwrap();
        assert_eq!(legacy.rooms_offset, 0);
        assert!(
            !serde_json::to_string(&legacy)
                .unwrap()
                .contains("rooms_offset")
        );

        let paged = Message {
            rooms_offset: 100,
            ..Message::default()
        };
        let json = serde_json::to_string(&paged).unwrap();
        assert!(json.contains("\"rooms_offset\":100"));
        let decoded: Message = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.rooms_offset, 100);
    }

    #[tokio::test]
    async fn rejects_oversize_empty_and_truncated_frames() {
        for bytes in [&[0, 1, 0, 1][..], &[0, 0, 0, 0], &[0, 0], &[0, 0, 0, 2, 1]] {
            assert_eq!(
                read_frame(&mut &bytes[..]).await.unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }

    #[tokio::test]
    async fn attachment_commands_only_accept_whitelisted_fields() {
        let cases: &[(&str, serde_json::Value)] = &[
            (
                "attachment.init",
                serde_json::json!({"type":"attachment.init","command_id":"c1","room":"lobby","logical_size":128}),
            ),
            (
                "attachment.chunk",
                serde_json::json!({"type":"attachment.chunk","command_id":"c2","upload_id":"u1","chunk_index":0,"ciphertext":"AA==","cipher_sha256":"00"}),
            ),
            (
                "attachment.resume",
                serde_json::json!({"type":"attachment.resume","command_id":"c3","upload_id":"u1"}),
            ),
            (
                "attachment.commit",
                serde_json::json!({"type":"attachment.commit","command_id":"c4","upload_id":"u1"}),
            ),
            (
                "attachment.download",
                serde_json::json!({"type":"attachment.download","command_id":"c5","attachment_id":"a1","chunk_index":0}),
            ),
        ];

        for (kind, valid) in cases {
            let mut valid_frame = Vec::new();
            write_frame(&mut valid_frame, &serde_json::to_vec(valid).unwrap())
                .await
                .unwrap();
            let parsed = read_lan_command(&mut valid_frame.as_slice())
                .await
                .expect("whitelisted fields must parse");
            assert_eq!(parsed.kind, *kind);

            let mut smuggled = valid.clone();
            smuggled["file_name"] = serde_json::json!("secret.txt");
            let mut bad_frame = Vec::new();
            write_frame(&mut bad_frame, &serde_json::to_vec(&smuggled).unwrap())
                .await
                .unwrap();
            let err = read_lan_command(&mut bad_frame.as_slice())
                .await
                .err()
                .expect("unknown field on attachment command must be rejected");
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
            assert!(
                err.to_string().contains("file_name"),
                "unexpected error for {kind}: {err}"
            );
        }
    }

    #[test]
    fn validates_client_message_ids_consistently() {
        assert!(is_valid_client_message_id(
            "550e8400-e29b-41d4-a716-446655440000"
        ));
        assert!(is_valid_client_message_id("bot-msg-1a2b3c"));
        assert!(!is_valid_client_message_id(""));
        assert!(!is_valid_client_message_id("12345"));
        assert!(!is_valid_client_message_id("has space"));
        assert!(!is_valid_client_message_id("line\nbreak"));
        assert!(!is_valid_client_message_id("非ASCII"));
        assert!(!is_valid_client_message_id(&"a".repeat(
            MAX_MESSAGE_ID_BYTES + 1
        )));
    }

    #[test]
    fn bot_platform_types_round_trip_and_prompt_limit_is_in_range() {
        const {
            assert!(BOT_PERSONA_PROMPT_MAX_BYTES >= 32 * 1024);
            assert!(BOT_PERSONA_PROMPT_MAX_BYTES <= 64 * 1024);
            assert!(BOT_PERSONA_PROMPT_MAX_BYTES + 4096 < MAX_FRAME_BYTES);
        }

        let bot = AccountBot {
            bot_id: "bot0123456789".into(),
            owner_code: "alice".into(),
            bot_type: "dsh".into(),
            display_name: "大肥鱼助手".into(),
            avatar: "🐟".into(),
            visibility_scope: "selected_groups".into(),
            allowed_group_ids: vec!["g-1".into()],
            trigger_mode: "mention".into(),
            permissions: BotPermissions {
                basic_chat: true,
                rich_media: true,
                room_actions: false,
            },
            enabled: true,
            created_at: "2026-12-05T10:00:00Z".into(),
            updated_at: "2026-12-05T10:00:00Z".into(),
        };
        let encoded = serde_json::to_string(&bot).unwrap();
        let decoded: AccountBot = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.bot_id, "bot0123456789");
        assert_eq!(decoded.bot_type, "dsh");
        assert!(decoded.permissions.rich_media);
        assert!(!decoded.permissions.room_actions);

        let plain = Message {
            kind: "private_chat".into(),
            content: "hi".into(),
            ..Message::default()
        };
        let plain_json = serde_json::to_string(&plain).unwrap();
        for omitted in [
            "is_bot",
            "bot_id",
            "bot_type",
            "reasoning_content",
            "stream_state",
            "ephemeral",
            "confirm_card",
            "reply_to_message_id",
        ] {
            assert!(!plain_json.contains(omitted), "default message should omit {omitted}");
        }

        let bot_msg = Message {
            kind: "group_message".into(),
            is_bot: true,
            bot_id: "bot0123456789".into(),
            bot_type: "open".into(),
            reasoning_content: "先分析问题".into(),
            stream_state: "streaming".into(),
            ephemeral: true,
            confirm_card: Some(serde_json::json!({
                "card_id": "c-1",
                "title": "执行操作",
                "status": "pending"
            })),
            reply_to_message_id: "m-0".into(),
            ..Message::default()
        };
        let round: Message = serde_json::from_str(&serde_json::to_string(&bot_msg).unwrap()).unwrap();
        assert!(round.is_bot);
        assert_eq!(round.bot_id, "bot0123456789");
        assert_eq!(round.bot_type, "open");
        assert_eq!(round.reasoning_content, "先分析问题");
        assert_eq!(round.stream_state, "streaming");
        assert!(round.ephemeral);
        assert_eq!(round.reply_to_message_id, "m-0");
        assert_eq!(round.confirm_card.unwrap()["card_id"], "c-1");
    }
}
