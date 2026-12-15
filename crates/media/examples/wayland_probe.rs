//! 手动验证 Wayland Portal 采集：运行后会弹出系统的共享屏幕选择框。
use meshdesk_media::Capturer;

fn main() {
    let width = std::env::args()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(640u32);
    let height = std::env::args()
        .nth(2)
        .and_then(|v| v.parse().ok())
        .unwrap_or(360u32);
    let mut capturer = match meshdesk_media::wayland::capturer(width, height) {
        Ok(capturer) => capturer,
        Err(err) => {
            eprintln!("创建采集器失败: {err}");
            std::process::exit(1);
        }
    };
    for index in 0..3 {
        match capturer.capture() {
            Ok(frame) => {
                let sum: u64 = frame.rgba.iter().take(4096).map(|v| *v as u64).sum();
                println!(
                    "frame {index}: {}x{} rgba_len={} sample_sum={sum}",
                    frame.width,
                    frame.height,
                    frame.rgba.len()
                );
            }
            Err(err) => {
                eprintln!("采集失败: {err}");
                std::process::exit(1);
            }
        }
    }
}
