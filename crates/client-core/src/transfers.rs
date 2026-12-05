use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use lan_chat_protocol::{
    ATTACHMENT_CHUNK_BYTES, E2EE_GROUP_TEXT, MAX_ATTACHMENT_BYTES, MAX_ONLINE_FILE_BYTES,
    MAX_ONLINE_IMAGE_BYTES, Message, ONLINE_CHUNK_BYTES,
};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    fs::{File, OpenOptions},
    io::{AsyncReadExt, AsyncWriteExt},
};
use uuid::Uuid;

use crate::{
    Client, Edition, Payload, checksum, filename,
    mls::{Mls, derive_wrap_key},
    session::{Network, StaleEpochError, TransportLost},
};

const MLS: &str = "mls-v1";
pub(crate) const MLS_TEXT: &str = "mls-text-v1";
pub(crate) const UNDECRYPTABLE_PLACEHOLDER: &str = "[加密消息 · 当前设备无此历史密钥]";

pub(crate) fn room_mls_group_id(room: &str) -> String {
    format!("lan-chat-room/{}", checksum(room.as_bytes()))
}

pub(crate) fn online_mls_group_id(group_id: &str) -> String {
    format!("lan-chat-group/{group_id}")
}

pub(crate) fn dm_mls_group_id(first: &str, second: &str) -> String {
    let a = first.trim().to_ascii_lowercase();
    let b = second.trim().to_ascii_lowercase();
    if a <= b {
        format!("lan-chat-dm/{a}:{b}")
    } else {
        format!("lan-chat-dm/{b}:{a}")
    }
}

pub(crate) fn account_of_identity(id: &str) -> &str {
    id.split_once('#').map_or(id, |(account, _)| account)
}

pub(crate) fn is_bot_peer(code: &str, title: &str) -> bool {
    let code_lower = code.trim().to_ascii_lowercase();
    if code_lower.starts_with("bot") {
        return true;
    }
    let title_lower = title.to_ascii_lowercase();
    title.contains("机器人")
        || title_lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| matches!(word, "ai" | "bot"))
}

fn actor_field(self_id: &str) -> String {
    if self_id.contains('#') {
        self_id.to_owned()
    } else {
        String::new()
    }
}

pub struct Cryptography {
    pub mls: Mls,
    pub(crate) identity: String,
    storage_path: Option<PathBuf>,
    cache_path: Option<PathBuf>,
    wrap_key: Option<[u8; 32]>,
    groups: HashMap<String, Group>,
    manifests: HashMap<String, Manifest>,
    message_attachments: HashMap<(String, String), String>,
    decrypted_texts: HashMap<(String, String), String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalCacheV1 {
    v: u8,
    manifests: HashMap<String, Manifest>,
    message_attachments: Vec<(String, String, String)>,
    decrypted_texts: Vec<(String, String, String)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SealedLocalCache {
    v: u8,
    nonce: String,
    ciphertext: String,
}

fn cache_aad(identity: &str) -> Vec<u8> {
    format!("lan-chat/mls-cache/v1\nidentity={identity}\n").into_bytes()
}

fn seal_cache(identity: &str, wrap_key: &[u8; 32], cache: &LocalCacheV1) -> Result<Vec<u8>> {
    let mut plaintext = serde_json::to_vec(cache)?;
    let mut nonce_bytes = [0u8; 12];
    SystemRandom::new()
        .fill(&mut nonce_bytes)
        .map_err(|_| anyhow::anyhow!("生成缓存随机数失败"))?;
    let key = LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, wrap_key).map_err(|_| anyhow::anyhow!("缓存密钥无效"))?,
    );
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(cache_aad(identity)),
        &mut plaintext,
    )
    .map_err(|_| anyhow::anyhow!("本地缓存加密失败"))?;
    Ok(serde_json::to_vec(&SealedLocalCache {
        v: 1,
        nonce: STANDARD.encode(nonce_bytes),
        ciphertext: STANDARD.encode(plaintext),
    })?)
}

fn open_cache(identity: &str, wrap_key: &[u8; 32], bytes: &[u8]) -> Result<LocalCacheV1> {
    let sealed: SealedLocalCache = serde_json::from_slice(bytes)?;
    ensure!(sealed.v == 1, "缓存版本不支持");
    let nonce_vec = STANDARD.decode(&sealed.nonce)?;
    let nonce_bytes: [u8; 12] = nonce_vec
        .try_into()
        .map_err(|_| anyhow::anyhow!("缓存随机数无效"))?;
    let mut data = STANDARD.decode(&sealed.ciphertext)?;
    let key = LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, wrap_key).map_err(|_| anyhow::anyhow!("缓存密钥无效"))?,
    );
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(cache_aad(identity)),
            &mut data,
        )
        .map_err(|_| anyhow::anyhow!("本地缓存解密失败"))?;
    let parsed: LocalCacheV1 = serde_json::from_slice(plain)?;
    ensure!(parsed.v == 1, "缓存内容版本不支持");
    Ok(parsed)
}

struct Group {
    room: String,
    epoch: u64,
    welcome_digest: String,
}

impl Cryptography {
    #[cfg(test)]
    pub fn new(identity: &str) -> Result<Self> {
        let identity = identity.to_ascii_lowercase();
        Ok(Self {
            mls: Mls::new(&identity)?,
            identity,
            storage_path: None,
            cache_path: None,
            wrap_key: None,
            groups: HashMap::new(),
            manifests: HashMap::new(),
            message_attachments: HashMap::new(),
            decrypted_texts: HashMap::new(),
        })
    }

    pub fn load_or_init(
        dir: &Path,
        edition: Edition,
        identity: &str,
        device_secret: &str,
    ) -> Result<(Self, bool)> {
        let identity_lower = identity.trim().to_ascii_lowercase();
        let id_hash = checksum(identity_lower.as_bytes());
        let storage_path = dir.join(format!("mls-state-{}-{id_hash}.enc", edition.as_str()));
        let cache_path = dir.join(format!("mls-cache-{}-{id_hash}.enc", edition.as_str()));
        let wrap_key = derive_wrap_key(
            device_secret.as_bytes(),
            &format!("mls-state/{}/{}", edition.as_str(), identity_lower),
        )?;
        let existing = std::fs::read(&storage_path).ok();
        let (mls, was_reset) =
            Mls::recover_or_reset(&identity_lower, existing.as_deref(), &wrap_key)?;
        let mut groups = HashMap::new();
        for group_id in mls.group_ids() {
            let room = group_id
                .strip_prefix("lan-chat-group/")
                .unwrap_or("")
                .to_owned();
            groups.insert(
                group_id.clone(),
                Group {
                    room,
                    epoch: mls.epoch(&group_id).unwrap_or(0),
                    welcome_digest: String::new(),
                },
            );
        }
        let mut manifests = HashMap::new();
        let mut message_attachments = HashMap::new();
        let mut decrypted_texts = HashMap::new();
        if let Ok(cache_bytes) = std::fs::read(&cache_path)
            && let Ok(cached) = open_cache(&identity_lower, &wrap_key, &cache_bytes)
        {
            manifests = cached.manifests;
            for (sender, msg_id, att_id) in cached.message_attachments {
                message_attachments.insert((sender, msg_id), att_id);
            }
            for (sender, msg_id, text) in cached.decrypted_texts {
                decrypted_texts.insert((sender, msg_id), text);
            }
        }
        let mut crypto = Self {
            mls,
            identity: identity_lower,
            storage_path: Some(storage_path),
            cache_path: Some(cache_path),
            wrap_key: Some(wrap_key),
            groups,
            manifests,
            message_attachments,
            decrypted_texts,
        };
        if was_reset || existing.is_none() {
            let _ = crypto.persist();
        }
        Ok((crypto, was_reset))
    }

    pub fn persist(&mut self) -> Result<()> {
        let (Some(path), Some(wrap_key)) = (&self.storage_path, &self.wrap_key) else {
            return Ok(());
        };
        let sealed = self.mls.export_snapshot(wrap_key)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("enc.tmp");
        std::fs::write(&temp, &sealed)?;
        std::fs::rename(&temp, path)?;
        if let Some(cache_path) = &self.cache_path {
            let cache = LocalCacheV1 {
                v: 1,
                manifests: self.manifests.clone(),
                message_attachments: self
                    .message_attachments
                    .iter()
                    .map(|((s, m), a)| (s.clone(), m.clone(), a.clone()))
                    .collect(),
                decrypted_texts: self
                    .decrypted_texts
                    .iter()
                    .map(|((s, m), t)| (s.clone(), m.clone(), t.clone()))
                    .collect(),
            };
            let sealed_cache = seal_cache(&self.identity, wrap_key, &cache)?;
            let cache_tmp = cache_path.with_extension("enc.tmp");
            std::fs::write(&cache_tmp, &sealed_cache)?;
            std::fs::rename(&cache_tmp, cache_path)?;
        }
        Ok(())
    }

    pub fn reset_identity(&mut self) -> Result<Vec<u8>> {
        self.mls = Mls::new(&self.identity)?;
        self.groups.clear();
        self.persist()?;
        self.mls.key_package()
    }

    pub fn export_mls_snapshot_for_backup(&mut self) -> Result<Option<String>> {
        let Some(wrap_key) = self.wrap_key else {
            return Ok(None);
        };
        let sealed = self.mls.export_snapshot(&wrap_key)?;
        Ok(Some(STANDARD.encode(sealed)))
    }

    pub fn cache_plaintext(&mut self, sender_code: &str, message_id: &str, plaintext: &str) {
        if !message_id.is_empty() {
            self.decrypted_texts.insert(
                (sender_code.to_ascii_lowercase(), message_id.to_owned()),
                plaintext.to_owned(),
            );
        }
    }

    pub fn protect_group_text(
        &mut self,
        group_id: &str,
        message_id: &str,
        plaintext: &str,
    ) -> Result<Value> {
        let epoch = self.mls.epoch(group_id).context("MLS 群组尚未就绪")?;
        let sealed = self.mls.protect(group_id, plaintext.as_bytes())?;
        let envelope = Envelope {
            v: 1,
            alg: MLS_TEXT.into(),
            group_id: group_id.into(),
            epoch,
            ciphertext: opaque(sealed)?,
        };
        let account = account_of_identity(&self.identity).to_owned();
        self.cache_plaintext(&account, message_id, plaintext);
        let _ = self.persist();
        Ok(serde_json::to_value(envelope)?)
    }

    pub fn unprotect_group_text(&mut self, message: &Message) -> Result<Option<String>> {
        let Some(encrypted) = &message.crypto else {
            return Ok(None);
        };
        if encrypted.get("alg").and_then(Value::as_str) != Some(MLS_TEXT) {
            return Ok(None);
        }
        if message.recalled {
            return Ok(Some(lan_chat_protocol::RECALLED_MESSAGE.into()));
        }
        let key = (
            message.user_code.to_ascii_lowercase(),
            message.message_id.clone(),
        );
        if let Some(cached) = self.decrypted_texts.get(&key) {
            return Ok(Some(cached.clone()));
        }
        let envelope: Envelope = serde_json::from_value(encrypted.clone())?;
        ensure!(envelope.v == 1, "加密消息版本不受支持");
        if !self.mls.has_group(&envelope.group_id) {
            return Ok(Some(UNDECRYPTABLE_PLACEHOLDER.into()));
        }
        let decoded = STANDARD.decode(&envelope.ciphertext)?;
        match self
            .mls
            .unprotect(&envelope.group_id, &decoded, &message.user_code)
        {
            Ok(plain_bytes) => {
                let text = String::from_utf8(plain_bytes).context("解密后的消息不是有效 UTF-8")?;
                self.decrypted_texts.insert(key, text.clone());
                let _ = self.persist();
                Ok(Some(text))
            }
            Err(_) => Ok(Some(UNDECRYPTABLE_PLACEHOLDER.into())),
        }
    }

    pub fn track_group(&mut self, group_id: &str, scope: &str, epoch: u64) {
        self.groups
            .entry(group_id.to_owned())
            .and_modify(|group| {
                if !scope.is_empty() {
                    group.room = scope.to_owned();
                }
                group.epoch = epoch;
            })
            .or_insert(Group {
                room: scope.to_owned(),
                epoch,
                welcome_digest: String::new(),
            });
    }
}

// Both arrive from other clients over the network, so they accept their known fields and nothing else.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    v: u8,
    attachment_id: String,
    file_name: String,
    room: String,
    group_id: String,
    logical_size: i64,
    chunk_size: i64,
    epoch: u64,
    key: String,
}

impl Manifest {
    fn check(&self) -> Result<()> {
        ensure!(
            self.v == 1
                && Uuid::parse_str(&self.attachment_id).is_ok()
                && valid_name(&self.file_name)
                && !self.room.is_empty()
                && !self.group_id.is_empty()
                && (self.epoch > 0 || self.group_id.starts_with("lan-chat-room/"))
                && (1..=MAX_ATTACHMENT_BYTES).contains(&self.logical_size)
                && self.chunk_size == ATTACHMENT_CHUNK_BYTES
                && STANDARD.decode(&self.key)?.len() == 32,
            "加密附件清单无效"
        );
        Ok(())
    }

    fn count(&self) -> i64 {
        (self.logical_size - 1) / self.chunk_size + 1
    }

    fn size(&self, index: i64) -> usize {
        (self.logical_size - index * self.chunk_size).min(self.chunk_size) as usize
    }

    fn key_nonce(&self, index: i64) -> Result<(LessSafeKey, Nonce, Vec<u8>)> {
        let key = UnboundKey::new(&AES_256_GCM, &STANDARD.decode(&self.key)?)
            .map_err(|_| anyhow::anyhow!("附件密钥无效"))?;
        let aad = format!("lan-chat/attachment-aead/v1\nattachment_id={}\nroom={}\ngroup_id={}\nlogical_size={}\nchunk_size={}\nchunk_index={}\n",
            self.attachment_id,self.room,self.group_id,self.logical_size,self.chunk_size,index).into_bytes();
        let nonce = digest(
            &SHA256,
            &[b"lan-chat/attachment-nonce/v1\n".as_slice(), &aad].concat(),
        );
        let nonce = Nonce::assume_unique_for_key(nonce.as_ref()[..12].try_into()?);
        Ok((LessSafeKey::new(key), nonce, aad))
    }

    fn summary(&self) -> Value {
        json!({"attachmentId":self.attachment_id,"fileName":self.file_name,"logicalSize":self.logical_size,
            "totalChunks":self.count(),"status":"available"})
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    v: u8,
    alg: String,
    group_id: String,
    epoch: u64,
    ciphertext: String,
}

impl Client {
    pub(crate) fn mls_event(&self, network: &Network, message: &Message) -> Result<()> {
        let mut guard = network.crypto.lock().expect("MLS state");
        let Some(crypto) = guard.as_mut() else {
            return Ok(());
        };
        let id = &message.group_id;
        match message.kind.as_str() {
            "mls.group.welcome" if !message.welcome.is_empty() => {
                if !message.target_user_code.eq_ignore_ascii_case(&crypto.identity) {
                    // Online broadcasts welcomes across all sessions of an account; ignore welcomes addressed to sibling devices.
                    if account_of_identity(&message.target_user_code)
                        .eq_ignore_ascii_case(account_of_identity(&crypto.identity))
                    {
                        return Ok(());
                    }
                    anyhow::bail!("MLS 邀请的目标、版本或校验值无效");
                }
                ensure!(
                    message.epoch > 0
                        && message.welcome_digest == checksum(message.welcome.as_bytes()),
                    "MLS 邀请的目标、版本或校验值无效"
                );
                let new = if let Some(existing) = crypto.groups.get(id)
                    && existing.welcome_digest == message.welcome_digest
                    && !existing.welcome_digest.is_empty()
                {
                    false
                } else {
                    if crypto.mls.has_group(id) {
                        // Accepting a fresh welcome after a key reset replaces stale local group state.
                        crypto.mls.drop_group(id);
                    }
                    crypto.mls.join(id, &STANDARD.decode(&message.welcome)?)?;
                    crypto.groups.insert(
                        id.clone(),
                        Group {
                            room: message.room.clone(),
                            epoch: message.epoch,
                            welcome_digest: message.welcome_digest.clone(),
                        },
                    );
                    let _ = crypto.persist();
                    true
                };
                network.send(Message {
                    kind: "mls.group.welcome.accept".into(),
                    protocol_version: MLS.into(),
                    user_code: actor_field(&crypto.identity),
                    group_id: id.clone(),
                    room: message.room.clone(),
                    target_user_code: crypto.identity.clone(),
                    epoch: message.epoch,
                    proposal_id: message.proposal_id.clone(),
                    welcome_digest: message.welcome_digest.clone(),
                    ..Message::default()
                })?;
                if new {
                    network.send(Message {
                        kind: "mls.key_package.publish".into(),
                        protocol_version: MLS.into(),
                        user_code: actor_field(&crypto.identity),
                        key_package: opaque(crypto.mls.key_package()?)?,
                        ..Message::default()
                    })?;
                    let _ = crypto.persist();
                }
            }
            "mls.group.proposal" | "mls.group.commit" => {
                let value = if message.kind == "mls.group.commit" {
                    &message.commit
                } else {
                    &message.proposal
                };
                if value.is_empty() || !crypto.mls.has_group(id) {
                    return Ok(());
                }
                let local_epoch = crypto.mls.epoch(id).unwrap_or(0);
                if message.epoch <= local_epoch {
                    return Ok(());
                }
                if local_epoch.checked_add(1) != Some(message.epoch) {
                    // Missed intermediate epochs: request sync catch-up asynchronously.
                    let _ = network.send(Message {
                        kind: "mls.group.sync".into(),
                        user_code: actor_field(&crypto.identity),
                        group_id: id.clone(),
                        room: message.room.clone(),
                        epoch: local_epoch,
                        ..Message::default()
                    });
                    return Ok(());
                }
                let body = STANDARD.decode(value)?;
                if message.kind == "mls.group.commit" {
                    crypto.mls.handle_commit(id, &body)?;
                    crypto.track_group(id, &message.room, message.epoch);
                } else {
                    crypto.mls.handle_proposal(id, &body)?;
                }
                let _ = crypto.persist();
            }
            "mls.group.rejoin_request" => {
                if message.action.eq_ignore_ascii_case("reset") {
                    crypto.mls.drop_group(id);
                    crypto.groups.remove(id);
                    let _ = crypto.persist();
                    return Ok(());
                }
                if !crypto.mls.has_group(id) || message.target_user_code.is_empty() {
                    return Ok(());
                }
                let target = message.target_user_code.to_ascii_lowercase();
                if target == crypto.identity {
                    return Ok(());
                }
                let scope = message.room.clone();
                let group_id = id.clone();
                let net = network.clone();
                drop(guard);
                tokio::spawn(async move {
                    let _ = Self::readd_member_after_reset(&net, &scope, &group_id, &target).await;
                });
            }
            _ => (),
        }
        Ok(())
    }

    async fn readd_member_after_reset(
        network: &Network,
        scope: &str,
        group_id: &str,
        target: &str,
    ) -> Result<()> {
        let already_in_roster = {
            let guard = network.crypto.lock().expect("MLS state");
            guard
                .as_ref()
                .and_then(|c| c.mls.members(group_id).ok())
                .is_some_and(|list| list.iter().any(|m| m.eq_ignore_ascii_case(target)))
        };
        if already_in_roster {
            let _ = Self::commit_remove_member(network, scope, group_id, target).await;
        }
        Self::commit_add_member(network, scope, group_id, target).await
    }

    async fn commit_add_leaf(
        network: &Network,
        scope: &str,
        group_id: &str,
        member_leaf: &str,
        package_b64: Option<&str>,
    ) -> Result<()> {
        for _ in 0..3 {
            let package_bytes = if let Some(b64) = package_b64 {
                STANDARD.decode(b64)?
            } else {
                let pkg_reply = network
                    .request(Message {
                        kind: "mls.key_package.fetch".into(),
                        protocol_version: MLS.into(),
                        room: scope.to_owned(),
                        group_id: group_id.to_owned(),
                        target_user_code: member_leaf.to_owned(),
                        ..Message::default()
                    })
                    .await?;
                STANDARD.decode(&pkg_reply.key_package)?
            };
            let proposal_id = format!("add-{}", Uuid::new_v4());
            let (staged, self_id) = {
                let mut guard = network.crypto.lock().expect("MLS state");
                let crypto = guard.as_mut().context("加密组件未就绪")?;
                if crypto
                    .mls
                    .members(group_id)
                    .unwrap_or_default()
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(member_leaf))
                {
                    return Ok(());
                }
                (
                    crypto.mls.add_staged(group_id, &package_bytes, member_leaf)?,
                    crypto.identity.clone(),
                )
            };
            let base = Message {
                protocol_version: MLS.into(),
                user_code: actor_field(&self_id),
                room: scope.to_owned(),
                group_id: group_id.to_owned(),
                epoch: staged.epoch,
                proposal_id,
                ..Message::default()
            };
            let prop_res = network
                .request(Message {
                    kind: "mls.group.proposal".into(),
                    action: "add".into(),
                    target_user_code: member_leaf.to_owned(),
                    proposal: opaque(staged.proposal)?,
                    ..base.clone()
                })
                .await;
            if let Err(err) = prop_res {
                let _ = Self::rollback_and_sync(network, scope, group_id).await;
                if err.is::<StaleEpochError>() {
                    continue;
                }
                return Err(err);
            }
            let commit_res = network
                .request(Message {
                    kind: "mls.group.commit".into(),
                    commit: opaque(staged.commit)?,
                    ..base.clone()
                })
                .await;
            if let Err(err) = commit_res {
                let _ = Self::rollback_and_sync(network, scope, group_id).await;
                if err.is::<StaleEpochError>() {
                    continue;
                }
                return Err(err);
            }
            {
                let mut guard = network.crypto.lock().expect("MLS state");
                if let Some(crypto) = guard.as_mut() {
                    let ep = crypto.mls.apply_pending_commit(group_id)?;
                    crypto.track_group(group_id, scope, ep);
                    let _ = crypto.persist();
                }
            }
            let welcome = opaque(staged.welcome)?;
            network
                .request(Message {
                    kind: "mls.group.welcome".into(),
                    target_user_code: member_leaf.to_owned(),
                    welcome_digest: checksum(welcome.as_bytes()),
                    welcome,
                    ..base
                })
                .await?;
            return Ok(());
        }
        anyhow::bail!("并发成员变更重试次数已用尽，请稍后再试")
    }

    async fn commit_add_member(
        network: &Network,
        scope: &str,
        group_id: &str,
        member: &str,
    ) -> Result<()> {
        if member.contains('#') {
            return Box::pin(Self::commit_add_leaf(network, scope, group_id, member, None)).await;
        }
        let pkg_reply = network
            .request(Message {
                kind: "mls.key_package.fetch".into(),
                protocol_version: MLS.into(),
                room: scope.to_owned(),
                group_id: group_id.to_owned(),
                target_user_code: member.to_owned(),
                ..Message::default()
            })
            .await?;
        let self_id = {
            let guard = network.crypto.lock().expect("MLS state");
            guard
                .as_ref()
                .map(|c| c.identity.clone())
                .unwrap_or_default()
        };
        if !pkg_reply.users.is_empty() {
            for entry in &pkg_reply.users {
                if let Some((leaf, kp_b64)) = entry.split_once(' ') {
                    if leaf.eq_ignore_ascii_case(&self_id) {
                        continue;
                    }
                    let _ = Box::pin(Self::commit_add_leaf(
                        network,
                        scope,
                        group_id,
                        leaf,
                        Some(kp_b64),
                    ))
                    .await;
                }
            }
            return Ok(());
        }
        if member.eq_ignore_ascii_case(&self_id) {
            return Ok(());
        }
        Box::pin(Self::commit_add_leaf(
            network,
            scope,
            group_id,
            member,
            Some(&pkg_reply.key_package),
        ))
        .await
    }

    async fn commit_remove_member(
        network: &Network,
        scope: &str,
        group_id: &str,
        member: &str,
    ) -> Result<()> {
        for _ in 0..3 {
            let proposal_id = format!("rm-{}", Uuid::new_v4());
            let (staged, self_id) = {
                let mut guard = network.crypto.lock().expect("MLS state");
                let crypto = guard.as_mut().context("加密组件未就绪")?;
                if !crypto
                    .mls
                    .members(group_id)
                    .unwrap_or_default()
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(member))
                {
                    return Ok(());
                }
                (
                    crypto.mls.remove_staged(group_id, member)?,
                    crypto.identity.clone(),
                )
            };
            let base = Message {
                protocol_version: MLS.into(),
                user_code: actor_field(&self_id),
                room: scope.to_owned(),
                group_id: group_id.to_owned(),
                epoch: staged.epoch,
                proposal_id,
                ..Message::default()
            };
            let prop_res = network
                .request(Message {
                    kind: "mls.group.proposal".into(),
                    action: "remove".into(),
                    target_user_code: member.to_owned(),
                    proposal: opaque(staged.proposal)?,
                    ..base.clone()
                })
                .await;
            if let Err(err) = prop_res {
                let _ = Self::rollback_and_sync(network, scope, group_id).await;
                if err.is::<StaleEpochError>() {
                    continue;
                }
                return Err(err);
            }
            let commit_res = network
                .request(Message {
                    kind: "mls.group.commit".into(),
                    commit: opaque(staged.commit)?,
                    ..base
                })
                .await;
            if let Err(err) = commit_res {
                let _ = Self::rollback_and_sync(network, scope, group_id).await;
                if err.is::<StaleEpochError>() {
                    continue;
                }
                return Err(err);
            }
            {
                let mut guard = network.crypto.lock().expect("MLS state");
                if let Some(crypto) = guard.as_mut() {
                    let ep = crypto.mls.apply_pending_commit(group_id)?;
                    crypto.track_group(group_id, scope, ep);
                    let _ = crypto.persist();
                }
            }
            return Ok(());
        }
        anyhow::bail!("并发移除成员重试次数已用尽，请稍后再试")
    }

    async fn rollback_and_sync(network: &Network, scope: &str, group_id: &str) -> Result<()> {
        let (local_epoch, self_id) = {
            let mut guard = network.crypto.lock().expect("MLS state");
            if let Some(crypto) = guard.as_mut() {
                let _ = crypto.mls.discard_pending(group_id);
                (
                    crypto.mls.epoch(group_id).unwrap_or(0),
                    crypto.identity.clone(),
                )
            } else {
                (0, String::new())
            }
        };
        let _ = network
            .request(Message {
                kind: "mls.group.sync".into(),
                user_code: actor_field(&self_id),
                group_id: group_id.to_owned(),
                room: scope.to_owned(),
                epoch: local_epoch,
                ..Message::default()
            })
            .await?;
        Ok(())
    }

    pub(crate) async fn ensure_group_e2ee(
        &self,
        network: &Network,
        scope: &str,
        group_id: &str,
        target_members: &[String],
    ) -> Result<()> {
        let (has_local, local_epoch, self_id) = {
            let guard = network.crypto.lock().expect("MLS state");
            let crypto = guard.as_ref().context("加密组件未就绪")?;
            (
                crypto.mls.has_group(group_id),
                crypto.mls.epoch(group_id).unwrap_or(0),
                crypto.identity.clone(),
            )
        };
        let sync_reply = network
            .request(Message {
                kind: "mls.group.sync".into(),
                user_code: actor_field(&self_id),
                group_id: group_id.to_owned(),
                room: scope.to_owned(),
                epoch: local_epoch,
                ..Message::default()
            })
            .await?;
        if sync_reply.content == "not_found" {
            let create_reply = network
                .request(Message {
                    kind: "mls.group.create".into(),
                    user_code: actor_field(&self_id),
                    group_id: group_id.to_owned(),
                    room: scope.to_owned(),
                    ..Message::default()
                })
                .await?;
            if create_reply.content == "created" {
                let mut guard = network.crypto.lock().expect("MLS state");
                let crypto = guard.as_mut().context("加密组件未就绪")?;
                if crypto.mls.has_group(group_id) {
                    crypto.mls.drop_group(group_id);
                }
                crypto.mls.create(group_id)?;
                crypto.track_group(group_id, scope, 0);
                let _ = crypto.persist();
            } else if !has_local {
                let _ = network
                    .request(Message {
                        kind: "mls.group.rejoin_request".into(),
                        user_code: actor_field(&self_id),
                        group_id: group_id.to_owned(),
                        room: scope.to_owned(),
                        ..Message::default()
                    })
                    .await;
                anyhow::bail!("正在等待群内成员同步加密钥匙，请稍后重试");
            }
        } else {
            let now_has = {
                let guard = network.crypto.lock().expect("MLS state");
                guard.as_ref().is_some_and(|c| c.mls.has_group(group_id))
            };
            if !now_has {
                let sole_self = sync_reply.users.is_empty()
                    || (sync_reply.users.len() == 1
                        && sync_reply.users[0].eq_ignore_ascii_case(&self_id));
                let _ = network
                    .request(Message {
                        kind: "mls.group.rejoin_request".into(),
                        user_code: actor_field(&self_id),
                        group_id: group_id.to_owned(),
                        room: scope.to_owned(),
                        action: if sole_self { "reset".into() } else { String::new() },
                        ..Message::default()
                    })
                    .await?;
                if sole_self {
                    let create_reply = network
                        .request(Message {
                            kind: "mls.group.create".into(),
                            user_code: actor_field(&self_id),
                            group_id: group_id.to_owned(),
                            room: scope.to_owned(),
                            ..Message::default()
                        })
                        .await?;
                    if create_reply.content == "created" {
                        let mut guard = network.crypto.lock().expect("MLS state");
                        let crypto = guard.as_mut().context("加密组件未就绪")?;
                        crypto.mls.create(group_id)?;
                        crypto.track_group(group_id, scope, 0);
                        let _ = crypto.persist();
                    }
                } else {
                    anyhow::bail!("正在等待群内在线成员同步加密钥匙，请稍后重试");
                }
            }
        }

        // Reconcile membership: remove departed/kicked accounts first (rotates key), then add missing device leaves.
        let current_roster = {
            let guard = network.crypto.lock().expect("MLS state");
            guard
                .as_ref()
                .and_then(|c| c.mls.members(group_id).ok())
                .unwrap_or_default()
        };
        let desired_accounts: std::collections::HashSet<String> = target_members
            .iter()
            .map(|m| account_of_identity(m).to_ascii_lowercase())
            .collect();
        for existing in &current_roster {
            let lower = existing.to_ascii_lowercase();
            let acct = account_of_identity(&lower);
            if lower != self_id && !desired_accounts.is_empty() && !desired_accounts.contains(acct) {
                let _ = Box::pin(Self::commit_remove_member(network, scope, group_id, &lower)).await;
            }
        }
        let refreshed_roster: std::collections::HashSet<String> = {
            let guard = network.crypto.lock().expect("MLS state");
            guard
                .as_ref()
                .and_then(|c| c.mls.members(group_id).ok())
                .unwrap_or_default()
                .into_iter()
                .map(|m| m.to_ascii_lowercase())
                .collect()
        };
        let include_self_siblings = self_id.contains('#');
        for member in target_members {
            let lower = member.to_ascii_lowercase();
            let is_self_acct = lower == account_of_identity(&self_id);
            if is_self_acct && !include_self_siblings {
                continue;
            }
            if !include_self_siblings && refreshed_roster.contains(&lower) {
                continue;
            }
            let _ = Box::pin(Self::commit_add_member(network, scope, group_id, &lower)).await;
        }
        Ok(())
    }

    pub(crate) fn decrypt_group_text(&self, network: &Network, message: &mut Message) {
        if message
            .crypto
            .as_ref()
            .and_then(|v| v.get("alg"))
            .and_then(Value::as_str)
            != Some(MLS_TEXT)
        {
            return;
        }
        let mut guard = network.crypto.lock().expect("MLS state");
        let Some(crypto) = guard.as_mut() else {
            message.content = UNDECRYPTABLE_PLACEHOLDER.into();
            return;
        };
        match crypto.unprotect_group_text(message) {
            Ok(Some(plain)) => message.content = plain,
            Ok(None) => {}
            Err(_) => message.content = UNDECRYPTABLE_PLACEHOLDER.into(),
        }
    }

    pub(crate) fn attachment_summary(
        &self,
        network: &Network,
        message: &Message,
    ) -> Result<Option<Value>> {
        let Some(encrypted) = &message.crypto else {
            return Ok(None);
        };
        if message.recalled || message.kind != "chat" {
            return Ok(None);
        }
        let mut guard = network.crypto.lock().expect("MLS state");
        let Some(crypto) = guard.as_mut() else {
            return Ok(None);
        };
        let key = (
            message.user_code.to_ascii_lowercase(),
            message.message_id.clone(),
        );
        if let Some(id) = crypto.message_attachments.get(&key) {
            return Ok(Some(crypto.manifests[id].summary()));
        }
        if encrypted.get("alg").and_then(Value::as_str) != Some(MLS) {
            return Ok(None);
        }
        let envelope: Envelope = serde_json::from_value(encrypted.clone())?;
        let Some(group) = crypto.groups.get(&envelope.group_id) else {
            return Ok(None);
        };
        ensure!(
            envelope.v == 1
                && (group.room.is_empty() || group.room == message.room)
                && envelope.epoch <= group.epoch,
            "加密附件群组信息不匹配"
        );
        let plain = match crypto.mls.unprotect(
            &envelope.group_id,
            &STANDARD.decode(envelope.ciphertext)?,
            &message.user_code,
        ) {
            Ok(plain) => plain,
            Err(_) => return Ok(None),
        };
        let manifest: Manifest = serde_json::from_slice(&plain)?;
        manifest.check()?;
        ensure!(
            manifest.group_id == envelope.group_id
                && manifest.room == message.room
                && manifest.epoch == envelope.epoch,
            "附件清单与消息不匹配"
        );
        let summary = manifest.summary();
        crypto
            .message_attachments
            .insert(key, manifest.attachment_id.clone());
        crypto
            .manifests
            .insert(manifest.attachment_id.clone(), manifest);
        let _ = crypto.persist();
        Ok(Some(summary))
    }

    pub(crate) async fn upload(
        &self,
        network: &Network,
        id: &str,
        room: &str,
        path: &Path,
    ) -> Result<()> {
        let (members, e2ee_text_supported) = {
            let state = self.state.lock().expect("client state");
            let members = state
                .members
                .iter()
                .filter(|member| {
                    member.room == room
                        && !member
                            .user_code
                            .eq_ignore_ascii_case(&state.identity.user_code)
                })
                .map(|member| member.user_code.clone())
                .collect::<Vec<_>>();
            let e2ee = state
                .session
                .as_ref()
                .is_some_and(|session| session.has(E2EE_GROUP_TEXT));
            (members, e2ee)
        };
        ensure!(!members.is_empty(), "频道中没有可用的在线接收者");
        let mut file = File::open(path).await?;
        let info = file.metadata().await?;
        ensure!(
            info.is_file() && (1..=MAX_ATTACHMENT_BYTES as u64).contains(&info.len()),
            "请选择大于 0 字节且不超过 5 GiB 的文件"
        );

        let init = network
            .request(Message {
                kind: "attachment.init".into(),
                room: room.into(),
                logical_size: info.len() as i64,
                ..Message::default()
            })
            .await?;
        ensure!(
            Uuid::parse_str(&init.upload_id).is_ok(),
            "服务端返回了无效的上传编号"
        );

        // Subtraction: when the room has a persistent MLS session (`e2ee-group-text-v1`), reuse it
        // and derive the 32-byte attachment key from the MLS group secret instead of creating a
        // redundant 24h temporary `lan-chat-attachment/<hash>` group.
        let (group, epoch, key) = if e2ee_text_supported {
            let persistent_group = room_mls_group_id(room);
            Box::pin(self.ensure_group_e2ee(network, room, &persistent_group, &members)).await?;
            let guard = network.crypto.lock().expect("MLS state");
            let crypto = guard.as_ref().context("加密组件未就绪")?;
            let key = crypto
                .mls
                .export_file_key(&persistent_group, &init.attachment_id)?;
            let epoch = crypto.mls.epoch(&persistent_group).unwrap_or(0);
            (persistent_group, epoch, key)
        } else {
            let group = format!(
                "lan-chat-attachment/{}",
                checksum(format!("{room}\0{id}").as_bytes())
            );
            {
                let mut guard = network.crypto.lock().expect("MLS state");
                guard.as_mut().context("加密组件未就绪")?.mls.create(&group)?;
            }
            for (index, member) in members.iter().enumerate() {
                let request = Message {
                    room: room.into(),
                    group_id: group.clone(),
                    epoch: index as u64 + 1,
                    proposal_id: format!("{id}-m{index}"),
                    protocol_version: MLS.into(),
                    ..Message::default()
                };
                let package = network
                    .request(Message {
                        kind: "mls.key_package.fetch".into(),
                        target_user_code: member.clone(),
                        ..request.clone()
                    })
                    .await?;
                let add = {
                    let mut guard = network.crypto.lock().expect("MLS state");
                    guard.as_mut().context("加密组件未就绪")?.mls.add(
                        &group,
                        &STANDARD.decode(package.key_package)?,
                        member,
                    )?
                };
                network
                    .request(Message {
                        kind: "mls.group.proposal".into(),
                        action: "add".into(),
                        target_user_code: member.clone(),
                        proposal: opaque(add.proposal)?,
                        ..request.clone()
                    })
                    .await?;
                network
                    .request(Message {
                        kind: "mls.group.commit".into(),
                        commit: opaque(add.commit)?,
                        ..request.clone()
                    })
                    .await?;
                let welcome = opaque(add.welcome)?;
                network
                    .request(Message {
                        kind: "mls.group.welcome".into(),
                        target_user_code: member.clone(),
                        welcome_digest: checksum(welcome.as_bytes()),
                        welcome,
                        ..request
                    })
                    .await?;
            }
            let mut key = [0; 32];
            SystemRandom::new()
                .fill(&mut key)
                .map_err(|_| anyhow::anyhow!("附件密钥生成失败"))?;
            (group, members.len() as u64, key)
        };

        let manifest = Manifest {
            v: 1,
            attachment_id: init.attachment_id,
            file_name: filename(path)?.into(),
            room: room.into(),
            group_id: group.clone(),
            logical_size: info.len() as i64,
            chunk_size: init.chunk_size,
            epoch,
            key: STANDARD.encode(key),
        };
        manifest.check()?;
        self.attachment_event(id,json!({"type":"attachment.init","attachmentId":manifest.attachment_id,"uploadId":init.upload_id,
            "chunkSize":manifest.chunk_size,"chunkIndex":0,"receivedIndexes":[],"expiresAt":init.expires_at,"logicalSize":manifest.logical_size}));
        for index in 0..manifest.count() {
            let mut data = vec![0; manifest.size(index)];
            file.read_exact(&mut data).await?;
            let (key, nonce, aad) = manifest.key_nonce(index)?;
            key.seal_in_place_append_tag(nonce, Aad::from(aad), &mut data)
                .map_err(|_| anyhow::anyhow!("附件分块加密失败"))?;
            let part = Message {
                kind: "attachment.chunk".into(),
                upload_id: init.upload_id.clone(),
                chunk_index: Some(index),
                ciphertext: STANDARD.encode(&data),
                cipher_sha256: checksum(&data),
                ..Message::default()
            };
            let mut interrupted = false;
            loop {
                let epoch = network.epoch();
                if interrupted {
                    let receipt = network
                        .request(Message {
                            kind: "attachment.resume".into(),
                            upload_id: init.upload_id.clone(),
                            ..Message::default()
                        })
                        .await;
                    match receipt {
                        Ok(receipt) => {
                            ensure!(
                                receipt.upload_id == init.upload_id,
                                "续传确认与上传请求不符"
                            );
                            let indexes = received_indexes(&receipt, manifest.count())?;
                            self.attachment_event(id, json!({"type":"attachment.resume","attachmentId":manifest.attachment_id,"receivedIndexes":indexes}));
                            if indexes.contains(&index) {
                                break;
                            }
                        }
                        Err(error) if error.is::<TransportLost>() => {
                            network.reconnected(epoch).await?;
                            continue;
                        }
                        Err(error) => return Err(error),
                    }
                }
                match network.request(part.clone()).await {
                    Ok(ack) => {
                        ensure!(
                            ack.chunk_index.unwrap_or(0) == index
                                && ack.upload_id == init.upload_id,
                            "分块确认与上传请求不符"
                        );
                        self.attachment_event(id, json!({"type":"attachment.chunk","attachmentId":manifest.attachment_id,"chunkIndex":index}));
                        break;
                    }
                    Err(error) if error.is::<TransportLost>() => {
                        network.reconnected(epoch).await?;
                        interrupted = true;
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        let commit = network
            .request(Message {
                kind: "attachment.commit".into(),
                upload_id: init.upload_id,
                ..Message::default()
            })
            .await?;
        ensure!(
            commit.attachment_id == manifest.attachment_id,
            "附件提交确认不匹配"
        );
        let message_id = format!("am-{}", &checksum(manifest.attachment_id.as_bytes())[..56]);
        let envelope = {
            let mut guard = network.crypto.lock().expect("MLS state");
            let crypto = guard.as_mut().context("加密组件未就绪")?;
            let sealed = crypto
                .mls
                .protect(&group, &serde_json::to_vec(&manifest)?)?;
            let envelope = Envelope {
                v: 1,
                alg: MLS.into(),
                group_id: group.clone(),
                epoch: manifest.epoch,
                ciphertext: opaque(sealed)?,
            };
            crypto.track_group(&group, room, manifest.epoch);
            let identity = crypto.identity.clone();
            crypto.message_attachments.insert(
                (identity, message_id.clone()),
                manifest.attachment_id.clone(),
            );
            crypto
                .manifests
                .insert(manifest.attachment_id.clone(), manifest);
            let _ = crypto.persist();
            envelope
        };
        network.send(Message {
            kind: "chat".into(),
            message_id,
            room: room.into(),
            crypto: Some(serde_json::to_value(envelope)?),
            ..Message::default()
        })?;
        self.attachment_event(id,json!({"type":"attachment.commit","attachmentId":commit.attachment_id,"content":commit.content}));
        Ok(())
    }

    pub(crate) async fn download(&self, network: &Network, id: &str) -> Result<()> {
        let manifest = network
            .crypto
            .lock()
            .expect("MLS state")
            .as_ref()
            .context("加密组件未就绪")?
            .manifests
            .get(id)
            .cloned()
            .context("找不到已解密的附件")?;
        let Some(path) = self.save(&manifest.file_name).await? else {
            return Ok(());
        };
        let (temp, mut file) = TemporaryFile::open(&path).await?;
        for index in 0..manifest.count() {
            let response = network
                .request(Message {
                    kind: "attachment.download".into(),
                    attachment_id: id.into(),
                    chunk_index: Some(index),
                    ..Message::default()
                })
                .await?;
            let mut data = STANDARD.decode(response.ciphertext)?;
            ensure!(
                response.attachment_id == id
                    && response.chunk_index.unwrap_or(0) == index
                    && checksum(&data) == response.cipher_sha256,
                "下载的附件分块校验失败"
            );
            let (key, nonce, aad) = manifest.key_nonce(index)?;
            let plain = key
                .open_in_place(nonce, Aad::from(aad), &mut data)
                .map_err(|_| anyhow::anyhow!("附件分块解密失败"))?;
            ensure!(
                plain.len() == manifest.size(index),
                "附件分块长度与清单不符"
            );
            file.write_all(plain).await?;
        }
        temp.commit(file, &path).await
    }

    pub(crate) async fn upload_online(
        &self,
        network: &Network,
        id: &str,
        target: &str,
        group: &str,
        path: &Path,
    ) -> Result<()> {
        let name = filename(path)?;
        ensure!(
            path.is_absolute() && valid_name(name),
            "请选择有效的本地文件"
        );
        let mut file = File::open(path).await?;
        let info = file.metadata().await?;
        ensure!(
            info.is_file() && info.len() <= MAX_ONLINE_FILE_BYTES as u64,
            "请选择不超过 32 MiB 的普通文件"
        );
        let size = info.len() as i64;
        let init = network
            .request(Message {
                kind: "dm_file_init".into(),
                target_user_code: target.into(),
                group_id: group.into(),
                file_name: name.into(),
                logical_size: size,
                ..Message::default()
            })
            .await?;
        ensure!(
            Uuid::parse_str(&init.attachment_id).is_ok() && init.chunk_size == ONLINE_CHUNK_BYTES,
            "服务端返回了无效的附件上传信息"
        );
        self.attachment_event(id,json!({"type":"attachment.init","attachmentId":init.attachment_id,"uploadId":init.upload_id,
            "chunkIndex":0,"chunkSize":init.chunk_size,"receivedIndexes":[],"expiresAt":init.expires_at,"logicalSize":size,"fileName":name}));
        let mut buffer = vec![0; ONLINE_CHUNK_BYTES as usize];
        for (index, offset) in (0..size).step_by(ONLINE_CHUNK_BYTES as usize).enumerate() {
            let part = &mut buffer[..(size - offset).min(ONLINE_CHUNK_BYTES) as usize];
            file.read_exact(part).await?;
            let ack = network
                .request(Message {
                    kind: "dm_file_chunk".into(),
                    attachment_id: init.attachment_id.clone(),
                    chunk_index: Some(index as i64),
                    file_data: STANDARD.encode(part),
                    ..Message::default()
                })
                .await?;
            ensure!(
                ack.attachment_id == init.attachment_id
                    && ack.chunk_index.unwrap_or(0) == index as i64,
                "附件上传确认与请求不符"
            );
            self.attachment_event(id,json!({"type":"attachment.chunk","attachmentId":init.attachment_id,"chunkIndex":index}));
        }
        let commit = network
            .request(Message {
                kind: "dm_file_commit".into(),
                attachment_id: init.attachment_id.clone(),
                ..Message::default()
            })
            .await?;
        ensure!(
            commit.attachment_id == init.attachment_id,
            "附件提交确认与请求不符"
        );
        Ok(())
    }

    pub(crate) async fn download_online(&self, network: &Network, id: &str) -> Result<()> {
        let request = |index| Message {
            kind: "dm_file_get".into(),
            attachment_id: id.into(),
            chunk_index: Some(index),
            ..Message::default()
        };
        let mut chunk = network.request(request(0)).await?;
        let (name, size) = (chunk.file_name.clone(), chunk.logical_size);
        ensure!(
            valid_name(&name) && (0..=MAX_ONLINE_FILE_BYTES).contains(&size),
            "服务端返回了无效的文件名或大小"
        );
        let Some(path) = self.save(&name).await? else {
            return Ok(());
        };
        let (temporary, mut file) = TemporaryFile::open(&path).await?;
        let mut index = 0;
        let mut left = size;
        loop {
            let data = STANDARD.decode(&chunk.file_data)?;
            ensure!(
                chunk.attachment_id == id
                    && chunk.chunk_index.unwrap_or(0) == index
                    && chunk.file_name == name
                    && chunk.logical_size == size
                    && chunk.chunk_size == ONLINE_CHUNK_BYTES
                    && data.len() as i64 == left.min(ONLINE_CHUNK_BYTES),
                "下载的文件分块与请求不符"
            );
            file.write_all(&data).await?;
            left -= data.len() as i64;
            if left == 0 {
                break;
            }
            index += 1;
            chunk = network.request(request(index)).await?;
        }
        temporary.commit(file, &path).await
    }

    pub(crate) async fn upload_image(
        &self,
        network: &Network,
        target: &str,
        group: &str,
        id: &str,
        path: &Path,
    ) -> Result<()> {
        let _transfer = network
            .transfer
            .try_lock()
            .context("请等待正在发送的图片")?;
        let mut data = Vec::new();
        File::open(path)
            .await?
            .take(MAX_ONLINE_IMAGE_BYTES as u64 + 1)
            .read_to_end(&mut data)
            .await?;
        ensure!(
            (1..=MAX_ONLINE_IMAGE_BYTES as usize).contains(&data.len()),
            "图片大小须在 1 字节至 4 MiB 之间"
        );
        image_mime(&data)?;
        for (index, chunk) in data.chunks(ONLINE_CHUNK_BYTES as usize).enumerate() {
            network.send(Message {
                kind: "dm_image_chunk".into(),
                message_id: id.into(),
                target_user_code: target.into(),
                group_id: group.into(),
                image_size: data.len() as i64,
                chunk_index: Some(index as i64),
                image_data: STANDARD.encode(chunk),
                ..Message::default()
            })?;
        }
        Ok(())
    }

    pub(crate) async fn read_image(&self, network: &Network, request: Payload) -> Result<String> {
        ensure!(
            (1..=MAX_ONLINE_IMAGE_BYTES).contains(&request.image_size),
            "图片大小无效"
        );
        let mut data = Vec::with_capacity(request.image_size as usize);
        for (index, offset) in (0..request.image_size)
            .step_by(ONLINE_CHUNK_BYTES as usize)
            .enumerate()
        {
            let response = network
                .request(Message {
                    kind: "dm_image_get".into(),
                    message_id: request.message_id.clone(),
                    user_code: request.form.user_code.clone(),
                    target_user_code: request.target_user_code.clone(),
                    group_id: request.group_id.clone(),
                    chunk_index: Some(index as i64),
                    ..Message::default()
                })
                .await?;
            let chunk = STANDARD.decode(response.image_data)?;
            ensure!(
                response.message_id == request.message_id
                    && response.group_id == request.group_id
                    && response.image_size == request.image_size
                    && response.chunk_index.unwrap_or(0) == index as i64
                    && chunk.len() as i64 == (request.image_size - offset).min(ONLINE_CHUNK_BYTES),
                "收到的图片分片与请求不符"
            );
            data.extend_from_slice(&chunk);
        }
        Ok(format!(
            "data:{};base64,{}",
            image_mime(&data)?,
            STANDARD.encode(data)
        ))
    }
}

fn received_indexes(receipt: &Message, count: i64) -> Result<Vec<i64>> {
    let mut indexes = receipt.received_indexes.clone();
    let bitmap = receipt.received_bitmap.as_bytes();
    ensure!(
        bitmap.len().is_multiple_of(2) && bitmap.len() / 2 <= ((count + 7) / 8) as usize,
        "服务端返回了无效的续传位图"
    );
    for (offset, pair) in bitmap.as_chunks::<2>().0.iter().enumerate() {
        let byte = u8::from_str_radix(std::str::from_utf8(pair)?, 16).context("读取续传位图")?;
        for bit in 0..8 {
            if byte & (1 << bit) != 0 {
                indexes.push(offset as i64 * 8 + bit);
            }
        }
    }
    ensure!(
        indexes.iter().all(|index| (0..count).contains(index)),
        "服务端返回了无效的续传索引"
    );
    Ok(indexes)
}

fn image_mime(data: &[u8]) -> Result<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok("image/png");
    }
    if data.starts_with(&[0xff, 0xd8, 0xff]) {
        return Ok("image/jpeg");
    }
    anyhow::bail!("请选择 JPEG 或 PNG 图片");
}

fn opaque(data: Vec<u8>) -> Result<String> {
    let encoded = STANDARD.encode(data);
    ensure!(
        (1..=48 * 1024).contains(&encoded.len()),
        "MLS 数据超出协议限制"
    );
    Ok(encoded)
}

fn valid_name(name: &str) -> bool {
    (1..=255).contains(&name.len())
        && !name.ends_with(['.', ' '])
        && !name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        && !name.chars().any(char::is_control)
        && !matches!(
            name.split('.')
                .next()
                .unwrap_or("")
                .to_ascii_uppercase()
                .as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}

struct TemporaryFile(Option<PathBuf>);

impl TemporaryFile {
    async fn open(destination: &Path) -> Result<(Self, File)> {
        let temporary = destination
            .parent()
            .context("保存位置无效")?
            .join(format!(".lan-chat-{}.partial", Uuid::new_v4()));
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)
            .await?;
        Ok((Self(Some(temporary)), file))
    }

    async fn commit(mut self, file: File, destination: &Path) -> Result<()> {
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(self.0.as_ref().expect("temporary file"), destination).await?;
        self.0 = None;
        Ok(())
    }
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        if let Some(path) = &self.0
            && let Err(error) = std::fs::remove_file(path)
        {
            eprintln!("清理部分下载失败: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope() -> Value {
        json!({"v":1,"alg":MLS,"group_id":"7d9d2f46-5b1e-4cbb-9d3a-1b2c3d4e5f60","epoch":3,"ciphertext":"AA=="})
    }

    fn manifest() -> Value {
        json!({"v":1,"attachment_id":"7d9d2f46-5b1e-4cbb-9d3a-1b2c3d4e5f60","file_name":"会议纪要.txt",
            "room":"lobby","group_id":"7d9d2f46-5b1e-4cbb-9d3a-1b2c3d4e5f61","logical_size":10,
            "chunk_size":ATTACHMENT_CHUNK_BYTES,"epoch":1,"key":STANDARD.encode([7u8; 32])})
    }

    #[test]
    fn an_inbound_envelope_carries_exactly_the_known_fields() {
        serde_json::from_value::<Envelope>(envelope()).expect("the known fields parse");
        let mut smuggled = envelope();
        smuggled["file_name"] = json!("明文文件名");
        assert!(serde_json::from_value::<Envelope>(smuggled).is_err());
    }

    #[test]
    fn an_inbound_manifest_carries_exactly_the_known_fields() {
        let parsed: Manifest = serde_json::from_value(manifest()).expect("the known fields parse");
        parsed.check().expect("valid manifest");
        // A manifest this client writes itself is still accepted.
        let written = serde_json::to_value(&parsed).expect("serialize");
        serde_json::from_value::<Manifest>(written).expect("own output parses");
        let mut smuggled = manifest();
        smuggled["path"] = json!("/etc/passwd");
        assert!(serde_json::from_value::<Manifest>(smuggled).is_err());
    }

    #[test]
    fn group_text_e2ee_round_trip_persistence_and_corrupt_reset() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("cc-mls-persist-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir)?;
        let (mut alice, alice_reset) =
            Cryptography::load_or_init(&dir, Edition::Online, "A001", "alice-device-secret-1234")?;
        let (mut bob, bob_reset) =
            Cryptography::load_or_init(&dir, Edition::Online, "B001", "bob-device-secret-5678")?;
        assert!(!alice_reset);
        assert!(!bob_reset);

        let gid = online_mls_group_id("grp-42");
        alice.mls.create(&gid)?;
        let add = alice.mls.add(&gid, &bob.mls.key_package()?, "b001")?;
        bob.mls.join(&gid, &add.welcome)?;
        alice.persist()?;
        bob.persist()?;

        let envelope = alice.protect_group_text(&gid, "m-1", "绝密群聊正文")?;
        assert!(!envelope.to_string().contains("绝密群聊正文"));

        let wire = Message {
            kind: "group_message".into(),
            message_id: "m-1".into(),
            group_id: "grp-42".into(),
            user_code: "A001".into(),
            crypto: Some(envelope),
            ..Message::default()
        };
        // Bob decrypts and caches; re-decrypting reads cache cleanly.
        assert_eq!(bob.unprotect_group_text(&wire)?, Some("绝密群聊正文".into()));
        assert_eq!(bob.unprotect_group_text(&wire)?, Some("绝密群聊正文".into()));

        // Reload Bob from disk after restart and decrypt a new message from Alice.
        let (mut bob_reloaded, was_reset) =
            Cryptography::load_or_init(&dir, Edition::Online, "B001", "bob-device-secret-5678")?;
        assert!(!was_reset);
        let env2 = alice.protect_group_text(&gid, "m-2", "重启后继续加密")?;
        let wire2 = Message {
            kind: "group_message".into(),
            message_id: "m-2".into(),
            group_id: "grp-42".into(),
            user_code: "A001".into(),
            crypto: Some(env2),
            ..Message::default()
        };
        assert_eq!(
            bob_reloaded.unprotect_group_text(&wire2)?,
            Some("重启后继续加密".into())
        );

        // Corrupt Bob's on-disk snapshot -> load_or_init safely resets without panicking.
        std::fs::write(bob_reloaded.storage_path.as_ref().unwrap(), b"broken-bytes")?;
        let (fresh_bob, corrupt_reset) =
            Cryptography::load_or_init(&dir, Edition::Online, "B001", "bob-device-secret-5678")?;
        assert!(corrupt_reset);
        assert!(!fresh_bob.mls.has_group(&gid));

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn persistent_room_group_derives_attachment_file_key_without_temp_group() -> Result<()> {
        let mut alice = Cryptography::new("A001")?;
        let mut bob = Cryptography::new("B001")?;
        let room_gid = room_mls_group_id("研发频道");
        assert!(room_gid.starts_with("lan-chat-room/"));
        alice.mls.create(&room_gid)?;
        let add = alice.mls.add(&room_gid, &bob.mls.key_package()?, "b001")?;
        bob.mls.join(&room_gid, &add.welcome)?;

        let att_id = Uuid::new_v4().to_string();
        let key_a = alice.mls.export_file_key(&room_gid, &att_id)?;
        let key_b = bob.mls.export_file_key(&room_gid, &att_id)?;
        assert_eq!(key_a, key_b);
        Ok(())
    }
}
