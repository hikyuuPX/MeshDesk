//! 快速冒烟：X11 采集尺寸，以及 1080p 测试图案的编码耗时。

use std::time::Instant;

use meshdesk_media::capture::{Capturer, TestPattern};
use meshdesk_media::{EncoderSettings, H264Encoder};

fn main() {
    #[cfg(target_os = "linux")]
    {
        match meshdesk_media::capture::X11Capturer::new() {
            Ok(mut cap) => {
                let t = Instant::now();
                match cap.capture() {
                    Ok(f) => println!(
                        "x11 capture: {}x{}, {} bytes, {} ms",
                        f.width,
                        f.height,
                        f.rgba.len(),
                        t.elapsed().as_millis()
                    ),
                    Err(e) => println!("x11 capture failed: {e}"),
                }
            }
            Err(e) => println!("x11 connect failed: {e}"),
        }
    }

    let settings = EncoderSettings {
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_kbps: 12_000,
        keyframe_interval: 120,
    };
    let mut enc = H264Encoder::new(settings).unwrap();
    let mut cap = TestPattern::new(1920, 1080);
    let frames = 10;
    let t = Instant::now();
    let mut bytes = 0;
    for i in 0..frames {
        let frame = cap.capture().unwrap();
        let out = enc.encode(&frame, i * 16).unwrap();
        bytes += out.data.len();
    }
    let elapsed = t.elapsed();
    println!(
        "1080p encode: {frames} frames in {:.0} ms ({:.1} fps), avg {:.0} KB/frame",
        elapsed.as_millis(),
        frames as f64 / elapsed.as_secs_f64(),
        bytes as f64 / frames as f64 / 1024.0
    );
}
