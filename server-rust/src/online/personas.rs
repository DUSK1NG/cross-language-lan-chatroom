use anyhow::{Result, bail, ensure};
use lan_chat_protocol::{
    BOT_PERSONA_ERROR_MAX_BYTES, BOT_PERSONA_ID_MAX_BYTES, BOT_PERSONA_MAX_COUNT,
    BOT_PERSONA_PROMPT_MAX_BYTES, BotPersona, BotPersonaRef, BotPersonaRevision, BotPersonaSummary,
    MAX_FRAME_BYTES, Message,
};
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::{BotKey, Online};
use crate::store::{Identity, Rejected, Store, user_code};

impl Online {
    pub(super) fn persona(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
    ) -> Result<()> {
        let cipher = self
            .bot_key
            .as_ref()
            .ok_or(Rejected("服务器未启用人格同步"))?;
        let (revision, content) = self.store.persona(cipher, &identity.code, request)?;
        if matches!(
            request.kind.as_str(),
            "bot_persona_save" | "bot_persona_delete"
        ) && let Ok(bots) = self.store.list_account_bots(&identity.code)
        {
            for bot in bots {
                self.emit_bot_event(
                    &bot.bot_id,
                    "persona.updated",
                    serde_json::json!({
                        "owner_code": identity.code,
                        "action": request.kind,
                        "revision": revision,
                    }),
                );
            }
        }
        self.deliver(
            id,
            Message {
                kind: request.kind.clone(),
                message_id: request.message_id.clone(),
                command_id: request.command_id.clone(),
                revision,
                content,
                ..Message::default()
            },
        );
        Ok(())
    }
}

fn persona_aad(owner: &str, persona_id: &str, column: &str) -> String {
    format!("lan-chat-astrbot-persona-v1\0{owner}\0{persona_id}\0{column}")
}

fn persona_ref(request: &Message) -> Result<BotPersonaRef> {
    Ok(serde_json::from_str(&request.content).map_err(|_| Rejected("人格请求格式无效"))?)
}

impl Store {
    fn persona(&self, cipher: &BotKey, account: &str, request: &Message) -> Result<(i64, String)> {
        match request.kind.as_str() {
            "bot_persona_index" => {
                let owner = user_code(&request.target_user_code)?;
                let mut statement = self.0.prepare(
                    "SELECT persona_id,revision FROM online_bot_personas
                     WHERE owner_code=? AND bot_user_code=? ORDER BY persona_id",
                )?;
                let entries = statement
                    .query_map(params![owner, account], |row| {
                        Ok(BotPersonaRevision {
                            persona_id: row.get(0)?,
                            revision: row.get(1)?,
                        })
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok((0, serde_json::to_string(&entries)?))
            }
            "bot_persona_fetch" => {
                let owner = user_code(&request.target_user_code)?;
                let reference = persona_ref(request)?;
                self.persona_read(cipher, &owner, &reference.persona_id, Some(account))
            }
            "bot_persona_save" | "bot_persona_get" | "bot_persona_list" | "bot_persona_delete" => {
                ensure!(
                    request.target_user_code.is_empty(),
                    Rejected("只能管理自己账号的人格")
                );
                match request.kind.as_str() {
                    "bot_persona_save" => self.persona_save(cipher, account, request),
                    "bot_persona_get" => {
                        let reference = persona_ref(request)?;
                        self.persona_read(cipher, account, &reference.persona_id, None)
                    }
                    "bot_persona_list" => {
                        let mut statement = self.0.prepare(
                            "SELECT persona_id,bot_user_code,revision FROM online_bot_personas
                             WHERE owner_code=? ORDER BY persona_id",
                        )?;
                        let entries = statement
                            .query_map([account], |row| {
                                Ok(BotPersonaSummary {
                                    persona_id: row.get(0)?,
                                    bot_user_code: row.get(1)?,
                                    revision: row.get(2)?,
                                })
                            })?
                            .collect::<rusqlite::Result<Vec<_>>>()?;
                        Ok((0, serde_json::to_string(&entries)?))
                    }
                    _ => {
                        let reference = persona_ref(request)?;
                        let changed = self.0.execute(
                            "DELETE FROM online_bot_personas WHERE owner_code=? AND persona_id=?",
                            params![account, reference.persona_id],
                        )?;
                        ensure!(changed == 1, Rejected("找不到该人格"));
                        Ok((0, String::new()))
                    }
                }
            }
            _ => bail!(Rejected("在线版不支持此命令")),
        }
    }

    fn persona_read(
        &self,
        cipher: &BotKey,
        owner: &str,
        persona_id: &str,
        bot: Option<&str>,
    ) -> Result<(i64, String)> {
        let (bot_user_code, revision, system_prompt, custom_error_message) = self
            .0
            .query_row(
                "SELECT bot_user_code,revision,system_prompt,custom_error_message
                 FROM online_bot_personas
                 WHERE owner_code=?1 AND persona_id=?2 AND (?3 IS NULL OR bot_user_code=?3)",
                params![owner, persona_id, bot],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Vec<u8>>(2)?,
                        row.get::<_, Vec<u8>>(3)?,
                    ))
                },
            )
            .optional()?
            .ok_or(Rejected("找不到该人格"))?;
        let persona = BotPersona {
            persona_id: persona_id.into(),
            bot_user_code,
            system_prompt: cipher.open_with_aad(
                &persona_aad(owner, persona_id, "system_prompt"),
                system_prompt,
            )?,
            custom_error_message: cipher.open_with_aad(
                &persona_aad(owner, persona_id, "custom_error_message"),
                custom_error_message,
            )?,
        };
        Ok((revision, serde_json::to_string(&persona)?))
    }

    fn persona_save(
        &self,
        cipher: &BotKey,
        owner: &str,
        request: &Message,
    ) -> Result<(i64, String)> {
        let mut persona: BotPersona =
            serde_json::from_str(&request.content).map_err(|_| Rejected("人格内容格式无效"))?;
        ensure!(request.revision >= 0, Rejected("人格版本号无效"));
        ensure!(
            !persona.persona_id.is_empty()
                && persona.persona_id.len() <= BOT_PERSONA_ID_MAX_BYTES
                && !persona.persona_id.chars().any(char::is_control),
            Rejected("人格编号须为 1–256 字节的单行文字")
        );
        ensure!(
            !persona.system_prompt.trim().is_empty()
                && persona.system_prompt.len() <= BOT_PERSONA_PROMPT_MAX_BYTES,
            Rejected("系统提示词须非空且不超过 48 KiB")
        );
        ensure!(
            persona.custom_error_message.len() <= BOT_PERSONA_ERROR_MAX_BYTES,
            Rejected("自定义出错回复不超过 1 KiB")
        );
        persona.bot_user_code = user_code(&persona.bot_user_code)?;
        self.resolve_dm_target(owner, &persona.bot_user_code)?;
        let reply = Message {
            kind: "bot_persona_get".into(),
            message_id: request.message_id.clone(),
            command_id: request.command_id.clone(),
            revision: i64::MAX,
            content: serde_json::to_string(&persona)?,
            ..Message::default()
        };
        ensure!(
            serde_json::to_vec(&reply)?.len() <= MAX_FRAME_BYTES - 1024,
            Rejected("人格内容编码后超过单帧长度")
        );
        let system_prompt = cipher.seal_with_aad(
            &persona_aad(owner, &persona.persona_id, "system_prompt"),
            &persona.system_prompt,
        )?;
        let custom_error_message = cipher.seal_with_aad(
            &persona_aad(owner, &persona.persona_id, "custom_error_message"),
            &persona.custom_error_message,
        )?;
        if request.revision == 0 {
            let changed = self.0.execute(
                "INSERT INTO online_bot_personas
                     (owner_code,persona_id,bot_user_code,revision,system_prompt,custom_error_message)
                 SELECT ?1,?2,?3,1,?4,?5
                 WHERE NOT EXISTS (SELECT 1 FROM online_bot_personas WHERE owner_code=?1 AND persona_id=?2)
                   AND (SELECT COUNT(*) FROM online_bot_personas WHERE owner_code=?1) < ?6",
                params![
                    owner,
                    persona.persona_id,
                    persona.bot_user_code,
                    system_prompt,
                    custom_error_message,
                    BOT_PERSONA_MAX_COUNT
                ],
            )?;
            ensure!(
                changed == 1,
                Rejected("人格已存在，或账号人格数已达 20 个上限")
            );
            return Ok((1, String::new()));
        }
        let changed = self.0.execute(
            "UPDATE online_bot_personas
             SET bot_user_code=?3,revision=revision+1,system_prompt=?4,custom_error_message=?5
             WHERE owner_code=?1 AND persona_id=?2 AND revision=?6",
            params![
                owner,
                persona.persona_id,
                persona.bot_user_code,
                system_prompt,
                custom_error_message,
                request.revision
            ],
        )?;
        ensure!(
            changed == 1,
            Rejected("人格不存在或已在其他设备更新，请重新读取账号人格")
        );
        Ok((request.revision + 1, String::new()))
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc;

    use super::*;

    const PROMPT: &str = "你是只有账号主人知道的提示词 SECRET-PROMPT";
    const ERROR_MESSAGE: &str = "出错回复 SECRET-ERROR";

    struct Fixture {
        online: Online,
        sessions: Vec<(Uuid, mpsc::Receiver<Message>)>,
    }

    impl Fixture {
        fn new(database: &std::path::Path, bot_key: Option<BotKey>) -> Result<Self> {
            let store = Store::open(database)?;
            for code in ["alice", "botaa", "carol"] {
                store.0.execute(
                    "INSERT INTO accounts (username,normalized_username,user_code,normalized_code,password_hash,created_at) VALUES (?1,?1,?1,?1,'fixture','')",
                    [code],
                )?;
            }
            let mut online = Online::new(store, None, bot_key);
            let mut sessions = Vec::new();
            for code in ["alice", "botaa", "carol"] {
                let id = Uuid::new_v4();
                let (sender, receiver) = mpsc::channel(64);
                online.register(
                    id,
                    Identity {
                        code: code.into(),
                        username: code.into(),
                        display_code: code.into(),
                    },
                    sender,
                    false,
                    false,
                )?;
                sessions.push((id, receiver));
            }
            Ok(Self { online, sessions })
        }

        /// `who`: 0 = alice (owner), 1 = botaa (bot), 2 = carol (unrelated).
        fn call(
            &mut self,
            who: usize,
            kind: &str,
            target: &str,
            revision: i64,
            content: String,
        ) -> Message {
            let (id, receiver) = &mut self.sessions[who];
            while receiver.try_recv().is_ok() {}
            self.online.command(
                *id,
                Message {
                    kind: kind.into(),
                    message_id: "m1".into(),
                    target_user_code: target.into(),
                    revision,
                    content,
                    ..Message::default()
                },
            );
            receiver.try_recv().expect("command reply")
        }
    }

    fn persona_json(id: &str, bot: &str) -> String {
        serde_json::json!({
            "persona_id": id, "bot_user_code": bot,
            "system_prompt": PROMPT, "custom_error_message": ERROR_MESSAGE
        })
        .to_string()
    }

    fn reference(id: &str) -> String {
        serde_json::json!({ "persona_id": id }).to_string()
    }

    #[test]
    fn bot_fetches_owner_persona_and_database_holds_no_plaintext() -> Result<()> {
        let database = std::env::temp_dir().join(format!("lan-chat-persona-{}.db", Uuid::new_v4()));
        let mut fixture = Fixture::new(&database, Some(BotKey::new(&[7; 32])?))?;

        let saved = fixture.call(
            0,
            "bot_persona_save",
            "",
            0,
            persona_json("工作助手", "BotAA"),
        );
        assert_eq!(
            (saved.kind.as_str(), saved.revision),
            ("bot_persona_save", 1)
        );
        assert_eq!(saved.message_id, "m1");

        let index = fixture.call(1, "bot_persona_index", "alice", 0, String::new());
        let entries: Vec<BotPersonaRevision> = serde_json::from_str(&index.content)?;
        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.persona_id.as_str(), entry.revision))
                .collect::<Vec<_>>(),
            [("工作助手", 1)]
        );

        let fetched = fixture.call(1, "bot_persona_fetch", "alice", 0, reference("工作助手"));
        let persona: BotPersona = serde_json::from_str(&fetched.content)?;
        assert_eq!(fetched.revision, 1);
        assert_eq!(
            (
                persona.bot_user_code.as_str(),
                persona.system_prompt.as_str(),
                persona.custom_error_message.as_str()
            ),
            ("botaa", PROMPT, ERROR_MESSAGE)
        );

        let plaintext_rows: i64 = fixture.online.store.0.query_row(
            "SELECT COUNT(*) FROM online_bot_personas
             WHERE instr(system_prompt, CAST('SECRET-PROMPT' AS BLOB)) > 0
                OR instr(custom_error_message, CAST('SECRET-ERROR' AS BLOB)) > 0",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(plaintext_rows, 0);

        fixture.online.store.0.execute(
            "UPDATE online_bot_personas SET system_prompt=custom_error_message",
            [],
        )?;
        assert_eq!(
            fixture
                .call(1, "bot_persona_fetch", "alice", 0, reference("工作助手"))
                .kind,
            "error"
        );
        drop(fixture);
        std::fs::remove_file(database)?;
        Ok(())
    }

    #[test]
    fn persona_access_stale_revision_and_count_limit_are_rejected() -> Result<()> {
        let database = std::env::temp_dir().join(format!("lan-chat-persona-{}.db", Uuid::new_v4()));
        let mut fixture = Fixture::new(&database, Some(BotKey::new(&[7; 32])?))?;
        fixture.call(0, "bot_persona_save", "", 0, persona_json("p1", "botaa"));

        let unauthorized = fixture.call(2, "bot_persona_fetch", "alice", 0, reference("p1"));
        let missing = fixture.call(1, "bot_persona_fetch", "alice", 0, reference("nope"));
        assert_eq!(
            (unauthorized.kind.as_str(), missing.kind.as_str()),
            ("error", "error")
        );
        assert_eq!(unauthorized.content, missing.content);
        let foreign_index = fixture.call(2, "bot_persona_index", "alice", 0, String::new());
        assert_eq!(foreign_index.content, "[]");
        assert_eq!(
            fixture
                .call(2, "bot_persona_get", "", 0, reference("p1"))
                .kind,
            "error"
        );
        assert_eq!(
            fixture
                .call(1, "bot_persona_get", "alice", 0, reference("p1"))
                .content,
            "只能管理自己账号的人格"
        );

        assert_eq!(
            fixture
                .call(0, "bot_persona_save", "", 0, persona_json("p1", "botaa"))
                .kind,
            "error"
        );
        assert_eq!(
            fixture
                .call(0, "bot_persona_save", "", 5, persona_json("p1", "botaa"))
                .kind,
            "error"
        );
        assert_eq!(
            fixture
                .call(0, "bot_persona_save", "", 1, persona_json("p1", "ghost"))
                .kind,
            "error"
        );
        assert_eq!(
            fixture
                .call(0, "bot_persona_save", "", 1, persona_json("p1", "carol"))
                .revision,
            2
        );
        assert_eq!(
            fixture
                .call(1, "bot_persona_fetch", "alice", 0, reference("p1"))
                .kind,
            "error"
        );

        for index in 2..=20 {
            let saved = fixture.call(
                0,
                "bot_persona_save",
                "",
                0,
                persona_json(&format!("p{index}"), "botaa"),
            );
            assert_eq!(saved.revision, 1);
        }
        assert_eq!(
            fixture
                .call(0, "bot_persona_save", "", 0, persona_json("p21", "botaa"))
                .kind,
            "error"
        );
        assert_eq!(
            fixture
                .call(0, "bot_persona_delete", "", 0, reference("p1"))
                .kind,
            "bot_persona_delete"
        );
        assert_eq!(
            fixture
                .call(0, "bot_persona_save", "", 0, persona_json("p21", "botaa"))
                .revision,
            1
        );
        drop(fixture);
        std::fs::remove_file(database)?;
        Ok(())
    }

    #[test]
    fn persona_prompt_accepts_48kib_and_rejects_oversized() -> Result<()> {
        let database = std::env::temp_dir().join(format!(
            "lan-chat-persona-48k-{}.db",
            Uuid::new_v4()
        ));
        let mut fixture = Fixture::new(&database, Some(BotKey::new(&[7; 32])?))?;
        let large_ok = serde_json::to_string(&BotPersona {
            persona_id: "long_ok".into(),
            bot_user_code: "botaa".into(),
            system_prompt: "A".repeat(40 * 1024),
            custom_error_message: String::new(),
        })?;
        let saved = fixture.call(0, "bot_persona_save", "", 0, large_ok);
        assert_eq!(saved.kind, "bot_persona_save");
        assert_eq!(saved.revision, 1);

        let too_large = serde_json::to_string(&BotPersona {
            persona_id: "too_big".into(),
            bot_user_code: "botaa".into(),
            system_prompt: "B".repeat(BOT_PERSONA_PROMPT_MAX_BYTES + 1),
            custom_error_message: String::new(),
        })?;
        let rejected = fixture.call(0, "bot_persona_save", "", 0, too_large);
        assert_eq!(rejected.kind, "error");
        assert!(rejected.content.contains("48 KiB"));

        drop(fixture);
        let _ = std::fs::remove_file(database);
        Ok(())
    }
}
