# MeshDesk

一套键鼠、N 台机器：有屏无缝跨，无屏即开即用。

MeshDesk 把「软件 KVM（键鼠跨屏）」和「低延迟串流（远程出画面）」合成一个产品，
面向混合操作系统、且存在无屏 / 无输入设备的机器的工作区。

- 控制面（发现、配对、布局、策略）：Rust 守护进程 `meshd`，本机 API + 事件流
- 数据面（输入注入、屏幕采集、编解码、传输）：Rust 守护进程，后续走 QUIC
- 表现层（托盘、设置、设备列表、串流控制）：Flutter 客户端 `app/`

> 状态：**M2 跨机可控**。两台机器之间已能发现、配对、建立链路并把输入与文本剪贴板送到对端；
> hub 侧的输入抓取（自动跨屏切换）还没做，目前用 `meshd forward` 手动验证。

## 目录

```
crates/core/    协议类型、配置、发现与布局（纯 Rust，无平台依赖）
crates/input/   输入注入与剪贴板后端（X11 XTEST / 占位实现）
crates/daemon/  meshd：IPC、发现、配对、链路、会话、后端装配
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

## 两台机器（M2）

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

配置两块屏的相对位置（像素坐标，与真实显示器排列一致；对端那块写对端 id）：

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
meshd capture start     # 接管指针；此时只有 MeshDesk 能看到鼠标事件
meshd capture status    # 抓到了哪些设备、虚拟坐标、当前在哪块屏
meshd capture stop      # 交还系统（守护进程退出时也会自动交还）
```

行为说明：

- **注入后端自动选择**：Wayland 会话优先用 `uinput` 合成一个内核级虚拟鼠标
  （`MeshDesk Virtual Mouse`，GNOME/KDE 原生窗口也收得到），X11 会话用 XTEST。
  实际选了哪个看 `/api/v1/status` 的 `input_backend`（`uinput` 或 `x11-xtest`），
  守护进程启动日志里也会打一行「输入后端」。
- X11 会话下，指针移到两块屏的交界自动切换：本机屏用 XTEST 绝对定位，对端屏转发相对增量，
  跨屏那一刻先发一次绝对坐标，保证两边光标位置一致。
- **Wayland 会话下也能边缘越界**：`capture start` 时会先把光标归零到桌面左上角
  （合成设备只能相对移动，归零后坐标靠增量累加就是准的），之后照常按布局判断越界。
  万一光标停在边界上想主动换屏，也可以用显式切换：

  ```bash
  meshd switch <对端 id>   # 输入焦点切到对端屏
  meshd switch local       # 切回本机屏
  ```

  切换后虚拟坐标会投影到目标屏边界，之后的移动从那里继续，不会立刻又弹回去。
  注意 `capture start` 瞬间光标会跳到左上角，这是归零动作，不是 bug。
- 布局里没有的对端屏永远不会被切到；只有本机屏时 `capture start` 会在日志里警告。
- 对端链路失败会退避 2 秒再试，不会因为鼠标移动把日志刷爆。
- 键盘抓取还没做（M3）：目前只有指针跨屏，对端要打字仍得靠 `forward` 或切 KVM。
- uinput 需要 `/dev/uinput` 写权限（上面那条 udev 规则）；没有权限时 daemon 会打警告并退回 XTEST。
- 抓取期间 Wayland 原生应用不会收到真实硬件事件（已被独占），注入走 `uinput`
  后它们能收到合成事件；如果用 XTEST 回退，则只有 XWayland 客户端收得到。

## 平台

| 平台 | M0 | 目标 |
| --- | --- | --- |
| Linux X11 | 输入注入 ✓、剪贴板 ✓ | 串流（M3） |
| Windows 10/11 | 骨架 | 输入注入 + 虚拟显示（M2.5 / M3） |
| Linux Wayland | 经 XWayland 部分可用 | 实验性（M6） |
| macOS | 不支持 | 延后（M6 之后） |
