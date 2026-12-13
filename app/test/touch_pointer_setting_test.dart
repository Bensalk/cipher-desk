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
    expect(loadTouchPointerSize(path), TouchPointerSize.normal);
  });

  test('saving and loading keeps each choice', () {
    for (final size in TouchPointerSize.values) {
      expect(saveTouchPointerSize(path, size), isTrue);
      expect(loadTouchPointerSize(path), size);
    }
  });

  test('a file saved by v1.2.7 still loads', () {
    File(path).writeAsStringSync('{"touch_pointer":"larger"}');
    expect(loadTouchPointerSize(path), TouchPointerSize.larger);
    File(path).writeAsStringSync('{"touch_pointer":"normal"}');
    expect(loadTouchPointerSize(path), TouchPointerSize.normal);
  });

  test('a damaged or unknown file means the normal size', () {
    File(path).writeAsStringSync('{not json');
    expect(loadTouchPointerSize(path), TouchPointerSize.normal);
    File(path).writeAsStringSync('["larger"]');
    expect(loadTouchPointerSize(path), TouchPointerSize.normal);
    File(path).writeAsStringSync('{"touch_pointer":"huge"}');
    expect(loadTouchPointerSize(path), TouchPointerSize.normal);
  });
}
