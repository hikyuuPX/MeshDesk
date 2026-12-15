import 'package:flutter_test/flutter_test.dart';
import 'package:meshdesk/viewer_window.dart';

void main() {
  test('识别独立画面窗口启动参数', () {
    expect(isViewerInvocation(const ['--viewer']), isTrue);
    expect(isViewerInvocation(const []), isFalse);
  });

  test('解析画面窗口的串流参数', () {
    final config = parseViewerArguments(const [
      '--viewer',
      '--peer=PC%20B',
      '--resolution=1920x1080',
      '--fps=60',
      '--bitrate=12000',
    ]);
    expect(config.peerName, 'PC B');
    expect(config.params.width, 1920);
    expect(config.params.height, 1080);
    expect(config.params.fps, 60);
    expect(config.params.bitrateKbps, 12000);
  });

  test('缺省参数回退到原始分辨率与默认帧率', () {
    final config = parseViewerArguments(const ['--viewer']);
    expect(config.peerName, '对端');
    expect(config.params.width, isNull);
    expect(config.params.height, isNull);
    expect(config.params.fps, 30);
    expect(config.params.bitrateKbps, 8000);
  });
}
