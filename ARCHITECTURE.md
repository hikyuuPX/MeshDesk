# MeshDesk 架构

## 进程模型

每台机器装同一个守护进程，角色由配置决定：

```
┌──────────────┐   本地 IPC (HTTP/WS, token)   ┌──────────────┐
│ Flutter UI   │ ◀───────────────────────────▶ │ meshd        │
│ (meshdesk)   │                               │ (Rust)       │
└──────────────┘                               └──────┬───────┘
                                                      │ QUIC / mDNS
                                                      ▼
                                               ┌──────────────┐
                                               │ meshd (对端) │
                                               └──────────────┘
```

- **meshd**：唯一持有权限的进程——设备发现、配对、输入注入、屏幕采集、编解码、传输。
- **Flutter UI**：只做表现与编排，崩溃不影响会话；可被替换成 CLI 或 Web。
- **mesh CLI**：脚本化入口（`mesh status` / `mesh pair` / `mesh serve`）。

拆分的理由：崩溃隔离、无屏节点可纯 headless、UI 可随时重启、安全边界收在一个进程。

## Crate 边界

| crate | 职责 | 依赖原则 |
| --- | --- | --- |
| `meshdesk-core` | 协议类型、配置模型、布局计算、发现抽象 | 纯 Rust，无 tokio、无平台 API |
| `meshdesk-daemon` | 本地 IPC、状态机、平台后端装配、传输 | 允许 tokio/axum/platform |

平台相关实现后置到 `platform/linux`、`platform/windows` 子模块，M0 只留 trait 与空实现。

## 控制面 / 数据面

- **控制面**：JSON over 本地 HTTP/WS。发现、配对、布局、能力协商、状态查询。
- **数据面**：QUIC（`quinn`）点对点直连。输入走不可靠 datagram；视频走单向流；
  剪贴板走带确认的小消息。M0 只有控制面骨架。

原则：**UI 进程永不进入数据路径**。串流画面若嵌入 Flutter，只接受外部纹理句柄，
不做像素拷回。

## 本地 IPC

- M0：`127.0.0.1:47800` HTTP + WS，Bearer token（`~/.config/meshdesk/token`，0600）。
- 目标：Linux/macOS 用 Unix domain socket，Windows 用命名管道，避免端口暴露。
  由 `Transport` trait 抽象，M1 切换而不改 API 语义。

## 安全模型

- 配对：6 位码，短时效 + 尝试限速；配对成功后用自签证书固定（cert pinning）。
- 会话：QUIC + TLS 1.3，证书指纹来自配对阶段，不依赖 CA。
- 本地 API：token 校验 + 仅回环地址；token 权限 0600。
- 默认拒绝：未配对设备只能看到发现广播，不能发起会话。

## 平台矩阵

| 能力 | Linux X11 | Windows | Linux Wayland | macOS |
| --- | --- | --- | --- | --- |
| 输入注入 | uinput/XTest | SendInput | 受限 | CGEvent |
| 屏幕采集 | X11 SHM / PipeWire | DXGI Desktop Duplication | PipeWire | ScreenCaptureKit |
| 虚拟显示 | Xvfb / DRM lease | IddCx 驱动 | 不适用 | — |
| 托盘 | libayatana-appindicator | 原生 | 同 X11 | — |

M0 只落地「守护进程能在 Ubuntu 26.04 上编译运行 + 返回健康状态」。

## 路线图映射

| 里程碑 | 内容 | 本仓库落点 |
| --- | --- | --- |
| M0 | 文档、协议、骨架、CI | 当前 |
| M1 | Linux↔Linux X11 输入 + 剪贴板 | `daemon/platform/linux` |
| M2 | Windows 输入注入 | `daemon/platform/windows` |
| M3 | 1080p60 串流 | `daemon/media` + QUIC |
| M4 | 4K120、虚拟显示驱动 | `driver/iddcx` |
| M5 | 签名安装包、自动更新 | `packaging/` |
| M6 | Wayland、macOS、安全审计 | — |

## 风险

1. **安全**：本质是远控，注入通道是最高危面；默认拒绝 + 最小权限 + 审计。
2. **Wayland**：无法绕过的协议限制，早说清楚，别承诺。
3. **驱动签名**：Windows 虚拟显示需 EV 证书与 WHQL 流程。
4. **GPL 污染**：只抄协议与思路，不拷代码；CI 用 `cargo-deny` 拦截。
