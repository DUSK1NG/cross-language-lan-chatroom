use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufReader},
    path::PathBuf,
};

use anyhow::{Context, Result, ensure};
use ring::digest::{SHA256, digest};

pub(crate) const PINS_FILE: &str = "known-hosts.json";

/// SHA-256 of the certificate DER as lowercase hex: the key discovery and pinning compare.
pub(crate) fn certificate_key(der: &[u8]) -> String {
    digest(&SHA256, der)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Four decimal digits derived from the certificate's DER bytes, for reading aloud between the
/// room owner and a guest. It is only a quick cross-check: four digits are easy to collide on
/// purpose, so the full SHA-256 fingerprint stays the confirmation that decides trust.
pub fn certificate_code(der: &[u8]) -> String {
    let hash = digest(&SHA256, der);
    let bytes = hash.as_ref();
    let value = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    format!("{:04}", value % 10_000)
}

pub fn certificate_code_from_pem(pem: &[u8]) -> Result<String> {
    let der = rustls_pemfile::certs(&mut BufReader::new(pem))
        .next()
        .context("文件中没有 X.509 证书")??;
    Ok(certificate_code(der.as_ref()))
}

/// A host name that was remembered with one certificate now presents another.
#[derive(Debug)]
pub(crate) struct CertificateChanged {
    pub host: String,
}

impl std::fmt::Display for CertificateChanged {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "房主「{}」的证书与首次记住的不一致，已拦截连接。确认房主重装过证书后，先移除这条记录再连接",
            self.host
        )
    }
}

impl std::error::Error for CertificateChanged {}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PinCheck {
    /// No certificate has been remembered for this host name yet.
    First,
    /// The host presents the certificate remembered for it.
    Match,
    /// The host name was remembered with a different certificate.
    Changed,
}

/// Host name to the SHA-256 (hex) of the certificate DER first trusted for it. A later
/// certificate under the same name is refused until the pin is forgotten on purpose.
pub(crate) struct Pins {
    path: PathBuf,
    hosts: BTreeMap<String, String>,
}

impl Pins {
    pub(crate) fn load(path: PathBuf) -> Result<Self> {
        let hosts = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("读取已记住的房主证书")?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => return Err(error).context("读取已记住的房主证书"),
        };
        Ok(Self { path, hosts })
    }

    pub(crate) fn check(&self, host: &str, key: &str) -> PinCheck {
        match self.hosts.get(host) {
            None => PinCheck::First,
            Some(pinned) if pinned == key => PinCheck::Match,
            Some(_) => PinCheck::Changed,
        }
    }

    pub(crate) fn remember(&mut self, host: &str, key: &str) -> Result<()> {
        ensure!(
            self.check(host, key) != PinCheck::Changed,
            "房主「{host}」已记住另一张证书"
        );
        self.hosts.insert(host.to_owned(), key.to_owned());
        self.save()
    }

    /// Returns whether a pin existed.
    pub(crate) fn forget(&mut self, host: &str) -> Result<bool> {
        let existed = self.hosts.remove(host).is_some();
        if existed {
            self.save()?;
        }
        Ok(existed)
    }

    fn save(&self) -> Result<()> {
        let pending = self.path.with_extension("json.tmp");
        fs::write(&pending, serde_json::to_vec_pretty(&self.hosts)?)
            .context("保存已记住的房主证书")?;
        fs::rename(&pending, &self.path).context("保存已记住的房主证书")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn pins() -> (Pins, PathBuf) {
        let dir = std::env::temp_dir().join(format!("lan-pins-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        (Pins::load(dir.join("known-hosts.json")).unwrap(), dir)
    }

    #[test]
    fn code_is_four_digits_and_the_same_for_der_and_pem() {
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let code = certificate_code(cert.cert.der());
        assert_eq!(code.len(), 4);
        assert!(code.bytes().all(|byte| byte.is_ascii_digit()));
        assert_eq!(code, certificate_code(cert.cert.der()));
        assert_eq!(
            certificate_code_from_pem(cert.cert.pem().as_bytes()).unwrap(),
            code
        );
        assert!(certificate_code_from_pem(b"not a certificate").is_err());
    }

    #[test]
    fn first_certificate_is_remembered_and_a_different_one_is_blocked() {
        let (mut pins, dir) = pins();
        assert_eq!(pins.check("Alice PC", "aa"), PinCheck::First);
        pins.remember("Alice PC", "aa").unwrap();
        assert_eq!(pins.check("Alice PC", "aa"), PinCheck::Match);
        assert_eq!(pins.check("Alice PC", "bb"), PinCheck::Changed);
        assert!(pins.remember("Alice PC", "bb").is_err());
        assert_eq!(pins.check("Bob PC", "bb"), PinCheck::First);

        let reloaded = Pins::load(dir.join("known-hosts.json")).unwrap();
        assert_eq!(reloaded.check("Alice PC", "bb"), PinCheck::Changed);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn forgetting_a_pin_allows_the_new_certificate() {
        let (mut pins, dir) = pins();
        pins.remember("Alice PC", "aa").unwrap();
        assert!(pins.forget("Alice PC").unwrap());
        assert!(!pins.forget("Alice PC").unwrap());
        pins.remember("Alice PC", "bb").unwrap();
        assert_eq!(pins.check("Alice PC", "bb"), PinCheck::Match);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_pin_file_is_an_error() {
        let dir = std::env::temp_dir().join(format!("lan-pins-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("known-hosts.json");
        fs::write(&path, b"{not json").unwrap();
        assert!(Pins::load(path).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
