import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';

import 'api.dart';
import 'daemon.dart';
import 'layout_editor.dart';
import 'settings_page.dart';
import 'stream_params.dart';
import 'theme.dart';
import 'viewer_window.dart';

/// 主界面：底部五个标签页（接管 / 设备 / 画面 / 布局 / 剪贴板）。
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
  int _tab = 0;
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
    if (widget.api == null && _api == null) {
      // 本机服务默认不随界面启动，只有用户手动点「启动本机服务」时才会拉起。
      // 这里只尝试读取已有 token；服务从未启动过时保持离线视图。
      try {
        final token = MeshDeskApi.readTokenSync(widget.tokenPath);
        if (!mounted) {
          return;
        }
        setState(() {
          _api = MeshDeskApi(token: token);
          _setupError = null;
        });
      } on ApiException {
        if (!mounted) {
          return;
        }
        setState(() {
          _api = null;
          _offlineError = '本机服务未启动';
        });
        return;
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

  Future<bool> _stopService() async {
    final api = _api;
    if (api == null || _busy) {
      return false;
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
      return false;
    }
    setState(() => _busy = true);
    try {
      await _daemon.stop(api);
      if (!mounted) {
        return true;
      }
      setState(() {
        _status = null;
        _devices = [];
        _layout = [];
        _pairing = null;
        _offlineError = '本机服务已停止';
      });
      return true;
    } on Object catch (err) {
      if (mounted) {
        _toast('停止服务失败：$err');
      }
      return false;
    } finally {
      if (mounted) {
        setState(() => _busy = false);
      }
    }
  }

  Future<void> _openSettings() async {
    final api = _api;
    if (api == null) {
      return;
    }
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (context) => SettingsPage(
          api: api,
          version: _status?.version ?? '',
          onStopService: _stopService,
        ),
      ),
    );
  }

  Future<void> _openViewer(StreamParams params) async {
    final status = _status;
    final session = status?.activeSession;
    final name = session == null ? '对端' : _nameOf(session);
    try {
      await openViewerWindow(params: params, peerName: name);
    } on Object catch (err) {
      if (mounted) {
        _toast('无法打开画面窗口：$err');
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
        api: api,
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
              decoration: softInputDecoration(labelText: '配对码'),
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
    final status = _status;
    final Widget body;
    if (_setupError != null) {
      body = _SetupView(
        message: _setupError!,
        busy: _busy,
        onRetry: _startup,
        onStart: _startService,
      );
    } else if (status == null) {
      body = _OfflineView(
        message: _offlineError,
        tokenPath: widget.tokenPath ?? MeshDeskApi.defaultTokenPath(),
        busy: _busy,
        onRetry: _startup,
        onStart: _startService,
      );
    } else {
      body = _buildTabs(status);
    }
    return Scaffold(
      backgroundColor: MeshColors.bg,
      body: SafeArea(
        child: Column(
          children: [
            if (_busy)
              const SizedBox(
                height: 2,
                child: LinearProgressIndicator(
                  minHeight: 2,
                  color: MeshColors.primary,
                  backgroundColor: Colors.transparent,
                ),
              ),
            Expanded(child: body),
          ],
        ),
      ),
    );
  }

  Widget _buildTabs(DaemonStatus status) {
    return Column(
      children: [
        Expanded(
          child: IndexedStack(
            index: _tab,
            children: [
              _buildCaptureTab(status),
              _buildDevicesTab(status),
              _StreamTab(
                hasSession: status.activeSession != null,
                sessionName: status.activeSession == null
                    ? null
                    : _nameOf(status.activeSession!),
                busy: _busy,
                onOpen: _openViewer,
              ),
              _buildLayoutTab(status),
              _buildClipboardTab(status),
            ],
          ),
        ),
        SoftTabBar(
          index: _tab,
          onChanged: (i) => setState(() => _tab = i),
          items: const [
            SoftTabItem(Icons.mouse_outlined, '接管'),
            SoftTabItem(Icons.router_outlined, '设备'),
            SoftTabItem(Icons.desktop_windows_outlined, '画面'),
            SoftTabItem(Icons.grid_view_outlined, '布局'),
            SoftTabItem(Icons.content_paste_outlined, '剪贴板'),
          ],
        ),
      ],
    );
  }

  Widget _buildCaptureTab(DaemonStatus status) {
    final theme = Theme.of(context);
    final capture = status.capture;
    final device = status.device;
    final active = capture.activePeer ?? 'local';
    final layoutPeers = _pairedLayoutPeers(status);
    final sessionName = status.activeSession == null
        ? null
        : _nameOf(status.activeSession!);
    final online = 1 + _devices.where((p) => p.online).length;
    final options = <String>['本机', for (final id in layoutPeers) _nameOf(id)];
    final activeIndex = active == 'local'
        ? 0
        : layoutPeers.indexOf(active) + 1;
    final position = capture.position.length >= 2
        ? '${capture.position[0].round()}, ${capture.position[1].round()}'
        : '—';
    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 6, 16, 16),
      children: [
        SoftPageHead(
          title: device.name.isEmpty ? '未命名设备' : device.name,
          subtitle:
              '在线 · ${status.inputBackend} 后端 · 已配对 ${status.pairedPeers} 台',
          dotColor: MeshColors.green,
          actions: [
            SoftIconButton(
              key: const ValueKey('open-settings'),
              icon: Icons.settings_outlined,
              tooltip: '设置',
              onPressed: _openSettings,
            ),
            SoftIconButton(
              icon: Icons.refresh,
              tooltip: '立即刷新',
              onPressed: _refresh,
            ),
          ],
        ),
        SoftCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Icon(
                    Icons.dns_outlined,
                    size: 19,
                    color: MeshColors.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text('本机服务', style: theme.textTheme.titleMedium),
                  ),
                  const SoftTag(label: '运行中', dotColor: MeshColors.green),
                ],
              ),
              const SizedBox(height: 6),
              Text(
                '本机服务默认关闭，只有手动启动后才会在后台运行；随时可以停止。',
                style: theme.textTheme.bodySmall,
              ),
              if (widget.api == null || widget.daemon != null) ...[
                const SizedBox(height: 12),
                SoftSecondaryButton(
                  key: const ValueKey('stop-daemon'),
                  icon: Icons.power_settings_new_outlined,
                  label: '停止本机服务',
                  small: true,
                  height: 38,
                  onPressed: _busy ? null : _stopService,
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: 12),
        SoftCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Icon(
                    Icons.mouse_outlined,
                    size: 19,
                    color: MeshColors.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text('键鼠接管', style: theme.textTheme.titleMedium),
                  ),
                  SoftTag(
                    label: capture.running ? '运行中' : '未接管',
                    dotColor: capture.running
                        ? MeshColors.green
                        : MeshColors.muted,
                  ),
                ],
              ),
              const SizedBox(height: 6),
              Text(
                capture.running
                    ? '物理键鼠已被独占，指针移到屏幕边缘会自动跨屏到布局里的对端；键盘跟随指针所在屏幕。'
                    : '开始接管后，可以用一套键鼠在布局里的多台机器之间切换。',
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 12),
              SoftPrimaryButton(
                key: const ValueKey('capture-toggle'),
                icon: capture.running
                    ? Icons.stop_outlined
                    : Icons.play_arrow_outlined,
                label: capture.running ? '停止接管' : '开始接管键鼠',
                expand: true,
                onPressed: _busy
                    ? null
                    : () => _run(
                        () => _api!.setCapture(!capture.running),
                        capture.running ? '已交还键鼠给系统' : '已开始接管键鼠',
                      ),
              ),
              if (capture.running && options.length > 1) ...[
                const SizedBox(height: 10),
                SoftSegmented(
                  options: options,
                  selected: activeIndex.clamp(0, options.length - 1),
                  onSelected: _busy
                      ? null
                      : (i) {
                          final target = i == 0 ? 'local' : layoutPeers[i - 1];
                          _run(
                            () => _api!.switchTo(target),
                            '输入已切到 ${target == 'local' ? '本机' : _nameOf(target)}',
                          );
                        },
                ),
              ],
              if (capture.running) ...[
                const SizedBox(height: 8),
                Text(
                  '设备 ${capture.devices.length} 台 · 位置 ($position) · 当前在 ${active == 'local' ? '本机' : _nameOf(active)}',
                  style: theme.textTheme.bodySmall,
                ),
                if (capture.error != null) ...[
                  const SizedBox(height: 4),
                  Text(
                    capture.error!,
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: MeshColors.danger,
                    ),
                  ),
                ],
              ],
            ],
          ),
        ),
        const SizedBox(height: 12),
        SoftCard(
          padding: const EdgeInsets.all(14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Icon(
                    Icons.grid_view_outlined,
                    size: 18,
                    color: MeshColors.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text('屏幕布局', style: theme.textTheme.titleMedium),
                  ),
                  GestureDetector(
                    key: const ValueKey('home-layout-edit'),
                    onTap: _busy ? null : _editLayout,
                    behavior: HitTestBehavior.opaque,
                    child: const Padding(
                      padding: EdgeInsets.symmetric(vertical: 4),
                      child: Row(
                        children: [
                          Icon(
                            Icons.edit_outlined,
                            size: 14,
                            color: MeshColors.primary,
                          ),
                          SizedBox(width: 4),
                          Text(
                            '编辑',
                            style: TextStyle(
                              fontSize: 12,
                              fontWeight: FontWeight.w600,
                              color: MeshColors.primaryText,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 6),
              if (_layout.isEmpty)
                Text(
                  '还没有配置布局。点「编辑」添加每台机器的屏幕位置。',
                  style: theme.textTheme.bodySmall,
                )
              else ...[
                SizedBox(
                  height: 120,
                  width: double.infinity,
                  child: _LayoutMap(
                    layout: _layout,
                    localId: device.id,
                    nameOf: _nameOf,
                  ),
                ),
                const SizedBox(height: 8),
                _LayoutLegend(
                  layout: _layout,
                  localId: device.id,
                  nameOf: _nameOf,
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: 12),
        Row(
          children: [
            Expanded(
              child: SoftStatCard(label: '在线设备', value: '$online'),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: SoftStatCard(label: '当前会话', value: sessionName ?? '—'),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: SoftStatCard(
                label: '剪贴板',
                value: sessionName == null ? '待连接' : '同步中',
              ),
            ),
          ],
        ),
      ],
    );
  }

  Widget _buildDevicesTab(DaemonStatus status) {
    final theme = Theme.of(context);
    final onlineCount = _devices.where((p) => p.online).length;
    final pairingActive = _pairing?.active ?? false;
    final code = _pairing?.code;
    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 6, 16, 16),
      children: [
        SoftPageHead(
          title: '设备',
          subtitle: '局域网中发现 ${_devices.length} 台 · $onlineCount 台在线',
          actions: [
            SoftIconButton(
              icon: Icons.refresh,
              tooltip: '立即刷新',
              onPressed: _refresh,
            ),
          ],
        ),
        SoftCard(
          padding: const EdgeInsets.all(14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Icon(
                    Icons.lan_outlined,
                    size: 18,
                    color: MeshColors.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text('同一局域网', style: theme.textTheme.titleMedium),
                  ),
                  SoftTag(label: '${_devices.length} 台'),
                ],
              ),
              const SizedBox(height: 10),
              if (_devices.isEmpty)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 6),
                  child: Text(
                    '同一局域网内的机器会自动出现在这里。',
                    style: theme.textTheme.bodySmall,
                  ),
                )
              else
                for (var i = 0; i < _devices.length; i++) ...[
                  if (i > 0) const SizedBox(height: 8),
                  _DeviceRow(
                    peer: _devices[i],
                    activeSession: status.activeSession,
                    busy: _busy,
                    onPair: _showPairDialog,
                    onConnect: (peer) => _run(
                      () => _api!.connectPeer(peer.id),
                      '已连接 ${peer.name}',
                    ),
                    onDisconnect: () => _run(_api!.disconnect, '会话已断开'),
                  ),
                ],
            ],
          ),
        ),
        const SizedBox(height: 12),
        SoftCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Icon(
                    Icons.link,
                    size: 19,
                    color: MeshColors.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      '让别的设备配对到本机',
                      style: theme.textTheme.titleMedium,
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              if (pairingActive && code != null) ...[
                SoftInset(
                  width: double.infinity,
                  padding: const EdgeInsets.symmetric(vertical: 12),
                  child: Center(
                    child: Text(
                      _formatCode(code),
                      style: const TextStyle(
                        fontSize: 26,
                        fontWeight: FontWeight.w800,
                        letterSpacing: 6,
                        color: MeshColors.text,
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: 8),
                Text(
                  '在另一台设备的「设备」列表里点「配对」，输入这个码（${_pairing!.remainingSeconds} 秒内有效）。',
                  style: theme.textTheme.bodySmall,
                ),
              ] else
                Text(
                  '在本机生成 6 位配对码，然后在另一台设备上输入它来建立信任。',
                  style: theme.textTheme.bodySmall,
                ),
              const SizedBox(height: 10),
              SoftSecondaryButton(
                icon: pairingActive ? Icons.refresh : Icons.pin_outlined,
                label: pairingActive ? '重新生成配对码' : '生成配对码',
                expand: true,
                onPressed: _busy
                    ? null
                    : () => _run(_api!.issuePairing, '已生成配对码'),
              ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _buildLayoutTab(DaemonStatus status) {
    final theme = Theme.of(context);
    final localRects = _layout
        .where((r) => r.deviceId == status.device.id)
        .toList()
      ..sort((a, b) {
        final x = a.x.compareTo(b.x);
        return x != 0 ? x : a.y.compareTo(b.y);
      });
    final deviceCount = _layout.map((r) => r.deviceId).toSet().length;
    final minX = _layout.isEmpty ? 0 : _layout.map((r) => r.x).reduce(math.min);
    final minY = _layout.isEmpty ? 0 : _layout.map((r) => r.y).reduce(math.min);
    final maxX = _layout.isEmpty
        ? 0
        : _layout.map((r) => r.x + r.width).reduce(math.max);
    final maxY = _layout.isEmpty
        ? 0
        : _layout.map((r) => r.y + r.height).reduce(math.max);
    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 6, 16, 16),
      children: [
        SoftPageHead(
          title: '屏幕布局',
          subtitle: _layout.isEmpty
              ? '尚未配置布局'
              : '${_layout.length} 块屏幕 · $deviceCount 台电脑',
          actions: [
            SoftIconButton(
              icon: Icons.refresh,
              tooltip: '立即刷新',
              onPressed: _refresh,
            ),
          ],
        ),
        SoftCard(
          padding: const EdgeInsets.all(14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Icon(
                    Icons.grid_view_outlined,
                    size: 18,
                    color: MeshColors.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text('位置示意', style: theme.textTheme.titleMedium),
                  ),
                  if (_layout.isNotEmpty)
                    Text(
                      '${maxX - minX}×${maxY - minY}',
                      style: theme.textTheme.labelSmall,
                    ),
                ],
              ),
              const SizedBox(height: 10),
              if (_layout.isEmpty)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 12),
                  child: Text(
                    '还没有配置布局。点「编辑布局」添加每台机器的屏幕位置。',
                    style: theme.textTheme.bodySmall,
                  ),
                )
              else ...[
                SizedBox(
                  height: 150,
                  width: double.infinity,
                  child: _LayoutMap(
                    layout: _layout,
                    localId: status.device.id,
                    nameOf: _nameOf,
                  ),
                ),
                const SizedBox(height: 10),
                _LayoutLegend(
                  layout: _layout,
                  localId: status.device.id,
                  nameOf: _nameOf,
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: 12),
        if (_layout.isNotEmpty)
          SoftCard(
            padding: const EdgeInsets.all(14),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    const Icon(
                      Icons.monitor,
                      size: 18,
                      color: MeshColors.primary,
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text('屏幕列表', style: theme.textTheme.titleMedium),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                for (var i = 0; i < _layout.length; i++) ...[
                  if (i > 0) const SizedBox(height: 8),
                  _ScreenRow(
                    name: _screenName(
                      _layout[i],
                      localRects,
                      status.device.id,
                    ),
                    meta:
                        '(${_layout[i].x}, ${_layout[i].y}) · ${_layout[i].width}×${_layout[i].height}',
                  ),
                ],
              ],
            ),
          ),
        const SizedBox(height: 12),
        SoftPrimaryButton(
          key: const ValueKey('layout-edit'),
          icon: Icons.edit_outlined,
          label: '编辑布局',
          expand: true,
          onPressed: _busy ? null : _editLayout,
        ),
      ],
    );
  }

  String _screenName(
    LayoutRect rect,
    List<LayoutRect> localRects,
    String localId,
  ) {
    if (rect.deviceId != localId) {
      return _nameOf(rect.deviceId);
    }
    if (localRects.isEmpty || localRects.first != rect) {
      return '本机 · 副屏';
    }
    return '本机 · 主屏';
  }

  Widget _buildClipboardTab(DaemonStatus status) {
    final theme = Theme.of(context);
    final hasSession = status.activeSession != null;
    final sessionName = status.activeSession == null
        ? null
        : _nameOf(status.activeSession!);
    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 6, 16, 16),
      children: [
        SoftPageHead(
          title: '剪贴板',
          subtitle: hasSession
              ? '自动同步已开启 · 约 0.4 秒送达对端'
              : '连接一台已配对设备后开启自动同步',
          dotColor: hasSession ? MeshColors.green : null,
        ),
        SoftCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Icon(
                    Icons.content_paste_outlined,
                    size: 19,
                    color: MeshColors.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text('文本内容', style: theme.textTheme.titleMedium),
                  ),
                  SoftTag(
                    label: hasSession ? '与 $sessionName 同步' : '未连接',
                    primary: hasSession,
                  ),
                ],
              ),
              const SizedBox(height: 10),
              SoftInset(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 8,
                ),
                child: TextField(
                  controller: _clipboardController,
                  minLines: 3,
                  maxLines: 4,
                  style: const TextStyle(
                    fontSize: 13,
                    height: 1.55,
                    color: MeshColors.text,
                  ),
                  decoration: const InputDecoration(
                    hintText: '复制或输入要同步的文本',
                    hintStyle: TextStyle(
                      color: MeshColors.muted,
                      fontSize: 12.5,
                    ),
                    border: InputBorder.none,
                    isDense: true,
                    contentPadding: EdgeInsets.zero,
                  ),
                  onChanged: (_) => _clipboardEdited = true,
                ),
              ),
              const SizedBox(height: 8),
              Text(
                '复制文本后会自动同步到当前连接的对端；也可以在下面手动写入并推送。',
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 10),
              Row(
                children: [
                  Expanded(
                    child: SoftSecondaryButton(
                      icon: Icons.download_outlined,
                      label: '读取本机',
                      small: true,
                      height: 40,
                      onPressed: _busy
                          ? null
                          : () => _run(() async {
                              final text = await _api!.clipboardGet();
                              _clipboardController.text = text ?? '';
                              _clipboardEdited = false;
                            }, '已读取本机剪贴板'),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: SoftPrimaryButton(
                      icon: Icons.upload_outlined,
                      label: '写入并同步',
                      small: true,
                      height: 40,
                      onPressed: _busy
                          ? null
                          : () => _run(() async {
                              await _api!.clipboardSet(
                                _clipboardController.text,
                              );
                              _clipboardEdited = false;
                            }, '剪贴板已写入并推送到对端'),
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
        const SizedBox(height: 12),
        SoftCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Icon(Icons.sync, size: 19, color: MeshColors.primary),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text('同步状态', style: theme.textTheme.titleMedium),
                  ),
                ],
              ),
              const SizedBox(height: 10),
              Row(
                children: [
                  Expanded(
                    child: SoftStatCard(
                      label: '方向',
                      value: hasSession ? '双向' : '—',
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: SoftStatCard(
                      label: '最近同步',
                      value: hasSession ? '自动' : '—',
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 10),
              Text(
                '仅在当前会话内同步，断开设备后自动停止。',
                style: theme.textTheme.bodySmall,
              ),
            ],
          ),
        ),
      ],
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

String _formatCode(String code) {
  if (code.length == 6) {
    return '${code.substring(0, 3)} ${code.substring(3)}';
  }
  return code;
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
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(20),
        child: SoftCard(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const SoftInset(
                padding: EdgeInsets.all(16),
                child: Icon(
                  Icons.key_off_outlined,
                  size: 32,
                  color: MeshColors.muted,
                ),
              ),
              const SizedBox(height: 14),
              Text('无法连接本机服务', style: theme.textTheme.titleMedium),
              const SizedBox(height: 8),
              Text(
                message,
                textAlign: TextAlign.center,
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 6),
              Text(
                '点击下面的按钮启动本机服务，界面会自动完成后续连接。',
                textAlign: TextAlign.center,
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 16),
              SoftPrimaryButton(
                icon: Icons.play_arrow_outlined,
                label: '启动本机服务',
                expand: true,
                onPressed: busy ? null : onStart,
              ),
              const SizedBox(height: 8),
              SoftSecondaryButton(
                icon: Icons.refresh,
                label: '重试',
                expand: true,
                onPressed: onRetry,
              ),
            ],
          ),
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
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(20),
        child: SoftCard(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const SoftInset(
                padding: EdgeInsets.all(16),
                child: Icon(
                  Icons.cloud_off_outlined,
                  size: 32,
                  color: MeshColors.danger,
                ),
              ),
              const SizedBox(height: 14),
              Text(
                'meshd 未运行或无法连接',
                style: theme.textTheme.titleMedium,
              ),
              const SizedBox(height: 8),
              if (message != null)
                Text(
                  message!,
                  textAlign: TextAlign.center,
                  style: theme.textTheme.bodySmall,
                ),
              const SizedBox(height: 8),
              Text(
                'token 路径：$tokenPath',
                style: theme.textTheme.bodySmall,
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 10),
              Text(
                '首次使用：① 点下方「启动本机服务」；② 在「设备」页配对另一台电脑；③ 回到「接管」页开启键鼠接管。',
                textAlign: TextAlign.center,
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 16),
              SoftPrimaryButton(
                icon: Icons.play_arrow_outlined,
                label: '启动本机服务',
                expand: true,
                onPressed: busy ? null : onStart,
              ),
              const SizedBox(height: 8),
              SoftSecondaryButton(
                icon: Icons.refresh,
                label: '重试',
                expand: true,
                onPressed: onRetry,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _DeviceRow extends StatelessWidget {
  const _DeviceRow({
    required this.peer,
    required this.activeSession,
    required this.busy,
    required this.onPair,
    required this.onConnect,
    required this.onDisconnect,
  });

  final PeerInfo peer;
  final String? activeSession;
  final bool busy;
  final void Function(PeerInfo peer) onPair;
  final void Function(PeerInfo peer) onConnect;
  final VoidCallback onDisconnect;

  IconData _platformIcon(String platform) {
    switch (platform) {
      case 'linux':
        return Icons.computer_outlined;
      case 'windows':
        return Icons.desktop_windows_outlined;
      case 'macos':
        return Icons.laptop_mac_outlined;
      default:
        return Icons.devices_other_outlined;
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final isActive = activeSession == peer.id;
    return SoftInset(
      padding: const EdgeInsets.all(10),
      radius: 14,
      child: Row(
        children: [
          Container(
            width: 36,
            height: 36,
            decoration: BoxDecoration(
              color: MeshColors.surface,
              shape: BoxShape.circle,
              boxShadow: MeshShadow.raisedSm,
            ),
            child: Icon(
              _platformIcon(peer.platform),
              size: 18,
              color: MeshColors.text,
            ),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  peer.name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.titleSmall,
                ),
                const SizedBox(height: 2),
                Text(
                  [
                    peer.platform,
                    peer.role,
                    if (peer.address != null) peer.address!,
                  ].join(' · '),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.bodySmall,
                ),
                const SizedBox(height: 5),
                Wrap(
                  spacing: 6,
                  runSpacing: 4,
                  children: [
                    SoftTag(
                      label: peer.online ? '在线' : '离线',
                      dotColor: peer.online ? MeshColors.green : null,
                    ),
                    SoftTag(
                      label: peer.paired ? '已配对' : '未配对',
                      primary: peer.paired,
                    ),
                  ],
                ),
              ],
            ),
          ),
          const SizedBox(width: 8),
          if (isActive)
            SoftSecondaryButton(
              label: '断开',
              small: true,
              height: 34,
              onPressed: busy ? null : onDisconnect,
            )
          else if (peer.paired)
            SoftPrimaryButton(
              label: '连接',
              small: true,
              height: 34,
              onPressed: busy ? null : () => onConnect(peer),
            )
          else
            SoftSecondaryButton(
              label: '配对',
              small: true,
              height: 34,
              onPressed: busy ? null : () => onPair(peer),
            ),
        ],
      ),
    );
  }
}

class _ScreenRow extends StatelessWidget {
  const _ScreenRow({required this.name, required this.meta});

  final String name;
  final String meta;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return SoftInset(
      padding: const EdgeInsets.all(10),
      radius: 14,
      child: Row(
        children: [
          Container(
            width: 36,
            height: 36,
            decoration: BoxDecoration(
              color: MeshColors.surface,
              shape: BoxShape.circle,
              boxShadow: MeshShadow.raisedSm,
            ),
            child: const Icon(
              Icons.monitor_outlined,
              size: 18,
              color: MeshColors.text,
            ),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(name, style: theme.textTheme.titleSmall),
                const SizedBox(height: 2),
                Text(meta, style: theme.textTheme.bodySmall),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _LayoutLegend extends StatelessWidget {
  const _LayoutLegend({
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
    return Wrap(
      spacing: 12,
      runSpacing: 5,
      children: [
        for (final rect in layout)
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Container(
                width: 8,
                height: 8,
                decoration: BoxDecoration(
                  color: rect.deviceId == localId
                      ? MeshColors.primary
                      : const Color(0xFFC6CDD8),
                  shape: BoxShape.circle,
                ),
              ),
              const SizedBox(width: 5),
              Text(
                '${rect.deviceId == localId ? '本机' : nameOf(rect.deviceId)} ${rect.width}×${rect.height}',
                style: theme.textTheme.labelSmall,
              ),
            ],
          ),
      ],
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
    final minX = layout.map((r) => r.x).reduce(math.min);
    final minY = layout.map((r) => r.y).reduce(math.min);
    final maxX = layout.map((r) => r.x + r.width).reduce(math.max);
    final maxY = layout.map((r) => r.y + r.height).reduce(math.max);
    final totalW = math.max(1, maxX - minX);
    final totalH = math.max(1, maxY - minY);
    return Container(
      decoration: softInsetBox(radius: 16),
      padding: const EdgeInsets.all(8),
      child: LayoutBuilder(
        builder: (context, constraints) {
          final availW = math.max(1.0, constraints.maxWidth);
          final availH = math.max(1.0, constraints.maxHeight);
          final scale = math.min(availW / totalW, availH / totalH);
          final offsetX = (availW - totalW * scale) / 2;
          final offsetY = (availH - totalH * scale) / 2;
          return Stack(
            children: [
              for (final rect in layout)
                Positioned(
                  left: offsetX + (rect.x - minX) * scale,
                  top: offsetY + (rect.y - minY) * scale,
                  width: rect.width * scale,
                  height: rect.height * scale,
                  child: Container(
                    margin: const EdgeInsets.all(1.5),
                    decoration: BoxDecoration(
                      color: rect.deviceId == localId
                          ? MeshColors.primarySoft
                          : const Color(0xFFDCE1E8),
                      border: Border.all(
                        color: rect.deviceId == localId
                            ? MeshColors.primary
                            : const Color(0xFFB9C2D0),
                        width: 1.2,
                      ),
                      borderRadius: BorderRadius.circular(8),
                    ),
                    alignment: Alignment.center,
                    child: Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 4),
                      child: Text(
                        rect.deviceId == localId
                            ? '本机'
                            : nameOf(rect.deviceId),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 11,
                          fontWeight: FontWeight.w700,
                          color: rect.deviceId == localId
                              ? MeshColors.primaryText
                              : MeshColors.text,
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}

class _StreamTab extends StatefulWidget {
  const _StreamTab({
    required this.hasSession,
    required this.sessionName,
    required this.busy,
    required this.onOpen,
  });

  final bool hasSession;
  final String? sessionName;
  final bool busy;
  final ValueChanged<StreamParams> onOpen;

  @override
  State<_StreamTab> createState() => _StreamTabState();
}

class _StreamTabState extends State<_StreamTab> {
  StreamParams _params = const StreamParams();

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 6, 16, 16),
      children: [
        SoftPageHead(
          title: '对端画面',
          subtitle: widget.hasSession
              ? '通过加密链路查看 ${widget.sessionName ?? '对端'} 的桌面'
              : '先连接一台已配对设备',
          dotColor: widget.hasSession ? MeshColors.green : null,
        ),
        SoftCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Icon(
                    Icons.tune,
                    size: 18,
                    color: MeshColors.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text('串流参数', style: theme.textTheme.titleMedium),
                  ),
                  const SoftTag(label: '3 项'),
                ],
              ),
              const SizedBox(height: 12),
              StreamParamsPanel(
                key: const ValueKey('home-stream-params'),
                value: _params,
                onChanged: (value) => setState(() => _params = value),
              ),
              const SizedBox(height: 10),
              Text(_params.summary, style: theme.textTheme.bodySmall),
            ],
          ),
        ),
        const SizedBox(height: 12),
        SoftCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  const Icon(
                    Icons.desktop_windows_outlined,
                    size: 18,
                    color: MeshColors.primary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text('预览', style: theme.textTheme.titleMedium),
                  ),
                  Text(
                    _params.resolutionLabel == '原始'
                        ? '对端分辨率'
                        : _params.resolutionLabel,
                    style: theme.textTheme.labelSmall,
                  ),
                ],
              ),
              const SizedBox(height: 12),
              SoftInset(
                width: double.infinity,
                padding: const EdgeInsets.symmetric(vertical: 36),
                radius: 16,
                child: Column(
                  children: [
                    const Icon(
                      Icons.desktop_windows_outlined,
                      size: 34,
                      color: Color(0xFFC2C9D4),
                    ),
                    const SizedBox(height: 8),
                    Text(
                      '点击下方按钮，在独立窗口中打开对端桌面',
                      style: theme.textTheme.bodySmall,
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 12),
              SoftPrimaryButton(
                key: const ValueKey('open-stream'),
                icon: Icons.open_in_new_rounded,
                label: '独立窗口查看',
                expand: true,
                onPressed: widget.hasSession && !widget.busy
                    ? () => widget.onOpen(_params)
                    : null,
              ),
            ],
          ),
        ),
        const SizedBox(height: 10),
        Text(
          '画面会打开一个独立窗口显示；窗口通过本地 WebSocket 接收帧，经由 QUIC 加密链路从对端取得。',
          style: theme.textTheme.bodySmall,
        ),
      ],
    );
  }
}
