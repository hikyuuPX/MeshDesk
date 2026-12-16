//! 音频串流：被查看端采集系统声音（PipeWire / PulseAudio 的默认输出监听），
//! 通过 QUIC 单向流以原始 PCM（48kHz 立体声 s16le）发送；查看端用本机音频服务播放。
//!
//! 音频流与视频流复用同一条 QUIC 连接：流首 4 字节为魔数 `MDAD`，随后是若干
//! `[u32 长度][PCM 分片]`。视频流没有该魔数，接收端据此分流（旧版视频流仍兼容）。

use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

pub const AUDIO_MAGIC: u32 = 0x4D44_4144; // "MDAD"
const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
const CHUNK_BYTES: usize = 4096;

/// 判断 PATH 中是否存在某个可执行文件（不启动子进程）。
fn program_exists(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| dir.join(name).is_file())
    })
}

/// 选择音频采集命令：PipeWire 的 `pw-record` 优先，其次 PulseAudio 的 `parec`。
/// 两者都从默认输出设备的 monitor 采集，输出 48kHz 立体声 s16。
fn capture_command() -> Option<(&'static str, Vec<&'static str>)> {
    if program_exists("pw-record") {
        return Some((
            "pw-record",
            vec![
                "--rate",
                "48000",
                "--channels",
                "2",
                "--format",
                "s16",
                "--latency",
                "20ms",
                "--raw",
                "--target",
                "@DEFAULT_MONITOR@",
                "-",
            ],
        ));
    }
    if program_exists("parec") {
        return Some((
            "parec",
            vec![
                "--device=@DEFAULT_MONITOR@",
                "--format=s16le",
                "--rate=48000",
                "--channels=2",
                "--latency-msec=20",
            ],
        ));
    }
    None
}

/// 选择音频播放命令：PipeWire 的 `pw-play` 优先，其次 PulseAudio 的 `pacat`、ALSA 的 `aplay`。
fn player_commands() -> Vec<(&'static str, Vec<&'static str>)> {
    let mut commands = Vec::new();
    if program_exists("pw-play") {
        commands.push((
            "pw-play",
            vec![
                "--rate",
                "48000",
                "--channels",
                "2",
                "--format",
                "s16",
                "--latency",
                "20ms",
                "--raw",
                "-",
            ],
        ));
    }
    if program_exists("pacat") {
        commands.push((
            "pacat",
            vec![
                "--playback",
                "--rate=48000",
                "--channels=2",
                "--format=s16le",
                "--latency-msec=20",
            ],
        ));
    }
    if program_exists("aplay") {
        commands.push((
            "aplay",
            vec!["-q", "-f", "S16_LE", "-r", "48000", "-c", "2", "-t", "raw", "-"],
        ));
    }
    commands
}

/// 在串流开始时调用：启动后台音频发送任务。
/// 设置 `MESHDESK_AUDIO_TESTTONE=1` 时改用内置测试音（无需音频设备，便于验证链路）；
/// 设置 `MESHDESK_NO_AUDIO=1` 可关闭音频串流。
pub fn spawn_sender(conn: quinn::Connection, stop: Arc<AtomicBool>) {
    if std::env::var("MESHDESK_NO_AUDIO").is_ok_and(|v| v == "1") {
        return;
    }
    let test_tone = std::env::var("MESHDESK_AUDIO_TESTTONE").is_ok_and(|v| v == "1");
    tokio::spawn(async move {
        let result = if test_tone {
            run_tone_sender(&conn, &stop).await
        } else {
            run_capture_sender(&conn, &stop).await
        };
        if let Err(err) = result {
            tracing::debug!(error = %err, "音频发送结束");
        }
    });
}

async fn open_audio_stream(conn: &quinn::Connection) -> Result<quinn::SendStream, String> {
    let mut send = conn
        .open_uni()
        .await
        .map_err(|err| format!("无法打开音频单向流：{err}"))?;
    send.write_all(&AUDIO_MAGIC.to_be_bytes())
        .await
        .map_err(|err| format!("写入音频流头失败：{err}"))?;
    Ok(send)
}

async fn send_chunk(send: &mut quinn::SendStream, pcm: &[u8]) -> Result<(), String> {
    send.write_all(&(pcm.len() as u32).to_be_bytes())
        .await
        .map_err(|err| format!("写入音频长度失败：{err}"))?;
    send.write_all(pcm)
        .await
        .map_err(|err| format!("写入音频数据失败：{err}"))?;
    Ok(())
}

/// 采集真实系统声音并发送；采集进程退出或收到 stop 时结束。
async fn run_capture_sender(
    conn: &quinn::Connection,
    stop: &AtomicBool,
) -> Result<(), String> {
    let Some((program, args)) = capture_command() else {
        tracing::warn!("未找到 pw-record / parec，跳过音频串流");
        return Ok(());
    };
    let mut send = open_audio_stream(conn).await?;
    let mut child = Command::new(program)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| format!("启动音频采集失败：{err}"))?;
    let Some(mut reader) = child.stdout.take() else {
        return Ok(());
    };
    let mut buf = vec![0u8; CHUNK_BYTES];
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let read = tokio::select! {
            result = reader.read(&mut buf) => result,
            _ = tokio::time::sleep(Duration::from_millis(200)) => continue,
        };
        let n = read.map_err(|err| format!("读取音频失败：{err}"))?;
        if n == 0 {
            tracing::debug!("音频采集进程已退出");
            break;
        }
        send_chunk(&mut send, &buf[..n]).await?;
    }
    send.finish().ok();
    let _ = child.kill().await;
    let _ = child.wait().await;
    Ok(())
}

/// 内置 440Hz 测试音发送器（每 20ms 一帧）。
async fn run_tone_sender(conn: &quinn::Connection, stop: &AtomicBool) -> Result<(), String> {
    let mut send = open_audio_stream(conn).await?;
    let mut ticker = tokio::time::interval(Duration::from_millis(20));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut phase = 0.0f64;
    loop {
        ticker.tick().await;
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let pcm = tone_chunk(&mut phase);
        send_chunk(&mut send, &pcm).await?;
    }
    send.finish().ok();
    Ok(())
}

/// 生成 20ms（960 帧）双声道 440Hz 正弦波 PCM。
fn tone_chunk(phase: &mut f64) -> Vec<u8> {
    let samples = (SAMPLE_RATE / 50) as usize;
    let mut out = Vec::with_capacity(samples * CHANNELS as usize * 2);
    let step = std::f64::consts::TAU * 440.0 / f64::from(SAMPLE_RATE);
    for _ in 0..samples {
        let value = (phase.sin() * 4000.0) as i16;
        out.extend_from_slice(&value.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
        *phase += step;
        if *phase > std::f64::consts::TAU {
            *phase -= std::f64::consts::TAU;
        }
    }
    out
}

/// 查看端：接受对端打开的音频单向流，逐片写入本机播放进程。
pub async fn recv_stream(mut recv: quinn::RecvStream) {
    let Some(mut player) = spawn_player() else {
        tracing::info!("未找到可用的音频播放工具（pw-play / pacat / aplay），跳过远端音频");
        return;
    };
    loop {
        let mut len_buf = [0u8; 4];
        if recv.read_exact(&mut len_buf).await.is_err() {
            break;
        }
        let len = u32::from_be_bytes(len_buf) as usize;
        if len == 0 || len > 1024 * 1024 {
            break;
        }
        let mut data = vec![0u8; len];
        if recv.read_exact(&mut data).await.is_err() {
            break;
        }
        let Some(stdin) = player.stdin.as_mut() else {
            break;
        };
        if stdin.write_all(&data).await.is_err() {
            tracing::debug!("音频播放进程已退出");
            break;
        }
    }
    let _ = player.kill().await;
    let _ = player.wait().await;
}

fn spawn_player() -> Option<tokio::process::Child> {
    for (program, args) in player_commands() {
        let child = Command::new(program)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn();
        if let Ok(child) = child {
            return Some(child);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;
    use meshdesk_core::config::Config;
    use meshdesk_core::protocol::{DeviceIdentity, Platform, Role};
    use std::time::Instant;

    fn state(name: &str) -> AppState {
        let mut config = Config::default();
        config.id = format!("id-{name}");
        config.device_name = name.to_string();
        config.role = Role::Hub;
        let identity = DeviceIdentity {
            id: config.id.clone(),
            name: name.to_string(),
            platform: Platform::Linux,
            role: Role::Hub,
        };
        AppState::new(config, identity, "token".into())
    }

    #[test]
    fn tone_chunk_is_stereo_20ms() {
        let mut phase = 0.0;
        let pcm = tone_chunk(&mut phase);
        assert_eq!(pcm.len(), 960 * 2 * 2);
        assert!(pcm.chunks_exact(4).any(|frame| frame != [0, 0, 0, 0]));
        for frame in pcm.chunks_exact(4) {
            assert_eq!(&frame[0..2], &frame[2..4]);
        }
    }

    #[tokio::test]
    async fn test_tone_reaches_peer_with_audio_magic() {
        let sender_state = state("sender");
        let receiver_state = state("receiver");
        let server_endpoint =
            crate::tls::server_endpoint(sender_state.tls(), "127.0.0.1:0".parse().unwrap())
                .unwrap();
        let addr = server_endpoint.local_addr().unwrap();
        let client_endpoint = crate::tls::client_endpoint(receiver_state.tls()).unwrap();
        let accept =
            tokio::spawn(async move { server_endpoint.accept().await.unwrap().await.unwrap() });
        let client_conn = client_endpoint
            .connect(addr, "meshdesk")
            .unwrap()
            .await
            .unwrap();
        let server_conn = accept.await.unwrap();

        let stop = Arc::new(AtomicBool::new(false));
        let sender_stop = stop.clone();
        let sender = tokio::spawn(async move {
            let _ = run_tone_sender(&server_conn, &sender_stop).await;
        });

        let mut recv = tokio::time::timeout(Duration::from_secs(5), client_conn.accept_uni())
            .await
            .expect("超时未收到音频流")
            .unwrap();
        let mut head = [0u8; 4];
        recv.read_exact(&mut head).await.unwrap();
        assert_eq!(u32::from_be_bytes(head), AUDIO_MAGIC);
        let mut len_buf = [0u8; 4];
        recv.read_exact(&mut len_buf).await.unwrap();
        let len = u32::from_be_bytes(len_buf) as usize;
        assert_eq!(len, 960 * 2 * 2);
        let mut data = vec![0u8; len];
        recv.read_exact(&mut data).await.unwrap();
        assert!(data.chunks_exact(4).any(|frame| frame != [0, 0, 0, 0]));

        let _ = Instant::now();
        stop.store(true, Ordering::Relaxed);
        sender.abort();
    }
}
