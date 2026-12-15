import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:meshdesk/home_page.dart';

import 'fake_api.dart';

void main() {
  testWidgets('主界面渲染状态、设备、布局与剪贴板', (tester) async {
    tester.view.physicalSize = const Size(900, 2600);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final api = fakeApi();
    await tester.pumpWidget(MaterialApp(home: HomePage(api: api)));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 50));

    expect(find.text('键鼠接管'), findsOneWidget);
    expect(find.text('设备 (2)'), findsOneWidget);
    expect(find.text('PC-B'), findsWidgets);
    expect(find.text('PC-C'), findsWidgets);
    expect(find.text('123456'), findsOneWidget);
    expect(find.text('屏幕布局'), findsOneWidget);
    expect(find.text('剪贴板'), findsOneWidget);
    expect(find.text('hello from test'), findsOneWidget);
    expect(find.textContaining('后端 uinput'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });
}
