use std::{
    fs,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use lan_chat_protocol::MAX_ONLINE_FILE_BYTES;
use ring::{
    hmac::{HMAC_SHA256, Key, sign, verify},
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{
    online::files,
    store::{Rejected, Store},
};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct MediaClaims {
    pub bot_id: String,
    pub conversation_kind: String,
    pub conversation_key: String,
    pub media_kind: String,
    pub media_id: String,
    pub exp: i64,
}

#[derive(Clone)]
pub struct MediaProxySigner {
    key: Key,
}

impl MediaProxySigner {
    pub fn random() -> Result<Self> {
        let mut secret = [0u8; 32];
        SystemRandom::new()
            .fill(&mut secret)
            .map_err(|_| anyhow::anyhow!("无法生成媒体代理签名密钥"))?;
        Ok(Self {
            key: Key::new(HMAC_SHA256, &secret),
        })
    }

    pub fn sign(&self, claims: &MediaClaims) -> Result<String> {
        let payload = serde_json::to_vec(claims)?;
        let encoded_payload = URL_SAFE_NO_PAD.encode(&payload);
        let tag = sign(&self.key, encoded_payload.as_bytes());
        let encoded_tag = URL_SAFE_NO_PAD.encode(tag.as_ref());
        Ok(format!("{encoded_payload}.{encoded_tag}"))
    }

    pub fn verify(&self, token: &str, expected_bot_id: &str, now_secs: i64) -> Result<MediaClaims> {
        let Some((encoded_payload, encoded_tag)) = token.split_once('.') else {
            bail!(Rejected("媒体下载令牌格式无效"));
        };
        ensure!(
            !encoded_tag.contains('.'),
            Rejected("媒体下载令牌格式无效")
        );
        let tag_bytes = URL_SAFE_NO_PAD
            .decode(encoded_tag)
            .map_err(|_| Rejected("媒体下载令牌签名无效"))?;
        verify(&self.key, encoded_payload.as_bytes(), &tag_bytes)
            .map_err(|_| Rejected("媒体下载令牌签名校验失败"))?;
        let payload_bytes = URL_SAFE_NO_PAD
            .decode(encoded_payload)
            .map_err(|_| Rejected("媒体下载令牌载荷无效"))?;
        let claims: MediaClaims =
            serde_json::from_slice(&payload_bytes).map_err(|_| Rejected("媒体下载令牌无效"))?;
        ensure!(
            claims.bot_id == expected_bot_id,
            Rejected("媒体下载令牌不属于当前机器人")
        );
        ensure!(claims.exp > now_secs, Rejected("媒体下载令牌已过期"));
        ensure!(
            matches!(claims.media_kind.as_str(), "image" | "file"),
            Rejected("不支持的媒体类型")
        );
        Ok(claims)
    }
}

pub struct LoadedMedia {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    pub file_name: String,
}

/// Loads local server-stored image or file bytes strictly scoped to `(conversation_kind, conversation_key)`.
/// Never issues outbound HTTP requests or follows redirects.
pub fn load_scoped_media(store: &Store, claims: &MediaClaims) -> Result<LoadedMedia> {
    let root = files::root(&store.0)?;
    if claims.media_kind == "image" {
        let found: Option<(Option<String>, Option<Vec<u8>>, i64)> = store
            .0
            .query_row(
                "SELECT online_image_ref,online_image,COALESCE(online_image_size,length(online_image),0)
                 FROM chat_messages
                 WHERE kind=?1 AND conversation_key=?2 AND message_id=?3 AND recalled=0",
                params![
                    claims.conversation_kind,
                    claims.conversation_key,
                    claims.media_id
                ],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((reference, inline, size)) = found else {
            bail!(Rejected("媒体不存在或不属于当前会话"));
        };
        ensure!(
            (1..=MAX_ONLINE_FILE_BYTES).contains(&size),
            Rejected("媒体大小超出允许范围")
        );
        let bytes = if let Some(ref_name) = reference.filter(|s| !s.is_empty()) {
            let path = files::image_path(&root, &ref_name)?;
            let meta = fs::metadata(&path).context("读取图片文件信息")?;
            ensure!(
                meta.len() <= MAX_ONLINE_FILE_BYTES as u64,
                Rejected("图片大小超出上限")
            );
            fs::read(&path).context("读取图片文件")?
        } else if let Some(blob) = inline.filter(|b| !b.is_empty()) {
            blob
        } else {
            bail!(Rejected("图片内容不可用"));
        };
        let content_type = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else {
            "image/jpeg"
        };
        let ext = if content_type == "image/png" {
            "png"
        } else {
            "jpg"
        };
        return Ok(LoadedMedia {
            bytes,
            content_type,
            file_name: format!("{}.{ext}", sanitize_download_name(&claims.media_id)),
        });
    }

    // File attachment bound to a message in the exact conversation.
    let found: Option<(String, i64, i64)> = store
        .0
        .query_row(
            "SELECT f.name,f.size,COALESCE(f.disk_backed,0)
             FROM online_files f
             JOIN chat_messages m ON m.id=f.chat_id
             WHERE f.id=?1 AND m.kind=?2 AND m.conversation_key=?3 AND m.recalled=0",
            params![
                claims.media_id,
                claims.conversation_kind,
                claims.conversation_key
            ],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((name, size, disk_backed)) = found else {
        bail!(Rejected("文件不存在或不属于当前会话"));
    };
    ensure!(
        (0..=MAX_ONLINE_FILE_BYTES).contains(&size),
        Rejected("文件大小超出允许范围")
    );
    let bytes = if disk_backed != 0 {
        let path = files::file_path(&root, &claims.media_id)?;
        let meta = fs::metadata(&path).context("读取附件文件信息")?;
        ensure!(
            meta.len() <= MAX_ONLINE_FILE_BYTES as u64,
            Rejected("附件大小超出上限")
        );
        fs::read(&path).context("读取附件文件")?
    } else {
        let mut stmt = store.0.prepare(
            "SELECT data FROM online_file_chunks WHERE file_id=?1 ORDER BY chunk_index ASC",
        )?;
        let chunks = stmt
            .query_map([&claims.media_id], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut combined = Vec::with_capacity(size.max(0) as usize);
        for chunk in chunks {
            ensure!(
                combined.len().saturating_add(chunk.len()) <= MAX_ONLINE_FILE_BYTES as usize,
                Rejected("附件大小超出上限")
            );
            combined.extend_from_slice(&chunk);
        }
        combined
    };
    Ok(LoadedMedia {
        bytes,
        content_type: "application/octet-stream",
        file_name: sanitize_download_name(&name),
    })
}

pub fn sanitize_download_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '\\' | '/' | '\r' | '\n' | ';'))
        .take(128)
        .collect();
    if cleaned.is_empty() {
        "attachment.bin".into()
    } else {
        cleaned
    }
}

/// Validates any external URL against SSRF / internal network redirects:
/// requires `https`, forbids userinfo, forbids localhost/local/internal domains,
/// and blocks loopback, RFC1918, link-local, CGNAT, unspecified, and IPv6 ULA/mapped private IPs.
pub fn validate_safe_external_media_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw).map_err(|_| Rejected("媒体地址格式无效"))?;
    ensure!(
        url.scheme() == "https",
        Rejected("仅允许 HTTPS 媒体地址")
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        Rejected("媒体地址不允许包含凭据")
    );
    let host = url.host_str().ok_or(Rejected("媒体地址缺少主机名"))?;
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    ensure!(
        lower != "localhost"
            && !lower.ends_with(".localhost")
            && !lower.ends_with(".local")
            && !lower.ends_with(".internal")
            && !lower.ends_with(".lan"),
        Rejected("禁止访问内网或本地主机地址")
    );
    let trimmed_ip = lower.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = trimmed_ip.parse::<IpAddr>() {
        ensure!(!is_non_global_ip(ip), Rejected("禁止访问内网或保留 IP 地址"));
    }
    Ok(url)
}

fn is_non_global_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        // CGNAT 100.64.0.0/10
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        // 0.0.0.0/8
        || o[0] == 0
        // Benchmarking 198.18.0.0/15
        || (o[0] == 198 && (18..=19).contains(&o[1]))
}

fn is_non_global_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_non_global_ipv4(v4);
    }
    let seg = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Unique Local Address fc00::/7
        || (seg[0] & 0xfe00) == 0xfc00
        // Link-local fe80::/10
        || (seg[0] & 0xffc0) == 0xfe80
}

fn is_non_global_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_non_global_ipv4(v4),
        IpAddr::V6(v6) => is_non_global_ipv6(v6),
    }
}

pub fn now_unix_secs() -> i64 {
    Utc::now().timestamp()
}
