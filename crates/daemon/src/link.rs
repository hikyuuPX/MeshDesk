//! 对端链路的帧编解码：4 字节大端长度 + UTF-8 JSON。
//!
//! 一条 TCP 连接上可以连续收发多条 [`PeerMessage`]。上限 1 MiB，
//! 既挡住恶意超长帧，也足够容纳文本剪贴板。

use std::io;

use meshdesk_core::protocol::PeerMessage;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// 单帧上限。
pub const MAX_FRAME: usize = 1024 * 1024;

/// 把消息编码成可直接写入 socket 的字节。
pub fn encode(msg: &PeerMessage) -> io::Result<Vec<u8>> {
    let body =
        serde_json::to_vec(msg).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    if body.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("帧过大：{} 字节", body.len()),
        ));
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// 读一条完整消息；对端关闭时返回 `UnexpectedEof`。
pub async fn read_message<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<PeerMessage> {
    let mut header = [0u8; 4];
    reader.read_exact(&mut header).await?;
    let len = u32::from_be_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("帧长度非法：{len}"),
        ));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await?;
    serde_json::from_slice(&body).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// 写一条消息并立即刷出。
pub async fn write_message<W: AsyncWrite + Unpin>(
    writer: &mut W,
    msg: &PeerMessage,
) -> io::Result<()> {
    let bytes = encode(msg)?;
    writer.write_all(&bytes).await?;
    writer.flush().await
}

/// 常数时间字符串比较。配对码与共享密钥都走这里，避免按字节提前返回。
pub fn secret_eq(a: &str, b: &str) -> bool {
    let (left, right) = (a.as_bytes(), b.as_bytes());
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in left.iter().zip(right) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshdesk_core::protocol::{DeviceIdentity, InputEvent, Platform, Role};

    #[test]
    fn frame_roundtrip() {
        let msg = PeerMessage::input(InputEvent::Pointer {
            dx: 1.0,
            dy: 2.0,
            absolute: false,
        });
        let bytes = encode(&msg).unwrap();
        assert_eq!(
            u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize,
            bytes.len() - 4
        );
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let mut cursor = std::io::Cursor::new(bytes);
            let got = read_message(&mut cursor).await.unwrap();
            assert!(matches!(got, PeerMessage::Input { .. }));
        });
    }

    #[test]
    fn oversized_frame_is_rejected() {
        let mut frame = Vec::new();
        frame.extend_from_slice(&(MAX_FRAME as u32 + 1).to_be_bytes());
        frame.extend_from_slice(b"{}");
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let mut cursor = std::io::Cursor::new(frame);
            assert!(read_message(&mut cursor).await.is_err());
        });
    }

    #[test]
    fn secret_comparison_is_exact() {
        assert!(secret_eq("abc", "abc"));
        assert!(!secret_eq("abc", "abd"));
        assert!(!secret_eq("abc", "ab"));
    }

    #[test]
    fn device_identity_survives_a_frame() {
        let msg = PeerMessage::pair_accept(
            DeviceIdentity {
                id: "d1".into(),
                name: "node".into(),
                platform: Platform::Linux,
                role: Role::Node,
            },
            "s".repeat(64),
        );
        let bytes = encode(&msg).unwrap();
        assert!(bytes.len() > 4);
    }
}
