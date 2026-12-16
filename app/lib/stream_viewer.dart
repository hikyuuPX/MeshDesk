import 'dart:async';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'api.dart';
import 'input_map.dart';
import 'stream_params.dart';
import 'theme.dart';

/// 对端画面查看器：进入时请求串流，退出时停止；通过本地 WebSocket 接收 JPEG 帧。
/// 运行中可通过工具栏的“参数”按钮调整分辨率/帧率/码率并重新开始串流。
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
  Uint8List? _frame;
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

  @override
  void initState() {
    super.initState();
    _params = widget.params;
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
            final bytes = Uint8List.fromList(message);
            final size = _jpegSize(bytes);
            setState(() {
              _frame = bytes;
              _frames++;
              _frameWidth = size?.$1;
              _frameHeight = size?.$2;
              _error = null;
            });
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
    setState(() {
      _params = params;
      _frame = null;
      _frames = 0;
      _frameWidth = null;
      _frameHeight = null;
      _error = null;
      _info = '正在向对端请求画面…';
    });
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
    if (applied == null || !mounted) {
      return;
    }
    await _applyParams(applied);
  }

  @override
  void dispose() {
    _generation++;
    _moveTimer?.cancel();
    _focusNode.dispose();
    _subscription?.cancel();
    _socket?.close();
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
    final frame = _frame;
    final error = _error;
    final size = (_frameWidth != null && _frameHeight != null)
        ? '$_frameWidth×$_frameHeight'
        : '对端桌面';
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
                    key: const ValueKey('stream-params'),
                    icon: Icons.tune_rounded,
                    tooltip: '串流参数',
                    onPressed: _openParamsDialog,
                  ),
                ],
              ),
              const SizedBox(height: 14),
              Expanded(
                child: Focus(
                  focusNode: _focusNode,
                  autofocus: true,
                  onKeyEvent: _handleKey,
                  child: LayoutBuilder(
                    builder: (context, constraints) {
                      final scale = _pixelScale(constraints.biggest);
                      return Listener(
                        behavior: HitTestBehavior.opaque,
                        onPointerHover: (e) =>
                            _queueMove(e.delta.dx, e.delta.dy, scale),
                        onPointerMove: (e) {
                          _queueMove(e.delta.dx, e.delta.dy, scale);
                          _handleButtons(e);
                        },
                        onPointerDown: (e) {
                          _focusNode.requestFocus();
                          _handleButtons(e);
                        },
                        onPointerUp: _handleButtons,
                        onPointerCancel: _handleButtons,
                        onPointerSignal: (e) {
                          if (e is PointerScrollEvent) {
                            _queueWheel(e.scrollDelta.dx, e.scrollDelta.dy);
                          }
                        },
                        child: ClipRRect(
                  borderRadius: BorderRadius.circular(18),
                  child: Container(
                    decoration: BoxDecoration(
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
                                          style: theme.textTheme.bodyMedium
                                              ?.copyWith(
                                                color: const Color(0xFFD6DCE6),
                                              ),
                                        ),
                                      ],
                                    ),
                                  ),
                                )
                              : frame == null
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
                                        style: theme.textTheme.bodyMedium
                                            ?.copyWith(
                                              color: const Color(0xFF9AA6B8),
                                            ),
                                      ),
                                    ],
                                  ),
                                )
                              : Image.memory(
                                  frame,
                                  gaplessPlayback: true,
                                  fit: BoxFit.contain,
                                ),
                        ),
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
                  ),
                ),
                      );
                    },
                  ),
                ),
              ),
              const SizedBox(height: 12),
              Text(
                _statusText,
                textAlign: TextAlign.center,
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 2),
              Text(
                _info,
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
}
