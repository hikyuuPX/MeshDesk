import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:meshdesk/api.dart';
import 'package:meshdesk/daemon.dart';
import 'package:meshdesk/home_page.dart';

import 'fake_api.dart';

class _FakeDaemon extends DaemonController {
  bool stopped = false;
  int ensureCalls = 0;

  @override
  Future<bool> ensureRunning() async {
    ensureCalls++;
    return true;
  }

  @override
  Future<void> stop(MeshDeskApi api) async {
    await api.shutdown();
    stopped = true;
  }
}

Future<void> _pumpHome(
  WidgetTester tester,
  MeshDeskApi api, {
  DaemonController? daemon,
}) async {
  tester.view.physicalSize = const Size(1000, 3200);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(home: HomePage(api: api, daemon: daemon)),
  );
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 50));
}

void main() {
  testWidgets('默认不随界面启动本机服务', (tester) async {
    final daemon = _FakeDaemon();
    await tester.pumpWidget(
      MaterialApp(
        home: HomePage(tokenPath: '/nonexistent/meshdesk/token', daemon: daemon),
      ),
    );
    await tester.pump();
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 100)),
    );
    await tester.pump();

    expect(daemon.ensureCalls, 0);
    expect(find.text('启动本机服务'), findsOneWidget);
    expect(find.text('本机服务未启动'), findsOneWidget);
  });

  testWidgets('主界面渲染状态、设备、布局与剪贴板', (tester) async {
    final api = fakeApi();
    await _pumpHome(tester, api);

    expect(find.text('键鼠接管'), findsOneWidget);
    expect(find.textContaining('uinput 后端'), findsOneWidget);
    expect(find.byKey(const ValueKey('tab-1')), findsOneWidget);

    await tester.tap(find.byKey(const ValueKey('tab-1')));
    await tester.pumpAndSettle();
    expect(find.text('同一局域网'), findsOneWidget);
    expect(find.text('PC-B'), findsWidgets);
    expect(find.text('PC-C'), findsWidgets);
    expect(find.text('123 456'), findsOneWidget);

    await tester.tap(find.byKey(const ValueKey('tab-3')));
    await tester.pumpAndSettle();
    expect(find.text('屏幕布局'), findsOneWidget);

    await tester.tap(find.byKey(const ValueKey('tab-4')));
    await tester.pumpAndSettle();
    expect(find.text('hello from test'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('界面内编辑并保存共享布局', (tester) async {
    final client = FakeClient();
    final api = fakeApi(client);
    await _pumpHome(tester, api);
    await tester.tap(find.byKey(const ValueKey('tab-3')));
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const ValueKey('layout-edit')));
    await tester.pumpAndSettle();
    expect(find.text('编辑屏幕布局'), findsOneWidget);

    // 直接把第二块屏幕向右拖一整块屏的宽度，应吸附到 2560+1920=4480。
    final box = tester.renderObject<RenderBox>(
      find.byKey(const ValueKey('layout-box-1')),
    );
    await tester.drag(
      find.byKey(const ValueKey('layout-box-1')),
      Offset(box.size.width * 1.5, 0),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('layout-save')));
    await tester.pumpAndSettle();

    expect(client.requests, contains('PUT /api/v1/layout'));
    final body = client.bodies.single! as Map<String, dynamic>;
    final layout = body['layout'] as List;
    expect((layout[1] as Map)['x'], greaterThan(2560));
    expect(find.text('编辑屏幕布局'), findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets('布局编辑器拒绝重叠屏幕', (tester) async {
    final api = fakeApi();
    await _pumpHome(tester, api);
    await tester.tap(find.byKey(const ValueKey('tab-3')));
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const ValueKey('layout-edit')));
    await tester.pumpAndSettle();
    // 把第二块屏幕向左拖过半，与第一块屏幕重叠。
    final box = tester.renderObject<RenderBox>(
      find.byKey(const ValueKey('layout-box-1')),
    );
    await tester.drag(
      find.byKey(const ValueKey('layout-box-1')),
      Offset(-box.size.width * 0.8, 0),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('layout-save')));
    await tester.pump();

    expect(find.textContaining('重叠'), findsOneWidget);
    expect(find.text('编辑屏幕布局'), findsOneWidget);
  });

  testWidgets('停止本机服务并显示离线视图', (tester) async {
    final client = FakeClient();
    final api = fakeApi(client);
    final daemon = _FakeDaemon();
    await _pumpHome(tester, api, daemon: daemon);

    await tester.tap(find.byKey(const ValueKey('stop-daemon')));
    await tester.pumpAndSettle();
    expect(find.text('停止本机服务？'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, '停止'));
    await tester.pumpAndSettle();

    expect(daemon.stopped, isTrue);
    expect(client.lastPath, '/api/v1/shutdown');
    expect(find.text('meshd 未运行或无法连接'), findsOneWidget);
    expect(find.text('启动本机服务'), findsOneWidget);
    expect(find.text('本机服务已停止'), findsOneWidget);
  });

  testWidgets('设置页可修改设备名并保存配置', (tester) async {
    final client = FakeClient();
    final api = fakeApi(client);
    final daemon = _FakeDaemon();
    await _pumpHome(tester, api, daemon: daemon);

    await tester.tap(find.byKey(const ValueKey('open-settings')));
    await tester.pumpAndSettle();
    expect(find.text('设置'), findsOneWidget);
    expect(find.text('首次使用引导'), findsOneWidget);

    final nameField = find.byKey(const ValueKey('settings-name'));
    expect(
      tester.widget<TextField>(nameField).controller?.text,
      'PC-A',
    );
    await tester.enterText(nameField, 'PC-A-NEW');
    await tester.tap(find.byKey(const ValueKey('settings-save')));
    await tester.pumpAndSettle();

    expect(client.lastMethod, 'PUT');
    expect(client.lastPath, '/api/v1/config');
    expect(client.lastBody, isA<Map<String, dynamic>>());
    final body = client.lastBody as Map<String, dynamic>;
    expect(body['device_name'], 'PC-A-NEW');
    expect(body['discovery_port'], 47801);
    expect(find.text('已保存'), findsOneWidget);
  });

  testWidgets('布局编辑器可识别本机屏幕', (tester) async {
    final client = FakeClient();
    final api = fakeApi(client);
    final daemon = _FakeDaemon();
    await _pumpHome(tester, api, daemon: daemon);

    await tester.tap(find.text('布局'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('layout-edit')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('layout-detect')));
    await tester.pumpAndSettle();

    expect(client.requests, contains('GET /api/v1/screens'));
    expect(find.byKey(const ValueKey('layout-box-2')), findsOneWidget);
    await tester.ensureVisible(find.byKey(const ValueKey('layout-save')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('layout-save')));
    await tester.pumpAndSettle();

    expect(client.requests, contains('PUT /api/v1/layout'));
    final body = client.bodies.single! as Map<String, dynamic>;
    final layout = (body['layout'] as List).whereType<Map<String, dynamic>>().toList();
    expect(layout.length, 3);
    final widths = layout.map((rect) => rect['width']).toSet();
    expect(widths, containsAll(<int>[2560, 1920]));
    final local = layout.where((rect) => rect['device_id'] == 'dev-a').toList();
    expect(local.length, 2);
  });
}
