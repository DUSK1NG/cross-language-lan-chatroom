use lan_chat_protocol::{LAN_JOIN_CODE, Message, RoomInfo};
use serde_json::{Value, json};

#[test]
fn join_code_fields_are_omitted_when_unused() {
    let value = serde_json::to_value(Message {
        kind: "login".into(),
        ..Message::default()
    })
    .unwrap();
    assert_eq!(value, json!({"type": "login"}));
}

#[test]
fn login_carries_the_join_code() {
    let wire =
        json!({"type": "login", "username": "Bob", "user_code": "B001", "join_code": "ab3d"});
    let message: Message = serde_json::from_value(wire).unwrap();
    assert_eq!(message.join_code, "ab3d");
}

#[test]
fn rejected_code_reports_remaining_attempts() {
    let value = serde_json::to_value(Message {
        kind: "login_error".into(),
        content: "Wrong join code".into(),
        attempts_left: 3,
        ..Message::default()
    })
    .unwrap();
    assert_eq!(value["attempts_left"], 3);
}

#[test]
fn approval_request_carries_a_countdown_for_a_non_blocking_banner() {
    let value = serde_json::to_value(Message {
        kind: "connection_approval_request".into(),
        message_id: "connection-1".into(),
        username: "Bob".into(),
        seconds_left: 60,
        ..Message::default()
    })
    .unwrap();
    assert_eq!(value["seconds_left"], 60);
    let back: Message = serde_json::from_value(value).unwrap();
    assert_eq!(back.seconds_left, 60);
}

#[test]
fn join_code_state_roundtrips() {
    let state = Message {
        kind: "join_code_state".into(),
        join_code: "AB3D".into(),
        seconds_left: 240,
        join_open: true,
        manual_approval: true,
        ..Message::default()
    };
    let value: Value = serde_json::to_value(&state).unwrap();
    assert_eq!(value["join_open"], true);
    assert_eq!(value["manual_approval"], true);
    let back: Message = serde_json::from_value(value).unwrap();
    assert_eq!(back.join_code, "AB3D");
    assert!(back.join_open && back.manual_approval);
}

#[test]
fn directory_entries_expose_the_private_and_password_flags() {
    let value = serde_json::to_value(RoomInfo {
        name: "secret".into(),
        private: true,
        password_required: true,
        ..RoomInfo::default()
    })
    .unwrap();
    assert_eq!(value["private"], true);
    assert_eq!(value["password_required"], true);
}

#[test]
fn capability_name_is_versioned() {
    assert_eq!(LAN_JOIN_CODE, "lan-join-code-v1");
}
