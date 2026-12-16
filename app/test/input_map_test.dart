import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:meshdesk/input_map.dart';

void main() {
  test('常用键映射到 Linux evdev 键码', () {
    expect(evdevFromHidUsage(PhysicalKeyboardKey.keyA.usbHidUsage), 30);
    expect(evdevFromHidUsage(PhysicalKeyboardKey.keyZ.usbHidUsage), 44);
    expect(evdevFromHidUsage(PhysicalKeyboardKey.digit1.usbHidUsage), 2);
    expect(evdevFromHidUsage(PhysicalKeyboardKey.escape.usbHidUsage), 1);
    expect(evdevFromHidUsage(PhysicalKeyboardKey.enter.usbHidUsage), 28);
    expect(evdevFromHidUsage(PhysicalKeyboardKey.arrowRight.usbHidUsage), 106);
    expect(evdevFromHidUsage(PhysicalKeyboardKey.controlLeft.usbHidUsage), 29);
    expect(evdevFromHidUsage(PhysicalKeyboardKey.altRight.usbHidUsage), 100);
    expect(evdevFromHidUsage(PhysicalKeyboardKey.f12.usbHidUsage), 88);
  });

  test('未知键返回 null', () {
    expect(evdevFromHidUsage(0x00070000), isNull);
  });
}
