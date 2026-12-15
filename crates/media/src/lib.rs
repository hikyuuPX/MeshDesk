//! 媒体管线：采集 → H.264 编码 → 分片 → 重组 → 解码。

pub mod capture;
pub mod decoder;
pub mod encoder;
pub mod packet;
#[cfg(target_os = "linux")]
pub mod wayland;

pub use capture::{Capturer, Frame, TestPattern};
pub use decoder::H264Decoder;
pub use encoder::{EncodedFrame, EncoderSettings, H264Encoder};
pub use packet::{
    AssembledFrame, DEFAULT_MAX_PAYLOAD, FrameAssembler, FrameFragment, fragment_frame,
};

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("无效配置: {0}")]
    InvalidConfig(String),
    #[error("无效帧: {0}")]
    InvalidFrame(String),
    #[error("编码失败: {0}")]
    Encode(String),
    #[error("解码失败: {0}")]
    Decode(String),
    #[error("采集失败: {0}")]
    Capture(String),
    #[error("分片错误: {0}")]
    Packet(String),
}
