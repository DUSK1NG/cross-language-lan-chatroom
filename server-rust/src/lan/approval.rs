use super::{APPROVAL_TIMEOUT, Approval, Hub};
use crate::store::{Identity, Rejected, now};
use anyhow::{Result, ensure};
use lan_chat_protocol::{LAN_JOIN_CODE, Message};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::sync::oneshot;
use uuid::Uuid;

/// Characters a generated join code may use: digits and letters without `0 1 I L O`.
pub(super) const JOIN_CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
pub(super) const JOIN_CODE_LEN: usize = 4;
pub(super) const JOIN_CODE_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum JoinCheck {
    Accepted,
    Wrong,
    Expired,
    Closed,
}

/// The room's current four character join code. Matching ignores case and surrounding
/// whitespace and compares in constant time.
pub(super) struct JoinCode {
    value: String,
    issued: Instant,
    open: bool,
}

impl JoinCode {
    pub(super) fn generate(now: Instant) -> Self {
        Self {
            value: random_code(),
            issued: now,
            open: true,
        }
    }

    /// An owner-chosen code: exactly four ASCII letters or digits.
    pub(super) fn custom(value: &str, now: Instant) -> Result<Self> {
        let value = value.trim();
        ensure!(
            value.len() == JOIN_CODE_LEN && value.bytes().all(|byte| byte.is_ascii_alphanumeric()),
            Rejected("Join code must be 4 letters or digits")
        );
        Ok(Self {
            value: value.to_ascii_uppercase(),
            issued: now,
            open: true,
        })
    }

    pub(super) fn value(&self) -> &str {
        &self.value
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// Replaces the code with a new random one and restarts the expiry timer.
    pub(super) fn refresh(&mut self, now: Instant) {
        let mut value = random_code();
        while value == self.value {
            value = random_code();
        }
        self.value = value;
        self.issued = now;
    }

    pub(super) fn seconds_left(&self, now: Instant) -> u64 {
        JOIN_CODE_TTL
            .saturating_sub(now.saturating_duration_since(self.issued))
            .as_secs()
    }

    pub(super) fn check(&self, input: &str, now: Instant) -> JoinCheck {
        if !self.open {
            return JoinCheck::Closed;
        }
        if now.saturating_duration_since(self.issued) >= JOIN_CODE_TTL {
            return JoinCheck::Expired;
        }
        let input = input.trim().to_ascii_uppercase();
        if input.len() == self.value.len()
            && bool::from(input.as_bytes().ct_eq(self.value.as_bytes()))
        {
            JoinCheck::Accepted
        } else {
            JoinCheck::Wrong
        }
    }
}

fn random_code() -> String {
    // 248 is the largest multiple of the alphabet size that fits in a byte, so the
    // modulo below is unbiased.
    let limit = (256 / JOIN_CODE_ALPHABET.len() * JOIN_CODE_ALPHABET.len()) as u8;
    let mut code = String::with_capacity(JOIN_CODE_LEN);
    while code.len() < JOIN_CODE_LEN {
        for byte in Uuid::new_v4().into_bytes() {
            if byte < limit && code.len() < JOIN_CODE_LEN {
                code.push(char::from(
                    JOIN_CODE_ALPHABET[usize::from(byte) % JOIN_CODE_ALPHABET.len()],
                ));
            }
        }
    }
    code
}

/// How a connection that is not already a verified device gets into the room.
pub(super) struct JoinPolicy {
    pub(super) code: JoinCode,
    /// Connections without a join code wait for the owner's approval.
    pub(super) manual_approval: bool,
}

impl JoinPolicy {
    pub(super) fn new(now: Instant, manual_approval: bool) -> Self {
        Self {
            code: JoinCode::generate(now),
            manual_approval,
        }
    }
}

impl Hub {
    pub(super) fn join_state(&self, now: Instant) -> Message {
        Message {
            kind: "join_code_state".into(),
            join_code: self.join.code.value().into(),
            seconds_left: self.join.code.seconds_left(now) as i64,
            join_open: self.join.code.is_open(),
            manual_approval: self.join.manual_approval,
            ..Message::default()
        }
    }

    /// Owner commands for the join code. Returns `false` when `action` is not one of them.
    pub(super) fn join_action(&mut self, id: Uuid, request: &Message) -> Result<bool> {
        let now = Instant::now();
        match request.content.as_str() {
            "join_code_get" => (),
            "join_code_refresh" => self.join.code.refresh(now),
            "join_code_set" => {
                let open = self.join.code.is_open();
                self.join.code = JoinCode::custom(&request.join_code, now)?;
                self.join.code.set_open(open);
            }
            "join_code_open" => self.join.code.set_open(request.enabled),
            "join_manual_approval" => self.join.manual_approval = request.enabled,
            _ => return Ok(false),
        }
        let state = self.join_state(now);
        if request.content == "join_code_get" {
            self.deliver(id, state);
        } else {
            let admins = self
                .clients
                .iter()
                .filter(|(_, peer)| peer.admin && peer.capabilities.contains(LAN_JOIN_CODE))
                .map(|(id, _)| *id)
                .collect::<Vec<_>>();
            for admin in admins {
                self.deliver(admin, state.clone());
            }
        }
        Ok(true)
    }
}

impl Hub {
    pub(super) fn request_approval(
        &mut self,
        identity: &Identity,
    ) -> (String, oneshot::Receiver<bool>) {
        let id = format!("connection-{}", Uuid::new_v4());
        let (send, receive) = oneshot::channel();
        let display = Message {
            kind: "connection_approval_request".into(),
            message_id: id.clone(),
            username: identity.username.clone(),
            user_code: identity.display_code.clone(),
            content: now(),
            seconds_left: APPROVAL_TIMEOUT.as_secs() as i64,
            ..Message::default()
        };
        self.pending.insert(
            id.clone(),
            Approval {
                display: display.clone(),
                decision: send,
            },
        );
        self.admins(display);
        (id, receive)
    }

    pub(super) fn expire_approval(&mut self, id: &str) {
        if let Some(approval) = self.pending.remove(id) {
            self.approval_result(approval.display, "expired", "");
        }
    }

    pub(super) fn approval_result(&mut self, request: Message, content: &str, command_id: &str) {
        self.admins(Message {
            kind: "connection_approval_result".into(),
            content: content.into(),
            command_id: command_id.into(),
            ..request
        });
    }

    pub(super) fn admins(&mut self, message: Message) {
        let ids = self
            .clients
            .iter()
            .filter_map(|(id, peer)| peer.admin.then_some(*id))
            .collect::<Vec<_>>();
        for id in ids {
            self.deliver(id, message.clone());
        }
    }
}

#[cfg(test)]
mod join_code_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn generated_codes_are_four_unambiguous_characters() {
        let now = Instant::now();
        for _ in 0..200 {
            let code = JoinCode::generate(now);
            let value = code.value();
            assert_eq!(value.len(), 4);
            assert!(
                value.bytes().all(|b| JOIN_CODE_ALPHABET.contains(&b)),
                "{value}"
            );
        }
        assert!(!JOIN_CODE_ALPHABET.iter().any(|b| b"01ILO".contains(b)));
    }

    #[test]
    fn check_is_case_insensitive_and_rejects_wrong_codes() {
        let now = Instant::now();
        let code = JoinCode::custom("ab3d", now).unwrap();
        assert_eq!(code.value(), "AB3D");
        assert_eq!(code.check("ab3d", now), JoinCheck::Accepted);
        assert_eq!(code.check(" AB3D ", now), JoinCheck::Accepted);
        assert_eq!(code.check("AB3E", now), JoinCheck::Wrong);
        assert_eq!(code.check("AB3", now), JoinCheck::Wrong);
        assert_eq!(code.check("AB3DD", now), JoinCheck::Wrong);
        assert_eq!(code.check("", now), JoinCheck::Wrong);
    }

    #[test]
    fn codes_expire_after_five_minutes_by_default() {
        let now = Instant::now();
        let code = JoinCode::generate(now);
        let value = code.value().to_owned();
        assert_eq!(
            code.check(&value, now + Duration::from_secs(299)),
            JoinCheck::Accepted
        );
        assert_eq!(code.check(&value, now + JOIN_CODE_TTL), JoinCheck::Expired);
        assert_eq!(code.seconds_left(now + Duration::from_secs(60)), 240);
    }

    #[test]
    fn custom_codes_must_be_four_ascii_alphanumerics() {
        let now = Instant::now();
        assert!(JoinCode::custom("abc", now).is_err());
        assert!(JoinCode::custom("abcde", now).is_err());
        assert!(JoinCode::custom("ab-d", now).is_err());
        assert!(JoinCode::custom("ab中", now).is_err());
        // Owners may pick digits or letters that generated codes avoid.
        assert_eq!(JoinCode::custom("0o1l", now).unwrap().value(), "0O1L");
    }

    #[test]
    fn closed_admission_rejects_even_the_right_code() {
        let now = Instant::now();
        let mut code = JoinCode::custom("WXYZ", now).unwrap();
        code.set_open(false);
        assert_eq!(code.check("wxyz", now), JoinCheck::Closed);
        code.set_open(true);
        assert_eq!(code.check("wxyz", now), JoinCheck::Accepted);
    }

    #[test]
    fn refresh_replaces_the_code_and_restarts_the_timer() {
        let start = Instant::now();
        let mut code = JoinCode::custom("WXYZ", start).unwrap();
        let later = start + Duration::from_secs(290);
        code.refresh(later);
        assert_ne!(code.value(), "WXYZ");
        assert_eq!(code.seconds_left(later), JOIN_CODE_TTL.as_secs());
    }
}
