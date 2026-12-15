import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:meshdesk/stream_params.dart';

void main() {
  test('StreamParams labels reflect selected values', () {
    const params = StreamParams(width: 1280, height: 720, fps: 60, bitrateKbps: 4000);
    expect(params.resolutionLabel, '1280×720');
    expect(params.fpsLabel, '60 fps');
    expect(params.bitrateLabel, '4 Mbps');
    expect(params.summary, '1280×720 · 60 fps · 4 Mbps');

    const auto = StreamParams();
    expect(auto.resolutionLabel, '原始');
    expect(auto.bitrateLabel, '8 Mbps');
  });

  testWidgets('StreamParamsPanel emits changed resolution, fps and bitrate',
      (tester) async {
    StreamParams current = const StreamParams();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: StatefulBuilder(
            builder: (context, setState) => StreamParamsPanel(
              value: current,
              onChanged: (value) => setState(() => current = value),
            ),
          ),
        ),
      ),
    );

    await tester.tap(find.byKey(const ValueKey('stream-resolution')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('1280×720').last);
    await tester.pumpAndSettle();
    expect(current.width, 1280);
    expect(current.height, 720);

    await tester.tap(find.byKey(const ValueKey('stream-fps')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('60 fps').last);
    await tester.pumpAndSettle();
    expect(current.fps, 60);

    await tester.tap(find.byKey(const ValueKey('stream-bitrate')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('12 Mbps').last);
    await tester.pumpAndSettle();
    expect(current.bitrateKbps, 12000);

    expect(find.text('1280×720 · 60 fps · 12 Mbps'), findsOneWidget);
  });
}
