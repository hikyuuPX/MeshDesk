import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:meshdesk/api.dart';
import 'package:meshdesk/daemon.dart';
import 'package:meshdesk/home_page.dart';

import 'fake_api.dart';

class _FakeDaemon extends DaemonController {
  bool stopped = false;

  @override
  Future<bool> ensureRunning() async => true;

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

    await tester.enterText(find.byKey(const ValueKey('layout-x-1')), '4480');
    await tester.tap(find.byKey(const ValueKey('layout-save')));
    await tester.pumpAndSettle();

    expect(client.requests, contains('PUT /api/v1/layout'));
    final body = client.bodies.single! as Map<String, dynamic>;
    final layout = body['layout'] as List;
    expect((layout[1] as Map)['x'], 4480);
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
    await tester.enterText(find.byKey(const ValueKey('layout-x-1')), '1000');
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
}
