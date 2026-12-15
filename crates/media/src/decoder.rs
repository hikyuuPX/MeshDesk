//! OpenH264 解码封装：Annex-B 字节流 → RGBA 帧。

use openh264::decoder::Decoder;

use crate::MediaError;
use crate::capture::Frame;

/// H.264 解码器。解码器内部保留参考帧，必须持续喂同一路流。
pub struct H264Decoder {
    inner: Decoder,
}

impl H264Decoder {
    pub fn new() -> Result<Self, MediaError> {
        let inner =
            Decoder::new().map_err(|e| MediaError::Decode(format!("初始化解码器失败: {e}")))?;
        Ok(Self { inner })
    }

    /// 喂入一帧（一个或多个 NAL 单元）。返回当前解出的画面。
    pub fn decode(&mut self, data: &[u8]) -> Result<Option<Frame>, MediaError> {
        if data.is_empty() {
            return Ok(None);
        }
        let Some(yuv) = self
            .inner
            .decode(data)
            .map_err(|e| MediaError::Decode(format!("解码失败: {e}")))?
        else {
            return Ok(None);
        };
        use openh264::formats::YUVSource;
        let (w, h) = yuv.dimensions();
        let mut rgba = vec![0u8; w * h * 4];
        yuv.write_rgba8(&mut rgba);
        Ok(Some(Frame {
            width: w as u32,
            height: h as u32,
            rgba,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_own_encoder_output() {
        use crate::capture::{Capturer, TestPattern};
        use crate::encoder::{EncoderSettings, H264Encoder};

        let settings = EncoderSettings {
            width: 160,
            height: 120,
            fps: 30,
            bitrate_kbps: 800,
            keyframe_interval: 30,
        };
        let mut enc = H264Encoder::new(settings).unwrap();
        let mut dec = H264Decoder::new().unwrap();
        let mut cap = TestPattern::new(160, 120);
        let source = cap.capture().unwrap();
        let out = enc.encode(&source, 0).unwrap();
        assert!(out.keyframe);
        let decoded = dec.decode(&out.data).unwrap().expect("首帧应解出画面");
        assert_eq!((decoded.width, decoded.height), (160, 120));
        assert_eq!(decoded.rgba.len(), 160 * 120 * 4);
        assert!(
            decoded
                .rgba
                .chunks_exact(4)
                .any(|p| p[0] > 0 || p[1] > 0 || p[2] > 0)
        );
    }
}
