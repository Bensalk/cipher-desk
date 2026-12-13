import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/state/touch_pointer_setting.dart';

void main() {
  late Directory dir;
  late String path;

  setUp(() {
    dir = Directory.systemTemp.createTempSync('touch_pointer_test');
    path = '${dir.path}${Platform.pathSeparator}touch_pointer.json';
  });

  tearDown(() => dir.deleteSync(recursive: true));

  test('no file means the normal size', () {
    expect(loadLargerTouchPointer(path), isFalse);
  });

  test('saving and loading keeps the choice', () {
    expect(saveLargerTouchPointer(path, larger: true), isTrue);
    expect(loadLargerTouchPointer(path), isTrue);
    expect(saveLargerTouchPointer(path, larger: false), isTrue);
    expect(loadLargerTouchPointer(path), isFalse);
  });

  test('a damaged file means the normal size', () {
    File(path).writeAsStringSync('{not json');
    expect(loadLargerTouchPointer(path), isFalse);
    File(path).writeAsStringSync('["larger"]');
    expect(loadLargerTouchPointer(path), isFalse);
  });
}
