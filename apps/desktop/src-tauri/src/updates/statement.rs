use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use minisign_verify::{PublicKey, Signature};
use ring::digest::{SHA256, digest};
use serde::Deserialize;

/// How far a statement's `issued_at` may lie ahead of the local clock. Only this bound is
/// relaxed; `expires_at`, the version check and the floor check use the exact local time.
const ISSUED_CLOCK_SKEW: chrono::TimeDelta = chrono::TimeDelta::hours(24);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Statement {
    schema: u32,
    edition: String,
    target: String,
    pub version: String,
    pub installer: String,
    sha256: String,
    pub size: u64,
    min_supported: String,
    pub floor: String,
    key_id: String,
    issued_at: String,
    expires_at: String,
}

pub(super) fn version(value: &str) -> Result<[u32; 3]> {
    let parts = value.split('.').collect::<Vec<_>>();
    ensure!(parts.len() == 3, "更新版本必须为 X.Y.Z");
    let mut result = [0; 3];
    for (index, part) in parts.into_iter().enumerate() {
        ensure!(!part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit())
            && (part == "0" || !part.starts_with('0')), "更新版本格式无效");
        result[index] = part.parse()?;
    }
    Ok(result)
}

fn key_payload(key: &str) -> Result<Vec<u8>> {
    let mut text = key.trim().to_owned();
    for _ in 0..3 {
        if text.contains('\n') {
            text = text.lines().rfind(|line| !line.trim().is_empty()).context("公钥为空")?.trim().into();
        }
        let bytes = STANDARD.decode(&text)?;
        if bytes.len() == 42 { return Ok(bytes); }
        text = String::from_utf8(bytes)?;
    }
    anyhow::bail!("公钥格式无效")
}

pub(super) fn verify(bytes: &[u8], signature: &[u8], key: &str) -> Result<Statement> {
    let payload = key_payload(key)?;
    let key = PublicKey::from_base64(&STANDARD.encode(&payload))?;
    let text = std::str::from_utf8(signature)?.trim();
    let decoded;
    let text = if text.starts_with("untrusted comment:") { text } else {
        decoded = String::from_utf8(STANDARD.decode(text)?)?;
        &decoded
    };
    key.verify(bytes, &Signature::decode(text)?, false)?;
    let statement: Statement = serde_json::from_slice(bytes)?;
    let key_id: String = payload[2..10].iter().map(|byte| format!("{byte:02x}")).collect();
    ensure!(statement.key_id == key_id, "更新声明签名密钥不匹配");
    Ok(statement)
}

impl Statement {
    pub fn validate(&self, current: &str, advertised: &str, size: u64, saved: &str, now: DateTime<Utc>) -> Result<()> {
        ensure!(self.schema == 1 && self.edition == super::EDITION && self.target == super::TARGET
            && super::is_accepted_installer(&self.installer), "更新声明与当前版本类型不匹配");
        ensure!(self.version == advertised && self.size == size && (1..=super::MAX_INSTALLER_BYTES).contains(&size), "更新清单与签名声明不匹配");
        ensure!(self.sha256.len() == 64 && self.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "更新摘要格式无效");
        let candidate = version(&self.version)?;
        let current = version(current)?;
        let floor = version(&self.floor)?;
        let minimum = version(&self.min_supported)?;
        ensure!(candidate > current && candidate >= version(saved)? && minimum <= floor && floor <= candidate, "更新版本回退或声明边界无效");
        ensure!(current >= minimum, "当前版本低于自动更新支持范围，请手动安装");
        let issued = DateTime::parse_from_rfc3339(&self.issued_at)?;
        let expires = DateTime::parse_from_rfc3339(&self.expires_at)?;
        ensure!(self.issued_at.ends_with('Z') && self.expires_at.ends_with('Z') && issued < expires
            && issued <= now + ISSUED_CLOCK_SKEW && now < expires, "更新声明尚未生效或已过期");
        Ok(())
    }

    pub fn verify_bytes(&self, bytes: &[u8]) -> Result<()> {
        let hash: String = digest(&SHA256, bytes).as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
        ensure!(bytes.len() as u64 == self.size && hash == self.sha256, "更新安装器与签名声明摘要不匹配");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Statement {
        Statement { schema: 1, edition: super::super::EDITION.into(), target: super::super::TARGET.into(),
            installer: super::super::INSTALLER.into(), version: "1.5.0".into(), size: 3,
            sha256: digest(&SHA256, b"abc").as_ref().iter().map(|b| format!("{b:02x}")).collect(),
            min_supported: "1.0.0".into(), floor: "1.4.0".into(), key_id: "0000000000000000".into(),
            issued_at: "2026-11-01T00:00:00Z".into(), expires_at: "2026-12-01T00:00:00Z".into() }
    }

    #[test]
    fn statement_rejects_rollback_metadata_forgery_and_expiry() {
        let now = "2026-11-15T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let s = fixture();
        assert!(s.validate("1.4.1", "1.5.0", 3, "1.4.1", now).is_ok());
        assert!(s.validate("1.5.0", "1.5.0", 3, "1.4.1", now).is_err());
        assert!(s.validate("1.4.1", "9.9.9", 3, "1.4.1", now).is_err());
        assert!(s.validate("1.4.1", "1.5.0", 3, "1.6.0", now).is_err());
        assert!(s.validate("0.9.0", "1.5.0", 3, "1.4.1", now).is_err());
        assert!(s.validate("1.4.1", "1.5.0", 3, "1.4.1", "2026-12-01T00:00:00Z".parse().unwrap()).is_err());
        assert!(s.verify_bytes(b"abc").is_ok());
        assert!(s.verify_bytes(b"abd").is_err());
        assert!(s.verify_bytes(b"abcd").is_err());
    }

    fn at(value: &str) -> DateTime<Utc> { value.parse().unwrap() }

    #[test]
    fn statement_is_valid_until_180_days_after_issue() {
        let mut s = fixture();
        s.issued_at = "2026-01-01T00:00:00Z".into();
        s.expires_at = "2026-06-30T00:00:00Z".into(); // 180 days
        assert!(s.validate("1.4.1", "1.5.0", 3, "1.4.1", at("2026-06-29T00:00:00Z")).is_ok());
        assert!(s.validate("1.4.1", "1.5.0", 3, "1.4.1", at("2026-06-30T00:00:01Z")).is_err());
    }

    #[test]
    fn issued_at_tolerates_24_hours_of_clock_skew() {
        let s = fixture(); // issued 2026-11-01T00:00:00Z
        assert!(s.validate("1.4.1", "1.5.0", 3, "1.4.1", at("2026-10-31T01:00:00Z")).is_ok());
        assert!(s.validate("1.4.1", "1.5.0", 3, "1.4.1", at("2026-10-30T23:00:00Z")).is_err());
    }

    #[test]
    fn rejects_noncanonical_versions_and_unsigned_statements() {
        for value in ["1.2", "1.02.3", "1.2.3-rc.1", "1.2.3+build", "v1.2.3", "1.2.-3"] {
            assert!(version(value).is_err(), "{value}");
        }
        assert!(verify(b"{}", b"unsigned", "invalid").is_err());
    }
}
