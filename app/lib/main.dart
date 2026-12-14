import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';

import 'health.dart';

const _healthUrl = 'http://127.0.0.1:47800/healthz';

void main() => runApp(const MeshDeskApp());

class MeshDeskApp extends StatelessWidget {
  const MeshDeskApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'MeshDesk',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(seedColor: const Color(0xFF3D6DF2)),
        useMaterial3: true,
      ),
      home: const HomePage(),
    );
  }
}

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  Timer? _timer;
  Health _health = const Health(ok: false);
  bool _checking = true;

  @override
  void initState() {
    super.initState();
    _poll();
    _timer = Timer.periodic(const Duration(seconds: 3), (_) => _poll());
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<void> _poll() async {
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 1);
    Health health;
    try {
      final request = await client.getUrl(Uri.parse(_healthUrl));
      final response = await request.close();
      final body = await response.transform(utf8.decoder).join();
      health = Health.parse(response.statusCode, body);
    } catch (_) {
      health = const Health(ok: false);
    } finally {
      client.close(force: true);
    }
    if (!mounted) {
      return;
    }
    setState(() {
      _health = health;
      _checking = false;
    });
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Scaffold(
      appBar: AppBar(
        title: const Text('MeshDesk'),
        actions: [
          IconButton(
            tooltip: '立即检测',
            onPressed: _poll,
            icon: const Icon(Icons.refresh),
          ),
        ],
      ),
      body: Padding(
        padding: const EdgeInsets.all(20),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _StatusCard(
              online: _health.ok,
              version: _health.version,
              checking: _checking,
            ),
            const SizedBox(height: 20),
            Text('设备', style: theme.textTheme.titleMedium),
            const SizedBox(height: 8),
            const Expanded(child: _EmptyDevices()),
            Text(
              'M0 骨架 · 设备发现与输入共享将在 M1 接入',
              style: theme.textTheme.bodySmall,
            ),
          ],
        ),
      ),
    );
  }
}

class _StatusCard extends StatelessWidget {
  const _StatusCard({
    required this.online,
    required this.checking,
    this.version,
  });

  final bool online;
  final bool checking;
  final String? version;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final Color color;
    final String label;
    if (checking) {
      color = theme.colorScheme.outline;
      label = '正在连接 meshd…';
    } else if (online) {
      color = const Color(0xFF2E7D32);
      label = version == null ? 'meshd 在线' : 'meshd 在线 · v$version';
    } else {
      color = theme.colorScheme.error;
      label = 'meshd 未运行';
    }

    return Card(
      child: ListTile(
        leading: Icon(Icons.circle, size: 14, color: color),
        title: const Text('守护进程'),
        subtitle: Text(label),
        trailing: online
            ? const Chip(label: Text('已连接'))
            : const Chip(label: Text('离线')),
      ),
    );
  }
}

class _EmptyDevices extends StatelessWidget {
  const _EmptyDevices();

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        border: Border.all(color: theme.colorScheme.outlineVariant),
        borderRadius: BorderRadius.circular(12),
      ),
      child: Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(
              Icons.devices_other,
              size: 40,
              color: theme.colorScheme.outline,
            ),
            const SizedBox(height: 8),
            Text('还没有发现设备', style: theme.textTheme.bodyMedium),
            const SizedBox(height: 4),
            Text(
              '同一局域网内的机器会自动出现',
              style: theme.textTheme.bodySmall,
            ),
          ],
        ),
      ),
    );
  }
}
