# MeshDesk

一套键鼠、N 台机器：有屏无缝跨，无屏即开即用。

MeshDesk 把「软件 KVM（键鼠跨屏）」和「低延迟串流（远程出画面）」合成一个产品，
面向混合操作系统、且存在无屏 / 无输入设备的机器的工作区。

- 控制面（发现、配对、布局、策略）：Rust 守护进程 `meshd`，本机 API + 事件流
- 数据面（输入注入、屏幕采集、编解码、传输）：Rust 守护进程，后续走 QUIC
- 表现层（托盘、设置、设备列表、串流控制）：Flutter 客户端 `app/`

> 状态：**M0 骨架**。协议、目录、CI 已就位；输入/串流能力尚未实现。

## 目录

```
crates/core/    协议类型、配置、发现与布局（纯 Rust，无平台依赖）
crates/daemon/  meshd：本地 IPC 服务、设备状态、配对
app/            Flutter 客户端（仅 UI，不碰数据面）
docs/           设计与接口文档
```

## 文档

- [PRODUCT.md](PRODUCT.md) — 用户、场景、MVP 范围、非目标、指标
- [ARCHITECTURE.md](ARCHITECTURE.md) — 进程模型、crate 边界、安全模型、平台矩阵
- [api.md](api.md) — 守护进程本地 API 契约（v0）

## 开发环境

需要 Rust stable 与 Flutter 3.44+。

```bash
# Rust（一次性）
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"

# 守护进程
cargo run -p meshdesk-daemon -- serve
curl -H "Authorization: Bearer $(cat ~/.config/meshdesk/token)" http://127.0.0.1:47800/healthz

# 校验
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 客户端
cd app && flutter run -d linux
```

## 平台

| 平台 | M0 | 目标 |
| --- | --- | --- |
| Linux X11 | 守护进程可运行 | 输入注入 + 串流（M1/M3） |
| Windows 10/11 | 骨架 | 输入注入 + 虚拟显示（M2/M3） |
| Linux Wayland | 不支持 | 实验性（M6） |
| macOS | 不支持 | 延后（M6 之后） |
