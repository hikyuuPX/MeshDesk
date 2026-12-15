//! Wayland 桌面采集：通过 `org.freedesktop.portal.ScreenCast` 取得 PipeWire 节点，
//! 再用 `gst-launch-1.0` 的 `pipewiresrc` 把帧转成 RGBA 从标准输出读入。
//!
//! 首次 `capture()` 会弹出桌面环境的共享选择框（GNOME 会显示共享屏幕确认）。
//! 采集线程持有 Portal 会话直到流结束，避免节点被回收。

use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use ashpd::desktop::PersistMode;
use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};

use crate::MediaError;
use crate::capture::{Capturer, Frame};

/// 用 `gst-launch` 把 PipeWire 节点转成固定尺寸的 RGBA 帧序列。
struct GstCapturer {
    rx: Receiver<Result<Frame, String>>,
    _thread: JoinHandle<()>,
}

impl GstCapturer {
    fn new(width: u32, height: u32) -> Result<Self, MediaError> {
        if width == 0 || height == 0 {
            return Err(MediaError::Capture("采集尺寸无效".to_string()));
        }
        let (tx, rx) = sync_channel(2);
        let thread = std::thread::Builder::new()
            .name("wayland-capture".to_string())
            .spawn(move || run_thread(width, height, tx))
            .map_err(|err| MediaError::Capture(format!("启动采集线程失败: {err}")))?;
        Ok(Self {
            rx,
            _thread: thread,
        })
    }
}

impl Capturer for GstCapturer {
    fn capture(&mut self) -> Result<Frame, MediaError> {
        match self.rx.recv_timeout(Duration::from_secs(120)) {
            Ok(Ok(frame)) => Ok(frame),
            Ok(Err(err)) => Err(MediaError::Capture(err)),
            Err(RecvTimeoutError::Timeout) => Err(MediaError::Capture("采集超时".to_string())),
            Err(RecvTimeoutError::Disconnected) => {
                Err(MediaError::Capture("采集线程已结束".to_string()))
            }
        }
    }
}

/// 运行采集线程：自建 tokio 运行时完成 Portal 会话，然后持续读 gst 输出。
fn run_thread(width: u32, height: u32, tx: SyncSender<Result<Frame, String>>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            let _ = tx.send(Err(format!("创建异步运行时失败: {err}")));
            return;
        }
    };
    runtime.block_on(async move {
        if let Err(err) = capture_async(width, height, tx.clone()).await {
            let _ = tx.send(Err(err));
        }
    });
}

async fn capture_async(
    width: u32,
    height: u32,
    tx: SyncSender<Result<Frame, String>>,
) -> Result<(), String> {
    let proxy = Screencast::new()
        .await
        .map_err(|err| format!("连接 ScreenCast Portal 失败: {err}"))?;
    let session = proxy
        .create_session()
        .await
        .map_err(|err| format!("创建 ScreenCast 会话失败: {err}"))?;
    proxy
        .select_sources(
            &session,
            CursorMode::Embedded,
            SourceType::Monitor.into(),
            false,
            None,
            PersistMode::DoNot,
        )
        .await
        .map_err(|err| format!("选择共享屏幕失败: {err}"))?;
    let request = proxy
        .start(&session, None)
        .await
        .map_err(|err| format!("请求共享屏幕失败: {err}"))?;
    let streams = request
        .response()
        .map_err(|err| format!("共享屏幕被取消或失败: {err}"))?;
    let stream = streams
        .streams()
        .first()
        .ok_or_else(|| "Portal 没有返回可用画面".to_string())?;
    let node_id = stream.pipe_wire_node_id();

    let caps = format!("video/x-raw,format=RGBA,width={width},height={height}");
    let mut child = Command::new("gst-launch-1.0")
        .arg("-q")
        .args(["pipewiresrc"])
        .arg(format!("path={node_id}"))
        .args(["!", "videoconvert", "!", "videoscale", "!"])
        .arg(&caps)
        .args(["!", "fdsink"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|err| format!("启动 gst-launch-1.0 失败: {err}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取 gst-launch 输出".to_string())?;

    let frame_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| "采集尺寸过大".to_string())?;
    let mut buf = vec![0u8; frame_len];
    let mut reader = std::io::BufReader::new(&mut stdout);
    let mut stopped_by_reader = false;
    loop {
        match std::io::Read::read_exact(&mut reader, &mut buf) {
            Ok(()) => {}
            Err(_) => break,
        }
        let frame = Frame {
            width,
            height,
            rgba: buf.clone(),
        };
        if tx.send(Ok(frame)).is_err() {
            stopped_by_reader = true;
            break;
        }
    }
    if stopped_by_reader {
        let _ = child.kill();
    }
    let status = child
        .wait()
        .map_err(|err| format!("等待 gst-launch 失败: {err}"))?;
    if !stopped_by_reader && !status.success() {
        return Err(format!("gst-launch 异常退出: {status}"));
    }
    // `session` 在流持续期间保持存活，结束后随作用域关闭 Portal 会话。
    drop(session);
    Ok(())
}

/// 构造 Wayland 采集器；真正的 Portal 会话在第一次 `capture()` 时建立。
pub fn capturer(width: u32, height: u32) -> Result<Box<dyn Capturer>, MediaError> {
    Ok(Box::new(GstCapturer::new(width, height)?))
}
