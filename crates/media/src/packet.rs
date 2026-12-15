//! 视频帧分片与重组。每个分片为独立的自描述包，可直接放进 QUIC datagram
//! 或带长度的流式帧中。

use std::collections::BTreeMap;

use crate::MediaError;

pub const MAGIC: [u8; 2] = *b"MD";
pub const VERSION: u8 = 1;
pub const PACKET_HEADER_LEN: usize = 24;
/// 默认单分片载荷，为 QUIC datagram 留出余量（IPv4/UDP/QUIC 头后通常 < 1200 字节）。
pub const DEFAULT_MAX_PAYLOAD: usize = 1200;

const FLAG_KEYFRAME: u8 = 0x01;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameFragment {
    pub stream_id: u32,
    pub frame_id: u32,
    pub pts_ms: u64,
    pub keyframe: bool,
    pub fragment_index: u16,
    pub fragment_count: u16,
    pub payload: Vec<u8>,
}

impl FrameFragment {
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(PACKET_HEADER_LEN + self.payload.len());
        buf.extend_from_slice(&MAGIC);
        buf.push(VERSION);
        buf.push(if self.keyframe { FLAG_KEYFRAME } else { 0 });
        buf.extend_from_slice(&self.stream_id.to_be_bytes());
        buf.extend_from_slice(&self.frame_id.to_be_bytes());
        buf.extend_from_slice(&self.fragment_index.to_be_bytes());
        buf.extend_from_slice(&self.fragment_count.to_be_bytes());
        buf.extend_from_slice(&self.pts_ms.to_be_bytes());
        buf.extend_from_slice(&self.payload);
        buf
    }

    /// 解析一个分片包。返回分片与剩余载荷切片。
    pub fn decode(buf: &[u8]) -> Result<FrameFragment, MediaError> {
        if buf.len() < PACKET_HEADER_LEN {
            return Err(MediaError::Packet("分片包短于头部长度".into()));
        }
        if buf[0..2] != MAGIC {
            return Err(MediaError::Packet("分片魔数不匹配".into()));
        }
        if buf[2] != VERSION {
            return Err(MediaError::Packet(format!("不支持的包版本 {}", buf[2])));
        }
        let flags = buf[3];
        let stream_id = u32::from_be_bytes(buf[4..8].try_into().unwrap());
        let frame_id = u32::from_be_bytes(buf[8..12].try_into().unwrap());
        let fragment_index = u16::from_be_bytes(buf[12..14].try_into().unwrap());
        let fragment_count = u16::from_be_bytes(buf[14..16].try_into().unwrap());
        let pts_ms = u64::from_be_bytes(buf[16..24].try_into().unwrap());
        if fragment_count == 0 || fragment_index >= fragment_count {
            return Err(MediaError::Packet(format!(
                "分片序号非法 {fragment_index}/{fragment_count}"
            )));
        }
        Ok(FrameFragment {
            stream_id,
            frame_id,
            pts_ms,
            keyframe: flags & FLAG_KEYFRAME != 0,
            fragment_index,
            fragment_count,
            payload: buf[PACKET_HEADER_LEN..].to_vec(),
        })
    }
}

/// 把一帧编码数据切成若干分片包。
pub fn fragment_frame(
    stream_id: u32,
    frame_id: u32,
    pts_ms: u64,
    keyframe: bool,
    data: &[u8],
    max_payload: usize,
) -> Result<Vec<Vec<u8>>, MediaError> {
    if max_payload == 0 {
        return Err(MediaError::Packet("max_payload 不能为 0".into()));
    }
    if data.is_empty() {
        return Err(MediaError::Packet("不能分片空帧".into()));
    }
    let count = data.len().div_ceil(max_payload);
    let count_u16 =
        u16::try_from(count).map_err(|_| MediaError::Packet("帧过大，分片数量超过 u16".into()))?;
    let mut out = Vec::with_capacity(count);
    for (index, chunk) in data.chunks(max_payload).enumerate() {
        let frag = FrameFragment {
            stream_id,
            frame_id,
            pts_ms,
            keyframe,
            fragment_index: index as u16,
            fragment_count: count_u16,
            payload: chunk.to_vec(),
        };
        out.push(frag.encode());
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledFrame {
    pub stream_id: u32,
    pub frame_id: u32,
    pub pts_ms: u64,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

#[derive(Debug)]
struct Partial {
    frame_id: u32,
    pts_ms: u64,
    keyframe: bool,
    count: usize,
    received: usize,
    parts: Vec<Option<Vec<u8>>>,
}

/// 帧重组器：容忍分片乱序与重复，丢弃过旧的不完整帧。
pub struct FrameAssembler {
    pending: BTreeMap<(u32, u32), Partial>,
    max_pending: usize,
}

impl Default for FrameAssembler {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameAssembler {
    pub fn new() -> Self {
        Self {
            pending: BTreeMap::new(),
            max_pending: 8,
        }
    }

    pub fn with_max_pending(max_pending: usize) -> Self {
        Self {
            pending: BTreeMap::new(),
            max_pending: max_pending.max(1),
        }
    }

    /// 推入一个分片包；返回刚拼装完成的帧。
    pub fn push(&mut self, packet: &[u8]) -> Result<Option<AssembledFrame>, MediaError> {
        let frag = FrameFragment::decode(packet)?;
        let key = (frag.stream_id, frag.frame_id);
        let partial = self.pending.entry(key).or_insert_with(|| Partial {
            frame_id: frag.frame_id,
            pts_ms: frag.pts_ms,
            keyframe: frag.keyframe,
            count: frag.fragment_count as usize,
            received: 0,
            parts: vec![None; frag.fragment_count as usize],
        });
        if partial.count != frag.fragment_count as usize {
            return Err(MediaError::Packet("同一帧的分片数量不一致".into()));
        }
        let idx = frag.fragment_index as usize;
        if partial.parts[idx].is_none() {
            partial.parts[idx] = Some(frag.payload);
            partial.received += 1;
        }
        let complete = partial.received == partial.count;
        if !complete {
            if self.pending.len() > self.max_pending {
                let oldest = *self.pending.keys().next().unwrap();
                self.pending.remove(&oldest);
            }
            return Ok(None);
        }
        let partial = self.pending.remove(&key).unwrap();
        // 丢弃同 stream 中比当前帧更旧的不完整帧。
        self.pending
            .retain(|(sid, fid), _| !(*sid == frag.stream_id && *fid < frag.frame_id));
        let mut data = Vec::new();
        for part in partial.parts {
            data.extend_from_slice(&part.expect("完整帧的分片必须齐全"));
        }
        Ok(Some(AssembledFrame {
            stream_id: frag.stream_id,
            frame_id: partial.frame_id,
            pts_ms: partial.pts_ms,
            keyframe: partial.keyframe,
            data,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_reassembly_out_of_order() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i * 13 % 251) as u8).collect();
        let packets = fragment_frame(7, 42, 1234, true, &data, 1200).unwrap();
        assert_eq!(packets.len(), 5);
        let mut asm = FrameAssembler::new();
        let mut done = None;
        for p in packets.iter().rev() {
            if let Some(f) = asm.push(p).unwrap() {
                done = Some(f);
            }
        }
        let f = done.expect("应拼装完成");
        assert_eq!(f.stream_id, 7);
        assert_eq!(f.frame_id, 42);
        assert_eq!(f.pts_ms, 1234);
        assert!(f.keyframe);
        assert_eq!(f.data, data);
    }

    #[test]
    fn rejects_bad_packet() {
        assert!(FrameFragment::decode(&[0u8; 10]).is_err());
        let mut p = fragment_frame(1, 1, 0, false, b"hello", 10)
            .unwrap()
            .remove(0);
        p[0] = b'X';
        assert!(FrameFragment::decode(&p).is_err());
    }

    #[test]
    fn duplicate_fragment_is_ignored() {
        let packets = fragment_frame(1, 1, 0, true, &[1u8; 200], 100).unwrap();
        assert_eq!(packets.len(), 2);
        let mut asm = FrameAssembler::new();
        assert!(asm.push(&packets[0]).unwrap().is_none());
        assert!(asm.push(&packets[0]).unwrap().is_none());
        assert!(asm.push(&packets[1]).unwrap().is_some());
    }
}
