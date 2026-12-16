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
| `meshdesk-input` | 输入注入与剪贴板后端（`InputSink` / `Clipboard` trait） | 只依赖 core；平台 API 收敛在此 |
| `meshdesk-media` | 屏幕采集（X11 / Wayland Portal）、H.264 编解码、视频分片与重组 | 只依赖 core/openh264；Wayland 采集用 ashpd + tokio |
| `meshdesk-daemon` | 本地 IPC、发现、配对、链路、会话状态、后端装配 | 允许 tokio/axum/platform |

平台相关实现放在 `meshdesk-input` 里（`x11.rs`、将来的 `windows.rs`、`wayland.rs`），
daemon 只做运行时探测与降级：`DISPLAY` 存在就装配 X11 后端，否则退回 `NullInputSink` / `MemoryClipboard`，
并通过 `/api/v1/status` 的 `input_backend` 暴露实际选择，方便排查。

## 控制面 / 数据面

- **控制面**：JSON over 本地 HTTP/WS。发现、配对、布局、能力协商、状态查询。
- **数据面**：QUIC（`quinn`）点对点直连。输入走不可靠 datagram；视频与音频各走独立单向流；
  剪贴板走带确认的小消息。

M3 起链路改为 **QUIC（quinn + rustls，ALPN `meshdesk/1`）**：TLS 1.3 自签证书，
应用层用配对时记录的 SHA-256 指纹校验（首次连接 TOFU 补记）。控制帧（配对、鉴权、输入、
剪贴板、stream.*）仍是长度前缀 JSON，走一条双向流；实现在 `crates/daemon/src/tls.rs`、
`link_server.rs` 与 `session.rs`，`link.rs` 的帧编解码保持不变。

## 发现与配对（M2）

三段式，全部在局域网内、不依赖服务器：

1. **发现**：每 3 秒向 `255.255.255.255:47801` 广播 `Beacon`（设备身份 + 链路端口）。
   收到的人写进对端表，超过 10 秒无消息即视为离线。广播只在同一网段有效。
2. **配对**：node 侧生成 6 位码（120 秒、一次性），hub 用码发起 `pair.request`；
   node 校验后生成本地随机密钥，通过 `pair.accept` 下发。双方把 `{id, address, secret}`
   写入 `~/.config/meshdesk/peers.json`（0600）。配对码是唯一的带外信任来源。
3. **链路**：hub 连 node 的 `link_listen`，先 `auth` 提交密钥（常数时间比较），
   `auth.ok` 之后同一连接上跑 `input` / `clipboard` / `ping`。任一方向断开即销毁会话。

安全边界：未配对设备只能看到广播，无法建立链路；密钥只在本机文件里，不上网。
链路走 QUIC/TLS 1.3，证书指纹在配对时记录，之后指纹不匹配直接拒绝。

原则：**UI 进程永不进入数据路径**。串流画面若嵌入 Flutter，只接受外部纹理句柄，
不做像素拷回。

## 抓取与跨屏路由（M2.5）

hub 侧的输入循环：`evdev` 独占指针 → 相对位移累加到虚拟坐标 → 按 `config.layout`
判断落点在哪块屏 → 本机屏和对端屏都按绝对坐标注入（对端坐标 = 虚拟坐标 − 对端桌面原点）。

- 抓取在 `meshdesk-input::Capture`：每设备一个线程、非阻塞轮询（2ms），
  退出前 `ungrab`；`Drop` 也会置停止标志，避免守护进程异常退出时鼠标卡死。
- 路由在 `meshdesk-daemon::hub::Router`：纯逻辑、无 IO、可单测。
  屏幕矩形是半开区间，越界时落到最近的一块屏再夹取——一次猛甩越过整块屏不会卡在边上。
- 本机与对端都只发绝对坐标：本机用「桌面像素 − 本机桌面原点」，对端用
  「桌面像素 − 对端桌面原点」，越过边界时两端光标自然落在各自对应的边缘，
  不需要额外的 warp 事件。
- 对端连接失败按 2 秒退避，避免鼠标事件流把日志和重连打爆。
- 注入分两个后端：X11 会话用 XTEST（可绝对定位，支持边缘越界）；Wayland 会话用
  `uinput` 合成**绝对坐标**鼠标（`meshdesk_input::uinput::UinputSink`，设备名
  `MeshDesk Virtual Mouse`），原生 Wayland 窗口也收得到。选哪个由 `XDG_SESSION_TYPE`
  决定，`/api/v1/status` 的 `input_backend` 暴露实际选择。
- `uinput` 设备用 ABS_X/ABS_Y（0..65535）按本机桌面包围盒尺寸归一化，滚轮仍用
  REL_WHEEL/REL_HWHEEL；协议 `dy > 0` 表示向上滚、`dx > 0` 表示向右滚，与 evdev 一致，
  采集与注入两端都不翻转符号。早期版本用相对坐标，在 GNOME Wayland 下会经过指针加速，
  注入的位移与实际光标位移不一致，路由器虚拟坐标随之漂移，表现为「可活动范围变小、
  到不了对端」——这是已经踩过的坑，改绝对坐标后问题消失。
- 绝对后端在抓取启动时直接把光标注到本机第一块屏的中心（`homing_point`）；只有
  XTest 不可用、退回相对增量语义的老后端才用「巨大负向增量钳制到左上角」的旧做法。
  老对端若只支持相对坐标，收到绝对事件也不应报错。
- `POST /api/v1/switch`（`meshd switch <target>`）仍保留，用于显式切换（光标正好停在
  边界上时），切换时把虚拟坐标投影到目标屏边界，避免下一次移动立刻弹回。
- 键盘抓取：与指针同一条抓取管线，`evdev` 键盘设备一起 `grab`；键码以
  `evdev:<code>` 原始形式转发并注入同一个键码，修饰键就是普通按键事件（Shift/Control
  自己按下/抬起），两端 XKB 布局差异留给接收端合成器。按键自动重复（`value == 2`）
  不转发，由接收端在按住期间合成。键盘归属跟随指针所在屏：`Router::route` 的非指针
  分支在 active 为对端时走 `Routed::Remote`，否则注回本机。接收端 `uinput` 有独立的
  `MeshDesk Virtual Keyboard` 设备；X11 用 XTEST，接收端 keycode = evdev code + 8。
  抓取键盘只在输入后端支持键盘注入（`x11-xtest` / `uinput`）时开启。

## 本地 IPC

- M0：`127.0.0.1:47800` HTTP + WS，Bearer token（`~/.config/meshdesk/token`，0600）。
- 目标：Linux/macOS 用 Unix domain socket，Windows 用命名管道，避免端口暴露。
  由 `Transport` trait 抽象，M1 切换而不改 API 语义。

## 安全模型

- 配对：6 位码，短时效 + 尝试限速；配对成功后用自签证书固定（cert pinning）。
  M2 的密钥由 node 生成、32 字节随机，比较走常数时间实现。
- 会话：QUIC + TLS 1.3，证书指纹来自配对阶段，不依赖 CA。
- 本地 API：token 校验 + 仅回环地址；token 权限 0600。
- 默认拒绝：未配对设备只能看到发现广播，不能发起会话。

## 剪贴板自动同步与图形客户端（M2.5+）

- 剪贴板：`state.rs` 保存 `clipboard_last` 与唯一的 `peer_link`；`clipboard_sync.rs` 每 400 ms
  轮询，变化则 `send_to_peer`；入站 `Clipboard` 走 `clipboard_apply_remote`，只写本地并更新已知值，
  不回推。`link_server.rs` 用 `select!` 同时处理入站帧与出站通道，因此 node 也能主动推送。
- 图形客户端：`app/`（Flutter，Material 3）仅通过本机 HTTP API 与 `meshd` 交互，不进入数据路径；
  `app/lib/api.dart` 是纯 `dart:io` 的强类型客户端，`app/lib/home_page.dart` 每 3 秒轮询状态/设备/
  布局/配对/剪贴板。界面测试用假 HTTP 后端（`app/test/fake_api.dart`）驱动，无需真实守护进程。
- 两端同一套界面：每台机器运行同一个 `meshdesk` 应用。**服务默认关闭**：界面启动时只同步读取
  token 并尝试连接本机服务，不会自动拉起 `meshd serve`；用户点击「启动本机服务」后
  `app/lib/daemon.dart` 才查找并拉起同包内的 `meshd serve`（`scripts/package-linux.sh` 把
  `meshd` 放进 Flutter bundle），并随时可「停止本机服务」。布局在 `app/lib/layout_editor.dart`
  中以拖动屏幕块的方式编辑（自动吸附、拒绝重叠）并通过 `PUT /api/v1/layout` 保存，
  `meshd` 写回 `config.toml` 并立即生效。远程画面在独立窗口打开：主界面通过
  `app/lib/viewer_window.dart` 以 `--viewer --peer=… --resolution=… --fps=… --bitrate=…`
  启动同一个可执行文件，新进程运行 `StreamViewerPage` 并自行读取 token；主进程不阻塞于画面。
- 界面风格：`app/lib/theme.dart` 定义柔和拟态（soft neumorphism）令牌与 `Soft*` 组件，
  与 `design/meshdesk-soft/tokens.css` 的 CSS 变量一一对应（背景 `#E9EDF2`、主色 `#3E5BD8`、
  凸起/凹槽阴影、圆角 14–24）。底部 `SoftTabBar` 五个标签页切换接管/设备/画面/布局/剪贴板。
- 画面窗口反向键鼠：`app/lib/stream_viewer.dart` 在画面窗口聚焦时用 `Listener` + `Focus`
  捕获鼠标移动/按键/滚轮/键盘事件，经 `app/lib/input_map.dart` 把 HID usage 映射为 evdev
  键码，合并 16 ms 的相对位移后通过 `POST /api/v1/forward` 发回本机守护进程，由守护进程
  转发到活动会话对应的对端（对端按 `evdev:<code>` 注入）。无活动会话时事件被忽略。
- 紧急释放：`crates/daemon/src/hub.rs` 的 `PanicChord` 在抓取线程里旁路观察真实键鼠事件，
  检测到 `Ctrl+Alt+Esc`（evdev 29/97 + 56/100 + 1）立即 `stop_capture()` 交还键鼠。
- 设置与引导：`app/lib/settings_page.dart` 读写 `GET/PUT /api/v1/config`，可改设备名、
  API/链路监听地址、发现开关与端口，并提示需重启服务才生效的项；「首次使用引导」四步
  与离线页三步提示帮助新用户完成「启动服务 → 配对 → 接管 → 画面」。
- 布局自动识别：`crates/daemon/src/screens.rs` 解析本机 `xrandr --listmonitors`，由
  `GET /api/v1/screens` 提供；界面「识别本机屏幕」用真实屏幕替换本机块并保留对端位置。
- 音频串流：`crates/daemon/src/audio.rs` 在被查看端用 `pw-record`/`parec` 采集默认输出
  monitor 的 48kHz 立体声 s16le PCM，通过视频所在 QUIC 连接另开一条单向流发送（流首 4 字节
  魔数 `MDAD`，随后 `[u32 长度][PCM]`）；查看端 `recv_loop` 按流首魔数分流给
  `audio::recv_stream`，写入 `pw-play`/`pacat`/`aplay` 播放。音频与视频同生命周期，
  由 `run_sender` 退出时的 `StopAudio` 停止；`MESHDESK_NO_AUDIO=1` 关闭，
  `MESHDESK_AUDIO_TESTTONE=1` 发送内置测试音。
- 串流省解码：`video.rs` 在无 `/api/v1/video` 预览订阅时跳帧、不执行 H.264 解码与预览编码；
  预览改为直接把解码后的 RGBA 经 WebSocket 发到界面（`MRGB` + 宽高 + 像素），界面用
  `decodeImageFromPixels` 上屏，去掉了 JPEG 二次编解码，界面仍兼容旧版 JPEG 帧。
- 托盘与小窗口：`app/lib/tray.dart` 用纯 Dart `dbus` 注册 `org.meshdesk.Tray`
  （StatusNotifierItem + com.canonical.dbusmenu，菜单项「显示 MeshDesk」「退出」），
  `app/lib/main.dart` 用 `window_manager` 设置 420×760 窗口并在关闭时隐藏到托盘；
  不依赖 libayatana-appindicator 原生库。GNOME 需要 AppIndicator 扩展才能显示图标。

## 平台矩阵

| 能力 | Linux X11 | Windows | Linux Wayland | macOS |
| --- | --- | --- | --- | --- |
| 输入注入 | uinput/XTest | SendInput | 受限 | CGEvent |
| 屏幕采集 | X11 SHM / PipeWire | DXGI Desktop Duplication | PipeWire | ScreenCaptureKit |
| 虚拟显示 | Xvfb / DRM lease | IddCx 驱动 | 不适用 | — |
| 托盘 | DBus StatusNotifierItem（Dart 实现，GNOME 需 AppIndicator 扩展） | 原生 | 同 X11 | — |
| 屏幕识别 | `xrandr --listmonitors`（`GET /api/v1/screens`） | 待实现 | 未实现（X11 XWayland 下可用 xrandr） | — |

M1 已落地 Linux X11 的输入注入（XTEST）与文本剪贴板（`arboard`）。
限制：Wayland 会话下只对 XWayland 客户端生效；`input.key` 目前用 X11 keysym 名，
M3 换成与布局无关的物理键位码。

## 路线图映射

| 里程碑 | 内容 | 本仓库落点 |
| --- | --- | --- |
| M0 | 文档、协议、骨架、CI | 当前 |
| M1 | Linux X11 输入注入 + 文本剪贴板 | `crates/input`（本机侧） |
| M2 | 局域网发现、配对、链路、远端注入（M3 起链路换 QUIC/TLS） | `daemon/{discovery,pairing,link,session,tls,link_server}.rs` |
| M2.5 | Windows 输入注入 | `crates/input/src/windows.rs` |
| M3 | 1080p60 串流 | `crates/media` + QUIC/daemon/UI 闭环已通，Wayland 采集已接入；硬件编码与参数 UI 待做 |
| M4 | 4K120、虚拟显示驱动 | `driver/iddcx` |
| M5 | 签名安装包、自动更新 | `packaging/` |
| M6 | Wayland、macOS、安全审计 | — |

## 风险

1. **安全**：本质是远控，注入通道是最高危面；默认拒绝 + 最小权限 + 审计。
2. **Wayland**：无法绕过的协议限制，早说清楚，别承诺。
3. **驱动签名**：Windows 虚拟显示需 EV 证书与 WHQL 流程。
4. **GPL 污染**：只抄协议与思路，不拷代码；CI 用 `cargo-deny` 拦截。
5. **配对暴力破解**：6 位码只有 100 万种，M2 没有尝试限速，同一网段内可被在线枚举。
   下一版给 `pair.request` 加按源 IP 的滑动窗口限速与失败次数上限。
6. **自签证书信任**：TLS 层接受自签证书，信任完全依赖应用层指纹比对；首次连接（旧记录无指纹）按 TOFU 补记。
