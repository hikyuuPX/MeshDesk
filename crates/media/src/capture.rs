//! 屏幕采集抽象与两个实现：测试图案（用于回环与 CI）和 X11 GetImage。

use crate::MediaError;

/// 一帧 RGBA8 图像（行优先，无额外 stride）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Frame {
    pub fn black(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![0; width as usize * height as usize * 4],
        }
    }

    pub fn validate(&self) -> Result<(), MediaError> {
        if self.width == 0 || self.height == 0 {
            return Err(MediaError::InvalidFrame("宽高不能为 0".into()));
        }
        let expected = self.width as usize * self.height as usize * 4;
        if self.rgba.len() != expected {
            return Err(MediaError::InvalidFrame(format!(
                "RGBA 长度 {} 与 {}x{} 不匹配",
                self.rgba.len(),
                self.width,
                self.height
            )));
        }
        Ok(())
    }
}

/// 采集源。每次 `capture` 返回当前屏幕的一帧。
pub trait Capturer: Send {
    fn capture(&mut self) -> Result<Frame, MediaError>;
}

/// 合成测试图案：渐变背景 + 移动竖条，帧间有差异，便于验证编码与丢帧恢复。
pub struct TestPattern {
    width: u32,
    height: u32,
    tick: u64,
}

impl TestPattern {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            tick: 0,
        }
    }
}

impl Capturer for TestPattern {
    fn capture(&mut self) -> Result<Frame, MediaError> {
        let w = self.width as usize;
        let h = self.height as usize;
        if w < 2 || h < 2 {
            return Err(MediaError::InvalidFrame("测试图案至少 2x2".into()));
        }
        let mut rgba = vec![0u8; w * h * 4];
        let bar = (self.tick as usize * 7) % w;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let r = (x * 255 / w) as u8;
                let g = (y * 255 / h) as u8;
                let b = if (x + y) % 2 == 0 { 200 } else { 60 };
                let (r, g, b) = if x >= bar && x < bar + 4 && y >= h / 4 && y < h * 3 / 4 {
                    (255, 255, 255)
                } else {
                    (r, g, b)
                };
                rgba[i] = r;
                rgba[i + 1] = g;
                rgba[i + 2] = b;
                rgba[i + 3] = 255;
            }
        }
        self.tick += 1;
        Ok(Frame {
            width: self.width,
            height: self.height,
            rgba,
        })
    }
}

/// X11 全屏采集：`GetImage` 读取根窗口。适用于 Xorg 会话。
///
/// 注意：在 XWayland 下对根窗口 `GetImage` 会返回 BadMatch（root 由 Wayland
/// 合成器接管），只能抓取 X11 窗口。GNOME/Wayland 原生桌面需用 xdg-desktop-portal
/// ScreenCast + PipeWire 采集（后续里程碑）。
#[cfg(target_os = "linux")]
pub struct X11Capturer {
    conn: x11rb::rust_connection::RustConnection,
    root: x11rb::protocol::xproto::Window,
    width: u32,
    height: u32,
}

#[cfg(target_os = "linux")]
impl X11Capturer {
    pub fn new() -> Result<Self, MediaError> {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::ConnectionExt as _;

        let (conn, screen_num) =
            x11rb::connect(None).map_err(|e| MediaError::Capture(format!("连接 X11 失败: {e}")))?;
        let screen = conn
            .setup()
            .roots
            .get(screen_num)
            .ok_or_else(|| MediaError::Capture("X11 screen 不存在".into()))?;
        let root = screen.root;
        let geom = conn
            .get_geometry(root)
            .map_err(|e| MediaError::Capture(format!("读取根窗口几何失败: {e}")))?
            .reply()
            .map_err(|e| MediaError::Capture(format!("读取根窗口几何失败: {e}")))?;
        Ok(Self {
            conn,
            root,
            width: geom.width as u32,
            height: geom.height as u32,
        })
    }
}

#[cfg(target_os = "linux")]
impl Capturer for X11Capturer {
    fn capture(&mut self) -> Result<Frame, MediaError> {
        use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};

        let reply = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                0,
                0,
                self.width as u16,
                self.height as u16,
                0x00ff_ffff,
            )
            .map_err(|e| MediaError::Capture(format!("GetImage 失败: {e}")))?
            .reply()
            .map_err(|e| MediaError::Capture(format!("GetImage 失败: {e}")))?;
        if reply.depth != 24 && reply.depth != 32 {
            return Err(MediaError::Capture(format!(
                "不支持的屏幕深度 {}",
                reply.depth
            )));
        }
        let pixels = self.width as usize * self.height as usize;
        if reply.data.len() != pixels * 4 {
            return Err(MediaError::Capture(format!(
                "GetImage 数据长度 {} 与 {}x{} 不符",
                reply.data.len(),
                self.width,
                self.height
            )));
        }
        // X11 24/32 位 ZPixmap 在常见 little-endian 服务器上是 BGRX。
        let rgba = bgrx_to_rgba(&reply.data);
        Ok(Frame {
            width: self.width,
            height: self.height,
            rgba,
        })
    }
}

/// 把 little-endian X11 24/32 位 ZPixmap（BGRX）转换为 RGBA8。
fn bgrx_to_rgba(data: &[u8]) -> Vec<u8> {
    let mut rgba = vec![0u8; data.len()];
    for (src, dst) in data.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = 255;
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgrx_converts_to_opaque_rgba() {
        assert_eq!(bgrx_to_rgba(&[1, 2, 3, 4]), vec![3, 2, 1, 255]);
    }

    #[test]
    fn test_pattern_frames_differ() {
        let mut cap = TestPattern::new(64, 48);
        let a = cap.capture().unwrap();
        let b = cap.capture().unwrap();
        assert_ne!(a.rgba, b.rgba);
        assert_eq!(a.rgba.len(), 64 * 48 * 4);
    }

    #[test]
    fn frame_validation() {
        let ok = Frame::black(4, 4);
        assert!(ok.validate().is_ok());
        let mut bad = Frame::black(4, 4);
        bad.rgba.pop();
        assert!(bad.validate().is_err());
    }
}
