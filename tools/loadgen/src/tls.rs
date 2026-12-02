//! TLS 客户端。服务端强制 TLS，所以压测必须走同一套握手，否则测到的不是真实路径。

use std::{fs, io, path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, pki_types::ServerName},
};

/// 从 PEM 证书文件构造信任根。测试环境用自签证书，必须显式提供，不信任系统默认。
pub fn load_client_config(cert_pem: &Path) -> Result<ClientConfig> {
    let mut roots = RootCertStore::empty();
    let mut reader = io::BufReader::new(
        fs::File::open(cert_pem).with_context(|| format!("无法打开证书 {}", cert_pem.display()))?,
    );
    let mut count = 0usize;
    for item in rustls_pemfile::certs(&mut reader) {
        roots.add(item.context("证书解析失败")?)?;
        count += 1;
    }
    ensure!(count > 0, "证书 {} 中没有 PEM 证书", cert_pem.display());
    Ok(ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth())
}

/// 与 `TlsConnector` 配套的服务端名字。证书里签的是 `localhost`。
pub fn server_name(name: &str) -> Result<ServerName<'static>> {
    ServerName::try_from(name.to_owned())
        .map_err(|error| anyhow::anyhow!("TLS 服务端名字 {name} 无效: {error}"))
}

pub fn client_config(config: ClientConfig) -> TlsConnector {
    TlsConnector::from(Arc::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_certificate_is_an_error() {
        let error = load_client_config(Path::new("definitely-not-here.pem")).unwrap_err();
        assert!(error.to_string().contains("无法打开证书"));
    }

    #[test]
    fn rejects_invalid_server_name() {
        assert!(server_name("localhost").is_ok());
        assert!(server_name("bad name/with slash").is_err());
    }

    #[test]
    fn empty_pem_file_is_rejected() {
        // Do not reuse a global directory: another Windows user/run can own its ACL.
        let dir = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!(
                "loadgen-tls-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("empty-{}.pem", std::process::id()));
        fs::write(&path, b"not a certificate").unwrap();
        let error = load_client_config(&path).unwrap_err().to_string();
        assert!(error.contains("没有 PEM 证书"), "{error}");
        fs::remove_dir_all(dir).unwrap();
    }
}
