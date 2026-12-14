# MeshDesk

一套键鼠、N 台机器：有屏无缝跨，无屏即开即用。

MeshDesk 把「软件 KVM（键鼠跨屏）」和「低延迟串流（远程出画面）」合成一个产品，
面向混合操作系统、且存在无屏 / 无输入设备的机器的工作区。

- 控制面（发现、配对、布局、策略）：Rust 守护进程 `meshd`，本机 API + 事件流
- 数据面（输入注入、屏幕采集、编解码、传输）：Rust 守护进程，后续走 QUIC
- 表现层（托盘、设置、设备列表、串流控制）：Flutter 客户端 `app/`

> 状态：**M1 本机可控**。协议、目录、CI 已就位；Linux X11 下已能注入键鼠、读写剪贴板。
> 跨机传输（M2）尚未实现。

## 目录

```
crates/core/    协议类型、配置、发现与布局（纯 Rust，无平台依赖）
crates/input/   输入注入与剪贴板后端（X11 XTEST / 占位实现）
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

# 本机自测：剪贴板与输入注入（需要正在运行的 meshd）
cargo run -q -p meshdesk-daemon -- clip get
cargo run -q -p meshdesk-daemon -- clip set "hello from meshd"
cargo run -q -p meshdesk-daemon -- inject '{"type":"input.pointer","dx":10,"dy":0}'


ARCHITECTURE.md 里有后端选择的说明：`DISPLAY` 存在时用 X11（XTEST），否则降级为只记录不注入。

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
| Linux X11 | 输入注入 ✓、剪贴板 ✓ | 串流（M3） |
| Windows 10/11 | 骨架 | 输入注入 + 虚拟显示（M2/M3） |
| Linux Wayland | 经 XWayland 部分可用 | 实验性（M6） |
| macOS | 不支持 | 延后（M6 之后） |
