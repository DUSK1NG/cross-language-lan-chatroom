//! 健康端点的集成测试：用真实二进制启动服务端，再用 HTTP 打三个路径。
//!
//! 这里不复用 `health` 模块的单元测试——那个测的是处理函数，这个测的是「命令行参数真的接通了」。

#![cfg(windows)]

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn server_binary() -> Option<PathBuf> {
    let candidate = PathBuf::from(env!("CARGO_BIN_EXE_lan-chat-server"));
    candidate.is_file().then_some(candidate)
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("临时端口");
    listener.local_addr().expect("本地地址").port()
}

/// 在线模式强制要求证书；用 rcgen 生成一份自签证书供测试使用。
fn write_self_signed(cert_path: &Path, key_path: &Path) {
    let mut params =
        rcgen::CertificateParams::new(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .expect("证书参数");
    params.is_ca = rcgen::IsCa::NoCa;
    let key_pair = rcgen::KeyPair::generate().expect("生成私钥");
    let certificate = params.self_signed(&key_pair).expect("自签证书");
    std::fs::write(cert_path, certificate.pem()).expect("写证书");
    std::fs::write(key_path, key_pair.serialize_pem()).expect("写私钥");
}

struct Server {
    child: Child,
    directory: PathBuf,
    port: u16,
    health: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        std::fs::remove_dir_all(&self.directory).ok();
    }
}

fn spawn() -> Option<Server> {
    let binary = server_binary()?;
    let directory =
        std::env::temp_dir().join(format!("lan-chat-health-it-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).expect("临时目录");
    let database = directory.join("chat.db");
    let port = free_port();
    let health = free_port();
    write_self_signed(&directory.join("server.crt"), &directory.join("server.key"));
    let child = Command::new(&binary)
        .arg("--mode")
        .arg("online")
        .arg("--listen")
        .arg(format!("127.0.0.1:{port}"))
        .arg("--db")
        .arg(&database)
        .arg("--health-listen")
        .arg(format!("127.0.0.1:{health}"))
        .arg("--cert")
        .arg(directory.join("server.crt"))
        .arg("--key")
        .arg(directory.join("server.key"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    Some(Server {
        child,
        directory,
        port,
        health,
    })
}

fn get(port: u16, path: &str) -> Option<String> {
    let address: SocketAddr = format!("127.0.0.1:{port}").parse().ok()?;
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
        .ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    Some(response)
}

fn wait_ready(port: u16) -> bool {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(response) = get(port, "/healthz")
            && response.starts_with("HTTP/1.1 200")
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[test]
fn health_endpoint_serves_healthz_and_metrics_without_identity() {
    let Some(server) = spawn() else {
        eprintln!("跳过：找不到 lan-chat-server 二进制");
        return;
    };
    let port = server.health;
    let _ = server.port;
    assert!(wait_ready(port), "健康端点未在 20 秒内就绪");

    let healthz = get(port, "/healthz").expect("healthz 响应");
    assert!(healthz.starts_with("HTTP/1.1 200"), "{healthz}");

    let metrics = get(port, "/metrics").expect("metrics 响应");
    assert!(metrics.starts_with("HTTP/1.1 200"), "{metrics}");
    assert!(metrics.contains("lanchat_active_sessions"), "{metrics}");
    assert!(metrics.contains("lanchat_disk_free_bytes"), "{metrics}");
    // 指标里不能出现账号、消息内容或文件路径。
    for forbidden in ["admin", "healthtest", "alice", "token", "PRIVATE KEY"] {
        assert!(
            !metrics.contains(forbidden),
            "指标不能包含 {forbidden}: {metrics}"
        );
    }

    // 未登录的健康端点只接受 GET。
    let address: SocketAddr = format!("127.0.0.1:{port}").parse().expect("地址");
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2)).expect("连接");
    stream
        .write_all(b"POST /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .expect("写请求");
    let mut response = String::new();
    stream.read_to_string(&mut response).ok();
    assert!(response.starts_with("HTTP/1.1 405"), "{response}");
}

#[test]
fn health_endpoint_rejects_non_loopback_listen_address() {
    let Some(binary) = server_binary() else {
        eprintln!("跳过：找不到 lan-chat-server 二进制");
        return;
    };
    let directory =
        std::env::temp_dir().join(format!("lan-chat-health-reject-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).expect("临时目录");
    write_self_signed(&directory.join("server.crt"), &directory.join("server.key"));
    let output = Command::new(&binary)
        .arg("--mode")
        .arg("online")
        .arg("--listen")
        .arg("127.0.0.1:0")
        .arg("--db")
        .arg(directory.join("chat.db"))
        .arg("--health-listen")
        .arg("0.0.0.0:8889")
        .arg("--cert")
        .arg(directory.join("server.crt"))
        .arg("--key")
        .arg(directory.join("server.key"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .expect("启动服务端");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "非 loopback 健康端点必须启动失败：{stderr}"
    );
    assert!(
        stderr.contains("loopback") || stderr.contains("健康端点"),
        "错误信息必须说明原因：{stderr}"
    );
    std::fs::remove_dir_all(&directory).ok();
}
