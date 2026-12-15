import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';

import 'api.dart';
import 'daemon.dart';
import 'layout_editor.dart';
import 'stream_params.dart';
import 'stream_viewer.dart';

/// 主界面：守护进程状态、键鼠接管、设备与配对、布局、剪贴板。
class HomePage extends StatefulWidget {
  const HomePage({super.key, this.api, this.tokenPath, this.daemon});

  /// 测试时可注入；正常运行时由界面根据 token 文件创建。
  final MeshDeskApi? api;
  final String? tokenPath;

  /// 测试时可注入；正常运行时由界面负责启动/停止本机 meshd。
  final DaemonController? daemon;

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  MeshDeskApi? _api;
  String? _setupError;
  String? _offlineError;
  DaemonStatus? _status;
  List<PeerInfo> _devices = [];
  List<LayoutRect> _layout = [];
  PairingInfo? _pairing;
  bool _busy = false;
  bool _refreshing = false;
  bool _clipboardEdited = false;
  final TextEditingController _clipboardController = TextEditingController();
  Timer? _timer;
  late final DaemonController _daemon;

  @override
  void initState() {
    super.initState();
    _api = widget.api;
    _daemon = widget.daemon ?? DaemonController();
    _startup();
    _timer = Timer.periodic(const Duration(seconds: 3), (_) {
      _refresh(silent: true);
    });
  }

  @override
  void dispose() {
    _timer?.cancel();
    _clipboardController.dispose();
    if (widget.api == null) {
      _api?.close();
    }
    super.dispose();
  }

  Future<void> _startup() async {
    if (widget.api == null) {
      // 界面自己负责拉起本机服务，用户不需要再开终端。
      try {
        await _daemon.ensureRunning();
      } on DaemonException catch (err) {
        if (!mounted) {
          return;
        }
        setState(() => _setupError = err.message);
        return;
      }
      if (!mounted) {
        return;
      }
      if (_api == null) {
        try {
          final token = await MeshDeskApi.readToken(widget.tokenPath);
          if (!mounted) {
            return;
          }
          setState(() {
            _api = MeshDeskApi(token: token);
            _setupError = null;
          });
        } on ApiException catch (err) {
          if (!mounted) {
            return;
          }
          setState(() => _setupError = err.message);
          return;
        }
      } else {
        setState(() => _setupError = null);
      }
    }
    await _refresh();
  }

  Future<void> _startService() async {
    if (widget.api != null) {
      await _refresh();
      return;
    }
    if (_busy) {
      return;
    }
    setState(() => _busy = true);
    try {
      await _daemon.ensureRunning();
      await _startup();
    } on DaemonException catch (err) {
      if (mounted) {
        setState(() => _setupError = err.message);
      }
    } finally {
      if (mounted) {
        setState(() => _busy = false);
      }
    }
  }

  Future<void> _stopService() async {
    final api = _api;
    if (api == null || _busy) {
      return;
    }
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('停止本机服务？'),
        content: const Text('停止后本机服务会退出，界面将变为离线状态；可以再点「启动本机服务」重新拉起。'),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('取消'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('停止'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) {
      return;
    }
    setState(() => _busy = true);
    try {
      await _daemon.stop(api);
      if (!mounted) {
        return;
      }
      setState(() {
        _status = null;
        _devices = [];
        _layout = [];
        _pairing = null;
        _offlineError = '本机服务已停止';
      });
    } finally {
      if (mounted) {
        setState(() => _busy = false);
      }
    }
  }

  Future<void> _editLayout() async {
    final api = _api;
    final status = _status;
    if (api == null || status == null || _busy) {
      return;
    }
    if (status.capture.running) {
      _toast('请先停止键鼠接管再修改布局');
      return;
    }
    final edited = await showDialog<List<LayoutRect>>(
      context: context,
      builder: (context) => LayoutEditorDialog(
        layout: _layout,
        localId: status.device.id,
        localName: status.device.name,
        desktopSize: status.desktopSize,
        devices: _devices,
      ),
    );
    if (!mounted || edited == null) {
      return;
    }
    await _run(() async {
      final saved = await api.setLayout(edited);
      if (mounted) {
        setState(() => _layout = saved);
      }
    }, '布局已保存');
  }

  Future<void> _refresh({bool silent = false}) async {
    final api = _api;
    if (api == null || _refreshing) {
      return;
    }
    _refreshing = true;
    try {
      final results = await Future.wait<Object>([
        api.status(),
        api.devices(),
        api.layout(),
        api.pairingStatus(),
      ]);
      String? clipboard;
      try {
        clipboard = await api.clipboardGet();
      } on ApiException {
        clipboard = null;
      }
      if (!mounted) {
        return;
      }
      setState(() {
        _status = results[0] as DaemonStatus;
        _devices = results[1] as List<PeerInfo>;
        _layout = results[2] as List<LayoutRect>;
        _pairing = results[3] as PairingInfo;
        _offlineError = null;
        if (!_clipboardEdited) {
          _clipboardController.text = clipboard ?? '';
        }
      });
    } on ApiException catch (err) {
      if (!mounted) {
        return;
      }
      setState(() {
        _status = null;
        _devices = [];
        _pairing = null;
        if (!silent) {
          _offlineError = err.message;
        }
      });
    } finally {
      _refreshing = false;
    }
  }

  Future<void> _run(Future<void> Function() action, String okMessage) async {
    final api = _api;
    if (api == null || _busy) {
      return;
    }
    setState(() => _busy = true);
    try {
      await action();
      await _refresh();
      if (mounted) {
        _toast(okMessage);
      }
    } on ApiException catch (err) {
      if (mounted) {
        _toast(err.message);
      }
    } finally {
      if (mounted) {
        setState(() => _busy = false);
      }
    }
  }

  void _toast(String message) {
    final messenger = ScaffoldMessenger.of(context);
    messenger
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(message)));
  }

  Map<String, String> get _deviceNames {
    final names = <String, String>{};
    final status = _status;
    if (status != null) {
      names[status.device.id] = status.device.name;
    }
    for (final peer in _devices) {
      names[peer.id] = peer.name;
    }
    return names;
  }

  String _nameOf(String id) {
    if (id == 'local') {
      return '本机';
    }
    final names = _deviceNames;
    final name = names[id];
    if (name != null && name.isNotEmpty) {
      return name;
    }
    return id.length > 8 ? '${id.substring(0, 8)}…' : id;
  }

  Future<void> _showPairDialog(PeerInfo peer) async {
    final controller = TextEditingController();
    final code = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('与 ${peer.name} 配对'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text('在对端设备的界面「配对」区域生成 6 位配对码，然后在这里输入它。'),
            const SizedBox(height: 12),
            TextField(
              controller: controller,
              autofocus: true,
              keyboardType: TextInputType.number,
              maxLength: 6,
              decoration: const InputDecoration(
                labelText: '配对码',
                border: OutlineInputBorder(),
              ),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(),
            child: const Text('取消'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(controller.text),
            child: const Text('配对'),
          ),
        ],
      ),
    );
    controller.dispose();
    if (!mounted || code == null || code.trim().isEmpty) {
      return;
    }
    await _run(() => _api!.pair(peer.id, code.trim()), '已与 ${peer.name} 配对');
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final status = _status;
    return Scaffold(
      appBar: AppBar(
        title: const Text('MeshDesk'),
        actions: [
          if (_busy)
            const Padding(
              padding: EdgeInsets.symmetric(horizontal: 16),
              child: SizedBox(
                width: 18,
                height: 18,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
            )
          else
            IconButton(
              tooltip: '立即刷新',
              onPressed: _refresh,
              icon: const Icon(Icons.refresh),
            ),
        ],
      ),
      body: _setupError != null
          ? _SetupView(
              message: _setupError!,
              busy: _busy,
              onRetry: _startup,
              onStart: _startService,
            )
          : status == null
          ? _OfflineView(
              message: _offlineError,
              tokenPath: widget.tokenPath ?? MeshDeskApi.defaultTokenPath(),
              busy: _busy,
              onRetry: _startup,
              onStart: _startService,
            )
          : RefreshIndicator(
              onRefresh: _refresh,
              child: ListView(
                padding: const EdgeInsets.fromLTRB(16, 8, 16, 32),
                children: [
                  _StatusCard(
                    status: status,
                    sessionName: status.activeSession == null
                        ? null
                        : _nameOf(status.activeSession!),
                    onStop: (widget.api == null || widget.daemon != null)
                        ? _stopService
                        : null,
                  ),
                  const SizedBox(height: 12),
                  _CaptureCard(
                    status: status,
                    busy: _busy,
                    layoutPeers: _pairedLayoutPeers(status),
                    nameOf: _nameOf,
                    onToggle: () => _run(
                      () => _api!.setCapture(!status.capture.running),
                      status.capture.running ? '已交还键鼠给系统' : '已开始接管键鼠',
                    ),
                    onSwitch: (target) => _run(
                      () => _api!.switchTo(target),
                      '输入已切到 ${target == 'local' ? '本机' : _nameOf(target)}',
                    ),
                  ),
                  const SizedBox(height: 12),
                  _StreamCard(
                    hasSession: status.activeSession != null,
                    busy: _busy,
                    onOpen: (params) async {
                      final api = _api;
                      if (api == null) {
                        return;
                      }
                      await Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) =>
                              StreamViewerPage(api: api, params: params),
                        ),
                      );
                    },
                  ),
                  const SizedBox(height: 12),
                  _DevicesCard(
                    devices: _devices,
                    activeSession: status.activeSession,
                    busy: _busy,
                    onPair: _showPairDialog,
                    onConnect: (peer) => _run(
                      () => _api!.connectPeer(peer.id),
                      '已连接 ${peer.name}',
                    ),
                    onDisconnect: () => _run(_api!.disconnect, '会话已断开'),
                  ),
                  const SizedBox(height: 12),
                  _PairingCard(
                    pairing: _pairing,
                    busy: _busy,
                    onIssue: () => _run(_api!.issuePairing, '已生成配对码'),
                  ),
                  const SizedBox(height: 12),
                  _LayoutCard(
                    layout: _layout,
                    localId: status.device.id,
                    nameOf: _nameOf,
                    busy: _busy,
                    onEdit: _editLayout,
                  ),
                  const SizedBox(height: 12),
                  _ClipboardCard(
                    controller: _clipboardController,
                    busy: _busy,
                    hasSession: status.activeSession != null,
                    onEdited: () => _clipboardEdited = true,
                    onReload: () => _run(() async {
                      final text = await _api!.clipboardGet();
                      _clipboardController.text = text ?? '';
                      _clipboardEdited = false;
                    }, '已读取本机剪贴板'),
                    onPush: () => _run(() async {
                      await _api!.clipboardSet(_clipboardController.text);
                      _clipboardEdited = false;
                    }, '剪贴板已写入并推送到对端'),
                  ),
                  const SizedBox(height: 16),
                  Text(
                    '本机服务（meshd）由这个界面自动启动和停止；配置位于 ~/.config/meshdesk/config.toml',
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: theme.colorScheme.outline,
                    ),
                  ),
                ],
              ),
            ),
    );
  }

  /// 布局里出现、且已配对的对端，用于显式切换按钮。
  List<String> _pairedLayoutPeers(DaemonStatus status) {
    final paired = {
      for (final peer in _devices)
        if (peer.paired) peer.id,
    };
    return _layout
        .map((rect) => rect.deviceId)
        .where((id) => id != status.device.id && paired.contains(id))
        .toSet()
        .toList();
  }
}

class _SetupView extends StatelessWidget {
  const _SetupView({
    required this.message,
    required this.busy,
    required this.onRetry,
    required this.onStart,
  });

  final String message;
  final bool busy;
  final VoidCallback onRetry;
  final VoidCallback onStart;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.key_off, size: 48, color: theme.colorScheme.outline),
            const SizedBox(height: 12),
            Text('无法连接本机服务', style: theme.textTheme.titleMedium),
            const SizedBox(height: 8),
            Text(message, textAlign: TextAlign.center),
            const SizedBox(height: 12),
            const Text('点击下面的按钮启动本机服务，界面会自动完成后续连接。'),
            const SizedBox(height: 16),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              alignment: WrapAlignment.center,
              children: [
                FilledButton.icon(
                  onPressed: busy ? null : onStart,
                  icon: const Icon(Icons.play_arrow),
                  label: const Text('启动本机服务'),
                ),
                OutlinedButton.icon(
                  onPressed: onRetry,
                  icon: const Icon(Icons.refresh),
                  label: const Text('重试'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _OfflineView extends StatelessWidget {
  const _OfflineView({
    required this.message,
    required this.tokenPath,
    required this.busy,
    required this.onRetry,
    required this.onStart,
  });

  final String? message;
  final String tokenPath;
  final bool busy;
  final VoidCallback onRetry;
  final VoidCallback onStart;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.cloud_off, size: 48, color: theme.colorScheme.error),
            const SizedBox(height: 12),
            Text('meshd 未运行或无法连接', style: theme.textTheme.titleMedium),
            const SizedBox(height: 8),
            if (message != null)
              Text(message!, textAlign: TextAlign.center),
            const SizedBox(height: 8),
            Text(
              'token 路径：$tokenPath',
              style: theme.textTheme.bodySmall,
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 16),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              alignment: WrapAlignment.center,
              children: [
                FilledButton.icon(
                  onPressed: busy ? null : onStart,
                  icon: const Icon(Icons.play_arrow),
                  label: const Text('启动本机服务'),
                ),
                OutlinedButton.icon(
                  onPressed: onRetry,
                  icon: const Icon(Icons.refresh),
                  label: const Text('重试'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _StatusCard extends StatelessWidget {
  const _StatusCard({
    required this.status,
    this.sessionName,
    this.onStop,
  });

  final DaemonStatus status;
  final String? sessionName;
  final VoidCallback? onStop;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final device = status.device;
    final shortId = device.id.length > 12
        ? '${device.id.substring(0, 12)}…'
        : device.id;
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Padding(
              padding: EdgeInsets.only(top: 4),
              child: Icon(Icons.circle, size: 12, color: Color(0xFF2E7D32)),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(device.name.isEmpty ? '未命名设备' : device.name,
                      style: theme.textTheme.titleMedium),
                  const SizedBox(height: 4),
                  Text(
                    '${device.platform} · ${device.role} · $shortId',
                    style: theme.textTheme.bodySmall,
                  ),
                  const SizedBox(height: 8),
                  Wrap(
                    spacing: 8,
                    runSpacing: 4,
                    children: [
                      Chip(
                        visualDensity: VisualDensity.compact,
                        label: Text('后端 ${status.inputBackend}'),
                      ),
                      Chip(
                        visualDensity: VisualDensity.compact,
                        label: Text('已配对 ${status.pairedPeers}'),
                      ),
                      Chip(
                        visualDensity: VisualDensity.compact,
                        label: Text(
                          sessionName == null
                              ? '未连接设备'
                              : '当前会话 $sessionName',
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
            if (onStop != null)
              Padding(
                padding: const EdgeInsets.only(left: 4),
                child: IconButton(
                  key: const ValueKey('stop-daemon'),
                  tooltip: '停止本机服务',
                  onPressed: onStop,
                  icon: const Icon(Icons.power_settings_new),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _CaptureCard extends StatelessWidget {
  const _CaptureCard({
    required this.status,
    required this.busy,
    required this.layoutPeers,
    required this.nameOf,
    required this.onToggle,
    required this.onSwitch,
  });

  final DaemonStatus status;
  final bool busy;
  final List<String> layoutPeers;
  final String Function(String id) nameOf;
  final VoidCallback onToggle;
  final void Function(String target) onSwitch;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final capture = status.capture;
    final active = capture.activePeer == null ? 'local' : capture.activePeer!;
    final position = capture.position.length >= 2
        ? '${capture.position[0].round()}, ${capture.position[1].round()}'
        : '—';
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.mouse, color: theme.colorScheme.primary),
                const SizedBox(width: 8),
                Expanded(
                  child: Text('键鼠接管', style: theme.textTheme.titleMedium),
                ),
                Chip(
                  visualDensity: VisualDensity.compact,
                  label: Text(capture.running ? '运行中' : '未接管'),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              capture.running
                  ? '物理键鼠已被独占，指针移到屏幕边缘会自动跨屏到布局里的对端；键盘跟随指针所在屏幕。'
                  : '开始接管后，可以用一套键鼠在布局里的多台机器之间切换。',
              style: theme.textTheme.bodySmall,
            ),
            const SizedBox(height: 8),
            if (capture.running) ...[
              Text(
                '设备 ${capture.devices.length} 台 · 位置 ($position) · 当前在 ${active == 'local' ? '本机' : nameOf(active)}',
                style: theme.textTheme.bodySmall,
              ),
              if (capture.error != null) ...[
                const SizedBox(height: 4),
                Text(
                  capture.error!,
                  style: theme.textTheme.bodySmall?.copyWith(
                    color: theme.colorScheme.error,
                  ),
                ),
              ],
              if (layoutPeers.isNotEmpty) ...[
                const SizedBox(height: 8),
                Wrap(
                  spacing: 8,
                  runSpacing: 4,
                  children: [
                    ChoiceChip(
                      label: const Text('切到本机'),
                      selected: active == 'local',
                      onSelected: busy ? null : (_) => onSwitch('local'),
                    ),
                    for (final peerId in layoutPeers)
                      ChoiceChip(
                        label: Text('切到 ${nameOf(peerId)}'),
                        selected: active == peerId,
                        onSelected: busy ? null : (_) => onSwitch(peerId),
                      ),
                  ],
                ),
              ],
            ],
            const SizedBox(height: 8),
            FilledButton.icon(
              onPressed: busy ? null : onToggle,
              icon: Icon(capture.running ? Icons.stop : Icons.play_arrow),
              label: Text(capture.running ? '停止接管' : '开始接管键鼠'),
            ),
          ],
        ),
      ),
    );
  }
}

class _DevicesCard extends StatelessWidget {
  const _DevicesCard({
    required this.devices,
    required this.activeSession,
    required this.busy,
    required this.onPair,
    required this.onConnect,
    required this.onDisconnect,
  });

  final List<PeerInfo> devices;
  final String? activeSession;
  final bool busy;
  final void Function(PeerInfo peer) onPair;
  final void Function(PeerInfo peer) onConnect;
  final VoidCallback onDisconnect;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('设备 (${devices.length})', style: theme.textTheme.titleMedium),
            const SizedBox(height: 8),
            if (devices.isEmpty)
              Text(
                '同一局域网内的机器会自动出现在这里。',
                style: theme.textTheme.bodySmall,
              )
            else
              for (final peer in devices) ...[
                const Divider(height: 24),
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Icon(_platformIcon(peer.platform),
                        color: theme.colorScheme.outline),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(peer.name, style: theme.textTheme.titleSmall),
                          const SizedBox(height: 2),
                          Text(
                            [
                              peer.platform,
                              peer.role,
                              if (peer.address != null) peer.address!,
                            ].join(' · '),
                            style: theme.textTheme.bodySmall,
                          ),
                          const SizedBox(height: 4),
                          Wrap(
                            spacing: 6,
                            runSpacing: 4,
                            children: [
                              _Tag(
                                label: peer.online ? '在线' : '离线',
                                color: peer.online
                                    ? const Color(0xFF2E7D32)
                                    : theme.colorScheme.outline,
                              ),
                              _Tag(
                                label: peer.paired ? '已配对' : '未配对',
                                color: peer.paired
                                    ? theme.colorScheme.primary
                                    : theme.colorScheme.outline,
                              ),
                              if (activeSession == peer.id)
                                _Tag(
                                  label: '当前会话',
                                  color: theme.colorScheme.tertiary,
                                ),
                            ],
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(width: 8),
                    Column(
                      crossAxisAlignment: CrossAxisAlignment.end,
                      children: [
                        if (activeSession == peer.id)
                          OutlinedButton(
                            onPressed: busy ? null : onDisconnect,
                            child: const Text('断开'),
                          )
                        else
                          FilledButton.tonal(
                            onPressed: busy || !peer.paired
                                ? null
                                : () => onConnect(peer),
                            child: const Text('连接'),
                          ),
                        if (!peer.paired)
                          TextButton(
                            onPressed: busy ? null : () => onPair(peer),
                            child: const Text('配对'),
                          ),
                      ],
                    ),
                  ],
                ),
              ],
          ],
        ),
      ),
    );
  }

  IconData _platformIcon(String platform) {
    switch (platform) {
      case 'linux':
        return Icons.computer;
      case 'windows':
        return Icons.desktop_windows;
      case 'macos':
        return Icons.laptop_mac;
      default:
        return Icons.devices_other;
    }
  }
}

class _Tag extends StatelessWidget {
  const _Tag({required this.label, required this.color});

  final String label;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return DecoratedBox(
      decoration: BoxDecoration(
        border: Border.all(color: color.withValues(alpha: 0.6)),
        borderRadius: BorderRadius.circular(6),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
        child: Text(
          label,
          style: Theme.of(context).textTheme.labelSmall?.copyWith(color: color),
        ),
      ),
    );
  }
}

class _PairingCard extends StatelessWidget {
  const _PairingCard({
    required this.pairing,
    required this.busy,
    required this.onIssue,
  });

  final PairingInfo? pairing;
  final bool busy;
  final VoidCallback onIssue;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final active = pairing?.active ?? false;
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.link, color: theme.colorScheme.primary),
                const SizedBox(width: 8),
                Expanded(
                  child: Text('让别的设备配对到本机',
                      style: theme.textTheme.titleMedium),
                ),
              ],
            ),
            const SizedBox(height: 8),
            if (active && pairing?.code != null) ...[
              Text(
                pairing!.code!,
                style: theme.textTheme.headlineMedium?.copyWith(
                  fontFamily: 'monospace',
                  letterSpacing: 6,
                ),
              ),
              const SizedBox(height: 4),
              Text(
                '在另一台设备的「设备」列表里点「配对」，输入这个码（${pairing!.remainingSeconds} 秒内有效）。',
                style: theme.textTheme.bodySmall,
              ),
            ] else
              Text(
                '在本机生成 6 位配对码，然后在另一台设备上输入它来建立信任。',
                style: theme.textTheme.bodySmall,
              ),
            const SizedBox(height: 8),
            OutlinedButton.icon(
              onPressed: busy ? null : onIssue,
              icon: const Icon(Icons.pin),
              label: Text(active ? '重新生成配对码' : '生成配对码'),
            ),
          ],
        ),
      ),
    );
  }
}

class _LayoutCard extends StatelessWidget {
  const _LayoutCard({
    required this.layout,
    required this.localId,
    required this.nameOf,
    required this.busy,
    required this.onEdit,
  });

  final List<LayoutRect> layout;
  final String localId;
  final String Function(String id) nameOf;
  final bool busy;
  final VoidCallback onEdit;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.grid_view, color: theme.colorScheme.primary),
                const SizedBox(width: 8),
                Expanded(
                  child: Text('屏幕布局', style: theme.textTheme.titleMedium),
                ),
                TextButton.icon(
                  key: const ValueKey('layout-edit'),
                  onPressed: busy ? null : onEdit,
                  icon: const Icon(Icons.edit_outlined),
                  label: const Text('编辑布局'),
                ),
              ],
            ),
            const SizedBox(height: 8),
            if (layout.isEmpty)
              Text(
                '还没有配置布局。点「编辑布局」添加每台机器的屏幕位置。',
                style: theme.textTheme.bodySmall,
              )
            else ...[
              SizedBox(
                height: 180,
                width: double.infinity,
                child: _LayoutMap(
                  layout: layout,
                  localId: localId,
                  nameOf: nameOf,
                ),
              ),
              const SizedBox(height: 8),
              for (final rect in layout)
                Text(
                  '${rect.deviceId == localId ? '本机' : nameOf(rect.deviceId)}  '
                  '(${rect.x}, ${rect.y})  ${rect.width}×${rect.height}',
                  style: theme.textTheme.bodySmall,
                ),
              const SizedBox(height: 4),
              Text('保存后立即生效，所有机器共享同一份布局。',
                  style: theme.textTheme.bodySmall),
            ],
          ],
        ),
      ),
    );
  }
}

class _LayoutMap extends StatelessWidget {
  const _LayoutMap({
    required this.layout,
    required this.localId,
    required this.nameOf,
  });

  final List<LayoutRect> layout;
  final String localId;
  final String Function(String id) nameOf;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final minX = layout.map((r) => r.x).reduce(math.min);
    final minY = layout.map((r) => r.y).reduce(math.min);
    final maxX = layout.map((r) => r.x + r.width).reduce(math.max);
    final maxY = layout.map((r) => r.y + r.height).reduce(math.max);
    final totalW = math.max(1, maxX - minX);
    final totalH = math.max(1, maxY - minY);

    return LayoutBuilder(
      builder: (context, constraints) {
        const padding = 8.0;
        final availW = math.max(1.0, constraints.maxWidth - padding * 2);
        final availH = math.max(1.0, constraints.maxHeight - padding * 2);
        final scale = math.min(availW / totalW, availH / totalH);
        final offsetX = (constraints.maxWidth - totalW * scale) / 2;
        final offsetY = (constraints.maxHeight - totalH * scale) / 2;
        return DecoratedBox(
          decoration: BoxDecoration(
            color: theme.colorScheme.surfaceContainerLowest,
            borderRadius: BorderRadius.circular(8),
          ),
          child: Stack(
            children: [
              for (final rect in layout)
                Positioned(
                  left: offsetX + (rect.x - minX) * scale,
                  top: offsetY + (rect.y - minY) * scale,
                  width: rect.width * scale,
                  height: rect.height * scale,
                  child: Container(
                    margin: const EdgeInsets.all(1),
                    decoration: BoxDecoration(
                      color: rect.deviceId == localId
                          ? theme.colorScheme.primaryContainer
                          : theme.colorScheme.secondaryContainer,
                      border: Border.all(
                        color: rect.deviceId == localId
                            ? theme.colorScheme.primary
                            : theme.colorScheme.secondary,
                      ),
                      borderRadius: BorderRadius.circular(4),
                    ),
                    alignment: Alignment.center,
                    child: Text(
                      rect.deviceId == localId
                          ? '本机'
                          : nameOf(rect.deviceId),
                      overflow: TextOverflow.ellipsis,
                      style: theme.textTheme.labelSmall,
                    ),
                  ),
                ),
            ],
          ),
        );
      },
    );
  }
}

class _ClipboardCard extends StatelessWidget {
  const _ClipboardCard({
    required this.controller,
    required this.busy,
    required this.hasSession,
    required this.onEdited,
    required this.onReload,
    required this.onPush,
  });

  final TextEditingController controller;
  final bool busy;
  final bool hasSession;
  final VoidCallback onEdited;
  final VoidCallback onReload;
  final VoidCallback onPush;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.content_paste, color: theme.colorScheme.primary),
                const SizedBox(width: 8),
                Expanded(
                  child: Text('剪贴板', style: theme.textTheme.titleMedium),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              hasSession
                  ? '复制文本后会自动同步到当前连接的对端（约 0.4 秒内）；下面也可以手动写入并推送。'
                  : '复制文本后会自动同步——先连接一台已配对设备。',
              style: theme.textTheme.bodySmall,
            ),
            const SizedBox(height: 8),
            TextField(
              controller: controller,
              minLines: 1,
              maxLines: 4,
              onChanged: (_) => onEdited(),
              decoration: const InputDecoration(
                labelText: '剪贴板文本',
                border: OutlineInputBorder(),
              ),
            ),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 4,
              children: [
                OutlinedButton.icon(
                  onPressed: busy ? null : onReload,
                  icon: const Icon(Icons.download),
                  label: const Text('读取本机'),
                ),
                FilledButton.icon(
                  onPressed: busy ? null : onPush,
                  icon: const Icon(Icons.upload),
                  label: const Text('写入并同步'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _StreamCard extends StatefulWidget {
  const _StreamCard({
    required this.hasSession,
    required this.busy,
    required this.onOpen,
  });

  final bool hasSession;
  final bool busy;
  final ValueChanged<StreamParams> onOpen;

  @override
  State<_StreamCard> createState() => _StreamCardState();
}

class _StreamCardState extends State<_StreamCard> {
  StreamParams _params = const StreamParams();

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.monitor, color: theme.colorScheme.primary),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text('对端画面', style: theme.textTheme.titleMedium),
                      const SizedBox(height: 4),
                      Text(
                        widget.hasSession
                            ? '通过加密链路查看当前连接设备的桌面画面'
                            : '先在下方连接一台已配对设备',
                        style: theme.textTheme.bodySmall,
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 8),
                FilledButton.tonal(
                  key: const ValueKey('open-stream'),
                  onPressed: widget.hasSession && !widget.busy
                      ? () => widget.onOpen(_params)
                      : null,
                  child: const Text('查看画面'),
                ),
              ],
            ),
            const SizedBox(height: 12),
            StreamParamsPanel(
              key: const ValueKey('home-stream-params'),
              value: _params,
              onChanged: (value) => setState(() => _params = value),
            ),
          ],
        ),
      ),
    );
  }
}

