import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:window_manager/window_manager.dart';

import 'api.dart';
import 'stream_params.dart';
import 'stream_viewer.dart';
import 'theme.dart';

const _viewerFlag = '--viewer';

/// 画面查看进程的启动参数。
class ViewerArguments {
  const ViewerArguments({
    this.peerName = '对端',
    this.params = const StreamParams(),
  });

  final String peerName;
  final StreamParams params;
}

/// 是否由主界面以「独立画面窗口」模式拉起。
bool isViewerInvocation(List<String> args) => args.contains(_viewerFlag);

ViewerArguments parseViewerArguments(List<String> args) {
  var peerName = '对端';
  int? width;
  int? height;
  var fps = 30;
  var bitrateKbps = 8000;
  for (final arg in args) {
    if (arg.startsWith('--peer=')) {
      final decoded = Uri.decodeComponent(arg.substring('--peer='.length));
      if (decoded.isNotEmpty) {
        peerName = decoded;
      }
    } else if (arg.startsWith('--resolution=')) {
      final parts = arg.substring('--resolution='.length).split('x');
      if (parts.length == 2) {
        width = int.tryParse(parts[0]);
        height = int.tryParse(parts[1]);
      }
    } else if (arg.startsWith('--fps=')) {
      fps = int.tryParse(arg.substring('--fps='.length)) ?? fps;
    } else if (arg.startsWith('--bitrate=')) {
      bitrateKbps =
          int.tryParse(arg.substring('--bitrate='.length)) ?? bitrateKbps;
    }
  }
  return ViewerArguments(
    peerName: peerName,
    params: StreamParams(
      width: width,
      height: height,
      fps: fps,
      bitrateKbps: bitrateKbps,
    ),
  );
}

/// 以独立进程/窗口打开对端画面。同一可执行文件带 `--viewer` 重新进入，
/// 这样画面窗口有独立的标题栏、尺寸和关闭按钮，不占用主界面。
Future<void> openViewerWindow({
  required StreamParams params,
  String peerName = '对端',
}) async {
  final args = <String>[
    _viewerFlag,
    '--peer=${Uri.encodeComponent(peerName)}',
    if (params.width != null && params.height != null)
      '--resolution=${params.width}x${params.height}',
    '--fps=${params.fps}',
    '--bitrate=${params.bitrateKbps}',
  ];
  final process = await Process.start(
    Platform.resolvedExecutable,
    args,
    mode: ProcessStartMode.normal,
  );
  _viewerProcesses.add(process);
  unawaited(
    process.exitCode.then((_) {
      _viewerProcesses.remove(process);
    }),
  );
}

final Set<Process> _viewerProcesses = {};

/// 主程序退出时一并关闭已经打开的画面窗口。
Future<void> closeViewerWindows() async {
  for (final process in _viewerProcesses.toList()) {
    process.kill();
  }
  _viewerProcesses.clear();
}

/// 独立画面窗口入口。
Future<void> runViewerWindow(List<String> args) async {
  final config = parseViewerArguments(args);
  WidgetsFlutterBinding.ensureInitialized();
  await windowManager.ensureInitialized();

  MeshDeskApi? api;
  String? error;
  try {
    final token = await MeshDeskApi.readToken();
    api = MeshDeskApi(token: token);
  } on ApiException catch (err) {
    error = err.message;
  }

  const options = WindowOptions(
    size: Size(1120, 700),
    minimumSize: Size(640, 420),
    center: true,
    title: 'MeshDesk 画面',
    backgroundColor: MeshColors.bg,
    skipTaskbar: false,
  );
  await windowManager.waitUntilReadyToShow(options, () async {
    await windowManager.setTitle('MeshDesk 画面 · ${config.peerName}');
    await windowManager.show();
    await windowManager.focus();
  });
  await windowManager.setPreventClose(true);
  windowManager.addListener(_ViewerWindowListener());

  runApp(_ViewerApp(config: config, api: api, error: error));
}

class _ViewerWindowListener with WindowListener {
  @override
  void onWindowClose() {
    unawaited(_quit());
  }

  static Future<void> _quit() async {
    await windowManager.destroy();
    exit(0);
  }
}

class _ViewerApp extends StatelessWidget {
  const _ViewerApp({required this.config, this.api, this.error});

  final ViewerArguments config;
  final MeshDeskApi? api;
  final String? error;

  @override
  Widget build(BuildContext context) {
    final api = this.api;
    return MaterialApp(
      title: 'MeshDesk 画面',
      debugShowCheckedModeBanner: false,
      theme: buildMeshTheme(),
      home: api == null
          ? _ViewerErrorPage(message: error ?? '本机服务未启动')
          : StreamViewerPage(
              api: api,
              params: config.params,
              peerName: config.peerName,
              onClose: () {
                unawaited(_ViewerWindowListener._quit());
              },
            ),
    );
  }
}

class _ViewerErrorPage extends StatelessWidget {
  const _ViewerErrorPage({required this.message});

  final String message;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Scaffold(
      backgroundColor: MeshColors.bg,
      body: Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: SoftCard(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(
                  Icons.desktop_windows_outlined,
                  size: 40,
                  color: MeshColors.muted,
                ),
                const SizedBox(height: 12),
                Text('无法打开对端画面', style: theme.textTheme.titleMedium),
                const SizedBox(height: 8),
                Text(
                  message,
                  textAlign: TextAlign.center,
                  style: theme.textTheme.bodySmall,
                ),
                const SizedBox(height: 6),
                Text(
                  '请先在主界面启动本机服务，再重新打开画面窗口。',
                  textAlign: TextAlign.center,
                  style: theme.textTheme.bodySmall,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
