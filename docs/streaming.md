# 串流（M3）设计

> 当前进度：**M3 串流闭环可用**（媒体管线、QUIC 单向流、daemon 采集/编码/解码、Flutter 预览）。
> Linux X11 与 Wayland（ScreenCast Portal + PipeWire 经 `gst-launch-1.0`）采集均已接入；
> 硬件编码、串流参数界面与多屏裁剪尚未实现。

## 管线

```
屏幕采集 ──RGBA──▶ H.264 编码 ──分片──▶ QUIC 单向流 ──重组──▶ H.264 解码 ──RGBA──▶ UI 显示
```

- 视频走 QUIC 单向流（可靠、有序）；输入继续走不可靠 datagram。
- 编码端每 30/60 帧强制一个关键帧，新订阅者先等下一个关键帧再接流。
- UI 进程不碰数据面：daemon 解码后通过本地接口暴露，Flutter 只做显示。

## `meshdesk-media` crate

| 模块 | 内容 |
| --- | --- |
| `capture` | `Capturer` trait、`Frame`（RGBA8）、`TestPattern`、Linux `X11Capturer` |
| `encoder` | `H264Encoder`、`EncoderSettings`、`EncodedFrame`（openh264 软编） |
| `packet` | 24 字节分片头、`fragment_frame`、`FrameAssembler`（容忍乱序/重复） |
| `decoder` | `H264Decoder`（openh264） |

编码参数：Baseline profile、ScreenContentRealTime、Bitrate 模式、Low 复杂度、
`skip_frames` 开启、场景切换检测关闭（保证固定 GOP）、关键帧间隔可配。

### 分片头（大端）

| 偏移 | 长度 | 字段 |
| --- | --- | --- |
| 0 | 2 | magic `MD` |
| 2 | 1 | version = 1 |
| 3 | 1 | flags（bit0 = keyframe） |
| 4 | 4 | stream_id |
| 8 | 4 | frame_id |
| 12 | 2 | fragment_index |
| 14 | 2 | fragment_count |
| 16 | 8 | pts_ms |
| 24 | n | payload（默认 ≤ 1200 字节，适配 QUIC MTU） |

重组器按 `(stream_id, frame_id)` 缓存，最多同时保留 8 帧；乱序、重复分片被容忍，
完成时交付完整帧并从缓存移除。

## 协议消息（`meshdesk-core`）

| `type` | 字段 |
| --- | --- |
| `stream.request` | `schema, stream_id, width, height, fps, bitrate_kbps, codec` |
| `stream.accept` | `schema, stream_id, width, height, fps, codec` |
| `stream.reject` | `schema, stream_id, reason` |
| `stream.stop` | `schema, stream_id` |

`codec` 目前为 `h264`。媒体分片是二进制帧，不走 JSON 链路。

## 采集限制与实测

- `TestPattern` 用于回环测试与 CI，不依赖显示器。
- `X11Capturer` 用 `GetImage` 抓根窗口，适用于 **Xorg** 会话。
  在 XWayland 下对根窗口 `GetImage` 返回 `BadMatch`，只适用于 X11 窗口。
- GNOME/Wayland 走 `xdg-desktop-portal` ScreenCast：daemon 用 ashpd 申请 PipeWire
  节点 id，再 spawn `gst-launch-1.0 pipewiresrc path=<id> ! videoconvert ! videoscale !
  video/x-raw,format=RGBA,width=W,height=H ! fdsink` 从 stdout 读 RGBA 帧。需要系统有
  GStreamer 的 `pipewire` 插件；首次 `capture()` 时桌面会弹出共享选择框，用户确认后
  会话保持到串流结束。`MESHDESK_FORCE_X11=1` 可强制 X11 采集。
- 缩放：Wayland 由 `videoscale` 直接输出请求尺寸；X11 先抓整屏，再由 daemon 用
  双线性缩放到请求的编码尺寸；`width`/`height` 为 0 或省略时使用对端桌面原始尺寸，
  超过桌面时等比缩到桌面内，宽高取偶数。
- 本机（Ubuntu 26.04，i7 级别 CPU）release 构建下，1080p 全运动测试图案约 **29 fps**
  （12000 kbps，openh264 软编）；debug 构建约 3 fps。1080p60 必须接硬编
  （Linux VA-API、Windows NVENC/QSV/AMF）或先以 1080p30 起步。

## 下一步

1. 硬件 H.264 编码后端（Linux VA-API、Windows NVENC/QSV/AMF）。
2. 多屏裁剪与单屏选择（目前采集整块桌面）。
3. 串流参数记忆与更多分辨率/码率档位。
4. Flutter 接收帧并显示（外部纹理，不在 Dart 里解码）。
