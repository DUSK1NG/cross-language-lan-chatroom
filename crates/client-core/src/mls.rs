use std::collections::HashMap;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use mls_rs::{
    CipherSuite, CipherSuiteProvider, Client, CryptoProvider, Group, GroupStateStorage, MlsMessage,
    client_builder::{
        BaseConfig, PaddingMode, WithCryptoProvider, WithGroupStateStorage, WithIdentityProvider,
        WithKeyPackageRepo,
    },
    crypto::{HpkeSecretKey, SignaturePublicKey, SignatureSecretKey},
    group::ReceivedMessage,
    identity::{
        SigningIdentity,
        basic::{BasicCredential, BasicIdentityProvider},
    },
    mls_rules::{CommitOptions, DefaultMlsRules, EncryptionOptions},
    storage_provider::{
        KeyPackageData,
        in_memory::{InMemoryGroupStateStorage, InMemoryKeyPackageStorage},
    },
};
use mls_rs_core::group::{EpochRecord, GroupState};
use mls_rs_crypto_rustcrypto::RustCryptoProvider;
use serde::{Deserialize, Serialize};

const SNAPSHOT_VERSION: u8 = 1;
const SNAPSHOT_ALG: &str = "chacha20poly1305-v1";
const SNAPSHOT_NONCE_LEN: usize = 12;
const MAX_SNAPSHOT_EPOCHS: u64 = 64;

type Config = WithKeyPackageRepo<
    InMemoryKeyPackageStorage,
    WithGroupStateStorage<
        InMemoryGroupStateStorage,
        WithIdentityProvider<
            BasicIdentityProvider,
            WithCryptoProvider<RustCryptoProvider, BaseConfig>,
        >,
    >,
>;

pub struct Mls {
    identity: String,
    secret_key: SignatureSecretKey,
    public_key: SignaturePublicKey,
    group_storage: InMemoryGroupStateStorage,
    key_packages: InMemoryKeyPackageStorage,
    client: Client<Config>,
    groups: HashMap<String, Group<Config>>,
}

pub struct AddMember {
    pub proposal: Vec<u8>,
    pub commit: Vec<u8>,
    pub welcome: Vec<u8>,
    pub epoch: u64,
}

pub struct CommitBundle {
    pub proposal: Vec<u8>,
    pub commit: Vec<u8>,
    pub epoch: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SealedSnapshot {
    v: u8,
    alg: String,
    nonce: String,
    ciphertext: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MlsSnapshotV1 {
    v: u8,
    identity: String,
    secret_key: String,
    public_key: String,
    key_packages: Vec<StoredKeyPackage>,
    groups: Vec<StoredGroup>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredKeyPackage {
    id: String,
    key_package_bytes: String,
    init_key: String,
    leaf_node_key: String,
    expiration: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredGroup {
    id: String,
    state: String,
    epochs: Vec<StoredEpoch>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredEpoch {
    id: u64,
    data: String,
}

fn build_client(
    identity: &str,
    secret: SignatureSecretKey,
    public: SignaturePublicKey,
    group_storage: InMemoryGroupStateStorage,
    key_packages: InMemoryKeyPackageStorage,
) -> Client<Config> {
    let credential = BasicCredential::new(identity.as_bytes().to_vec());
    Client::builder()
        .crypto_provider(RustCryptoProvider::default())
        .identity_provider(BasicIdentityProvider)
        .group_state_storage(group_storage)
        .key_package_repo(key_packages)
        .mls_rules(
            DefaultMlsRules::new()
                .with_encryption_options(EncryptionOptions::new(true, PaddingMode::None))
                .with_commit_options(CommitOptions::new().with_path_required(true)),
        )
        .signing_identity(
            SigningIdentity::new(credential.into_credential(), public),
            secret,
            CipherSuite::P256_AES128,
        )
        .build()
}

fn snapshot_aad(identity: &str) -> Vec<u8> {
    format!(
        "lan-chat/mls-snapshot/v1\nidentity={}\n",
        identity.trim().to_ascii_lowercase()
    )
    .into_bytes()
}

pub fn derive_wrap_key(device_secret: &[u8], purpose: &str) -> Result<[u8; 32]> {
    ensure!(!device_secret.is_empty(), "设备密钥不能为空");
    ensure!(!purpose.is_empty(), "派生用途不能为空");
    let cs = RustCryptoProvider::default()
        .cipher_suite_provider(CipherSuite::CURVE25519_CHACHA)
        .context("ChaCha20-Poly1305 密码套件不可用")?;
    let prk = cs.kdf_extract(b"lan-chat/mls-wrap/v1", device_secret)?;
    let expanded = cs.kdf_expand(&prk, purpose.as_bytes(), 32)?;
    let mut key = [0u8; 32];
    key.copy_from_slice(&expanded);
    Ok(key)
}

impl Mls {
    pub fn new(identity: &str) -> Result<Self> {
        ensure!(!identity.trim().is_empty(), "MLS 身份不能为空");
        let provider = RustCryptoProvider::default();
        let suite = CipherSuite::P256_AES128;
        let (secret, public) = provider
            .cipher_suite_provider(suite)
            .context("MLS P-256 密码套件不可用")?
            .signature_key_generate()?;
        let group_storage = InMemoryGroupStateStorage::new();
        let key_packages = InMemoryKeyPackageStorage::new();
        let client = build_client(
            identity,
            secret.clone(),
            public.clone(),
            group_storage.clone(),
            key_packages.clone(),
        );
        Ok(Self {
            identity: identity.to_owned(),
            secret_key: secret,
            public_key: public,
            group_storage,
            key_packages,
            client,
            groups: HashMap::new(),
        })
    }

    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub fn has_group(&self, id: &str) -> bool {
        self.groups.contains_key(id)
    }

    pub fn epoch(&self, id: &str) -> Option<u64> {
        self.groups.get(id).map(Group::current_epoch)
    }

    pub fn group_ids(&self) -> Vec<String> {
        self.groups.keys().cloned().collect()
    }

    pub fn members(&self, id: &str) -> Result<Vec<String>> {
        let group = self.groups.get(id).context("MLS 群组不存在")?;
        let mut out = Vec::new();
        for member in group.roster().members() {
            let credential = member
                .signing_identity
                .credential
                .as_basic()
                .context("MLS 成员凭证不是 BasicCredential")?;
            let name = String::from_utf8(credential.identifier().to_vec())
                .context("MLS 成员标识不是有效 UTF-8")?;
            out.push(name);
        }
        Ok(out)
    }

    pub fn drop_group(&mut self, id: &str) {
        self.groups.remove(id);
        self.group_storage.delete_group(id.as_bytes());
    }

    pub fn key_package(&self) -> Result<Vec<u8>> {
        let package = self.client.generate_key_package_message(
            Default::default(),
            Default::default(),
            None,
        )?;
        bare(&package, 5)
    }

    pub fn create(&mut self, id: &str) -> Result<()> {
        ensure!(!self.groups.contains_key(id), "MLS 群组已存在");
        let mut group = self.client.create_group_with_id(
            id.as_bytes().to_vec(),
            Default::default(),
            Default::default(),
            None,
        )?;
        group.write_to_storage()?;
        self.groups.insert(id.into(), group);
        Ok(())
    }

    pub fn add_staged(&mut self, id: &str, package: &[u8], expected: &str) -> Result<AddMember> {
        let package = wrap(package, 5)?;
        check_identity(
            package
                .as_key_package()
                .context("MLS KeyPackage 无效")?
                .signing_identity(),
            expected,
        )?;
        let group = self.groups.get_mut(id).context("MLS 群组不存在")?;
        let next_epoch = group.current_epoch() + 1;
        let proposal = group.propose_add(package, Vec::new())?;
        let commit = group.commit(Vec::new())?;
        let welcome = commit
            .welcome_messages
            .first()
            .context("MLS 成员增加缺少 Welcome")?;
        Ok(AddMember {
            proposal: proposal.to_bytes()?,
            commit: commit.commit_message.to_bytes()?,
            welcome: bare(welcome, 3)?,
            epoch: next_epoch,
        })
    }

    pub fn add(&mut self, id: &str, package: &[u8], expected: &str) -> Result<AddMember> {
        let result = self.add_staged(id, package, expected)?;
        self.apply_pending_commit(id)?;
        Ok(result)
    }

    pub fn remove_staged(&mut self, id: &str, member_identity: &str) -> Result<CommitBundle> {
        ensure!(!member_identity.trim().is_empty(), "待移除成员标识不能为空");
        let group = self.groups.get_mut(id).context("MLS 群组不存在")?;
        let self_index = group.current_member_index();
        let target_index = group
            .roster()
            .members()
            .into_iter()
            .find(|member| {
                member
                    .signing_identity
                    .credential
                    .as_basic()
                    .map(|cred| cred.identifier().eq_ignore_ascii_case(member_identity.as_bytes()))
                    .unwrap_or(false)
            })
            .map(|member| member.index)
            .context("MLS 群组中不存在该成员")?;
        ensure!(target_index != self_index, "不能移除当前成员自身");
        let next_epoch = group.current_epoch() + 1;
        let proposal = group.propose_remove(target_index, Vec::new())?;
        let commit = group.commit(Vec::new())?;
        Ok(CommitBundle {
            proposal: proposal.to_bytes()?,
            commit: commit.commit_message.to_bytes()?,
            epoch: next_epoch,
        })
    }

    pub fn remove(&mut self, id: &str, member_identity: &str) -> Result<CommitBundle> {
        let bundle = self.remove_staged(id, member_identity)?;
        self.apply_pending_commit(id)?;
        Ok(bundle)
    }

    pub fn update_self_staged(&mut self, id: &str) -> Result<CommitBundle> {
        let group = self.groups.get_mut(id).context("MLS 群组不存在")?;
        let next_epoch = group.current_epoch() + 1;
        let proposal = group.propose_update(Vec::new())?;
        let commit = group.commit(Vec::new())?;
        Ok(CommitBundle {
            proposal: proposal.to_bytes()?,
            commit: commit.commit_message.to_bytes()?,
            epoch: next_epoch,
        })
    }

    pub fn update_self(&mut self, id: &str) -> Result<CommitBundle> {
        let bundle = self.update_self_staged(id)?;
        self.apply_pending_commit(id)?;
        Ok(bundle)
    }

    pub fn apply_pending_commit(&mut self, id: &str) -> Result<u64> {
        let group = self.groups.get_mut(id).context("MLS 群组不存在")?;
        group.apply_pending_commit()?;
        group.write_to_storage()?;
        Ok(group.current_epoch())
    }

    pub fn discard_pending(&mut self, id: &str) -> Result<()> {
        if let Some(group) = self.groups.get_mut(id) {
            group.clear_pending_commit();
        }
        let restored = self
            .client
            .load_group(id.as_bytes())
            .context("回滚 MLS 群组状态失败")?;
        self.groups.insert(id.into(), restored);
        Ok(())
    }

    pub fn join(&mut self, id: &str, welcome: &[u8]) -> Result<()> {
        ensure!(!self.groups.contains_key(id), "MLS 群组已存在");
        let (mut group, _) = self.client.join_group(None, &wrap(welcome, 3)?, None)?;
        ensure!(
            group.group_id() == id.as_bytes(),
            "MLS Welcome 群组 ID 不匹配"
        );
        group.write_to_storage()?;
        self.groups.insert(id.into(), group);
        Ok(())
    }

    pub fn handle_proposal(&mut self, id: &str, proposal: &[u8]) -> Result<()> {
        ensure!(
            matches!(self.receive(id, proposal)?, ReceivedMessage::Proposal(_)),
            "MLS 消息不是 Proposal"
        );
        Ok(())
    }

    pub fn handle_commit(&mut self, id: &str, commit: &[u8]) -> Result<()> {
        ensure!(
            matches!(self.receive(id, commit)?, ReceivedMessage::Commit(_)),
            "MLS 消息不是 Commit"
        );
        Ok(())
    }

    pub fn protect(&mut self, id: &str, plaintext: &[u8]) -> Result<Vec<u8>> {
        let group = self.groups.get_mut(id).context("MLS 群组不存在")?;
        let bytes = group
            .encrypt_application_message(plaintext, Vec::new())?
            .to_bytes()?;
        group.write_to_storage()?;
        Ok(bytes)
    }

    pub fn unprotect(&mut self, id: &str, ciphertext: &[u8], expected: &str) -> Result<Vec<u8>> {
        let ReceivedMessage::ApplicationMessage(message) = self.receive(id, ciphertext)? else {
            bail!("MLS 消息不是应用数据");
        };
        let sender = self.groups[id]
            .member_at_index(message.sender_index)
            .context("MLS 发送者不存在")?;
        check_identity(sender.signing_identity(), expected)?;
        Ok(message.data().to_vec())
    }

    pub fn export_file_key(&self, id: &str, attachment_id: &str) -> Result<[u8; 32]> {
        ensure!(!attachment_id.is_empty(), "附件标识不能为空");
        let group = self.groups.get(id).context("MLS 群组不存在")?;
        let secret = group.export_secret(b"lan-chat/file-key/v1", attachment_id.as_bytes(), 32)?;
        let mut key = [0u8; 32];
        key.copy_from_slice(&secret);
        Ok(key)
    }

    pub fn export_snapshot(&mut self, wrap_key: &[u8; 32]) -> Result<Vec<u8>> {
        for group in self.groups.values_mut() {
            group.write_to_storage()?;
        }

        let key_packages = self
            .key_packages
            .key_packages()
            .into_iter()
            .map(|(id, pkg)| StoredKeyPackage {
                id: BASE64.encode(id),
                key_package_bytes: BASE64.encode(pkg.key_package_bytes),
                init_key: BASE64.encode(pkg.init_key.as_ref()),
                leaf_node_key: BASE64.encode(pkg.leaf_node_key.as_ref()),
                expiration: pkg.expiration,
            })
            .collect();

        let mut stored_groups = Vec::new();
        for group_id_bytes in self.group_storage.stored_groups() {
            let Ok(group_id) = String::from_utf8(group_id_bytes.clone()) else {
                continue;
            };
            if !self.groups.contains_key(&group_id) {
                continue;
            }
            let Some(state) = self.group_storage.state(&group_id_bytes)? else {
                continue;
            };
            let mut epochs = Vec::new();
            if let Some(max_epoch) = self.group_storage.max_epoch_id(&group_id_bytes)? {
                let min_epoch = max_epoch.saturating_sub(MAX_SNAPSHOT_EPOCHS);
                for epoch_id in min_epoch..=max_epoch {
                    if let Some(data) = self.group_storage.epoch(&group_id_bytes, epoch_id)? {
                        epochs.push(StoredEpoch {
                            id: epoch_id,
                            data: BASE64.encode(&*data),
                        });
                    }
                }
            }
            stored_groups.push(StoredGroup {
                id: group_id,
                state: BASE64.encode(&*state),
                epochs,
            });
        }

        let snapshot = MlsSnapshotV1 {
            v: SNAPSHOT_VERSION,
            identity: self.identity.clone(),
            secret_key: BASE64.encode(self.secret_key.as_bytes()),
            public_key: BASE64.encode(self.public_key.as_bytes()),
            key_packages,
            groups: stored_groups,
        };
        let plaintext = serde_json::to_vec(&snapshot)?;
        let cs = RustCryptoProvider::default()
            .cipher_suite_provider(CipherSuite::CURVE25519_CHACHA)
            .context("ChaCha20-Poly1305 密码套件不可用")?;
        let mut nonce = [0u8; SNAPSHOT_NONCE_LEN];
        cs.random_bytes(&mut nonce)?;
        let ciphertext =
            cs.aead_seal(wrap_key, &plaintext, Some(&snapshot_aad(&self.identity)), &nonce)?;
        let sealed = SealedSnapshot {
            v: SNAPSHOT_VERSION,
            alg: SNAPSHOT_ALG.to_owned(),
            nonce: BASE64.encode(nonce),
            ciphertext: BASE64.encode(ciphertext),
        };
        Ok(serde_json::to_vec(&sealed)?)
    }

    pub fn import_snapshot(
        expected_identity: &str,
        sealed_bytes: &[u8],
        wrap_key: &[u8; 32],
    ) -> Result<Self> {
        ensure!(!expected_identity.trim().is_empty(), "MLS 身份不能为空");
        let sealed: SealedSnapshot =
            serde_json::from_slice(sealed_bytes).context("MLS 本地快照格式损坏")?;
        ensure!(sealed.v == SNAPSHOT_VERSION, "不支持的 MLS 快照版本");
        ensure!(sealed.alg == SNAPSHOT_ALG, "不支持的 MLS 快照算法");
        let nonce = BASE64
            .decode(&sealed.nonce)
            .context("MLS 快照 nonce 损坏")?;
        ensure!(nonce.len() == SNAPSHOT_NONCE_LEN, "MLS 快照 nonce 长度无效");
        let ciphertext = BASE64
            .decode(&sealed.ciphertext)
            .context("MLS 快照密文编码损坏")?;
        let cs = RustCryptoProvider::default()
            .cipher_suite_provider(CipherSuite::CURVE25519_CHACHA)
            .context("ChaCha20-Poly1305 密码套件不可用")?;
        let plaintext = cs
            .aead_open(
                wrap_key,
                &ciphertext,
                Some(&snapshot_aad(expected_identity)),
                &nonce,
            )
            .context("MLS 本地密钥状态解密失败")?;
        let snapshot: MlsSnapshotV1 =
            serde_json::from_slice(&plaintext).context("MLS 本地状态反序列化失败")?;
        ensure!(snapshot.v == SNAPSHOT_VERSION, "不支持的 MLS 状态版本");
        ensure!(
            snapshot.identity.eq_ignore_ascii_case(expected_identity),
            "MLS 本地状态与当前账号不匹配"
        );

        let secret = SignatureSecretKey::new(
            BASE64
                .decode(&snapshot.secret_key)
                .context("MLS 签名私钥损坏")?,
        );
        let public = SignaturePublicKey::new(
            BASE64
                .decode(&snapshot.public_key)
                .context("MLS 签名公钥损坏")?,
        );

        let key_packages = InMemoryKeyPackageStorage::new();
        for pkg in snapshot.key_packages {
            let id = BASE64.decode(&pkg.id).context("MLS KeyPackage ID 损坏")?;
            let bytes = BASE64
                .decode(&pkg.key_package_bytes)
                .context("MLS KeyPackage 数据损坏")?;
            let init_key = HpkeSecretKey::from(
                BASE64
                    .decode(&pkg.init_key)
                    .context("MLS KeyPackage init_key 损坏")?,
            );
            let leaf_node_key = HpkeSecretKey::from(
                BASE64
                    .decode(&pkg.leaf_node_key)
                    .context("MLS KeyPackage leaf_node_key 损坏")?,
            );
            key_packages.insert(
                id,
                KeyPackageData::new(bytes, init_key, leaf_node_key, pkg.expiration),
            );
        }

        let mut group_storage = InMemoryGroupStateStorage::new();
        let mut group_ids = Vec::with_capacity(snapshot.groups.len());
        for group in snapshot.groups {
            let state = BASE64
                .decode(&group.state)
                .context("MLS 群组状态编码损坏")?;
            let mut epochs = Vec::with_capacity(group.epochs.len());
            for ep in group.epochs {
                let data = BASE64.decode(&ep.data).context("MLS 历史纪元数据损坏")?;
                epochs.push(EpochRecord::new(ep.id, data.into()));
            }
            group_storage.write(
                GroupState {
                    id: group.id.as_bytes().to_vec(),
                    data: state.into(),
                },
                epochs,
                Vec::new(),
            )?;
            group_ids.push(group.id);
        }

        let client = build_client(
            &snapshot.identity,
            secret.clone(),
            public.clone(),
            group_storage.clone(),
            key_packages.clone(),
        );
        let mut groups = HashMap::with_capacity(group_ids.len());
        for id in group_ids {
            let group = client
                .load_group(id.as_bytes())
                .with_context(|| format!("加载 MLS 群组状态失败: {id}"))?;
            groups.insert(id, group);
        }

        Ok(Self {
            identity: snapshot.identity,
            secret_key: secret,
            public_key: public,
            group_storage,
            key_packages,
            client,
            groups,
        })
    }

    pub fn recover_or_reset(
        identity: &str,
        sealed_bytes: Option<&[u8]>,
        wrap_key: &[u8; 32],
    ) -> Result<(Self, bool)> {
        match sealed_bytes {
            Some(bytes) if !bytes.is_empty() => match Self::import_snapshot(identity, bytes, wrap_key)
            {
                Ok(mls) => Ok((mls, false)),
                Err(_) => Ok((Self::new(identity)?, true)),
            },
            _ => Ok((Self::new(identity)?, false)),
        }
    }

    fn receive(&mut self, id: &str, message: &[u8]) -> Result<ReceivedMessage> {
        let group = self.groups.get_mut(id).context("MLS 群组不存在")?;
        let received = group.process_incoming_message(MlsMessage::from_bytes(message)?)?;
        group.write_to_storage()?;
        Ok(received)
    }
}

fn identity_matches(actual: &[u8], expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    if actual.eq_ignore_ascii_case(expected.as_bytes()) {
        return true;
    }
    if !expected.contains('#')
        && actual.len() > expected.len() + 1
        && actual[expected.len()] == b'#'
        && actual[..expected.len()].eq_ignore_ascii_case(expected.as_bytes())
    {
        return true;
    }
    false
}

fn check_identity(identity: &SigningIdentity, expected: &str) -> Result<()> {
    let credential = identity
        .credential
        .as_basic()
        .context("MLS 身份不是 BasicCredential")?;
    ensure!(
        identity_matches(credential.identifier(), expected),
        "MLS 身份与认证用户不匹配"
    );
    Ok(())
}

// The original attachment protocol carries raw KeyPackage and Welcome records.
fn bare(message: &MlsMessage, kind: u8) -> Result<Vec<u8>> {
    let data = message.to_bytes()?;
    ensure!(data.starts_with(&[0, 1, 0, kind]), "MLS 控制消息格式无效");
    Ok(data[4..].to_vec())
}

fn wrap(data: &[u8], kind: u8) -> Result<MlsMessage> {
    Ok(MlsMessage::from_bytes(&[&[0, 1, 0, kind], data].concat())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_package_and_application_sender_are_bound_to_accounts() -> Result<()> {
        let mut alice = Mls::new("a001")?;
        let mut bob = Mls::new("b001")?;
        alice.create("test")?;
        let package = bob.key_package()?;
        assert!(alice.add("test", &package, "mallory").is_err());
        let add = alice.add("test", &package, "B001")?;
        bob.join("test", &add.welcome)?;
        let cipher = alice.protect("test", b"hello")?;
        assert_eq!(bob.unprotect("test", &cipher, "A001")?, b"hello");
        let cipher = alice.protect("test", b"forged attribution")?;
        assert!(bob.unprotect("test", &cipher, "b001").is_err());
        Ok(())
    }

    #[test]
    fn member_removal_rotates_keys_and_blocks_removed_and_late_joiners() -> Result<()> {
        let mut alice = Mls::new("a001")?;
        let mut bob = Mls::new("b001")?;
        let mut carol = Mls::new("c001")?;
        let mut dave = Mls::new("d001")?;

        alice.create("room-1")?;
        let add_bob = alice.add("room-1", &bob.key_package()?, "b001")?;
        bob.join("room-1", &add_bob.welcome)?;

        let add_carol = alice.add("room-1", &carol.key_package()?, "c001")?;
        bob.handle_proposal("room-1", &add_carol.proposal)?;
        bob.handle_commit("room-1", &add_carol.commit)?;
        carol.join("room-1", &add_carol.welcome)?;

        // Before Dave joins, Alice sends an old message.
        let before_dave = alice.protect("room-1", b"old secret")?;
        assert_eq!(bob.unprotect("room-1", &before_dave, "a001")?, b"old secret");
        assert_eq!(
            carol.unprotect("room-1", &before_dave, "a001")?,
            b"old secret"
        );

        // Remove Bob -> keys rotate; Carol processes removal; Bob cannot decrypt post-removal traffic.
        let remove_bob = alice.remove("room-1", "b001")?;
        carol.handle_proposal("room-1", &remove_bob.proposal)?;
        carol.handle_commit("room-1", &remove_bob.commit)?;

        let after_removal = alice.protect("room-1", b"post-removal secret")?;
        assert_eq!(
            carol.unprotect("room-1", &after_removal, "a001")?,
            b"post-removal secret"
        );
        assert!(bob.unprotect("room-1", &after_removal, "a001").is_err());

        // Add Dave -> Dave can decrypt new messages, NOT old messages from before he joined.
        let add_dave = alice.add("room-1", &dave.key_package()?, "d001")?;
        carol.handle_proposal("room-1", &add_dave.proposal)?;
        carol.handle_commit("room-1", &add_dave.commit)?;
        dave.join("room-1", &add_dave.welcome)?;

        assert!(dave.unprotect("room-1", &before_dave, "a001").is_err());
        let after_dave = alice.protect("room-1", b"welcome dave")?;
        assert_eq!(
            dave.unprotect("room-1", &after_dave, "a001")?,
            b"welcome dave"
        );
        Ok(())
    }

    #[test]
    fn persistent_snapshot_survives_restart_and_corrupted_state_resets_safely() -> Result<()> {
        let alice_wrap = derive_wrap_key(b"alice-device-secret-0123456789abcdef", "mls-state")?;
        let bob_wrap = derive_wrap_key(b"bob-device-secret-0123456789abcdef", "mls-state")?;

        let mut alice = Mls::new("a001")?;
        let mut bob = Mls::new("b001")?;
        alice.create("room-persist")?;
        let add = alice.add("room-persist", &bob.key_package()?, "b001")?;
        bob.join("room-persist", &add.welcome)?;

        let alice_blob = alice.export_snapshot(&alice_wrap)?;
        let bob_blob = bob.export_snapshot(&bob_wrap)?;

        // Reload both from encrypted snapshots (simulating app restart).
        let (mut alice_reloaded, alice_reset) =
            Mls::recover_or_reset("a001", Some(&alice_blob), &alice_wrap)?;
        let (mut bob_reloaded, bob_reset) =
            Mls::recover_or_reset("b001", Some(&bob_blob), &bob_wrap)?;
        assert!(!alice_reset);
        assert!(!bob_reset);
        assert_eq!(alice_reloaded.epoch("room-persist"), Some(1));
        assert_eq!(bob_reloaded.epoch("room-persist"), Some(1));

        let cipher = alice_reloaded.protect("room-persist", b"after restart")?;
        assert_eq!(
            bob_reloaded.unprotect("room-persist", &cipher, "a001")?,
            b"after restart"
        );

        // Wrong wrap key or corrupted bytes must trigger safe reset escape hatch instead of panicking.
        let (fresh_from_wrong_key, reset_wrong) =
            Mls::recover_or_reset("a001", Some(&alice_blob), &bob_wrap)?;
        assert!(reset_wrong);
        assert!(!fresh_from_wrong_key.has_group("room-persist"));
        assert!(!fresh_from_wrong_key.key_package()?.is_empty());

        let (fresh_from_corrupt, reset_corrupt) =
            Mls::recover_or_reset("a001", Some(b"corrupted-garbage"), &alice_wrap)?;
        assert!(reset_corrupt);
        assert!(!fresh_from_corrupt.has_group("room-persist"));
        Ok(())
    }

    #[test]
    fn staged_commit_can_roll_back_when_server_rejects_stale_epoch() -> Result<()> {
        let mut alice = Mls::new("a001")?;
        let mut bob = Mls::new("b001")?;
        let carol = Mls::new("c001")?;
        let mut dave = Mls::new("d001")?;

        alice.create("room-race")?;
        let add_bob = alice.add("room-race", &bob.key_package()?, "b001")?;
        bob.join("room-race", &add_bob.welcome)?;

        // Alice and Bob concurrently stage commits at epoch 1 -> 2.
        let _alice_losing = alice.add_staged("room-race", &carol.key_package()?, "c001")?;
        let bob_winning = bob.add_staged("room-race", &dave.key_package()?, "d001")?;

        // Server accepts Bob's commit and rejects Alice's as stale.
        bob.apply_pending_commit("room-race")?;
        dave.join("room-race", &bob_winning.welcome)?;

        alice.discard_pending("room-race")?;
        assert_eq!(alice.epoch("room-race"), Some(1));
        alice.handle_proposal("room-race", &bob_winning.proposal)?;
        alice.handle_commit("room-race", &bob_winning.commit)?;
        assert_eq!(alice.epoch("room-race"), Some(2));

        let msg = dave.protect("room-race", b"converged after conflict")?;
        assert_eq!(
            alice.unprotect("room-race", &msg, "d001")?,
            b"converged after conflict"
        );
        Ok(())
    }

    #[test]
    fn file_key_derivation_matches_members_and_rotates_with_epoch() -> Result<()> {
        let mut alice = Mls::new("a001")?;
        let mut bob = Mls::new("b001")?;
        alice.create("room-files")?;
        let add = alice.add("room-files", &bob.key_package()?, "b001")?;
        bob.join("room-files", &add.welcome)?;

        let k_alice_1 = alice.export_file_key("room-files", "att-001")?;
        let k_bob_1 = bob.export_file_key("room-files", "att-001")?;
        let k_other = alice.export_file_key("room-files", "att-002")?;
        assert_eq!(k_alice_1, k_bob_1);
        assert_ne!(k_alice_1, k_other);

        // Self-update rotates epoch and file key.
        let update = alice.update_self("room-files")?;
        bob.handle_proposal("room-files", &update.proposal)?;
        bob.handle_commit("room-files", &update.commit)?;
        let k_alice_2 = alice.export_file_key("room-files", "att-001")?;
        let k_bob_2 = bob.export_file_key("room-files", "att-001")?;
        assert_eq!(k_alice_2, k_bob_2);
        assert_ne!(k_alice_1, k_alice_2);
        Ok(())
    }

    #[test]
    fn multi_device_dm_group_encrypts_across_devices_and_rejects_impersonator() -> Result<()> {
        let mut alice_pc = Mls::new("a001#pc1")?;
        let mut alice_phone = Mls::new("a001#phone1")?;
        let mut bob_pc = Mls::new("b002#pc2")?;

        let dm_gid = "lan-chat-dm/a001:b002";
        alice_pc.create(dm_gid)?;

        // Add Alice's phone leaf and Bob's PC leaf to the same 2-person multi-device DM group.
        let add_phone = alice_pc.add(dm_gid, &alice_phone.key_package()?, "a001#phone1")?;
        alice_phone.join(dm_gid, &add_phone.welcome)?;

        let add_bob = alice_pc.add(dm_gid, &bob_pc.key_package()?, "b002#pc2")?;
        alice_phone.handle_proposal(dm_gid, &add_bob.proposal)?;
        alice_phone.handle_commit(dm_gid, &add_bob.commit)?;
        bob_pc.join(dm_gid, &add_bob.welcome)?;

        // Alice PC sends a DM; both Alice's phone and Bob's PC decrypt verifying bare account "A001".
        let ct = alice_pc.protect(dm_gid, "跨设备私聊加密消息".as_bytes())?;
        assert_eq!(
            alice_phone.unprotect(dm_gid, &ct, "A001")?,
            "跨设备私聊加密消息".as_bytes()
        );
        assert_eq!(
            bob_pc.unprotect(dm_gid, &ct, "A001")?,
            "跨设备私聊加密消息".as_bytes()
        );
        // Wrong account or prefix collision must be strictly rejected (each MLS ciphertext uses its own ratchet generation).
        let ct_wrong_acct = bob_pc.protect(dm_gid, b"wrong account check")?;
        assert!(alice_pc.unprotect(dm_gid, &ct_wrong_acct, "A001").is_err());
        let ct_prefix = bob_pc.protect(dm_gid, b"prefix collision check")?;
        assert!(alice_pc.unprotect(dm_gid, &ct_prefix, "b00").is_err());
        let ct_valid = bob_pc.protect(dm_gid, b"from bob")?;
        assert_eq!(alice_pc.unprotect(dm_gid, &ct_valid, "B002")?, b"from bob");
        Ok(())
    }
}
