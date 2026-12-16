import 'package:flutter/material.dart';

import 'api.dart';
import 'theme.dart';

/// 设置页：服务手动开关、设备与发现配置、首次使用引导。
class SettingsPage extends StatefulWidget {
  const SettingsPage({
    super.key,
    required this.api,
    required this.onStopService,
    this.version = '',
  });

  final MeshDeskApi api;

  /// 由首页处理确认、停止服务和离线状态切换；返回是否真的停止。
  final Future<bool> Function() onStopService;
  final String version;

  @override
  State<SettingsPage> createState() => _SettingsPageState();
}

class _SettingsPageState extends State<SettingsPage> {
  final _nameController = TextEditingController();
  final _listenController = TextEditingController();
  final _linkListenController = TextEditingController();
  final _discoveryPortController = TextEditingController();
  bool _discoveryEnabled = true;

  bool _loading = true;
  bool _saving = false;
  bool _stopping = false;
  bool _restartRequired = false;
  String? _error;
  String? _notice;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _nameController.dispose();
    _listenController.dispose();
    _linkListenController.dispose();
    _discoveryPortController.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
      _notice = null;
    });
    try {
      final config = await widget.api.config();
      if (!mounted) {
        return;
      }
      setState(() {
        _nameController.text = config.deviceName;
        _listenController.text = config.listen;
        _linkListenController.text = config.linkListen;
        _discoveryPortController.text = '${config.discoveryPort}';
        _discoveryEnabled = config.discoveryEnabled;
        _restartRequired = false;
        _loading = false;
      });
    } on Object catch (err) {
      if (!mounted) {
        return;
      }
      setState(() {
        _error = '读取配置失败：$err';
        _loading = false;
      });
    }
  }

  Future<void> _save() async {
    if (_saving || _loading) {
      return;
    }
    final port = int.tryParse(_discoveryPortController.text.trim());
    if (port == null || port < 1 || port > 65535) {
      setState(() => _error = '发现端口需在 1-65535 之间');
      return;
    }
    setState(() {
      _saving = true;
      _error = null;
      _notice = null;
    });
    try {
      final result = await widget.api.updateConfig(
        deviceName: _nameController.text.trim(),
        listen: _listenController.text.trim(),
        linkListen: _linkListenController.text.trim(),
        discoveryEnabled: _discoveryEnabled,
        discoveryPort: port,
      );
      if (!mounted) {
        return;
      }
      setState(() {
        _restartRequired = result.restartRequired;
        _notice = result.restartRequired
            ? '已保存；监听地址或发现设置需重启本机服务后生效'
            : '已保存';
      });
    } on Object catch (err) {
      if (mounted) {
        setState(() => _error = '保存失败：$err');
      }
    } finally {
      if (mounted) {
        setState(() => _saving = false);
      }
    }
  }

  Future<void> _stopService() async {
    if (_stopping) {
      return;
    }
    setState(() {
      _stopping = true;
      _error = null;
    });
    final stopped = await widget.onStopService();
    if (!mounted) {
      return;
    }
    setState(() => _stopping = false);
    if (stopped) {
      Navigator.of(context).pop();
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final busy = _saving || _stopping;
    return Scaffold(
      backgroundColor: MeshColors.bg,
      body: SafeArea(
        child: Column(
          children: [
            if (busy)
              const SizedBox(
                height: 2,
                child: LinearProgressIndicator(
                  minHeight: 2,
                  color: MeshColors.primary,
                  backgroundColor: Colors.transparent,
                ),
              ),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(16, 6, 16, 16),
                children: [
                  SoftPageHead(
                    title: '设置',
                    subtitle: '本机服务、设备与使用引导',
                    actions: [
                      SoftIconButton(
                        icon: Icons.arrow_back_rounded,
                        tooltip: '返回',
                        onPressed: () => Navigator.of(context).pop(),
                      ),
                    ],
                  ),
                  _buildServiceCard(context),
                  const SizedBox(height: 12),
                  _buildGuideCard(context),
                  const SizedBox(height: 12),
                  _buildDeviceCard(context, theme),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildServiceCard(BuildContext context) {
    final theme = Theme.of(context);
    return SoftCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Icon(Icons.dns_outlined, size: 19, color: MeshColors.primary),
              const SizedBox(width: 8),
              Text('本机服务', style: theme.textTheme.titleMedium),
              const Spacer(),
              const SoftTag(label: '运行中', dotColor: MeshColors.green, primary: true),
            ],
          ),
          const SizedBox(height: 10),
          Text(
            '服务需要手动开启，不会随界面自动启动；关闭界面后服务继续运行，再次打开界面会连接已有服务。',
            style: theme.textTheme.bodySmall,
          ),
          if (widget.version.isNotEmpty) ...[
            const SizedBox(height: 6),
            Text('版本 ${widget.version}', style: theme.textTheme.bodySmall),
          ],
          const SizedBox(height: 12),
          SoftSecondaryButton(
            key: const ValueKey('settings-stop-service'),
            icon: Icons.stop_circle_outlined,
            label: _stopping ? '正在停止…' : '停止本机服务',
            expand: true,
            onPressed: _stopping ? null : _stopService,
          ),
        ],
      ),
    );
  }

  Widget _buildGuideCard(BuildContext context) {
    final theme = Theme.of(context);
    const steps = [
      ('启动服务', '点「接管」页的服务卡片手动启动本机服务；界面不会自动拉起服务。'),
      ('配对设备', '在「设备」页生成 6 位配对码，在另一台电脑输入即可完成配对。'),
      ('开启接管', '在「接管」页开启键鼠接管，鼠标可跨屏移动；Ctrl+Alt+Esc 紧急释放键鼠。'),
      ('远程画面', '在「画面」页调整参数并打开预览窗口；画面窗口内键鼠操作会转发给对端。'),
    ];
    return SoftCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Icon(Icons.menu_book_outlined,
                  size: 19, color: MeshColors.primary),
              const SizedBox(width: 8),
              Text('首次使用引导', style: theme.textTheme.titleMedium),
            ],
          ),
          const SizedBox(height: 6),
          for (var i = 0; i < steps.length; i++)
            Padding(
              padding: const EdgeInsets.only(top: 10),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  SoftTag(label: '${i + 1}', primary: true),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          steps[i].$1,
                          style: const TextStyle(
                            fontSize: 13,
                            fontWeight: FontWeight.w700,
                            color: MeshColors.text,
                          ),
                        ),
                        const SizedBox(height: 2),
                        Text(steps[i].$2, style: theme.textTheme.bodySmall),
                      ],
                    ),
                  ),
                ],
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildDeviceCard(BuildContext context, ThemeData theme) {
    return SoftCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Icon(Icons.tune_rounded, size: 19, color: MeshColors.primary),
              const SizedBox(width: 8),
              Text('设备与网络', style: theme.textTheme.titleMedium),
            ],
          ),
          const SizedBox(height: 12),
          if (_error != null) ...[
            Text(
              _error!,
              style: theme.textTheme.bodySmall?.copyWith(
                color: MeshColors.danger,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 8),
          ],
          if (_notice != null) ...[
            Text(
              _notice!,
              style: theme.textTheme.bodySmall?.copyWith(
                color: MeshColors.green,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 8),
          ],
          if (_loading)
            const Padding(
              padding: EdgeInsets.symmetric(vertical: 18),
              child: Center(child: CircularProgressIndicator()),
            )
          else ...[
            TextField(
              key: const ValueKey('settings-name'),
              controller: _nameController,
              maxLength: 48,
              decoration: softInputDecoration(labelText: '设备名称'),
            ),
            const SizedBox(height: 10),
            TextField(
              key: const ValueKey('settings-listen'),
              controller: _listenController,
              decoration: softInputDecoration(labelText: '本地 API 监听地址'),
            ),
            const SizedBox(height: 10),
            TextField(
              key: const ValueKey('settings-link-listen'),
              controller: _linkListenController,
              decoration: softInputDecoration(labelText: '对端链路监听地址'),
            ),
            const SizedBox(height: 6),
            Row(
              children: [
                Expanded(
                  child: Text(
                    '局域网自动发现',
                    style: theme.textTheme.bodyMedium,
                  ),
                ),
                Switch(
                  key: const ValueKey('settings-discovery'),
                  value: _discoveryEnabled,
                  onChanged: (value) => setState(() => _discoveryEnabled = value),
                ),
              ],
            ),
            TextField(
              key: const ValueKey('settings-discovery-port'),
              controller: _discoveryPortController,
              keyboardType: TextInputType.number,
              decoration: softInputDecoration(labelText: '发现端口（UDP，默认 47801）'),
            ),
            if (_restartRequired) ...[
              const SizedBox(height: 4),
              Text(
                '保存后如修改了监听地址或发现设置，请停止并重新启动本机服务。',
                style: theme.textTheme.bodySmall,
              ),
            ],
            const SizedBox(height: 14),
            Row(
              children: [
                Expanded(
                  child: SoftSecondaryButton(
                    label: '重新读取',
                    icon: Icons.refresh_rounded,
                    onPressed: _saving ? null : _load,
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: SoftPrimaryButton(
                    key: const ValueKey('settings-save'),
                    label: _saving ? '保存中…' : '保存设置',
                    icon: Icons.save_outlined,
                    onPressed: _saving ? null : _save,
                  ),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }
}
