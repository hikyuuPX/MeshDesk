import 'dart:io';

import 'api.dart';

/// 界面管理本机守护进程时抛出的错误。
class DaemonException implements Exception {
  DaemonException(this.message);

  final String message;

  @override
  String toString() => message;
}

/// 查找、启动、停止本机 `meshd` 守护进程。
///
/// 客户端与服务端运行同一套桌面界面：界面负责拉起本机服务，用户不需要在终端里
/// 执行 `meshd serve`。
class DaemonController {
  DaemonController({
    this.baseUrl = defaultDaemonBaseUrl,
    this.binaryOverride,
    this.stateDir,
  });

  final String baseUrl;

  /// 测试或特殊部署时可显式指定 `meshd` 路径。
  final String? binaryOverride;

  /// 覆盖配置目录（对应 `MESHDESK_STATE_DIR`），主要给测试使用。
  final String? stateDir;

  /// 探测 `/healthz`：守护进程是否已在运行。
  Future<bool> isRunning() async {
    final client = HttpClient()..connectionTimeout = const Duration(milliseconds: 500);
    try {
      final request = await client.getUrl(Uri.parse('$baseUrl/healthz'));
      final response = await request.close().timeout(const Duration(seconds: 1));
      await response.drain<void>();
      return response.statusCode == 200;
    } catch (_) {
      return false;
    } finally {
      client.close(force: true);
    }
  }

  /// 找到本机 `meshd` 可执行文件；找不到返回 null。
  String? findDaemon() {
    final candidates = <String>[];
    final override = binaryOverride ?? Platform.environment['MESHD_BIN'];
    if (override != null && override.isNotEmpty) {
      candidates.add(override);
    }
    final sep = Platform.pathSeparator;
    final executable = Platform.isWindows ? 'meshd.exe' : 'meshd';
    final exeDir = File(Platform.resolvedExecutable).parent.path;
    // 应用包内（与服务一起分发）以及 macOS bundle 的 Resources 目录。
    candidates.add('$exeDir$sep$executable');
    if (Platform.isMacOS) {
      candidates.add('$exeDir/../Resources/$executable');
    }
    // 开发环境：可执行文件位于 app/build/linux/x64/<mode>/bundle/，向上找仓库 target。
    var dir = Directory(exeDir);
    for (var i = 0; i < 8; i++) {
      candidates.add('${dir.path}/target/release/$executable');
      candidates.add('${dir.path}/target/debug/$executable');
      final parent = dir.parent;
      if (parent.path == dir.path) {
        break;
      }
      dir = parent;
    }
    final home = Platform.environment['HOME'];
    if (home != null && home.isNotEmpty) {
      candidates.add('$home/.local/bin/meshdesk/$executable');
      candidates.add('$home/.local/bin/$executable');
    }
    if (Platform.isLinux) {
      candidates.add('/usr/local/bin/$executable');
      candidates.add('/usr/bin/$executable');
    }
    final pathEnv = Platform.environment['PATH'] ?? '';
    final separator = Platform.isWindows ? ';' : ':';
    for (final entry in pathEnv.split(separator)) {
      if (entry.isEmpty) {
        continue;
      }
      candidates.add('$entry$sep$executable');
    }
    for (final candidate in candidates) {
      if (File(candidate).existsSync()) {
        return candidate;
      }
    }
    return null;
  }

  /// 确保守护进程运行：已运行直接返回 `false`；由本界面启动则返回 `true`。
  Future<bool> ensureRunning() async {
    if (await isRunning()) {
      return false;
    }
    final binary = findDaemon();
    if (binary == null) {
      throw DaemonException(
        '找不到本机服务程序 meshd。请确认应用包内包含 meshd，'
        '或通过 MESHD_BIN 指定它的路径。',
      );
    }
    final env = <String, String>{};
    if (stateDir != null) {
      env['MESHDESK_STATE_DIR'] = stateDir!;
    }
    await Process.start(
      binary,
      const ['serve'],
      mode: ProcessStartMode.detached,
      environment: env,
    );
    for (var i = 0; i < 40; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 200));
      if (await isRunning()) {
        return true;
      }
    }
    throw DaemonException('已尝试启动本机服务（$binary），但 8 秒内没有就绪。');
  }

  /// 请求守护进程退出，并等待它真正停止。
  Future<void> stop(MeshDeskApi api) async {
    try {
      await api.shutdown();
    } on ApiException {
      // 服务可能已经退出，下面继续等待健康检查失败即可。
    }
    for (var i = 0; i < 25; i++) {
      if (!await isRunning()) {
        return;
      }
      await Future<void>.delayed(const Duration(milliseconds: 200));
    }
  }
}
