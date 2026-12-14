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
  "paired_peers": 1,
  "active_sessions": 0,
  "input_backend": "x11-xtest"
}
```

### `GET /api/v1/devices`

```json
[
  {
    "id": "c3d4…",
    "name": "pc-c",
    "platform": "windows",
    "address": "192.168.1.22:47800",
    "role": "node",
    "capabilities": ["input_injection", "screen_capture", "virtual_display", "h264"],
    "paired": true,
    "online": true,
    "last_seen": "2026-12-14T16:00:00Z"
  }
]
```

`capabilities` 枚举：`input_injection` `screen_capture` `virtual_display` `clipboard`
`h264` `hevc` `av1`。

### `POST /api/v1/pair`

请求：`{ "code": "123456" }`。M0 返回 501。

### `POST /api/v1/inject`

请求体是一条数据面输入事件（形状见文末）。M1 用它做本机自测，M2 起数据面直接复用同一实现。

```json
{ "type": "input.pointer", "dx": 24, "dy": -8 }
```

成功 `204`；事件体非法 `422`；没有可用后端 `503`（`backend_error`）。

### `GET /api/v1/clipboard` / `PUT /api/v1/clipboard`

M1 只同步文本。

```json
// GET：剪贴板为空时 text 为 null
{ "text": "hello" }

// PUT：成功返回 204
{ "text": "hello" }
```

### `GET /api/v1/config` / `PUT /api/v1/config`

读取或替换配置（见 `meshdesk_core::config::Config`）。M0 只读。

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
