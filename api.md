# 守护进程本地 API（v0）

Flutter UI / CLI 与 `meshd` 之间的契约。M0 用回环 TCP，M1 换成 Unix socket / 命名管道，
语义不变。

## 基础

- 地址：`http://127.0.0.1:47800`（配置项 `listen`）
- 鉴权：`Authorization: Bearer <token>`；token 位于 `~/.config/meshdesk/token`（0600）
- 编码：JSON（UTF-8）
- 版本：路径前缀 `/api/v1`；事件消息带 `schema` 字段

## 错误格式

所有非 2xx：

```json
{ "error": { "code": "not_paired", "message": "peer is not paired" } }
```

| code | HTTP | 含义 |
| --- | --- | --- |
| `unauthorized` | 401 | token 缺失或错误 |
| `not_found` | 404 | 资源不存在 |
| `not_implemented` | 501 | M0 占位接口 |
| `invalid_request` | 400 | 参数不合法 |

## 端点

### `GET /healthz`

无需鉴权。用于 UI 探活与启动顺序判断。

```json
{ "ok": true, "version": "0.1.0", "uptime_s": 42 }
```

### `GET /api/v1/status`

```json
{
  "device": { "id": "a1b2…", "name": "pc-a", "platform": "linux", "role": "hub" },
  "listen": "127.0.0.1:47800",
  "peers_discovered": 2,
  "paired_peers": 1,
  "active_session": "c3d4…",
  "input_backend": "uinput",
  "desktop_size": [4480, 1440],
  "capture": {
    "running": true,
    "devices": [
      { "path": "/dev/input/event6", "name": "Razer DeathAdder V3 Pro", "kind": "pointer" }
    ],
    "position": [551.0, 569.0],
    "active_peer": null,
    "error": null
  }
}
```

`active_session` 为当前出站链路的对端 id，没有会话时为 `null`。
`desktop_size` 是根据当前布局算出的本机（仅本设备屏幕）桌面逻辑尺寸 `[宽, 高]`，供界面画布局图和校验坐标。
`capture` 是 M2.5 的指针抓取状态：`running` 表示物理设备被本进程独占；
`position` 是跨屏路由维护的虚拟坐标；`active_peer` 非空表示指针正停在对端屏上；
`error` 会给出被跳过的设备原因（权限不足等）。
```

### `GET /api/v1/devices`

```json
[
  {
    "id": "c3d4…",
    "name": "pc-c",
    "platform": "windows",
    "role": "node",
    "address": "192.168.1.22:47812",
    "paired": true,
    "online": true
  }
]
```

`address` 是对端链路地址（`ip:link_port`），未发现到 IP 时为 `null`。
`online` 表示最近 10 秒内还收到过它的信标或链路消息。

能力协商（`capabilities`）还没接上，M2 只返回当前实现的字段。

### `POST /api/v1/pair`（hub 侧）

请求：`{ "peer_id": "c3d4…", "code": "123456" }`。

连接对端链路端口，提交配对码；对端校验通过后下发共享密钥，双方写入
`peers.json`（0600）。配对码错或过期返回 `409`。

### `GET|POST /api/v1/pairing`（node 侧）

`POST` 生成新的 6 位码，`GET` 查看当前码：

```json
{ "active": true, "code": "123456", "remaining_s": 118 }
```

未生成或已过期时 `active` 为 `false`。码 120 秒有效、用后即焚。

### `POST|DELETE /api/v1/sessions`（hub 侧）

`POST { "peer_id": "c3d4…" }`：与已配对设备建立数据链路，成功返回
`{ "active": true, "peer_id": "…" }`。未配对、不知道地址、对端拒绝鉴权都返回 `409`。

`DELETE`：断开当前链路，返回 `{ "active": false, "peer_id": "…" }`。

### `POST /api/v1/forward`（hub 侧）

请求体是一条输入事件，转发到当前链路。成功 `204`；没有活动会话 `409`。

```json
{ "type": "input.key", "code": "evdev:30", "pressed": true }
```

### `POST /api/v1/capture`（hub 侧，Linux）

开/关物理指针抓取与跨屏路由。请求体 `{"enabled": true}` 或 `{"enabled": false}`，
返回与 `status.capture` 相同的对象。

- `enabled: true` 时进程用 `EVIOCGRAB` 独占所有指针设备；**其它程序看不到鼠标事件**，
  因此必须保证路由能把它注回本机（X11 会话下是 XTEST）。
- 需要 `/dev/input` 读权限：`sudo usermod -aG input $USER` 后重新登录。
- 已在运行时再次 `true` 返回 `500`；没在运行时 `false` 也返回 `500`（错误里写明原因）。
- 守护进程退出或 `capture stop` 会自动 `ungrab`，指针交还系统。
- 只听 `config.layout`：布局里只有本机屏时不会跨屏。

### `POST /api/v1/switch`（hub 侧）

显式切换输入焦点：`{"target": "local"}` 或 `{"target": "<对端 id>"}`。
返回与 `status.capture` 相同的对象；抓取没运行、目标不在布局里、或已经在该屏上时返回 `500`
（错误里写明原因）。Wayland 下这是唯一的跨屏方式：合成设备只能相对移动，
判断不了"光标是否推到屏幕边缘"。

### `POST /api/v1/inject`

请求体是一条数据面输入事件（形状见文末）。M1 用它做本机自测，M2 起数据面直接复用同一实现。

```json
{ "type": "input.pointer", "dx": 24, "dy": -8 }
```

成功 `204`；事件体非法 `422`；没有可用后端 `503`（`backend_error`）。

### `GET /api/v1/clipboard` / `PUT /api/v1/clipboard`

M1 只同步文本。M2 起，`PUT` 在有活动链路时会把文本顺便推给对端（对端只写本地，
不会回推，避免回环）；推送失败不影响本地写入的返回码。

```json
// GET：剪贴板为空时 text 为 null
{ "text": "hello" }

// PUT：成功返回 204
{ "text": "hello" }
```

### `GET /api/v1/config`

读取配置（见 `meshdesk_core::config::Config`），其中 `layout` 为当前生效的布局。
修改布局用下面的 `PUT /api/v1/layout`；修改设备名 / 监听地址 / 发现设置用
`PUT /api/v1/config`。

### `PUT /api/v1/config`

修改可热更新的配置子集并写回 `config.toml`。请求体字段均可省略（`SettingsPatch`）：

```json
{
  "device_name": "owen-laptop",
  "listen": "127.0.0.1:47800",
  "link_listen": "0.0.0.0:47802",
  "discovery_enabled": true,
  "discovery_port": 47801
}
```

- `device_name` 非空且不超过 48 字符；`listen` / `link_listen` 需是合法的 `IP:端口`；
  `discovery_port` 范围 1–65535。校验失败返回 `400`。
- 设备名立即生效；修改 `listen` / `link_listen` / 发现设置后需要重启守护进程
  （`POST /api/v1/shutdown` 后再启动），返回 `restart_required` 标记这一点。
- 成功返回 `{"config": Config, "restart_required": bool}`。

### `GET /api/v1/screens`

让守护进程识别本机真实屏幕，返回建议的布局矩形（`xrandr --listmonitors`，仅 Linux X11；
其他平台或识别失败返回 500）：

```json
{ "screens": [ { "name": "HDMI-1", "x": 0, "y": 0, "width": 2560, "height": 1440 } ] }
```

图形界面的「布局 → 编辑布局 → 识别本机屏幕」调用这个端点。

### `PUT /api/v1/layout`

替换共享屏幕布局，写回本机 `config.toml` 并立即生效（不重启守护进程）。

```json
{ "layout": [
  { "device_id": "a1b2…", "x": 0, "y": 0, "width": 2560, "height": 1440 },
  { "device_id": "c3d4…", "x": 2560, "y": 0, "width": 1920, "height": 1080 }
] }
```

成功返回 `{ "layout": [...], "desktop_size": [宽, 高] }`。校验规则：`device_id` 非空、
宽高大于 0 且不超过 32768、坐标绝对值不超过 1000000、矩形两两不重叠；失败返回 `400`。
键鼠接管运行中修改布局返回 `409`，需先 `POST /api/v1/capture {"enabled": false}`。
界面（Flutter）的「编辑布局」对话框就是调用这个端点。

### `POST /api/v1/stream`

请求当前对端开始或停止画面串流。实际视频帧走 QUIC 单向流（`stream.request` /
`stream.accept` / `stream.reject` / `stream.stop` 控制消息走对端链路控制流），
解码后的最新帧通过 `GET /api/v1/video` 推送。

```json
{ "enabled": true, "stream_id": 1, "width": 1920, "height": 1080,
  "fps": 30, "bitrate_kbps": 8000 }
```

`width`/`height` 省略或为 `0` 表示「原始」，由对端按桌面尺寸决定；显式指定的分辨率
原样生效（宽高取偶数），可低于或高于对端桌面，高于桌面时由采集端缩放放大。
`fps` 取值 `1..=120`，`bitrate_kbps` 最小 `500`。
成功 `200 {"ok": true, "stream_id": 1, "enabled": true}`；没有可用对端链路 `409`。
停止时只传 `{ "enabled": false }`。

### `GET /api/v1/video`（WebSocket）

需要 `Authorization: Bearer <token>`。每收到一帧对端画面预览，服务端就推送一条
二进制消息，内容是一张 JPEG；尚未收到帧前不发送。界面用它在「对端画面」窗口显示。

### `POST /api/v1/shutdown`

请求本机守护进程退出（约 120 ms 后），返回 `{"ok": true}`。界面用它实现
「停止本机服务」，之后可在同一界面重新启动。

## 事件流 `GET /api/v1/events`（WebSocket）

服务端推送，每条都是一个 JSON 对象：

```json
{ "schema": 1, "type": "device.online", "at": "2026-12-14T16:00:00Z", "device": { … } }
```

| type | 载荷 | 说明 |
| --- | --- | --- |
| `hello` | `{ daemon_version }` | 连接建立后首条 |
| `device.online` | `device` | 发现或重连 |
| `device.offline` | `{ id }` | 超时或断开 |
| `session.started` | `{ id, peer_id, mode }` | `mode`: `kvm` \| `stream` |
| `session.ended` | `{ id, reason }` | — |
| `clipboard.updated` | `{ kind, preview }` | `kind`: `text` \| `image` |
| `error` | `{ code, message }` | 非致命错误 |

M0：连接后发 `hello`，此后每 10s 发一次心跳 `{"schema":1,"type":"ping"}`。

## 数据面消息（M1+，先定形状）

不经过本地 API，走 QUIC。此处仅登记 schema，避免以后各写一套：

```json
{ "schema": 1, "type": "input.pointer", "dx": 12, "dy": -3 }
{ "schema": 1, "type": "input.button", "button": "left", "pressed": true }
{ "schema": 1, "type": "input.wheel", "dx": 0, "dy": 120 }
{ "schema": 1, "type": "input.key", "code": "Return", "pressed": true, "modifiers": ["ctrl"] }
{ "schema": 1, "type": "clipboard.text", "text": "…" }
```

坐标语义：`input.pointer` 为相对位移；带 `"absolute": true` 时 `dx/dy` 为绝对像素坐标。

键名语义：M1 的 `code` 是 X11 keysym 名（`a`、`Return`、`F5`、`Left`）；跨平台后（M3）换成与布局无关的物理键位码，
届时 `code` 的取值会集中到 `meshdesk-core` 里的一张表。
