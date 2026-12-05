#[cfg(test)]
use anyhow::bail;
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use ring::digest::{Context, SHA1_FOR_LEGACY_USE_ONLY};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_WS_PAYLOAD: usize = 1024 * 1024;

pub const OP_TEXT: u8 = 0x1;
pub const OP_CLOSE: u8 = 0x8;
pub const OP_PING: u8 = 0x9;
pub const OP_PONG: u8 = 0xA;

/// Computes `Sec-WebSocket-Accept` per RFC 6455 §4.2.2 using SHA-1 + Base64.
pub fn accept_key(client_key: &str) -> String {
    let mut ctx = Context::new(&SHA1_FOR_LEGACY_USE_ONLY);
    ctx.update(client_key.trim().as_bytes());
    ctx.update(WS_GUID.as_bytes());
    let digest = ctx.finish();
    BASE64.encode(digest.as_ref())
}

#[derive(Debug)]
pub struct WsFrame {
    pub opcode: u8,
    pub payload: Vec<u8>,
}

/// Reads a single RFC 6455 client-to-server WebSocket frame (must be masked per §5.1).
pub async fn read_client_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<WsFrame> {
    let mut header = [0u8; 2];
    reader.read_exact(&mut header).await?;
    let fin = (header[0] & 0x80) != 0;
    let opcode = header[0] & 0x0f;
    let masked = (header[1] & 0x80) != 0;
    ensure!(fin, "暂不支持分片 WebSocket 帧");
    ensure!(masked, "客户端 WebSocket 帧必须带掩码");
    let mut len = (header[1] & 0x7f) as u64;
    if len == 126 {
        let mut ext = [0u8; 2];
        reader.read_exact(&mut ext).await?;
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        reader.read_exact(&mut ext).await?;
        len = u64::from_be_bytes(ext);
    }
    ensure!(len <= MAX_WS_PAYLOAD as u64, "WebSocket 帧超出大小上限");
    let mut mask = [0u8; 4];
    reader.read_exact(&mut mask).await?;
    let mut payload = vec![0u8; len as usize];
    if !payload.is_empty() {
        reader.read_exact(&mut payload).await?;
        for (i, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[i % 4];
        }
    }
    Ok(WsFrame { opcode, payload })
}

/// Writes an unmasked RFC 6455 server-to-client WebSocket frame.
pub async fn write_server_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    opcode: u8,
    payload: &[u8],
) -> Result<()> {
    ensure!(payload.len() <= MAX_WS_PAYLOAD, "WebSocket 帧超出大小上限");
    let first = 0x80 | (opcode & 0x0f);
    if payload.len() < 126 {
        writer.write_all(&[first, payload.len() as u8]).await?;
    } else if payload.len() <= u16::MAX as usize {
        let len = (payload.len() as u16).to_be_bytes();
        writer.write_all(&[first, 126, len[0], len[1]]).await?;
    } else {
        let len = (payload.len() as u64).to_be_bytes();
        let mut header = [0u8; 10];
        header[0] = first;
        header[1] = 127;
        header[2..].copy_from_slice(&len);
        writer.write_all(&header).await?;
    }
    if !payload.is_empty() {
        writer.write_all(payload).await?;
    }
    writer.flush().await?;
    Ok(())
}

/// Helper used by tests and clients to write a masked client-to-server WebSocket frame.
#[cfg(test)]
pub async fn write_client_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    opcode: u8,
    payload: &[u8],
) -> Result<()> {
    let mask = [0x37u8, 0xfa, 0x21, 0x3d];
    let first = 0x80 | (opcode & 0x0f);
    if payload.len() < 126 {
        writer
            .write_all(&[first, 0x80 | (payload.len() as u8)])
            .await?;
    } else if payload.len() <= u16::MAX as usize {
        let len = (payload.len() as u16).to_be_bytes();
        writer
            .write_all(&[first, 0x80 | 126, len[0], len[1]])
            .await?;
    } else {
        bail!("test frame too large");
    }
    writer.write_all(&mask).await?;
    let mut masked = payload.to_vec();
    for (i, byte) in masked.iter_mut().enumerate() {
        *byte ^= mask[i % 4];
    }
    writer.write_all(&masked).await?;
    writer.flush().await?;
    Ok(())
}

/// Helper used by tests to read an unmasked server-to-client WebSocket frame.
#[cfg(test)]
pub async fn read_server_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<WsFrame> {
    let mut header = [0u8; 2];
    reader.read_exact(&mut header).await?;
    let opcode = header[0] & 0x0f;
    let mut len = (header[1] & 0x7f) as u64;
    if len == 126 {
        let mut ext = [0u8; 2];
        reader.read_exact(&mut ext).await?;
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        reader.read_exact(&mut ext).await?;
        len = u64::from_be_bytes(ext);
    }
    let mut payload = vec![0u8; len as usize];
    if !payload.is_empty() {
        reader.read_exact(&mut payload).await?;
    }
    Ok(WsFrame { opcode, payload })
}
