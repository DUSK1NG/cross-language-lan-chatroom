use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use mls_rs::{CipherSuite, CipherSuiteProvider, CryptoProvider};
use mls_rs_crypto_rustcrypto::RustCryptoProvider;
use serde::{Deserialize, Serialize};

pub const RECOVERY_BACKUP_ALG: &str = "pbkdf2-sha256-chacha20poly1305-v1";
pub const RECOVERY_BACKUP_VERSION: u8 = 1;
pub const RECOVERY_CODE_MIN_CHARS: usize = 12;
pub const RECOVERY_CODE_MAX_BYTES: usize = 128;
pub const MAX_RECOVERY_BACKUP_BYTES: usize = 4 * 1024 * 1024;
pub const DEFAULT_PBKDF2_ITERATIONS: u32 = 100_000;
pub const MAX_PBKDF2_ITERATIONS: u32 = 1_000_000;

const CROCKFORD_BASE32: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryBackupBlob {
    pub v: u8,
    pub alg: String,
    pub iterations: u32,
    pub salt: String,
    pub nonce: String,
    pub ciphertext: String,
}

fn chacha_suite() -> Result<<RustCryptoProvider as CryptoProvider>::CipherSuiteProvider> {
    RustCryptoProvider::default()
        .cipher_suite_provider(CipherSuite::CURVE25519_CHACHA)
        .context("ChaCha20-Poly1305 密码套件不可用")
}

pub fn generate_recovery_code() -> Result<String> {
    let cs = chacha_suite()?;
    let mut raw = [0u8; 24];
    cs.random_bytes(&mut raw)?;
    let mut out = String::with_capacity(29);
    for (idx, byte) in raw.into_iter().enumerate() {
        if idx > 0 && idx % 4 == 0 {
            out.push('-');
        }
        out.push(CROCKFORD_BASE32[(byte & 0x1f) as usize] as char);
    }
    Ok(out)
}

pub fn validate_recovery_code(code: &str) -> Result<()> {
    let trimmed = code.trim();
    ensure!(!trimmed.is_empty(), "聊天记录恢复码不能为空");
    ensure!(
        trimmed.chars().count() >= RECOVERY_CODE_MIN_CHARS,
        "聊天记录恢复码至少需要 {RECOVERY_CODE_MIN_CHARS} 个字符"
    );
    ensure!(
        trimmed.len() <= RECOVERY_CODE_MAX_BYTES,
        "聊天记录恢复码不能超过 {RECOVERY_CODE_MAX_BYTES} 字节"
    );
    ensure!(
        !trimmed.chars().any(char::is_control),
        "聊天记录恢复码不能包含控制字符"
    );
    Ok(())
}

fn pbkdf2_hmac_sha256(
    cs: &<RustCryptoProvider as CryptoProvider>::CipherSuiteProvider,
    password: &[u8],
    salt: &[u8],
    iterations: u32,
) -> Result<[u8; 32]> {
    ensure!(iterations >= 1, "PBKDF2 迭代次数无效");
    let mut salt_block = Vec::with_capacity(salt.len() + 4);
    salt_block.extend_from_slice(salt);
    salt_block.extend_from_slice(&1u32.to_be_bytes());

    let mut u = cs.mac(password, &salt_block)?;
    ensure!(u.len() == 32, "HMAC-SHA256 输出长度异常");
    let mut derived = [0u8; 32];
    derived.copy_from_slice(&u);

    for _ in 1..iterations {
        u = cs.mac(password, &u)?;
        for (dst, byte) in derived.iter_mut().zip(u.iter()) {
            *dst ^= *byte;
        }
    }
    Ok(derived)
}

fn backup_aad(user_code: &str) -> Result<Vec<u8>> {
    let normalized = user_code.trim().to_ascii_lowercase();
    ensure!(!normalized.is_empty(), "账号标识不能为空");
    Ok(format!("lan-chat/recovery-backup/v1\nuser_code={normalized}\n").into_bytes())
}

pub fn seal_backup(
    user_code: &str,
    recovery_code: &str,
    plaintext: &[u8],
) -> Result<RecoveryBackupBlob> {
    validate_recovery_code(recovery_code)?;
    ensure!(
        plaintext.len() <= MAX_RECOVERY_BACKUP_BYTES,
        "聊天记录备份超出 {MAX_RECOVERY_BACKUP_BYTES} 字节上限"
    );
    let aad = backup_aad(user_code)?;
    let cs = chacha_suite()?;
    let mut salt = [0u8; SALT_LEN];
    cs.random_bytes(&mut salt)?;
    let mut nonce = [0u8; NONCE_LEN];
    cs.random_bytes(&mut nonce)?;
    let key = pbkdf2_hmac_sha256(
        &cs,
        recovery_code.trim().as_bytes(),
        &salt,
        DEFAULT_PBKDF2_ITERATIONS,
    )?;
    let ciphertext = cs.aead_seal(&key, plaintext, Some(&aad), &nonce)?;
    Ok(RecoveryBackupBlob {
        v: RECOVERY_BACKUP_VERSION,
        alg: RECOVERY_BACKUP_ALG.to_owned(),
        iterations: DEFAULT_PBKDF2_ITERATIONS,
        salt: BASE64.encode(salt),
        nonce: BASE64.encode(nonce),
        ciphertext: BASE64.encode(ciphertext),
    })
}

pub fn open_backup(
    user_code: &str,
    recovery_code: &str,
    blob: &RecoveryBackupBlob,
) -> Result<Vec<u8>> {
    validate_recovery_code(recovery_code)?;
    ensure!(
        blob.v == RECOVERY_BACKUP_VERSION,
        "不支持的聊天记录备份版本"
    );
    ensure!(blob.alg == RECOVERY_BACKUP_ALG, "不支持的聊天记录备份算法");
    ensure!(
        (DEFAULT_PBKDF2_ITERATIONS..=MAX_PBKDF2_ITERATIONS).contains(&blob.iterations),
        "聊天记录备份密钥派生参数超出安全范围"
    );
    let aad = backup_aad(user_code)?;
    let salt = BASE64
        .decode(&blob.salt)
        .context("聊天记录备份 salt 无效")?;
    ensure!(salt.len() == SALT_LEN, "聊天记录备份 salt 长度无效");
    let nonce = BASE64
        .decode(&blob.nonce)
        .context("聊天记录备份 nonce 无效")?;
    ensure!(nonce.len() == NONCE_LEN, "聊天记录备份 nonce 长度无效");
    let ciphertext = BASE64
        .decode(&blob.ciphertext)
        .context("聊天记录备份密文编码无效")?;
    ensure!(
        ciphertext.len() <= MAX_RECOVERY_BACKUP_BYTES + 64,
        "聊天记录备份密文超出上限"
    );

    let cs = chacha_suite()?;
    let key = pbkdf2_hmac_sha256(
        &cs,
        recovery_code.trim().as_bytes(),
        &salt,
        blob.iterations,
    )?;
    let plaintext = cs
        .aead_open(&key, &ciphertext, Some(&aad), &nonce)
        .context("聊天记录恢复码错误或备份已损坏")?;
    ensure!(
        plaintext.len() <= MAX_RECOVERY_BACKUP_BYTES,
        "聊天记录备份超出上限"
    );
    Ok(plaintext.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbkdf2_hmac_sha256_matches_rfc_test_vectors() -> Result<()> {
        let cs = chacha_suite()?;
        let dk1 = pbkdf2_hmac_sha256(&cs, b"password", b"salt", 1)?;
        assert_eq!(
            dk1,
            [
                0x12, 0x0f, 0xb6, 0xcf, 0xfc, 0xf8, 0xb3, 0x2c, 0x43, 0xe7, 0x22, 0x52, 0x56,
                0xc4, 0xf8, 0x37, 0xa8, 0x65, 0x48, 0xc9, 0x2c, 0xcc, 0x35, 0x48, 0x08, 0x05,
                0x98, 0x7c, 0xb7, 0x0b, 0xe1, 0x7b,
            ]
        );
        let dk2 = pbkdf2_hmac_sha256(&cs, b"password", b"salt", 2)?;
        assert_eq!(
            dk2,
            [
                0xae, 0x4d, 0x0c, 0x95, 0xaf, 0x6b, 0x46, 0xd3, 0x2d, 0x0a, 0xdf, 0xf9, 0x28,
                0xf0, 0x6d, 0xd0, 0x2a, 0x30, 0x3f, 0x8e, 0xf3, 0xc2, 0x51, 0xdf, 0xd6, 0xe2,
                0xd8, 0x5a, 0x95, 0x47, 0x4c, 0x43,
            ]
        );
        Ok(())
    }

    #[test]
    fn generates_valid_high_entropy_recovery_code() -> Result<()> {
        let first = generate_recovery_code()?;
        let second = generate_recovery_code()?;
        assert_ne!(first, second);
        assert_eq!(first.split('-').count(), 6);
        assert!(first.split('-').all(|part| part.len() == 4));
        validate_recovery_code(&first)?;
        assert!(validate_recovery_code("short").is_err());
        assert!(validate_recovery_code("            ").is_err());
        Ok(())
    }

    #[test]
    fn seal_and_open_backup_round_trip_and_reject_tampering() -> Result<()> {
        let code = generate_recovery_code()?;
        let payload =
            r#"{"messages":[{"room":"lobby","content":"机密聊天记录-2026"}]}"#.as_bytes();
        let blob = seal_backup("A001", &code, payload)?;
        assert_eq!(blob.v, RECOVERY_BACKUP_VERSION);
        assert_eq!(blob.alg, RECOVERY_BACKUP_ALG);
        assert!(blob.iterations >= DEFAULT_PBKDF2_ITERATIONS);
        // Server only sees ciphertext, never plaintext.
        let serialized = serde_json::to_string(&blob)?;
        assert!(!serialized.contains("机密聊天记录"));

        // Exact user_code (case-insensitive) + recovery_code opens cleanly.
        assert_eq!(open_backup("a001", &code, &blob)?, payload);

        // Wrong recovery code fails.
        let wrong_code = generate_recovery_code()?;
        assert!(open_backup("A001", &wrong_code, &blob).is_err());

        // Cross-account replay fails (AAD binds user_code).
        assert!(open_backup("B002", &code, &blob).is_err());

        // Tampered ciphertext fails.
        let mut tampered = blob.clone();
        tampered.ciphertext.replace_range(0..2, "AA");
        if tampered.ciphertext == blob.ciphertext {
            tampered.ciphertext.replace_range(0..2, "BB");
        }
        assert!(open_backup("A001", &code, &tampered).is_err());

        // Downgraded iterations rejected.
        let mut downgraded = blob;
        downgraded.iterations = 10;
        assert!(open_backup("A001", &code, &downgraded).is_err());
        Ok(())
    }
}
