//! `meshd`：MeshDesk 守护进程入口。

mod audio;
mod client;
mod clipboard_sync;
mod discovery;
mod hub;
mod ipc;
mod link;
mod link_server;
mod pairing;
mod peers;
mod screens;
mod session;
mod state;
mod tls;
mod util;
mod video;

use std::path::Path;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use meshdesk_core::config::Config;
use meshdesk_core::protocol::{DeviceIdentity, Platform};
use meshdesk_input::{Clipboard, InputSink};
use tracing_subscriber::EnvFilter;

use crate::state::AppState;

#[derive(Debug, Parser)]
#[command(name = "meshd", version, about = "MeshDesk 守护进程")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 启动守护进程（默认）
    Serve,
    /// 打印本地 API token
    Token,
    /// 打印生效配置
    Config,
    /// 注入一条输入事件（JSON，形状见 api.md 的 input.* 类型）
    Inject {
        /// 例如 {"type":"input.pointer","dx":10,"dy":0}
        event: String,
    },
    /// 读取或写入本机剪贴板
    Clip {
        #[command(subcommand)]
        action: Option<ClipCommand>,
    },
    /// 列出发现到与已配对的对端
    Devices,
    /// 在本机生成配对码（node 侧，120 秒有效）
    PairCode,
    /// 用对端显示的配对码完成配对（hub 侧）
    Pair {
        /// 对端 id（见 `meshd devices`）
        peer: String,
        /// 对端显示的 6 位码
        code: String,
    },
    /// 与已配对设备建立数据链路（hub 侧）
    Connect {
        /// 对端 id
        peer: String,
    },
    /// 断开当前数据链路
    Disconnect,
    /// 把一条输入事件转发到当前链路（hub 侧，自测用）
    Forward {
        /// 例如 {"type":"input.pointer","dx":10,"dy":0}
        event: String,
    },
    /// 开/关物理指针抓取与跨屏路由（Linux）
    Capture {
        #[command(subcommand)]
        action: CaptureCommand,
    },
    /// 显式切换输入焦点：local 或对端 id（Wayland 下代替边缘越界）
    Switch {
        /// `local` 或对端设备 id
        target: String,
    },
}

#[derive(Debug, Subcommand)]
enum CaptureCommand {
    /// 接管本机指针（抓取期间只有 MeshDesk 能看到鼠标）
    Start,
    /// 交还本机指针
    Stop,
    /// 打印抓取状态：设备、虚拟坐标、当前所在屏
    Status,
}

#[derive(Debug, Subcommand)]
enum ClipCommand {
    /// 打印当前剪贴板文本
    Get,
    /// 用给定文本覆盖剪贴板
    Set { text: String },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    match Cli::parse().command.unwrap_or(Command::Serve) {
        Command::Serve => serve().await,
        Command::Token => {
            let dir = prepare_dir()?;
            println!("{}", util::ensure_token(&dir)?);
            Ok(())
        }
        Command::Config => {
            let dir = prepare_dir()?;
            let mut config = load_config(&dir.join("config.toml"))?;
            if config.id.is_empty() {
                config.id = "<未初始化，运行 meshd serve 生成>".to_string();
            }
            print!("{}", config.to_toml()?);
            Ok(())
        }
        Command::Inject { event } => {
            let client = client::Client::connect()?;
            let (status, body) = client.post_json("/api/v1/inject", &event)?;
            expect_success(status, &body)
        }
        Command::Clip { action } => clip(action.unwrap_or(ClipCommand::Get)),
        Command::Devices => devices(),
        Command::PairCode => pair_code(),
        Command::Pair { peer, code } => pair(peer, code),
        Command::Connect { peer } => connect(peer),
        Command::Disconnect => disconnect(),
        Command::Forward { event } => forward(event),
        Command::Capture { action } => capture(action),
        Command::Switch { target } => switch(&target),
    }
}

fn switch(target: &str) -> Result<()> {
    let client = client::Client::connect()?;
    let payload = serde_json::json!({ "target": target }).to_string();
    let (status, body) = client.post_json("/api/v1/switch", &payload)?;
    expect_success(status, &body)?;
    print_capture(&body)
}

fn capture(action: CaptureCommand) -> Result<()> {
    let client = client::Client::connect()?;
    match action {
        CaptureCommand::Start | CaptureCommand::Stop => {
            let enabled = matches!(action, CaptureCommand::Start);
            let payload = serde_json::json!({ "enabled": enabled }).to_string();
            let (status, body) = client.post_json("/api/v1/capture", &payload)?;
            expect_success(status, &body)?;
            print_capture(&body)
        }
        CaptureCommand::Status => {
            let (status, body) = client.get("/api/v1/status")?;
            expect_success(status, &body)?;
            let value: serde_json::Value =
                serde_json::from_str(&body).context("响应不是合法 JSON")?;
            let capture = value.get("capture").cloned().unwrap_or_default();
            print_capture(&capture.to_string())
        }
    }
}

fn print_capture(body: &str) -> Result<()> {
    let value: serde_json::Value = serde_json::from_str(body).context("响应不是合法 JSON")?;
    let running = value["running"].as_bool().unwrap_or(false);
    println!("抓取：{}", if running { "运行中" } else { "已停止" });
    if let Some(devices) = value["devices"].as_array() {
        for device in devices {
            println!(
                "  {} ({}) {}",
                device["name"].as_str().unwrap_or("-"),
                device["kind"].as_str().unwrap_or("-"),
                device["path"].as_str().unwrap_or("-")
            );
        }
    }
    if let Some(position) = value["position"].as_array() {
        if position.len() == 2 {
            println!(
                "虚拟坐标：({}, {})",
                position[0].as_f64().unwrap_or_default(),
                position[1].as_f64().unwrap_or_default()
            );
        }
    }
    match value["active_peer"].as_str() {
        Some(peer) => println!("当前在屏：对端 {peer}"),
        None => println!("当前在屏：本机"),
    }
    if let Some(error) = value["error"].as_str() {
        println!("注意：{error}");
    }
    Ok(())
}

fn clip(action: ClipCommand) -> Result<()> {
    let client = client::Client::connect()?;
    match action {
        ClipCommand::Get => {
            let (status, body) = client.get("/api/v1/clipboard")?;
            if !(200..300).contains(&status) {
                bail!("读取剪贴板失败（HTTP {status}）：{body}");
            }
            let value: serde_json::Value =
                serde_json::from_str(&body).context("响应不是合法 JSON")?;
            match value.get("text").and_then(|text| text.as_str()) {
                Some(text) => println!("{text}"),
                None => eprintln!("剪贴板为空"),
            }
            Ok(())
        }
        ClipCommand::Set { text } => {
            let payload = serde_json::json!({ "text": text }).to_string();
            let (status, body) = client.put_json("/api/v1/clipboard", &payload)?;
            expect_success(status, &body)
        }
    }
}

fn devices() -> Result<()> {
    let client = client::Client::connect()?;
    let (status, body) = client.get("/api/v1/devices")?;
    expect_success(status, &body)?;
    let peers: Vec<serde_json::Value> = serde_json::from_str(&body).context("响应不是合法 JSON")?;
    if peers.is_empty() {
        println!("还没有发现任何设备。确认另一台机器也在运行 meshd，且在同一网段。");
        return Ok(());
    }
    println!(
        "{:<20} {:<16} {:<8} {:<10} {:<24} {}",
        "ID", "名称", "平台", "配对", "地址", "在线"
    );
    for peer in peers {
        let paired = peer["paired"].as_bool().unwrap_or(false);
        let online = peer["online"].as_bool().unwrap_or(false);
        println!(
            "{:<20} {:<16} {:<8} {:<10} {:<24} {}",
            peer["id"].as_str().unwrap_or("-"),
            peer["name"].as_str().unwrap_or("-"),
            peer["platform"].as_str().unwrap_or("-"),
            if paired { "已配对" } else { "未配对" },
            peer["address"].as_str().unwrap_or("未知"),
            if online { "是" } else { "否" },
        );
    }
    Ok(())
}

fn pair_code() -> Result<()> {
    let client = client::Client::connect()?;
    let (status, body) = client.post_json("/api/v1/pairing", "{}")?;
    expect_success(status, &body)?;
    let value: serde_json::Value = serde_json::from_str(&body).context("响应不是合法 JSON")?;
    let code = value["code"].as_str().unwrap_or_default();
    let remaining = value["remaining_s"].as_u64().unwrap_or(0);
    println!("配对码：{code}（{remaining} 秒内有效）");
    println!("在另一台机器上执行：meshd pair <本机 id> {code}");
    Ok(())
}

fn pair(peer: String, code: String) -> Result<()> {
    let client = client::Client::connect()?;
    let payload = serde_json::json!({ "peer_id": peer, "code": code }).to_string();
    let (status, body) = client.post_json("/api/v1/pair", &payload)?;
    expect_success(status, &body)?;
    let value: serde_json::Value = serde_json::from_str(&body).context("响应不是合法 JSON")?;
    println!("配对成功：{}", value["name"].as_str().unwrap_or(&peer));
    Ok(())
}

fn connect(peer: String) -> Result<()> {
    let client = client::Client::connect()?;
    let payload = serde_json::json!({ "peer_id": peer }).to_string();
    let (status, body) = client.post_json("/api/v1/sessions", &payload)?;
    expect_success(status, &body)?;
    println!("链路已建立：{peer}");
    Ok(())
}

fn disconnect() -> Result<()> {
    let client = client::Client::connect()?;
    let (status, body) = client.delete("/api/v1/sessions")?;
    expect_success(status, &body)?;
    println!("链路已断开");
    Ok(())
}

fn forward(event: String) -> Result<()> {
    let client = client::Client::connect()?;
    let (status, body) = client.post_json("/api/v1/forward", &event)?;
    expect_success(status, &body)
}

fn expect_success(status: u16, body: &str) -> Result<()> {
    if (200..300).contains(&status) {
        Ok(())
    } else {
        bail!("请求失败（HTTP {status}）：{body}")
    }
}

async fn serve() -> Result<()> {
    let dir = prepare_dir()?;
    let config_path = dir.join("config.toml");

    let mut config = load_config(&config_path)?;
    if config.id.is_empty() {
        config.id = util::random_hex(16);
        save_config(&config_path, &config)?;
        tracing::info!(path = %config_path.display(), "已生成设备标识");
    }

    let token = util::ensure_token(&dir)?;
    let listen = config.listen.clone();
    let identity = DeviceIdentity {
        id: config.id.clone(),
        name: config.device_name.clone(),
        platform: Platform::current(),
        role: config.role,
    };

    let state = match build_backends() {
        Some((input, clipboard)) => {
            AppState::with_backends(config, identity, token, input, clipboard)
        }
        None => {
            tracing::warn!("没有可用的图形后端：输入只记录不注入，剪贴板使用进程内实现");
            AppState::new_persistent(config, identity, token)
        }
    };
    clipboard_sync::spawn(state.clone());
    discovery::spawn(state.clone());
    {
        let link_state = state.clone();
        tokio::spawn(async move {
            if let Err(err) = link_server::serve(link_state).await {
                tracing::error!(error = %err, "对端链路监听已停止");
            }
        });
    }
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .with_context(|| format!("无法监听 {listen}"))?;

    tracing::info!(
        %listen,
        device = %state.identity().name,
        backend = state.input_backend(),
        version = meshdesk_core::VERSION,
        "meshd 已启动"
    );

    axum::serve(listener, ipc::router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("HTTP 服务异常退出")?;
    Ok(())
}

/// 选择输入与剪贴板后端；图形会话不可用时返回 `None`，由调用方降级。
///
/// 优先级：Wayland 会话下先试 uinput（内核级虚拟鼠标，原生 Wayland 窗口也收得到），
/// 失败再退回 X11/XTEST；X11 会话下直接用 XTEST（能绝对定位，边缘越界更准）。
fn build_backends() -> Option<(Box<dyn InputSink>, Box<dyn Clipboard>)> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let clipboard: Box<dyn Clipboard> =
            match meshdesk_input::clipboard::ArboardClipboard::connect() {
                Ok(clipboard) => Box::new(clipboard),
                Err(err) => {
                    tracing::warn!(%err, "剪贴板后端不可用，降级为占位实现");
                    Box::new(meshdesk_input::MemoryClipboard::default())
                }
            };

        #[cfg(target_os = "linux")]
        if is_wayland() {
            match meshdesk_input::UinputSink::connect() {
                Ok(sink) => {
                    tracing::info!("输入后端：uinput 虚拟鼠标（Wayland 会话）");
                    return Some((Box::new(sink), clipboard));
                }
                Err(err) => tracing::warn!(%err, "uinput 不可用，尝试 X11 后端"),
            }
        }

        if std::env::var_os("DISPLAY").is_some() {
            match meshdesk_input::x11::X11Sink::connect() {
                Ok(sink) => {
                    warn_if_wayland();
                    return Some((Box::new(sink), clipboard));
                }
                Err(err) => tracing::warn!(%err, "X11 输入后端不可用，降级为占位实现"),
            }
        }

        // 纯 Wayland（没有 DISPLAY）：XTEST 用不了，但 uinput 仍然可以注入。
        #[cfg(target_os = "linux")]
        match meshdesk_input::UinputSink::connect() {
            Ok(sink) => {
                tracing::info!("输入后端：uinput 虚拟鼠标（无 X11）");
                return Some((Box::new(sink), clipboard));
            }
            Err(err) => tracing::warn!(%err, "uinput 也不可用"),
        }
    }
    None
}

fn is_wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland")
}

/// Wayland 会话下 XTEST 只作用于 XWayland 客户端，提前把限制说清楚。
fn warn_if_wayland() {
    if is_wayland() {
        tracing::warn!(
            "当前是 Wayland 会话：X11 后端只影响 XWayland 应用，原生 Wayland 窗口收不到注入事件"
        );
    }
}

fn prepare_dir() -> Result<std::path::PathBuf> {
    let dir = util::state_dir()?;
    std::fs::create_dir_all(&dir).with_context(|| format!("无法创建配置目录 {}", dir.display()))?;
    Ok(dir)
}

fn load_config(path: &Path) -> Result<Config> {
    if !path.exists() {
        return Ok(Config::default());
    }
    let raw =
        std::fs::read_to_string(path).with_context(|| format!("无法读取 {}", path.display()))?;
    Config::from_toml(&raw).map_err(Into::into)
}

fn save_config(path: &Path, config: &Config) -> Result<()> {
    let raw = config.to_toml()?;
    util::write_private(path, raw.as_bytes())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("收到退出信号，正在关闭");
}
