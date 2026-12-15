import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';

import 'api.dart';
import 'stream_params.dart';

/// 对端画面查看器：进入时请求串流，退出时停止；通过本地 WebSocket 接收 JPEG 帧。
/// 运行中可通过工具栏的“参数”按钮调整分辨率/帧率/码率并重新开始串流。
class StreamViewerPage extends StatefulWidget {
  const StreamViewerPage({
    super.key,
    required this.api,
    this.params = const StreamParams(),
  });

  final MeshDeskApi api;
  final StreamParams params;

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
              title: const Text('串流参数'),
              content: SizedBox(
                width: 360,
                child: StreamParamsPanel(
                  value: pending,
                  onChanged: (value) => setDialogState(() => pending = value),
                ),
              ),
              actions: [
                TextButton(
                  onPressed: () => Navigator.of(dialogContext).pop(),
                  child: const Text('取消'),
                ),
                FilledButton(
                  key: const ValueKey('apply-stream-params'),
                  onPressed: () => Navigator.of(dialogContext).pop(pending),
                  child: const Text('应用'),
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
    _subscription?.cancel();
    _socket?.close();
    widget.api.stream(false).catchError((Object _) {});
    super.dispose();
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

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final frame = _frame;
    final error = _error;
    return Scaffold(
      appBar: AppBar(
        title: const Text('对端画面'),
        actions: [
          IconButton(
            key: const ValueKey('stream-params'),
            tooltip: '串流参数',
            onPressed: _openParamsDialog,
            icon: const Icon(Icons.tune),
          ),
        ],
      ),
      body: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          children: [
            Expanded(
              child: Center(
                child: error != null
                    ? Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Icon(Icons.error_outline,
                              size: 48, color: theme.colorScheme.error),
                          const SizedBox(height: 12),
                          Text(error, textAlign: TextAlign.center),
                        ],
                      )
                    : frame == null
                        ? const CircularProgressIndicator()
                        : Image.memory(
                            frame,
                            gaplessPlayback: true,
                            fit: BoxFit.contain,
                          ),
              ),
            ),
            const SizedBox(height: 8),
            Text(_statusText, style: theme.textTheme.bodySmall),
            const SizedBox(height: 2),
            Text(_info, style: theme.textTheme.bodySmall),
          ],
        ),
      ),
    );
  }
}
