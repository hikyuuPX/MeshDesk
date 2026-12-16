import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:window_manager/window_manager.dart';

import 'home_page.dart';
import 'theme.dart';
import 'tray.dart';
import 'viewer_window.dart';

Future<void> main(List<String> args) async {
  if (isViewerInvocation(args)) {
    await runViewerWindow(args);
    return;
  }
  WidgetsFlutterBinding.ensureInitialized();
  await windowManager.ensureInitialized();

  final tray = MeshTray(
    onShow: () async {
      await windowManager.show();
      await windowManager.focus();
    },
    onQuit: () async {
      try {
        await closeViewerWindows();
        await windowManager.destroy();
      } on Object {
        // 窗口已不存在时仍然要退出进程。
      }
      exit(0);
    },
  );
  await tray.start();

  const options = WindowOptions(
    size: Size(420, 760),
    minimumSize: Size(380, 620),
    center: true,
    title: 'MeshDesk',
    backgroundColor: MeshColors.bg,
    skipTaskbar: false,
  );
  await windowManager.waitUntilReadyToShow(options, () async {
    await windowManager.show();
    await windowManager.focus();
  });
  await windowManager.setPreventClose(true);
  windowManager.addListener(_WindowListener(tray));

  runApp(const MeshDeskApp());
}

class _WindowListener with WindowListener {
  _WindowListener(this.tray);

  final MeshTray tray;

  @override
  void onWindowClose() {
    // 关闭窗口时隐藏到托盘，进程与后台服务继续运行；从托盘菜单退出。
    unawaited(windowManager.hide());
  }
}

class MeshDeskApp extends StatelessWidget {
  const MeshDeskApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'MeshDesk',
      debugShowCheckedModeBanner: false,
      theme: buildMeshTheme(),
      home: const HomePage(),
    );
  }
}
