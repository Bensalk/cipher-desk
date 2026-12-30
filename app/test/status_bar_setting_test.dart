import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/state/settings.dart';
import 'package:cipher_desk/state/status_bar_setting.dart';

void main() {
  late Directory dir;
  late String path;

  setUp(() {
    dir = Directory.systemTemp.createTempSync('status_bar_test');
    path = '${dir.path}${Platform.pathSeparator}status_bar.json';
  });

  tearDown(() => dir.deleteSync(recursive: true));

  test('no file or a damaged one: the status bar is shown', () {
    expect(loadHideStatusBar(path), isFalse);
    for (final text in ['{not json', '["hide_status_bar"]', '{"hide_status_bar":"yes"}']) {
      File(path).writeAsStringSync(text);
      expect(loadHideStatusBar(path), isFalse);
    }
  });

  test('saving and loading keeps the choice', () {
    for (final hide in [true, false]) {
      expect(saveHideStatusBar(path, hide: hide), isTrue);
      expect(loadHideStatusBar(path), hide);
    }
  });

  test('loading does not notify, changing does', () {
    final s = AppSettings();
    var notified = 0;
    s.addListener(() => notified++);
    expect(s.hideStatusBar, isFalse);
    s.loadHideStatusBar(true);
    s.hideStatusBar = true;
    expect(notified, 0);
    s.hideStatusBar = false;
    expect(notified, 1);
  });
}
