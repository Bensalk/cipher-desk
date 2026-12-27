import 'dart:io';

import 'package:cipher_desk/state/view_memory.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  late Directory dir;
  late ViewMemory views;

  setUp(() {
    dir = Directory.systemTemp.createTempSync('view_memory_test');
    views = ViewMemory('${dir.path}${Platform.pathSeparator}views.json');
  });

  tearDown(() => dir.deleteSync(recursive: true));

  test('each connection has its own view', () {
    expect(views.of('a'), isNull);
    expect(views.keep('a', 'fit'), isTrue);
    expect(views.keep('b', 'original'), isTrue);
    expect(views.keep('a', 'stretch'), isTrue);
    expect(views.of('a'), 'stretch');
    expect(views.of('b'), 'original');
    views.forget('a');
    expect(views.of('a'), isNull);
    expect(views.of('b'), 'original');
  });

  test('a damaged file means nothing was chosen yet', () {
    for (final text in ['{not json', '["fit"]', '{"a":3}', '']) {
      File(views.path).writeAsStringSync(text);
      expect(views.of('a'), isNull);
    }
    expect(views.keep('a', 'fit'), isTrue);
    expect(views.of('a'), 'fit');
  });

  test('a folder that cannot be written is no fault', () {
    final nowhere = ViewMemory('${dir.path}/missing/views.json');
    expect(nowhere.keep('a', 'fit'), isFalse);
    expect(nowhere.of('a'), isNull);
    nowhere.forget('a');
  });
}
