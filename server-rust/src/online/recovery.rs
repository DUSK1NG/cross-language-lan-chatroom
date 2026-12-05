use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use lan_chat_protocol::{MAX_RECOVERY_BACKUP_BYTES, Message, ONLINE_CHUNK_BYTES};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::Deserialize;
use uuid::Uuid;

use super::Online;
use crate::store::{Identity, Rejected, now};

const EXPECTED_ALG: &str = "pbkdf2-sha256-chacha20poly1305-v1";
const MIN_ITERATIONS: u32 = 100_000;
const MAX_ITERATIONS: u32 = 1_000_000;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;

pub(super) struct RecoveryUpload {
    pub(super) logical_size: usize,
    pub(super) next_chunk: i64,
    pub(super) revision: i64,
    pub(super) buffer: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BackupEnvelope {
    v: u8,
    alg: String,
    iterations: u32,
    salt: String,
    nonce: String,
    ciphertext: String,
}

fn validate_backup_blob(blob_json: &str) -> Result<()> {
    ensure!(
        !blob_json.is_empty() && blob_json.len() <= MAX_RECOVERY_BACKUP_BYTES,
        Rejected("聊天记录备份大小超出允许范围")
    );
    let parsed: BackupEnvelope =
        serde_json::from_str(blob_json).map_err(|_| Rejected("聊天记录备份格式无效"))?;
    ensure!(parsed.v == 1, Rejected("不支持的聊天记录备份版本"));
    ensure!(parsed.alg == EXPECTED_ALG, Rejected("不支持的聊天记录备份加密算法"));
    ensure!(
        (MIN_ITERATIONS..=MAX_ITERATIONS).contains(&parsed.iterations),
        Rejected("聊天记录备份密钥派生参数超出安全范围")
    );
    let salt = BASE64
        .decode(&parsed.salt)
        .map_err(|_| Rejected("聊天记录备份 salt 无效"))?;
    ensure!(salt.len() == SALT_LEN, Rejected("聊天记录备份 salt 长度无效"));
    let nonce = BASE64
        .decode(&parsed.nonce)
        .map_err(|_| Rejected("聊天记录备份 nonce 无效"))?;
    ensure!(nonce.len() == NONCE_LEN, Rejected("聊天记录备份 nonce 长度无效"));
    let ciphertext = BASE64
        .decode(&parsed.ciphertext)
        .map_err(|_| Rejected("聊天记录备份密文无效"))?;
    ensure!(!ciphertext.is_empty(), Rejected("聊天记录备份密文不能为空"));
    Ok(())
}

impl Online {
    pub(super) fn recovery_backup(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
    ) -> Result<()> {
        let owner = &identity.code;
        match request.kind.as_str() {
            "recovery_backup_put" => self.recovery_put(id, owner, request),
            "recovery_backup_get" => self.recovery_get(id, owner, request),
            "recovery_backup_delete" => self.recovery_delete(id, owner, request),
            _ => unreachable!("recovery_backup dispatch"),
        }
    }

    fn recovery_put(&mut self, id: Uuid, owner: &str, request: &Message) -> Result<()> {
        let complete_blob = if let Some(chunk_idx) = request.chunk_index {
            ensure!(chunk_idx >= 0, Rejected("备份分片序号无效"));
            let chunk_bytes = request.content.as_bytes();
            ensure!(
                !chunk_bytes.is_empty() && chunk_bytes.len() <= ONLINE_CHUNK_BYTES as usize,
                Rejected("备份分片长度无效")
            );
            let peer = self.peers.get_mut(&id).ok_or(Rejected("连接已关闭"))?;
            if chunk_idx == 0 {
                let total = usize::try_from(request.logical_size)
                    .map_err(|_| Rejected("备份总长度无效"))?;
                ensure!(
                    (1..=MAX_RECOVERY_BACKUP_BYTES).contains(&total),
                    Rejected("聊天记录备份大小超出允许范围")
                );
                let mut buffer = Vec::with_capacity(total.min(64 * 1024));
                ensure!(chunk_bytes.len() <= total, Rejected("备份分片超出声明总长度"));
                buffer.extend_from_slice(chunk_bytes);
                if buffer.len() == total {
                    peer.recovery_upload = None;
                    Some((
                        String::from_utf8(buffer).map_err(|_| Rejected("备份内容必须是 UTF-8"))?,
                        request.revision,
                    ))
                } else {
                    peer.recovery_upload = Some(RecoveryUpload {
                        logical_size: total,
                        next_chunk: 1,
                        revision: request.revision,
                        buffer,
                    });
                    None
                }
            } else {
                let Some(upload) = peer.recovery_upload.as_mut() else {
                    return Err(Rejected("未找到进行中的备份上传").into());
                };
                if chunk_idx != upload.next_chunk {
                    peer.recovery_upload = None;
                    return Err(Rejected("备份分片顺序无效").into());
                }
                if upload.buffer.len().saturating_add(chunk_bytes.len()) > upload.logical_size {
                    peer.recovery_upload = None;
                    return Err(Rejected("备份分片超出声明总长度").into());
                }
                upload.buffer.extend_from_slice(chunk_bytes);
                upload.next_chunk += 1;
                if upload.buffer.len() == upload.logical_size {
                    let finished = peer.recovery_upload.take().expect("upload");
                    Some((
                        String::from_utf8(finished.buffer)
                            .map_err(|_| Rejected("备份内容必须是 UTF-8"))?,
                        finished.revision,
                    ))
                } else {
                    None
                }
            }
        } else {
            // Single-frame upload.
            if let Some(peer) = self.peers.get_mut(&id) {
                peer.recovery_upload = None;
            }
            Some((request.content.clone(), request.revision))
        };

        let Some((blob_json, expected_rev)) = complete_blob else {
            self.deliver(
                id,
                Message {
                    kind: "recovery_backup_put".into(),
                    command_id: request.command_id.clone(),
                    chunk_index: request.chunk_index,
                    content: "chunk_ok".into(),
                    ..Message::default()
                },
            );
            return Ok(());
        };

        validate_backup_blob(&blob_json)?;
        let tx = self
            .store
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing_rev: Option<i64> = tx
            .query_row(
                "SELECT revision FROM recovery_backups WHERE user_code=?",
                [owner],
                |row| row.get(0),
            )
            .optional()?;
        if expected_rev > 0 && existing_rev != Some(expected_rev) {
            return Err(Rejected("云端备份版本已更新，请先同步再覆盖").into());
        }
        let next_rev = existing_rev.unwrap_or(0).saturating_add(1);
        let updated_at = now();
        let byte_size = blob_json.len() as i64;
        tx.execute(
            "INSERT INTO recovery_backups(user_code,blob_json,byte_size,revision,updated_at)
             VALUES (?,?,?,?,?)
             ON CONFLICT(user_code) DO UPDATE SET
               blob_json=excluded.blob_json,
               byte_size=excluded.byte_size,
               revision=excluded.revision,
               updated_at=excluded.updated_at",
            params![owner, blob_json, byte_size, next_rev, updated_at],
        )?;
        tx.commit()?;

        self.deliver(
            id,
            Message {
                kind: "recovery_backup_put".into(),
                command_id: request.command_id.clone(),
                chunk_index: request.chunk_index,
                logical_size: byte_size,
                revision: next_rev,
                created_at: updated_at,
                content: "stored".into(),
                ..Message::default()
            },
        );
        Ok(())
    }

    fn recovery_get(&mut self, id: Uuid, owner: &str, request: &Message) -> Result<()> {
        let index = request.chunk_index.unwrap_or(0);
        ensure!(index >= 0, Rejected("备份分片序号无效"));
        let row: Option<(String, i64, String)> = self
            .store
            .0
            .query_row(
                "SELECT blob_json,revision,updated_at FROM recovery_backups WHERE user_code=?",
                [owner],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((blob_json, revision, updated_at)) = row else {
            self.deliver(
                id,
                Message {
                    kind: "recovery_backup_get".into(),
                    command_id: request.command_id.clone(),
                    revision: 0,
                    logical_size: 0,
                    content: String::new(),
                    ..Message::default()
                },
            );
            return Ok(());
        };
        let total = blob_json.len();
        let chunk_len = ONLINE_CHUNK_BYTES as usize;
        let offset = (index as usize).saturating_mul(chunk_len);
        ensure!(offset < total, Rejected("请求的备份分片超出范围"));
        let end = offset.saturating_add(chunk_len).min(total);
        // Recovery backup JSON is pure ASCII (base64 + ASCII keys/digits).
        let slice = blob_json
            .get(offset..end)
            .ok_or(Rejected("备份分片边界无效"))?;
        self.deliver(
            id,
            Message {
                kind: "recovery_backup_get".into(),
                command_id: request.command_id.clone(),
                chunk_index: Some(index),
                logical_size: total as i64,
                revision,
                created_at: updated_at,
                has_more: end < total,
                content: slice.to_owned(),
                ..Message::default()
            },
        );
        Ok(())
    }

    fn recovery_delete(&mut self, id: Uuid, owner: &str, request: &Message) -> Result<()> {
        self.store
            .0
            .execute("DELETE FROM recovery_backups WHERE user_code=?", [owner])?;
        if let Some(peer) = self.peers.get_mut(&id) {
            peer.recovery_upload = None;
        }
        self.deliver(
            id,
            Message {
                kind: "recovery_backup_delete".into(),
                command_id: request.command_id.clone(),
                content: "deleted".into(),
                ..Message::default()
            },
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use lan_chat_protocol::{MAX_RECOVERY_BACKUP_BYTES, ONLINE_CHUNK_BYTES};
    use tokio::sync::mpsc;

    fn sample_blob(payload_len: usize) -> String {
        let salt = BASE64.encode([7u8; 16]);
        let nonce = BASE64.encode([9u8; 12]);
        let ciphertext = BASE64.encode(vec![0x5au8; payload_len]);
        serde_json::json!({
            "v": 1,
            "alg": "pbkdf2-sha256-chacha20poly1305-v1",
            "iterations": 100_000,
            "salt": salt,
            "nonce": nonce,
            "ciphertext": ciphertext,
        })
        .to_string()
    }

    #[test]
    fn recovery_backup_put_get_delete_chunked_and_account_isolated() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("online-recovery-{}", Uuid::new_v4()));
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
        let mut online = Online::new(store, None, None);

        let (a_tx, mut a_rx) = mpsc::channel(64);
        let (b_tx, mut b_rx) = mpsc::channel(64);
        let a_id = Uuid::new_v4();
        let b_id = Uuid::new_v4();
        online.register(a_id, alice.clone(), a_tx, true, true)?;
        online.register(b_id, bob.clone(), b_tx, true, true)?;

        // Empty get returns revision 0 and empty content.
        online.recovery_backup(
            a_id,
            &alice,
            &Message {
                kind: "recovery_backup_get".into(),
                command_id: "g0".into(),
                ..Message::default()
            },
        )?;
        let empty = a_rx.try_recv()?;
        assert_eq!(empty.revision, 0);
        assert!(empty.content.is_empty());

        // Multi-chunk upload (> 40 KiB, stays inside 64 KiB frame limit).
        let big_blob = sample_blob(55 * 1024);
        assert!(big_blob.len() > ONLINE_CHUNK_BYTES as usize);
        let chunk_size = ONLINE_CHUNK_BYTES as usize;
        for (idx, chunk) in big_blob.as_bytes().chunks(chunk_size).enumerate() {
            online.recovery_backup(
                a_id,
                &alice,
                &Message {
                    kind: "recovery_backup_put".into(),
                    command_id: format!("p{idx}"),
                    chunk_index: Some(idx as i64),
                    logical_size: big_blob.len() as i64,
                    content: String::from_utf8(chunk.to_vec())?,
                    ..Message::default()
                },
            )?;
            let reply = a_rx.try_recv()?;
            assert_eq!(reply.kind, "recovery_backup_put");
            if (idx + 1) * chunk_size >= big_blob.len() {
                assert_eq!(reply.content, "stored");
                assert_eq!(reply.revision, 1);
            } else {
                assert_eq!(reply.content, "chunk_ok");
            }
        }

        // Bob cannot read Alice's backup (strict account isolation).
        online.recovery_backup(
            b_id,
            &bob,
            &Message {
                kind: "recovery_backup_get".into(),
                command_id: "bg".into(),
                ..Message::default()
            },
        )?;
        let bob_reply = b_rx.try_recv()?;
        assert_eq!(bob_reply.revision, 0);
        assert!(bob_reply.content.is_empty());

        // Alice downloads across chunks and reassembles byte-for-byte.
        let mut downloaded = String::new();
        let mut idx = 0i64;
        loop {
            online.recovery_backup(
                a_id,
                &alice,
                &Message {
                    kind: "recovery_backup_get".into(),
                    command_id: format!("dg{idx}"),
                    chunk_index: Some(idx),
                    ..Message::default()
                },
            )?;
            let part = a_rx.try_recv()?;
            assert_eq!(part.revision, 1);
            downloaded.push_str(&part.content);
            if !part.has_more {
                break;
            }
            idx += 1;
        }
        assert_eq!(downloaded, big_blob);

        // Oversized (> 4 MiB) and invalid algorithm blobs are rejected.
        assert!(
            online
                .recovery_backup(
                    a_id,
                    &alice,
                    &Message {
                        kind: "recovery_backup_put".into(),
                        chunk_index: Some(0),
                        logical_size: (MAX_RECOVERY_BACKUP_BYTES + 1) as i64,
                        content: "x".into(),
                        ..Message::default()
                    }
                )
                .is_err()
        );
        assert!(
            online
                .recovery_backup(
                    a_id,
                    &alice,
                    &Message {
                        kind: "recovery_backup_put".into(),
                        content: r#"{"v":1,"alg":"plaintext","iterations":100000,"salt":"AA==","nonce":"AA==","ciphertext":"AA=="}"#.into(),
                        ..Message::default()
                    }
                )
                .is_err()
        );

        // Delete removes only Alice's backup.
        online.recovery_backup(
            a_id,
            &alice,
            &Message {
                kind: "recovery_backup_delete".into(),
                command_id: "del".into(),
                ..Message::default()
            },
        )?;
        let del = a_rx.try_recv()?;
        assert_eq!(del.content, "deleted");

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
