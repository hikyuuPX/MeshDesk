# MeshDesk

一套键鼠、N 台机器：有屏无缝跨，无屏即开即用。

MeshDesk 把「软件 KVM（键鼠跨屏）」和「低延迟串流（远程出画面）」合成一个产品，
面向混合操作系统、且存在无屏 / 无输入设备的机器的工作区。

- 控制面（发现、配对、布局、策略）：Rust 守护进程 `meshd`，本机 API + 事件流
- 数据面（输入注入、屏幕采集、编解码、传输）：Rust 守护进程，后续走 QUIC
- 表现层（托盘、设置、设备列表、串流控制）：Flutter 客户端 `app/`

> 状态：**M2.5 键鼠跨屏可用 + Flutter 图形客户端 + M3 媒体管线基础**。两台 Linux 机器之间已能发现、配对、建立链路，
> 抓取本机键鼠并按布局跨屏切换，目标端用 X11 XTEST 或 Wayland uinput 注入；文本剪贴板在链路上
> 双向自动同步（约 0.4 秒）；图形客户端可完成设备、配对、接管、切换、布局编辑和剪贴板操作。
> 对端链路已从明文 TCP 换成 QUIC/TLS 1.3（自签证书 + 配对时记录的 SHA-256 指纹校验），
> 配对/鉴权/剪贴板/输入全部走加密链路；M3 串流闭环已打通：`POST /api/v1/stream`
> 请求对端画面，H.264 经 QUIC 单向流传到本机解码，界面「对端画面」窗口通过
> `/api/v1/video`（WebSocket 二进制原始 RGBA，`MRGB` 头 + 宽高 + 像素；旧版 JPEG 帧仍兼容）显示。界面可设置分辨率 / 帧率 / 码率，
> 打开画面后也能在工具栏里调整并自动重启串流；采集源：X11 会话用 X11 整屏；
> Wayland 会话走 `xdg-desktop-portal` ScreenCast + PipeWire（`gst-launch-1.0` 的
> `pipewiresrc` 读帧，需要系统装有 GStreamer 的 `pipewire` 插件），首次采集时
> 桌面会弹出共享选择框需手动确认一次会话；`MESHDESK_FORCE_X11=1` 可强制走 X11。
> 开发/自测可用 `MESHDESK_STREAM_TESTPATTERN=1 meshd serve` 以测试图案作为画面源。
> 串流同时带回**系统音频**：被查看端采集默认输出的监听信号（`pw-record` / `parec`），
> 经 QUIC 单向流发给查看端由 `pw-play` / `pacat` / `aplay` 播放；`MESHDESK_NO_AUDIO=1`
> 可关闭，`MESHDESK_AUDIO_TESTTONE=1` 用 440Hz 测试音验证链路。

## 目录

```
crates/core/    协议类型、配置、发现与布局（纯 Rust，无平台依赖）
crates/input/   输入注入与剪贴板后端（X11 XTEST / uinput / 占位实现）
crates/media/   屏幕采集、H.264 编解码与视频分片封装
crates/daemon/  meshd：IPC、发现、配对、链路、会话、后端装配
app/            Flutter 客户端（仅 UI，不碰数据面）
docs/           设计与接口文档
```

## 文档

- [PRODUCT.md](PRODUCT.md) — 用户、场景、MVP 范围、非目标、指标
- [ARCHITECTURE.md](ARCHITECTURE.md) — 进程模型、crate 边界、安全模型、平台矩阵
- [api.md](api.md) — 守护进程本地 API 契约（v0）
- [docs/streaming.md](docs/streaming.md) — M3 串流媒体管线与分片协议

## 开发环境

需要 Rust stable 与 Flutter 3.44+。

```bash
# Rust（一次性；Debian/Ubuntu 也可以直接 apt install rustc cargo）
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"

# 守护进程
cargo build -p meshdesk-daemon && ./target/debug/meshd serve
curl -H "Authorization: Bearer $(cat ~/.config/meshdesk/token)" http://127.0.0.1:47800/healthz

# 本机自测：剪贴板与输入注入（需要正在运行的 meshd）
cargo run -q -p meshdesk-daemon -- clip get
cargo run -q -p meshdesk-daemon -- clip set "hello from meshd"
cargo run -q -p meshdesk-daemon -- inject '{"type":"input.pointer","dx":10,"dy":0}'
```

后端选择见 [ARCHITECTURE.md](ARCHITECTURE.md)：`DISPLAY` 存在时用 X11（XTEST），否则降级为只记录不注入。

```bash
# 校验
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
# 注意：cargo test 不会重建 target/debug/meshd。改了 daemon 代码后要
# cargo build -p meshdesk-daemon 再重启进程，否则跑的还是旧二进制（踩过这个坑）。

# 客户端
cd app && flutter run -d linux
```

## 图形客户端（Flutter）：两端同一套界面

每台机器（hub 和被控端都一样）安装并运行这同一个桌面应用即可。界面默认**不会**自动在后台拉起
`meshd serve`：打开软件后若本机服务未运行，会停在离线提示页，由用户手动点「启动本机服务」；
启动后界面读取配置目录里的 token 并连接本机服务，不需要再开终端执行守护进程或 `capture` 命令：

- 设备状态（名称、id、输入后端、已配对数量、当前会话）
- 键鼠接管开关、按布局显式切换本机/对端
- 设备列表：在线状态、配对、连接/断开
- 配对码生成与配对输入（对端在界面里生成码，本端在界面里输入码）
- 屏幕布局：可视化界面中**直接拖动屏幕块**调整位置，靠近其他屏幕边缘自动吸附对齐，
  也可添加/删除设备屏幕；保存后写回 `config.toml` 并立即生效，不再手动输入坐标；
  「识别本机屏幕」按钮调用 `xrandr` 自动读取本机真实屏幕尺寸与相对偏移（Linux X11）
- 对端画面：在**独立窗口**中打开并显示（可单独移动、缩放或全屏，不占主界面）；
  分辨率（原始 / 720p / 1080p / 1440p）、帧率（30/60）、码率（4–40 Mbps）设置，
  所设分辨率原样作为输出尺寸（高于对端桌面时缩放放大），查看画面时可在工具栏
  「参数」里修改并重启串流；画面窗口聚焦时，**本机鼠标移动/按键/
  滚轮和键盘事件会转发给对端**（经 `POST /api/v1/forward`，仅在有活动会话时生效）。
  查看体验参考 Parsec：**F11 切换全屏、Esc 退出全屏**，全屏时鼠标静止 2.5 秒后
  顶栏自动隐藏（移动鼠标恢复），底部实时显示接收帧率 / 码率 / 解码耗时；
  渲染只解码最新一帧，解码期间到达的旧帧直接丢弃，避免延迟积压
- 设置页（右上角齿轮）：查看版本、停止本机服务、修改设备名 / 本地 API 监听地址 /
  对端链路监听地址 / 局域网发现开关与端口（保存到 `config.toml`，监听与发现相关项
  需重启服务生效）、内置「首次使用引导」四步说明
- 剪贴板读取与手动写入
- 「停止本机服务」/「启动本机服务」按钮（默认关闭，需要时手动启动），不需要命令行管理进程；
  离线页会显示首次使用的三步提示
- 界面采用柔和拟态风格（设计令牌见 `design/meshdesk-soft/tokens.css`），底部 5 个标签页：
  接管 / 设备 / 画面 / 布局 / 剪贴板；设置页与首次使用引导已在客户端实现（离线页提示 +
  设置页四步引导 + `design/meshdesk-soft/` 的 HTML 原型）
- 启动后驻留系统托盘：关闭窗口只隐藏到托盘（键鼠接管、剪贴板同步、串流继续运行），
  托盘菜单可「显示 MeshDesk」或「退出」；托盘通过纯 Dart DBus StatusNotifierItem 实现，
  GNOME 需启用 AppIndicator 扩展

```bash
cd app
flutter pub get
flutter run -d linux      # 开发运行
# 构建发行包（包含 meshd，一起分发）
../scripts/package-linux.sh
./build/linux/x64/release/bundle/meshdesk

# 构建 Debian 安装包（输出到 dist/，安装后命令为 meshdesk）
../scripts/package-deb.sh
# sudo apt install ./dist/meshdesk_0.1.0_amd64.deb
```

deb 会安装到 `/opt/meshdesk`，并附带 `/usr/share/applications/meshdesk.desktop`、
应用图标，以及让当前桌面用户可写 `/dev/uinput` 的 udev 规则（Wayland 键鼠注入需要）。

界面默认连接 `http://127.0.0.1:47800`，配置目录 `~/.config/meshdesk/`；可用环境变量
`MESHD_BIN` 指定 `meshd` 路径、`MESHDESK_STATE_DIR` 覆盖配置目录。界面不参与数据路径，
守护进程未运行或 token 缺失时会显示离线提示，并提供「启动本机服务」按钮（不会自动启动）。

窗口默认 420×760 小窗口（最小 380×620），由 `window_manager` 控制；关闭按钮被拦截为
隐藏到托盘，真正退出请用托盘菜单的「退出」。

![主界面](app/screenshots/home_narrow.png)

## 两台机器（M2）

图形界面已经覆盖下面这套流程（发现、配对、连接、切屏），命令行仅作为脚本/调试入口。
两台机器在同一网段、都跑着 `meshd` 即可。广播只在同一网段生效，跨网段要等 M3 的中继/手动地址。

```bash
# B 机（被控，node）：生成配对码
meshd pair-code              # 打印 6 位码，120 秒内有效、用后即焚

# A 机（键鼠所在，hub）：发现 → 配对 → 建链路
meshd devices                # 列表里能看到 B 的 id、地址、配对状态
meshd pair <B 的 id> 123456
meshd connect <B 的 id>

# 验证：事件与剪贴板真的到了 B
meshd forward '{"type":"input.pointer","dx":40,"dy":0}'
meshd clip set "hello from A"   # B 的剪贴板会同步

meshd disconnect             # 收工
```

对端表在 `~/.config/meshdesk/peers.json`（0600），只保存已配对设备与密钥。

## 指针跨屏（M2.5）

hub 机可以把物理鼠标"抓"走，按虚拟布局在屏幕边界自动切换本机/对端。

```bash
# 一次性：本机用户加入 input 组（读 /dev/input 需要），之后重新登录
sudo usermod -aG input "$USER"
```

配置两块屏的相对位置（像素坐标，与真实显示器排列一致；对端那块写对端 id）。
推荐直接在图形界面的「屏幕布局 → 编辑布局」里改，下面手写 `config.toml` 的格式仅供参考：

```toml
# ~/.config/meshdesk/config.toml
[[layout]]
device_id = "<本机 id>"      # meshd config 里能查到
x = 0
y = 0
width = 1920
height = 1080

[[layout]]
device_id = "<对端 id>"
x = 1920                     # 放在本机右侧
y = 0
width = 1920
height = 1080
```

```bash
# 以下命令等价于图形界面里的「键鼠接管」开关和切屏按钮
meshd capture start     # 接管键盘和指针；此时只有 MeshDesk 能看到键鼠事件
meshd capture status    # 抓到了哪些设备、虚拟坐标、当前在哪块屏
meshd capture stop      # 交还系统（守护进程退出时也会自动交还）
```

行为说明：

- **注入后端自动选择**：Wayland 会话优先用 `uinput` 合成内核级虚拟鼠标和虚拟键盘
  （`MeshDesk Virtual Mouse` / `MeshDesk Virtual Keyboard`，GNOME/KDE 原生窗口也收得到），
  X11 会话用 XTEST。实际选了哪个看 `/api/v1/status` 的 `input_backend`
  （`uinput` 或 `x11-xtest`），守护进程启动日志里也会打一行「输入后端」。
- 指针移到两块屏的交界自动切换：本机屏和对端屏都按绝对坐标注入（对端坐标 = 虚拟坐标 −
  对端桌面原点），越界时两端光标自然落到各自对应的边缘。Wayland 下 `uinput` 的绝对坐标
  不受指针加速影响，不会漂移。
- `capture start` 时，绝对注入后端会把光标注到本机第一块屏的中心；只有拿不到绝对定位
  的老式相对后端才会把光标钳制到左上角再累加（缺少绝对定位信息时相对移动从桌面中心起算）。
- **紧急释放**：抓取键鼠期间在本机按 `Ctrl+Alt+Esc` 会立即停止接管并交还键鼠，
  防注入或路由异常时卡住鼠标键盘；停止后重新点「键鼠接管」即可恢复。
- **键盘跟着指针走**：指针在本机时按键注入本机，指针切到对端后按键转发到对端。
  按键用 `evdev:<code>` 原始键码，接收端按同一个键码注入；长按重复由接收端合成，
  不逐条转发重复事件（`value == 2` 被忽略）。若想主动换屏：

  ```bash
  meshd switch <对端 id>   # 输入焦点切到对端屏（键盘也一起过去）
  meshd switch local       # 切回本机屏
  ```

  切换后虚拟坐标会投影到目标屏边界，之后的移动从那里继续，不会立刻又弹回去。
- 布局里没有的对端屏永远不会被切到；只有本机屏时 `capture start` 会在日志里警告。
- 对端链路失败会退避 2 秒再试，不会因为鼠标移动把日志刷爆。
- uinput 需要 `/dev/uinput` 写权限（上面那条 udev 规则）；没有权限时 daemon 会打警告并退回 XTEST。
- 抓取期间 Wayland 原生应用不会收到真实硬件事件（已被独占），注入走 `uinput`
  后它们能收到合成事件；如果用 XTEST 回退，则只有 XWayland 客户端收得到。
- 抓取键盘会独占本机所有键盘设备；抓取期间键盘事件只能经由 MeshDesk 注入，所以
  后端不支持键盘注入（`input_backend = null`）时只会抓指针，不会抓键盘。

## 音频串流

查看对端画面时，被查看端会自动采集系统声音并随视频一起发送，查看端在本机播放；
音频与视频同生命周期，停止查看或断开连接时自动停止。

- 采集：优先 `pw-record --target @DEFAULT_MONITOR@`（PipeWire），否则 `parec`（PulseAudio）
- 播放：优先 `pw-play`，否则 `pacat`、`aplay`
- 格式：48kHz 立体声 s16le PCM 分片（每片 20ms 左右），不经二次编码
- 依赖对应命令行工具在 PATH 中（PipeWire 通常已随 `pipewire` 包提供）
- 环境变量：`MESHDESK_NO_AUDIO=1` 完全关闭音频串流；`MESHDESK_AUDIO_TESTTONE=1`
  在发送端用内置测试音代替采集（用于验证链路，无需声卡）

## 剪贴板自动同步

活动会话存在时，`meshd` 每 400 ms 轮询一次系统剪贴板：本机文本变化会自动推送到对端；对端推送来的
文本只写入本机、不会回推，避免来回弹。手动 `meshd clip set` 或图形界面的「写入并同步」同样会立即
推送；`meshd clip get` 只读本机。自动同步要求两端都运行带该功能的 `meshd`。

## 平台

| 平台 | M0 | 目标 |
| --- | --- | --- |
| Linux X11 | 输入注入 ✓、剪贴板 ✓、串流 ✓、设置/布局识别 ✓ | 完善中（硬件编码待做） |
| Windows 10/11 | 骨架（守护进程未实现；画面查看的 Flutter 代码跨平台，未编译验证） | 输入注入 + 虚拟显示（M2.5 / M3） |
| Linux Wayland | 输入 uinput ✓、剪贴板 ✓、串流（Portal/PipeWire）✓ | 实验性（M6） |
| macOS | 不支持 | 延后（M6 之后） |
