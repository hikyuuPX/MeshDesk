//! OpenH264 编码封装：RGBA 帧 → Annex-B 字节流。

use openh264::encoder::{
    BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, IntraFramePeriod, Profile,
    RateControlMode, UsageType,
};
use openh264::formats::{RgbaSliceU8, YUVBuffer};
use openh264::{OpenH264API, Timestamp};

use crate::MediaError;
use crate::capture::Frame;

/// 编码参数（宽度和高度必须为偶数且至少 16 像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncoderSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// 关键帧间隔（帧数）；0 表示自动。
    pub keyframe_interval: u32,
}

impl EncoderSettings {
    pub fn validate(&self) -> Result<(), MediaError> {
        if self.width < 16 || self.height < 16 || self.width % 2 != 0 || self.height % 2 != 0 {
            return Err(MediaError::InvalidConfig(
                "编码尺寸需为偶数且不小于 16x16".into(),
            ));
        }
        if self.fps == 0 || self.fps > 240 {
            return Err(MediaError::InvalidConfig("帧率必须在 1..=240".into()));
        }
        if self.bitrate_kbps == 0 {
            return Err(MediaError::InvalidConfig("码率必须大于 0".into()));
        }
        Ok(())
    }
}

/// 一帧编码结果。`data` 为空表示编码器跳过了该帧（码控）。
#[derive(Debug, Clone)]
pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub keyframe: bool,
    pub skipped: bool,
}

/// H.264 编码器。
pub struct H264Encoder {
    inner: Encoder,
    settings: EncoderSettings,
}

impl H264Encoder {
    pub fn new(settings: EncoderSettings) -> Result<Self, MediaError> {
        settings.validate()?;
        let config = EncoderConfig::new()
            .bitrate(BitRate::from_bps(
                settings.bitrate_kbps.saturating_mul(1000),
            ))
            .max_frame_rate(FrameRate::from_hz(settings.fps as f32))
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .complexity(Complexity::Low)
            .profile(Profile::Baseline)
            .skip_frames(true)
            .scene_change_detect(false)
            .adaptive_quantization(false)
            .background_detection(false)
            .intra_frame_period(IntraFramePeriod::from_num_frames(
                settings.keyframe_interval,
            ));
        let inner = Encoder::with_api_config(OpenH264API::from_source(), config)
            .map_err(|e| MediaError::Encode(format!("初始化 H.264 编码器失败: {e}")))?;
        Ok(Self { inner, settings })
    }

    pub fn settings(&self) -> EncoderSettings {
        self.settings
    }

    /// 编码一帧 RGBA。`pts_ms` 为相对流起点的毫秒时间戳。
    pub fn encode(&mut self, frame: &Frame, pts_ms: u64) -> Result<EncodedFrame, MediaError> {
        frame.validate()?;
        if frame.width != self.settings.width || frame.height != self.settings.height {
            return Err(MediaError::InvalidFrame(format!(
                "帧尺寸 {}x{} 与编码器 {}x{} 不一致",
                frame.width, frame.height, self.settings.width, self.settings.height
            )));
        }
        let dims = (frame.width as usize, frame.height as usize);
        let yuv = YUVBuffer::from_rgba8_source(RgbaSliceU8::new(&frame.rgba, dims));
        let bitstream = self
            .inner
            .encode_at(&yuv, Timestamp::from_millis(pts_ms))
            .map_err(|e| MediaError::Encode(format!("编码失败: {e}")))?;
        let frame_type = bitstream.frame_type();
        let data = bitstream.to_vec();
        let skipped = matches!(frame_type, FrameType::Skip) || data.is_empty();
        let keyframe = matches!(frame_type, FrameType::IDR | FrameType::I);
        Ok(EncodedFrame {
            data,
            keyframe,
            skipped,
        })
    }

    /// 请求下一帧输出关键帧（用于丢包恢复或新客户端加入）。
    pub fn force_keyframe(&mut self) {
        self.inner.force_intra_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{Capturer, TestPattern};

    #[test]
    fn rejects_odd_dimensions() {
        let s = EncoderSettings {
            width: 101,
            height: 100,
            fps: 30,
            bitrate_kbps: 800,
            keyframe_interval: 30,
        };
        assert!(s.validate().is_err());
        assert!(H264Encoder::new(s).is_err());
    }

    #[test]
    fn encodes_keyframe_and_motion() {
        let settings = EncoderSettings {
            width: 160,
            height: 120,
            fps: 30,
            bitrate_kbps: 800,
            keyframe_interval: 30,
        };
        let mut enc = H264Encoder::new(settings).unwrap();
        let mut cap = TestPattern::new(160, 120);
        let mut saw_key = false;
        let mut saw_delta = false;
        for i in 0..5 {
            let frame = cap.capture().unwrap();
            let out = enc.encode(&frame, i * 33).unwrap();
            if out.keyframe {
                saw_key = true;
                assert!(!out.data.is_empty());
                // Annex-B 起始码
                assert_eq!(&out.data[..4], &[0, 0, 0, 1]);
            } else if !out.skipped {
                saw_delta = true;
            }
        }
        assert!(saw_key);
        assert!(saw_delta, "no delta frame (skipped all or all keyframes)");
        enc.force_keyframe();
        let frame = cap.capture().unwrap();
        let out = enc.encode(&frame, 1000).unwrap();
        assert!(out.keyframe);
    }
}
