import 'dart:io';

import 'package:cipher_desk/state/ask_again_setting.dart';
import 'package:flutter_test/flutter_test.dart';

class _Clock extends Stopwatch {
  Duration time = Duration.zero;

  @override
  Duration get elapsed => time;
}

void main() {
  test('a confirmation lasts as long as was chosen', () {
    final clock = _Clock();
    final last = LastConfirmed(clock);
    const hour = Duration(hours: 1);
    expect(last.within(hour), isFalse, reason: 'never confirmed since the app started');
    clock.time = const Duration(minutes: 5);
    last.now();
    expect(last.within(Duration.zero), isFalse, reason: 'every time');
    clock.time = const Duration(minutes: 64);
    expect(last.within(hour), isTrue);
    expect(last.within(const Duration(minutes: 15)), isFalse);
    clock.time = const Duration(minutes: 65);
    expect(last.within(hour), isFalse);
  });

  test('the choice is kept; anything else means every time', () {
    final dir = Directory.systemTemp.createTempSync('ask_again');
    addTearDown(() => dir.deleteSync(recursive: true));
    final path = '${dir.path}/ask_again.json';
    expect(loadAskAgainSeconds(path), 0);
    for (final seconds in askAgainChoices.keys) {
      expect(saveAskAgainSeconds(path, seconds), isTrue);
      expect(loadAskAgainSeconds(path), seconds);
    }
    for (final bad in ['', '{"ask_again_seconds": 999999}', '[1]', '{"ask_again_seconds": "900"}']) {
      File(path).writeAsStringSync(bad);
      expect(loadAskAgainSeconds(path), 0, reason: bad);
    }
  });
}
