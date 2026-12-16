//! 本机屏幕识别：解析 `xrandr --listmonitors` 输出，供布局编辑器“识别本机屏幕”。

use serde::{Deserialize, Serialize};
use std::process::Command;

/// 本机的一块显示器及其在 X 桌面里的位置（像素）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedScreen {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// 运行 `xrandr --listmonitors` 并解析；没有 X11/Wayland-XWayland 或没有 xrandr 时返回错误。
pub fn detect_local_screens() -> Result<Vec<DetectedScreen>, String> {
    let output = Command::new("xrandr")
        .arg("--listmonitors")
        .output()
        .map_err(|err| format!("无法运行 xrandr：{err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        return Err(if stderr.is_empty() {
            "xrandr 识别屏幕失败".to_string()
        } else {
            format!("xrandr 识别屏幕失败：{stderr}")
        });
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let screens = parse_xrandr_monitors(&text);
    if screens.is_empty() {
        return Err("xrandr 没有返回任何显示器".to_string());
    }
    Ok(screens)
}

/// 解析 `xrandr --listmonitors` 的输出，例如：
///
/// ```text
/// Monitors: 2
///  0: +*HDMI-1 2560/600x1440/340+0+0  HDMI-1
///  1: +eDP-1 1920/360x1080/200+2560+360  eDP-1
/// ```
pub fn parse_xrandr_monitors(output: &str) -> Vec<DetectedScreen> {
    let mut screens = Vec::new();
    for line in output.lines() {
        let Some((index, rest)) = line.split_once(':') else {
            continue;
        };
        if !index.trim().chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let mut parts = rest.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        let Some(geometry) = parts.next() else {
            continue;
        };
        let name = name.trim_start_matches(['+', '*']).to_string();
        let Some((width, height, x, y)) = parse_geometry(geometry) else {
            continue;
        };
        screens.push(DetectedScreen {
            name,
            x,
            y,
            width,
            height,
        });
    }
    screens
}

/// 解析几何串 `宽/毫米x高/毫米+X+Y`；偏移允许负数。
fn parse_geometry(geometry: &str) -> Option<(u32, u32, i32, i32)> {
    let bytes = geometry.as_bytes();
    let mut i = 0usize;
    let read_digits = |i: &mut usize| -> Option<i64> {
        let start = *i;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
        if *i == start {
            return None;
        }
        std::str::from_utf8(&bytes[start..*i]).ok()?.parse().ok()
    };

    let width = read_digits(&mut i)? as u32;
    if bytes.get(i) != Some(&b'/') {
        return None;
    }
    i += 1;
    read_digits(&mut i)?; // 物理宽度（毫米）
    if bytes.get(i) != Some(&b'x') {
        return None;
    }
    i += 1;
    let height = read_digits(&mut i)? as u32;
    if bytes.get(i) != Some(&b'/') {
        return None;
    }
    i += 1;
    read_digits(&mut i)?; // 物理高度（毫米）
    let mut offsets = [0i32; 2];
    for slot in &mut offsets {
        let sign = match bytes.get(i) {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => return None,
        };
        i += 1;
        *slot = (read_digits(&mut i)? as i32) * sign;
    }
    Some((width, height, offsets[0], offsets[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_monitors() {
        let output = "Monitors: 2\n 0: +*HDMI-1 2560/600x1440/340+0+0  HDMI-1\n 1: +eDP-1 1920/360x1080/200+2560+360  eDP-1\n";
        let screens = parse_xrandr_monitors(output);
        assert_eq!(
            screens,
            vec![
                DetectedScreen {
                    name: "HDMI-1".into(),
                    x: 0,
                    y: 0,
                    width: 2560,
                    height: 1440
                },
                DetectedScreen {
                    name: "eDP-1".into(),
                    x: 2560,
                    y: 360,
                    width: 1920,
                    height: 1080
                },
            ]
        );
    }

    #[test]
    fn ignores_headers_and_supports_negative_offsets() {
        let output = "Monitors: 1\n 0: +DP-1 1920/500x1080/300+0-120  DP-1\n";
        let screens = parse_xrandr_monitors(output);
        assert_eq!(screens.len(), 1);
        assert_eq!((screens[0].x, screens[0].y), (0, -120));
    }
}
