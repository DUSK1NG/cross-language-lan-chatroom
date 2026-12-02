//! 目标约束：本工具只允许环回地址，且这条限制没有开关。
//!
//! 压测工具一旦能指向任意主机，误用就会打到生产。因此限制放在解析之后的第一道：
//! 每个解析结果都必须是环回，任何一个不是就整体拒绝，避免「域名解析出一个公网地址
//! 混在环回地址里」这种绕行。

use std::net::{IpAddr, SocketAddr};

use anyhow::{Context, Result, bail, ensure};

/// 环回判定。IPv4 整段 `127.0.0.0/8` 与 IPv6 `::1` 都算。
pub fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

/// 校验一个已解析的套接字地址。非环回直接报错，调用方无法绕过。
pub fn guard_target(address: SocketAddr) -> Result<SocketAddr> {
    ensure!(
        is_loopback(address.ip()),
        "拒绝压测目标 {address}：loadgen 只允许环回地址（127.0.0.0/8、::1），不能对生产发起负载"
    );
    Ok(address)
}

/// 解析 `host:port` 并逐个校验。任一结果非环回或解析为空都拒绝。
pub async fn resolve_loopback(target: &str) -> Result<SocketAddr> {
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host(target)
        .await
        .with_context(|| format!("无法解析目标 {target}"))?
        .collect();
    ensure!(!addrs.is_empty(), "目标 {target} 没有解析出任何地址");
    for address in &addrs {
        if !is_loopback(address.ip()) {
            bail!(
                "拒绝压测目标 {target}：解析到非环回地址 {address}；loadgen 只允许环回地址，不能对生产发起负载"
            );
        }
    }
    Ok(addrs[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_loopback_v4_and_v6() {
        assert!(guard_target("127.0.0.1:8080".parse().unwrap()).is_ok());
        assert!(guard_target("127.9.9.9:1".parse().unwrap()).is_ok());
        assert!(guard_target("[::1]:8080".parse().unwrap()).is_ok());
    }

    #[test]
    fn rejects_every_non_loopback_family() {
        for target in [
            "0.0.0.0:8080",
            "10.0.0.5:8080",
            "192.168.1.10:8080",
            "203.0.113.7:443",
            "[2001:db8::1]:443",
            "[::]:443",
        ] {
            let error = guard_target(target.parse().unwrap())
                .unwrap_err()
                .to_string();
            assert!(error.contains("只允许环回"), "{target}: {error}");
        }
    }

    #[tokio::test]
    async fn resolves_localhost_only() {
        let address = resolve_loopback("localhost:9").await.unwrap();
        assert!(is_loopback(address.ip()));
    }

    #[tokio::test]
    async fn refuses_to_resolve_public_literal() {
        // 字面量公网地址不需要真实 DNS，仍必须在连接前被拒绝。
        assert!(resolve_loopback("203.0.113.7:443").await.is_err());
    }
}
