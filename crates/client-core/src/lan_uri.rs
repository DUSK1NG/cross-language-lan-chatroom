use std::collections::BTreeMap;
use std::net::Ipv6Addr;

use anyhow::{Result, bail, ensure};
use mls_rs_crypto_rustcrypto::RustCryptoProvider;
use mls_rs_core::crypto::{CipherSuite, CipherSuiteProvider, CryptoProvider};
use serde::{Deserialize, Serialize};

const SCHEME: &str = "lanchat://join?";
const VERSION: &str = "1";
const HOST_MAX_BYTES: usize = 253;
const JOIN_URI_NAME_MAX_BYTES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParsedJoinUri {
    pub host: String,
    pub port: u16,
    pub code: String,
    pub fingerprint: String,
    pub name: Option<String>,
}

/// Parses and validates a `lanchat://join?v=1&host=...&port=...&code=...&fp=...` invitation URI.
/// Shares the exact validation rules of `lan-chat-protocol::JoinUri` without pulling `tokio`.
pub fn parse_join_uri(text: &str) -> Result<ParsedJoinUri> {
    let trimmed = text.trim();
    let Some(query) = trimmed.strip_prefix(SCHEME) else {
        bail!("不是有效的 lanchat://join 邀请链接");
    };
    let mut fields = BTreeMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_percent(key)?;
        let value = decode_percent(value)?;
        if fields.insert(key.clone(), value).is_some() {
            bail!("邀请链接包含重复参数：{key}");
        }
    }
    let mut take = |name: &str| -> Result<String> {
        fields
            .remove(name)
            .ok_or_else(|| anyhow::anyhow!("邀请链接缺少参数：{name}"))
    };
    ensure!(take("v")? == VERSION, "不支持的邀请链接版本");
    let host = valid_host(&take("host")?)?;
    let port_raw = take("port")?;
    let port = (!port_raw.is_empty() && port_raw.bytes().all(|b| b.is_ascii_digit()))
        .then(|| port_raw.parse::<u16>().ok())
        .flatten()
        .filter(|port| *port != 0)
        .ok_or_else(|| anyhow::anyhow!("邀请链接端口无效"))?;
    let code = take("code")?;
    ensure!(
        code.len() == 4 && code.bytes().all(|b| b.is_ascii_alphanumeric()),
        "邀请链接入房码须为 4 位字母或数字"
    );
    let fingerprint = take("fp")?;
    ensure!(
        fingerprint.len() == 4 && fingerprint.bytes().all(|b| b.is_ascii_digit()),
        "邀请链接证书校验码须为 4 位数字"
    );
    let name = fields.remove("name").filter(|n| !n.is_empty());
    if let Some(ref name) = name {
        ensure!(
            name.len() <= JOIN_URI_NAME_MAX_BYTES && !name.chars().any(char::is_control),
            "邀请链接房主名称无效"
        );
    }
    Ok(ParsedJoinUri {
        host,
        port,
        code: code.to_ascii_uppercase(),
        fingerprint,
        name,
    })
}

/// Computes the lowercase hex SHA-256 fingerprint of a DER-encoded X.509 certificate.
pub fn certificate_sha256_hex(der: &[u8]) -> Result<String> {
    let cs = RustCryptoProvider::default()
        .cipher_suite_provider(CipherSuite::CURVE25519_CHACHA)
        .ok_or_else(|| anyhow::anyhow!("SHA-256 套件不可用"))?;
    let hash = cs
        .hash(der)
        .map_err(|e| anyhow::anyhow!("计算证书指纹失败: {e}"))?;
    let mut out = String::with_capacity(hash.len() * 2);
    for b in hash {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

/// Computes the 4-digit certificate check code matching desktop `trust::certificate_code`.
pub fn certificate_code(der: &[u8]) -> Result<String> {
    let cs = RustCryptoProvider::default()
        .cipher_suite_provider(CipherSuite::CURVE25519_CHACHA)
        .ok_or_else(|| anyhow::anyhow!("SHA-256 套件不可用"))?;
    let hash = cs
        .hash(der)
        .map_err(|e| anyhow::anyhow!("计算证书校验码失败: {e}"))?;
    ensure!(hash.len() >= 4, "证书摘要长度异常");
    let value = u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]);
    Ok(format!("{:04}", value % 10_000))
}

fn valid_host(host: &str) -> Result<String> {
    if let Some(inner) = host.strip_prefix('[') {
        let Some(inner) = inner.strip_suffix(']') else {
            bail!("邀请链接主机地址无效");
        };
        let addr: Ipv6Addr = inner
            .parse()
            .map_err(|_| anyhow::anyhow!("邀请链接 IPv6 地址无效"))?;
        return Ok(format!("[{addr}]"));
    }
    let valid_label = |label: &str| {
        (1..=63).contains(&label.len())
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    ensure!(
        host.len() <= HOST_MAX_BYTES && host.split('.').all(valid_label),
        "邀请链接主机地址无效"
    );
    Ok(host.to_owned())
}

fn decode_percent(value: &str) -> Result<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            ensure!(i + 2 < bytes.len(), "邀请链接百分号编码不完整");
            let hi = hex_nibble(bytes[i + 1])?;
            let lo = hex_nibble(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| anyhow::anyhow!("邀请链接包含无效 UTF-8"))
}

fn hex_nibble(byte: u8) -> Result<u8> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => bail!("邀请链接十六进制编码无效"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_join_uri_and_rejects_malformed() {
        let parsed = parse_join_uri(
            "lanchat://join?v=1&host=192.168.1.5&port=8888&code=ab3d&fp=0429&name=%E6%88%BF%E4%B8%BB",
        )
        .unwrap();
        assert_eq!(parsed.host, "192.168.1.5");
        assert_eq!(parsed.port, 8888);
        assert_eq!(parsed.code, "AB3D");
        assert_eq!(parsed.fingerprint, "0429");
        assert_eq!(parsed.name.as_deref(), Some("房主"));

        assert!(parse_join_uri("https://example.com").is_err());
        assert!(parse_join_uri("lanchat://join?v=2&host=1.2.3.4&port=8888&code=AB3D&fp=0429").is_err());
        assert!(parse_join_uri("lanchat://join?v=1&host=evil/path&port=8888&code=AB3D&fp=0429").is_err());
        assert!(parse_join_uri("lanchat://join?v=1&host=1.2.3.4&port=0&code=AB3D&fp=0429").is_err());
        assert!(parse_join_uri("lanchat://join?v=1&host=1.2.3.4&port=8888&code=AB3&fp=0429").is_err());
        assert!(parse_join_uri("lanchat://join?v=1&host=1.2.3.4&port=8888&code=AB3D&fp=042a").is_err());
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn certificate_code_matches_desktop_trust_module() {
        let sample = b"sample-x509-der-bytes-for-parity-check";
        assert_eq!(
            certificate_code(sample).unwrap(),
            crate::trust::certificate_code(sample)
        );
        assert_eq!(certificate_sha256_hex(sample).unwrap().len(), 64);
    }
}
