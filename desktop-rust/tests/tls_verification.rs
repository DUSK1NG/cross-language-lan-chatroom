//! The transport must refuse every server but the one presenting the certificate it was handed.

use std::{fs, path::PathBuf, sync::Arc, time::Duration};

use lan_chat_transport::connect;
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        crypto::ring::default_provider,
        pki_types::{CertificateDer, PrivateKeyDer},
    },
};

struct Server {
    port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A TLS server on localhost that presents `key`'s certificate to every connection.
async fn server(key: rcgen::CertifiedKey) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("address").port();
    let config = ServerConfig::builder_with_provider(default_provider().into())
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(key.cert.der().to_vec())],
            PrivateKeyDer::try_from(key.key_pair.serialize_der()).expect("key"),
        )
        .expect("server config");
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            // A refused handshake is the expected outcome of the negative cases below.
            let _ = acceptor.accept(stream).await;
        }
    });
    Server { port, task }
}

/// A folder in the temp directory for the certificates a test hands to the transport.
struct Directory(PathBuf);

impl Directory {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lan-chat-transport-{tag}-{}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("directory");
        Self(path)
    }

    fn certificate(&self, pem: &str) -> PathBuf {
        let path = self.0.join("server.crt");
        fs::write(&path, pem).expect("certificate");
        path
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn certificate() -> rcgen::CertifiedKey {
    rcgen::generate_simple_self_signed(vec!["localhost".into()]).expect("certificate")
}

#[tokio::test]
async fn the_server_is_reached_when_its_certificate_is_the_trusted_one() {
    let key = certificate();
    let pem = key.cert.pem();
    let server = server(key).await;
    let directory = Directory::new("trusted");
    let file = directory.certificate(&pem);

    tokio::time::timeout(
        Duration::from_secs(20),
        connect("127.0.0.1", server.port, "localhost", Some(&file)),
    )
    .await
    .expect("the connection does not hang")
    .expect("the trusted certificate is accepted");
}

#[tokio::test]
async fn a_server_presenting_a_certificate_nobody_trusted_is_refused() {
    let server = server(certificate()).await;
    let other = certificate();
    let directory = Directory::new("other");
    // The client trusts a different self-signed certificate than the one the server shows.
    let file = directory.certificate(&other.cert.pem());

    let error = tokio::time::timeout(
        Duration::from_secs(20),
        connect("127.0.0.1", server.port, "localhost", Some(&file)),
    )
    .await
    .expect("the refused connection does not hang")
    .expect_err("an untrusted certificate must not connect");
    assert!(
        format!("{error:#}").contains("验证 TLS 服务器证书"),
        "unexpected error: {error:#}"
    );
}

#[tokio::test]
async fn without_a_trusted_certificate_a_self_signed_server_is_refused() {
    let server = server(certificate()).await;

    tokio::time::timeout(
        Duration::from_secs(20),
        connect("127.0.0.1", server.port, "localhost", None),
    )
    .await
    .expect("the refused connection does not hang")
    .expect_err("a self-signed certificate is not trusted by default");
}
