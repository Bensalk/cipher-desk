import 'dart:io';

import 'package:cipher_desk/platform/windows_signin.dart';
import 'package:cipher_desk/state/ask_again_setting.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  const hour = Duration(hours: 1);
  const minute = 60 * 1000;

  PcTime at(int minutes, {int signIn = 7, int clockAhead = 0}) => PcTime(
        clock: 1800000000000 + (minutes + clockAhead) * minute,
        running: 5000000 + minutes * minute,
        signIn: signIn,
      );

  test('a confirmation lasts as long as was chosen', () {
    PcTime? now = at(0);
    final last = LastConfirmed(() => now);
    expect(last.within(hour), isFalse, reason: 'never confirmed');
    now = at(5);
    last.now();
    expect(last.within(Duration.zero), isFalse, reason: 'every time');
    now = at(64);
    expect(last.within(hour), isTrue);
    expect(last.within(const Duration(minutes: 15)), isFalse);
    now = at(65);
    expect(last.within(hour), isFalse);
    now = null;
    expect(last.within(hour), isFalse, reason: 'Windows gives no time');
  });

  test('it goes on after the app was closed, but not after a restart or with a changed clock', () {
    final dir = Directory.systemTemp.createTempSync('last_confirmed');
    addTearDown(() => dir.deleteSync(recursive: true));
    final path = '${dir.path}/last_confirmed.json';
    bool stillCounts(PcTime? now) => (LastConfirmed(() => now)..path = path).within(hour);
    expect(stillCounts(at(1)), isFalse);
    (LastConfirmed(() => at(0))..path = path).now();
    expect(stillCounts(at(59)), isTrue);
    expect(stillCounts(at(60)), isFalse);
    expect(stillCounts(at(10, clockAhead: 1)), isTrue, reason: 'a small correction');
    expect(stillCounts(at(10, clockAhead: -30)), isFalse, reason: 'clock put back');
    expect(stillCounts(at(10, clockAhead: 30)), isFalse, reason: 'clock put forward');
    expect(stillCounts(at(10, signIn: 8)), isFalse, reason: 'a new sign-in');
    expect(stillCounts(at(-10)), isFalse, reason: 'runs shorter than then: restarted');
    for (final bad in ['', '[]', '{"clock": 1, "running": "2", "sign_in": 7}']) {
      File(path).writeAsStringSync(bad);
      expect(stillCounts(at(1)), isFalse, reason: bad);
    }
  });

  test('Windows tells the time and the sign-in', () {
    final first = readPcTime()!;
    final second = readPcTime()!;
    expect(first.signIn, isNot(0));
    expect(second.signIn, first.signIn);
    expect(first.running, greaterThan(0));
    expect(second.running, greaterThanOrEqualTo(first.running));
  }, skip: !Platform.isWindows);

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
