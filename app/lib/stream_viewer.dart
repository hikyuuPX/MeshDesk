import 'dart:async';
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:window_manager/window_manager.dart';

import 'api.dart';
import 'input_map.dart';
import 'stream_params.dart';
import 'theme.dart';

/// 对端画面查看器：进入时请求串流，退出时停止；通过本地 WebSocket 接收帧。
///
/// 交互参考 Parsec：F11（或工具栏按钮）切换全屏，全屏时鼠标静止后自动隐藏顶栏，
/// 只解码最新一帧避免积压，并显示接收帧率 / 码率 / 解码耗时。
class StreamViewerPage extends StatefulWidget {
  const StreamViewerPage({
    super.key,
    required this.api,
    this.params = const StreamParams(),
    this.peerName = '对端',
    this.onClose,
  });

  final MeshDeskApi api;
  final StreamParams params;
  final String peerName;

  /// 独立窗口模式下由宿主关闭窗口；为空时作为页面返回上一级。
  final VoidCallback? onClose;

  @override
  State<StreamViewerPage> createState() => _StreamViewerPageState();
}

class _StreamViewerPageState extends State<StreamViewerPage> {
  WebSocket? _socket;
  StreamSubscription<dynamic>? _subscription;
  ui.Image? _image;
  Uint8List? _pendingFrame;
  int? _pendingRawWidth;
  int? _pendingRawHeight;
  bool _decoding = false;
  String? _error;
  String _info = '正在向对端请求画面…';
  int _frames = 0;
  int? _frameWidth;
  int? _frameHeight;
  late StreamParams _params;
  int _generation = 0;

  final FocusNode _focusNode = FocusNode(debugLabel: 'viewer');
  int _lastButtons = 0;
  double _moveDx = 0;
  double _moveDy = 0;
  Timer? _moveTimer;
  double _wheelDx = 0;
  double _wheelDy = 0;
  Future<void> _sendQueue = Future<void>.value();
  bool _forwardErrorShown = false;

  // 接收统计（每秒刷新一次）。
  Timer? _statsTimer;
  int _fpsWindowFrames = 0;
  int _bytesWindow = 0;
  int _decodeWindowMs = 0;
  int _decodeWindowFrames = 0;
  int _recvFps = 0;
  int _kbps = 0;
  bool _rawFrames = false;
  double _avgDecodeMs = 0;

  // 全屏与悬浮工具栏。
  bool _fullscreen = false;
  bool _chromeVisible = true;
  Timer? _chromeTimer;

  bool get _isStandalone => widget.onClose != null;

  @override
  void initState() {
    super.initState();
    _params = widget.params;
    _statsTimer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (!mounted) {
        return;
      }
      setState(() {
        _recvFps = _fpsWindowFrames;
        _kbps = _bytesWindow * 8 ~/ 1000;
        if (_decodeWindowFrames > 0) {
          _avgDecodeMs = _decodeWindowMs / _decodeWindowFrames;
        }
        _fpsWindowFrames = 0;
        _bytesWindow = 0;
        _decodeWindowMs = 0;
        _decodeWindowFrames = 0;
      });
    });
    _start();
  }

  Future<void> _start() async {
    final generation = ++_generation;
    final params = _params;
    try {
      await widget.api.stream(
        true,
        width: params.width,
        height: params.height,
        fps: params.fps,
        bitrateKbps: params.bitrateKbps,
      );
    } on ApiException catch (err) {
      if (mounted && generation == _generation) {
        setState(() {
          _error = err.message;
          _info = '无法开始串流';
        });
      }
      return;
    }
    if (!mounted || generation != _generation) {
      return;
    }
    try {
      final socket = await widget.api.videoSocket();
      if (!mounted || generation != _generation) {
        socket.close();
        return;
      }
      _socket = socket;
      _subscription = socket.listen(
        (message) {
          if (message is List<int> && mounted && generation == _generation) {
            _onVideoMessage(message, generation);
          }
        },
        onError: (Object err) {
          if (mounted && generation == _generation) {
            setState(() => _error = '画面连接中断：$err');
          }
        },
        onDone: () {
          if (mounted && generation == _generation) {
            setState(() => _info = '画面连接已关闭');
          }
        },
      );
    } on Object catch (err) {
      if (mounted && generation == _generation) {
        setState(() => _error = '无法连接画面通道：$err');
      }
    }
  }

  void _onVideoMessage(List<int> message, int generation) {
    final bytes = message is Uint8List ? message : Uint8List.fromList(message);
    _frames++;
    _fpsWindowFrames++;
    _bytesWindow += bytes.length;
    // 新协议：`MRGB` + u32 宽 + u32 高（大端）+ RGBA；旧版守护进程发 JPEG，保留兼容。
    final isRaw = bytes.length >= 12 &&
        bytes[0] == 0x4D &&
        bytes[1] == 0x52 &&
        bytes[2] == 0x47 &&
        bytes[3] == 0x42;
    if (isRaw) {
      _rawFrames = true;
      final width = ByteData.sublistView(bytes, 4, 8).getUint32(0);
      final height = ByteData.sublistView(bytes, 8, 12).getUint32(0);
      _frameWidth = width;
      _frameHeight = height;
      _pendingRawWidth = width;
      _pendingRawHeight = height;
      _pendingFrame = Uint8List.sublistView(bytes, 12);
    } else {
      final size = _jpegSize(bytes);
      _pendingRawWidth = null;
      _pendingRawHeight = null;
      if (size != null) {
        _frameWidth = size.$1;
        _frameHeight = size.$2;
      }
      _pendingFrame = bytes;
    }
    if (!_decoding) {
      unawaited(_drainDecode(generation));
    }
  }

  /// 始终只解码最新一帧：解码期间到达的旧帧被直接丢弃，避免延迟越积越大。
  Future<void> _drainDecode(int generation) async {
    if (_decoding) {
      return;
    }
    _decoding = true;
    try {
      while (true) {
        final bytes = _pendingFrame;
        if (bytes == null) {
          break;
        }
        final rawWidth = _pendingRawWidth;
        final rawHeight = _pendingRawHeight;
        _pendingFrame = null;
        _pendingRawWidth = null;
        _pendingRawHeight = null;
        final stopwatch = Stopwatch()..start();
        ui.Image? decoded;
        try {
          if (rawWidth != null && rawHeight != null) {
            decoded = await _decodeRaw(bytes, rawWidth, rawHeight);
          } else {
            final codec = await ui.instantiateImageCodec(bytes);
            final frameInfo = await codec.getNextFrame();
            codec.dispose();
            decoded = frameInfo.image;
          }
        } on Object {
          decoded = null;
        }
        stopwatch.stop();
        if (!mounted || generation != _generation) {
          decoded?.dispose();
          break;
        }
        if (decoded == null) {
          continue;
        }
        _decodeWindowMs += stopwatch.elapsedMilliseconds;
        _decodeWindowFrames++;
        // 解码期间又来了新帧：不展示这一帧，直接继续处理最新帧。
        if (_pendingFrame != null) {
          decoded.dispose();
          continue;
        }
        final old = _image;
        setState(() {
          _image = decoded;
          _error = null;
        });
        if (old != null) {
          WidgetsBinding.instance.addPostFrameCallback((_) => old.dispose());
        }
      }
    } finally {
      _decoding = false;
    }
    if (_pendingFrame != null && mounted && generation == _generation) {
      unawaited(_drainDecode(generation));
    }
  }

  Future<void> _closeTransport() async {
    await _subscription?.cancel();
    _subscription = null;
    final socket = _socket;
    _socket = null;
    await socket?.close();
  }

  Future<void> _applyParams(StreamParams params) async {
    if (params.width == _params.width &&
        params.height == _params.height &&
        params.fps == _params.fps &&
        params.bitrateKbps == _params.bitrateKbps) {
      return;
    }
    ++_generation;
    await _closeTransport();
    try {
      await widget.api.stream(false);
    } on Object catch (_) {
      // 旧流可能已不存在，忽略停止失败。
    }
    if (!mounted) {
      return;
    }
    final old = _image;
    setState(() {
      _params = params;
      _image = null;
      _pendingFrame = null;
      _pendingRawWidth = null;
      _pendingRawHeight = null;
      _frames = 0;
      _frameWidth = null;
      _frameHeight = null;
      _error = null;
      _info = '正在向对端请求画面…';
      _fpsWindowFrames = 0;
      _bytesWindow = 0;
      _decodeWindowMs = 0;
      _decodeWindowFrames = 0;
      _recvFps = 0;
      _kbps = 0;
      _rawFrames = false;
      _avgDecodeMs = 0;
    });
    if (old != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) => old.dispose());
    }
    await _start();
  }

  Future<void> _openParamsDialog() async {
    var pending = _params;
    final applied = await showDialog<StreamParams>(
      context: context,
      builder: (dialogContext) {
        return StatefulBuilder(
          builder: (context, setDialogState) {
            return AlertDialog(
              backgroundColor: MeshColors.surface,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(18),
              ),
              title: const Text('串流参数'),
              content: SizedBox(
                width: 360,
                child: StreamParamsPanel(
                  value: pending,
                  onChanged: (value) => setDialogState(() => pending = value),
                ),
              ),
              actions: [
                SoftSecondaryButton(
                  label: '取消',
                  small: true,
                  onPressed: () => Navigator.of(dialogContext).pop(),
                ),
                SoftPrimaryButton(
                  key: const ValueKey('apply-stream-params'),
                  label: '应用',
                  small: true,
                  onPressed: () => Navigator.of(dialogContext).pop(pending),
                ),
              ],
            );
          },
        );
      },
    );
    if (!mounted) {
      return;
    }
    _focusNode.requestFocus();
    if (applied == null) {
      return;
    }
    await _applyParams(applied);
  }

  @override
  void dispose() {
    _generation++;
    _statsTimer?.cancel();
    _chromeTimer?.cancel();
    _moveTimer?.cancel();
    _focusNode.dispose();
    _subscription?.cancel();
    _socket?.close();
    _image?.dispose();
    widget.api.stream(false).catchError((Object _) {});
    super.dispose();
  }

  void _sendEvent(Map<String, dynamic> event) {
    _sendQueue = _sendQueue.then((_) async {
      try {
        await widget.api.forwardInput(event);
      } on Object {
        _notifyForwardError();
      }
    });
  }

  void _notifyForwardError() {
    if (_forwardErrorShown || !mounted) {
      return;
    }
    _forwardErrorShown = true;
    setState(() => _info = '键鼠转发失败：需要本机服务与对端之间存在活动会话');
  }

  void _flushMove() {
    _moveTimer?.cancel();
    _moveTimer = null;
    final dx = _moveDx;
    final dy = _moveDy;
    _moveDx = 0;
    _moveDy = 0;
    if (dx == 0 && dy == 0) {
      return;
    }
    _sendEvent({
      'type': 'input.pointer',
      'dx': dx,
      'dy': dy,
      'absolute': false,
    });
  }

  /// 本地窗口的位移按“对端像素/本地像素”换算成对端指针位移，约 60Hz 合并发送。
  void _queueMove(double dx, double dy, double scale) {
    if (dx == 0 && dy == 0) {
      return;
    }
    _moveDx += dx * scale;
    _moveDy += dy * scale;
    _moveTimer ??= Timer(const Duration(milliseconds: 16), _flushMove);
  }

  void _sendButton(String button, bool pressed) {
    _flushMove();
    _sendEvent({'type': 'input.button', 'button': button, 'pressed': pressed});
  }

  static const Map<int, String> _buttonBits = {
    kPrimaryButton: 'left',
    kSecondaryButton: 'right',
    kMiddleMouseButton: 'middle',
    kBackMouseButton: 'back',
    kForwardMouseButton: 'forward',
  };

  void _handleButtons(PointerEvent event) {
    final changed = event.buttons ^ _lastButtons;
    _lastButtons = event.buttons;
    for (final entry in _buttonBits.entries) {
      if (changed & entry.key != 0) {
        _sendButton(entry.value, event.buttons & entry.key != 0);
      }
    }
  }

  /// Flutter：scrollDelta.dy > 0 表示向下滚；协议 dy > 0 表示向上滚。
  void _queueWheel(double dxPx, double dyPx) {
    _wheelDx += dxPx;
    _wheelDy -= dyPx;
    _flushWheel();
  }

  void _flushWheel() {
    const notch = 53.0;
    final nx = (_wheelDx / notch).truncate();
    final ny = (_wheelDy / notch).truncate();
    if (nx == 0 && ny == 0) {
      return;
    }
    _wheelDx -= nx * notch;
    _wheelDy -= ny * notch;
    _sendEvent({
      'type': 'input.wheel',
      'dx': nx.toDouble(),
      'dy': ny.toDouble(),
    });
  }

  KeyEventResult _handleKey(FocusNode node, KeyEvent event) {
    if (event is KeyRepeatEvent) {
      return KeyEventResult.handled;
    }
    if (event is! KeyDownEvent && event is! KeyUpEvent) {
      return KeyEventResult.ignored;
    }
    final logicalKey = event.logicalKey;
    if (logicalKey == LogicalKeyboardKey.f11) {
      if (event is KeyDownEvent) {
        _toggleFullscreen();
      }
      return KeyEventResult.handled;
    }
    if (logicalKey == LogicalKeyboardKey.escape && _fullscreen) {
      if (event is KeyDownEvent) {
        _toggleFullscreen();
      }
      return KeyEventResult.handled;
    }
    final code = evdevFromHidUsage(event.physicalKey.usbHidUsage);
    if (code == null) {
      return KeyEventResult.ignored;
    }
    _flushMove();
    _sendEvent({
      'type': 'input.key',
      'code': 'evdev:$code',
      'pressed': event is KeyDownEvent,
    });
    return KeyEventResult.handled;
  }

  void _toggleFullscreen() {
    final next = !_fullscreen;
    if (mounted) {
      setState(() {
        _fullscreen = next;
        _chromeVisible = true;
      });
    }
    if (_isStandalone) {
      unawaited(windowManager.setFullScreen(next).catchError((Object _) {}));
    }
    if (next) {
      _noteActivity();
    } else {
      _chromeTimer?.cancel();
    }
    _focusNode.requestFocus();
  }

  /// 全屏时鼠标/键盘有操作就显示顶栏，静止 2.5 秒后自动隐藏。
  void _noteActivity() {
    if (!_fullscreen) {
      return;
    }
    _chromeTimer?.cancel();
    if (!_chromeVisible) {
      setState(() => _chromeVisible = true);
    }
    _chromeTimer = Timer(const Duration(milliseconds: 2500), () {
      if (mounted && _fullscreen) {
        setState(() => _chromeVisible = false);
      }
    });
  }

  double _pixelScale(Size view) {
    final fw = _frameWidth?.toDouble();
    final fh = _frameHeight?.toDouble();
    if (fw == null || fh == null || fw <= 0 || fh <= 0) {
      return 1;
    }
    if (view.width <= 0 || view.height <= 0) {
      return 1;
    }
    final factor = math.min(view.width / fw, view.height / fh);
    return factor <= 0 ? 1 : 1 / factor;
  }

  /// 把原始 RGBA 像素直接交给 Flutter 引擎生成图像（不经过 JPEG 编解码）。
  Future<ui.Image> _decodeRaw(Uint8List pixels, int width, int height) {
    final completer = Completer<ui.Image>();
    ui.decodeImageFromPixels(
      pixels,
      width,
      height,
      ui.PixelFormat.rgba8888,
      completer.complete,
    );
    return completer.future;
  }

  /// 从 JPEG 字节里读出实际画面尺寸（SOF 段），解析失败返回 null。
  (int, int)? _jpegSize(Uint8List bytes) {
    if (bytes.length < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8) {
      return null;
    }
    var index = 2;
    while (index + 8 < bytes.length) {
      if (bytes[index] != 0xFF) {
        index++;
        continue;
      }
      final marker = bytes[index + 1];
      if (marker == 0xD8 || marker == 0x01 || (marker >= 0xD0 && marker <= 0xD7)) {
        index += 2;
        continue;
      }
      if (marker == 0xD9 || marker == 0xDA) {
        break;
      }
      final length = (bytes[index + 2] << 8) | bytes[index + 3];
      if (length < 2) {
        break;
      }
      final isSof = marker >= 0xC0 &&
          marker <= 0xCF &&
          marker != 0xC4 &&
          marker != 0xC8 &&
          marker != 0xCC;
      if (isSof) {
        final height = (bytes[index + 5] << 8) | bytes[index + 6];
        final width = (bytes[index + 7] << 8) | bytes[index + 8];
        return (width, height);
      }
      index += 2 + length;
    }
    return null;
  }

  String get _statusText {
    final actual = (_frameWidth != null && _frameHeight != null)
        ? ' · 实际 $_frameWidth×$_frameHeight'
        : '';
    final frames = _frames > 0 ? ' · 已接收 $_frames 帧' : '';
    return '${_params.summary}$actual$frames';
  }

  String get _statsText {
    if (_frames == 0) {
      return '';
    }
    final rate = _rawFrames
        ? ''
        : (_kbps >= 1000
            ? ' · ${(_kbps / 1000).toStringAsFixed(1)} Mbps'
            : ' · $_kbps kbps');
    return '$_recvFps fps$rate · 解码 ${_avgDecodeMs.toStringAsFixed(1)} ms';
  }

  /// 所选分辨率未被对端应用时给出明确提示（通常是对端 meshd 还是旧版本）。
  String? get _mismatchWarning {
    final width = _params.width;
    final height = _params.height;
    final actualWidth = _frameWidth;
    final actualHeight = _frameHeight;
    if (width == null ||
        height == null ||
        actualWidth == null ||
        actualHeight == null) {
      return null;
    }
    if (actualWidth == width && actualHeight == height) {
      return null;
    }
    return '对端实际输出 $actualWidth×$actualHeight，未应用所选 $width×$height：'
        '请更新并重启对端 MeshDesk 服务';
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    if (_fullscreen) {
      return Scaffold(
        backgroundColor: Colors.black,
        body: Stack(
          children: [
            Positioned.fill(child: _buildVideoArea(theme, fullscreen: true)),
            Positioned(
              left: 0,
              top: 0,
              right: 0,
              child: _fullscreenChrome(
                child: SafeArea(
                  bottom: false,
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(10, 8, 10, 0),
                    child: Row(
                      children: [
                        _OverlayIconButton(
                          icon: Icons.close_rounded,
                          tooltip: '关闭画面',
                          onPressed:
                              widget.onClose ?? () => Navigator.of(context).pop(),
                        ),
                        const SizedBox(width: 10),
                        Expanded(
                          child: Text(
                            '${widget.peerName} · 对端画面',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.titleMedium?.copyWith(
                              color: Colors.white,
                            ),
                          ),
                        ),
                        _OverlayIconButton(
                          key: const ValueKey('stream-params'),
                          icon: Icons.tune_rounded,
                          tooltip: '串流参数',
                          onPressed: _openParamsDialog,
                        ),
                        const SizedBox(width: 6),
                        _OverlayIconButton(
                          key: const ValueKey('stream-fullscreen'),
                          icon: Icons.fullscreen_exit_rounded,
                          tooltip: '退出全屏（F11 / Esc）',
                          onPressed: _toggleFullscreen,
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              child: _fullscreenChrome(
                child: SafeArea(
                  top: false,
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        if (_mismatchWarning != null)
                          Text(
                            _mismatchWarning!,
                            textAlign: TextAlign.center,
                            style: theme.textTheme.bodySmall?.copyWith(
                              color: const Color(0xFFFF8A8A),
                            ),
                          ),
                        if (_error != null)
                          Text(
                            _error!,
                            textAlign: TextAlign.center,
                            style: theme.textTheme.bodySmall?.copyWith(
                              color: const Color(0xFFFF8A8A),
                            ),
                          ),
                        Text(
                          _statsText.isEmpty
                              ? 'F11 或 Esc 退出全屏'
                              : '$_statsText · F11 / Esc 退出全屏',
                          textAlign: TextAlign.center,
                          style: theme.textTheme.bodySmall?.copyWith(
                            color: const Color(0xCCEDF0F5),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
      );
    }
    return Scaffold(
      backgroundColor: MeshColors.bg,
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
          child: Column(
            children: [
              Row(
                children: [
                  SoftIconButton(
                    icon: widget.onClose == null
                        ? Icons.arrow_back_rounded
                        : Icons.close_rounded,
                    tooltip: widget.onClose == null ? '返回' : '关闭窗口',
                    onPressed:
                        widget.onClose ?? () => Navigator.of(context).pop(),
                  ),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Text('对端画面', style: theme.textTheme.titleLarge),
                  ),
                  SoftIconButton(
                    key: const ValueKey('stream-fullscreen'),
                    icon: Icons.fullscreen_rounded,
                    tooltip: '全屏（F11）',
                    onPressed: _toggleFullscreen,
                  ),
                  const SizedBox(width: 6),
                  SoftIconButton(
                    key: const ValueKey('stream-params'),
                    icon: Icons.tune_rounded,
                    tooltip: '串流参数',
                    onPressed: _openParamsDialog,
                  ),
                ],
              ),
              const SizedBox(height: 14),
              Expanded(child: _buildVideoArea(theme, fullscreen: false)),
              const SizedBox(height: 12),
              Text(
                _statusText,
                textAlign: TextAlign.center,
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 2),
              Text(
                _statsText.isEmpty ? _info : '$_statsText · $_info',
                textAlign: TextAlign.center,
                style: theme.textTheme.bodySmall,
              ),
              if (_mismatchWarning != null) ...[
                const SizedBox(height: 4),
                Text(
                  _mismatchWarning!,
                  textAlign: TextAlign.center,
                  style: theme.textTheme.bodySmall?.copyWith(
                    color: MeshColors.danger,
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }

  Widget _fullscreenChrome({required Widget child}) {
    return IgnorePointer(
      ignoring: !_chromeVisible,
      child: AnimatedOpacity(
        opacity: _chromeVisible ? 1 : 0,
        duration: const Duration(milliseconds: 180),
        child: MouseRegion(
          onHover: (_) => _noteActivity(),
          child: child,
        ),
      ),
    );
  }

  Widget _buildVideoArea(ThemeData theme, {required bool fullscreen}) {
    return Focus(
      focusNode: _focusNode,
      autofocus: true,
      onKeyEvent: _handleKey,
      child: LayoutBuilder(
        builder: (context, constraints) {
          final scale = _pixelScale(constraints.biggest);
          Widget surface = Listener(
            behavior: HitTestBehavior.opaque,
            onPointerHover: (e) {
              _noteActivity();
              _queueMove(e.delta.dx, e.delta.dy, scale);
            },
            onPointerMove: (e) {
              _noteActivity();
              _queueMove(e.delta.dx, e.delta.dy, scale);
              _handleButtons(e);
            },
            onPointerDown: (e) {
              _noteActivity();
              _focusNode.requestFocus();
              _handleButtons(e);
            },
            onPointerUp: (e) {
              _noteActivity();
              _handleButtons(e);
            },
            onPointerCancel: _handleButtons,
            onPointerSignal: (e) {
              _noteActivity();
              if (e is PointerScrollEvent) {
                _queueWheel(e.scrollDelta.dx, e.scrollDelta.dy);
              }
            },
            child: _videoSurface(theme, fullscreen: fullscreen),
          );
          if (fullscreen) {
            surface = ColoredBox(color: Colors.black, child: surface);
          } else {
            surface = ClipRRect(
              borderRadius: BorderRadius.circular(18),
              child: surface,
            );
          }
          return surface;
        },
      ),
    );
  }

  Widget _videoSurface(ThemeData theme, {required bool fullscreen}) {
    final error = _error;
    final image = _image;
    final size = (_frameWidth != null && _frameHeight != null)
        ? '$_frameWidth×$_frameHeight'
        : '对端桌面';
    return Container(
      decoration: fullscreen
          ? null
          : BoxDecoration(
              color: MeshColors.screen,
              borderRadius: BorderRadius.circular(18),
              boxShadow: MeshShadow.raised,
            ),
      child: Stack(
        children: [
          Positioned.fill(
            child: error != null
                ? Center(
                    child: Padding(
                      padding: const EdgeInsets.all(24),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          const Icon(
                            Icons.error_outline_rounded,
                            size: 48,
                            color: Color(0xFF7F8BA0),
                          ),
                          const SizedBox(height: 12),
                          Text(
                            error,
                            textAlign: TextAlign.center,
                            style: theme.textTheme.bodyMedium?.copyWith(
                              color: const Color(0xFFD6DCE6),
                            ),
                          ),
                        ],
                      ),
                    ),
                  )
                : image == null
                ? Center(
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        const Icon(
                          Icons.desktop_windows_outlined,
                          size: 44,
                          color: Color(0xFF7F8BA0),
                        ),
                        const SizedBox(height: 10),
                        Text(
                          '等待第一帧...',
                          style: theme.textTheme.bodyMedium?.copyWith(
                            color: const Color(0xFF9AA6B8),
                          ),
                        ),
                      ],
                    ),
                  )
                : RawImage(
                    image: image,
                    fit: BoxFit.contain,
                    filterQuality: FilterQuality.low,
                  ),
          ),
          if (!fullscreen)
            Positioned(
              left: 12,
              top: 12,
              child: Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 10,
                  vertical: 5,
                ),
                decoration: BoxDecoration(
                  color: const Color(0x99232934),
                  borderRadius: BorderRadius.circular(999),
                ),
                child: Text(
                  '${widget.peerName} · $size',
                  style: theme.textTheme.labelSmall?.copyWith(
                    color: const Color(0xFFEDF0F5),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

/// 全屏时叠在画面上的深色小按钮，鼠标操作后出现、静止后随顶栏一起隐藏。
class _OverlayIconButton extends StatelessWidget {
  const _OverlayIconButton({
    super.key,
    required this.icon,
    required this.tooltip,
    required this.onPressed,
  });

  final IconData icon;
  final String tooltip;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: tooltip,
      child: Material(
        color: const Color(0x99232934),
        shape: const CircleBorder(),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onPressed,
          child: Padding(
            padding: const EdgeInsets.all(10),
            child: Icon(icon, size: 20, color: const Color(0xFFEDF0F5)),
          ),
        ),
      ),
    );
  }
}
