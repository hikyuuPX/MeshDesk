import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';

import 'api.dart';

/// 对端画面查看器：进入时请求串流，退出时停止；通过本地 WebSocket 接收 JPEG 帧。
class StreamViewerPage extends StatefulWidget {
  const StreamViewerPage({super.key, required this.api});

  final MeshDeskApi api;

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

  @override
  void initState() {
    super.initState();
    _start();
  }

  Future<void> _start() async {
    try {
      await widget.api.stream(true);
    } on ApiException catch (err) {
      if (mounted) {
        setState(() {
          _error = err.message;
          _info = '无法开始串流';
        });
      }
      return;
    }
    try {
      final socket = await widget.api.videoSocket();
      if (!mounted) {
        socket.close();
        return;
      }
      _socket = socket;
      _subscription = socket.listen(
        (message) {
          if (message is List<int> && mounted) {
            setState(() {
              _frame = Uint8List.fromList(message);
              _frames++;
              _info = '已接收 $_frames 帧';
              _error = null;
            });
          }
        },
        onError: (Object err) {
          if (mounted) {
            setState(() => _error = '画面连接中断：$err');
          }
        },
        onDone: () {
          if (mounted) {
            setState(() => _info = '画面连接已关闭');
          }
        },
      );
    } on Object catch (err) {
      if (mounted) {
        setState(() => _error = '无法连接画面通道：$err');
      }
    }
  }

  @override
  void dispose() {
    _subscription?.cancel();
    _socket?.close();
    widget.api.stream(false).catchError((Object _) {});
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final frame = _frame;
    final error = _error;
    return Scaffold(
      appBar: AppBar(title: const Text('对端画面')),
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
            Text(_info, style: theme.textTheme.bodySmall),
          ],
        ),
      ),
    );
  }
}
