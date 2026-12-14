import 'package:flutter_test/flutter_test.dart';
import 'package:meshdesk/health.dart';

void main() {
  test('健康响应解析成功', () {
    final health = Health.parse(200, '{"ok":true,"version":"0.1.0"}');
    expect(health.ok, isTrue);
    expect(health.version, '0.1.0');
  });

  test('非 200 视为离线', () {
    final health = Health.parse(500, '{"ok":true}');
    expect(health.ok, isFalse);
  });

  test('非法 JSON 视为离线', () {
    final health = Health.parse(200, 'not json');
    expect(health.ok, isFalse);
  });
}
