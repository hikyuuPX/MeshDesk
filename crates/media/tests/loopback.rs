//! 采集 → 编码 → 分片 → 乱序重组 → 解码的端到端回环。

use meshdesk_media::packet::{DEFAULT_MAX_PAYLOAD, fragment_frame};
use meshdesk_media::{
    Capturer, EncoderSettings, FrameAssembler, H264Decoder, H264Encoder, TestPattern,
};

#[test]
fn capture_encode_packetize_decode() {
    let settings = EncoderSettings {
        width: 320,
        height: 240,
        fps: 30,
        bitrate_kbps: 1200,
        keyframe_interval: 30,
    };
    let mut enc = H264Encoder::new(settings).unwrap();
    let mut dec = H264Decoder::new().unwrap();
    let mut asm = FrameAssembler::new();
    let mut cap = TestPattern::new(320, 240);
    let mut decoded_frames = 0;
    let mut packets = 0;
    let mut keyframes = 0;

    for i in 0..12u64 {
        let frame = cap.capture().unwrap();
        let out = enc.encode(&frame, i * 33).unwrap();
        if out.skipped {
            continue;
        }
        if out.keyframe {
            keyframes += 1;
        }
        let frags = fragment_frame(
            1,
            i as u32,
            i * 33,
            out.keyframe,
            &out.data,
            DEFAULT_MAX_PAYLOAD,
        )
        .unwrap();
        packets += frags.len();
        // 每帧内倒序输入，验证乱序重组。
        let mut assembled = None;
        for p in frags.iter().rev() {
            if let Some(f) = asm.push(p).unwrap() {
                assembled = Some(f);
            }
        }
        let assembled = assembled.expect("分片应重组为完整帧");
        assert_eq!(assembled.frame_id, i as u32);
        assert_eq!(assembled.keyframe, out.keyframe);
        if let Some(decoded) = dec.decode(&assembled.data).unwrap() {
            assert_eq!((decoded.width, decoded.height), (320, 240));
            assert_eq!(decoded.rgba.len(), 320 * 240 * 4);
            decoded_frames += 1;
        }
    }
    assert!(keyframes >= 1);
    assert!(packets >= 12);
    assert!(decoded_frames >= 5, "解出帧数过少: {decoded_frames}");
}
