import 'package:cipher_desk/session/screen_stats.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  final t0 = DateTime(2026, 12, 20, 10);
  DateTime at(int ms) => t0.add(Duration(milliseconds: ms));

  test('nothing happened: no line', () {
    final s = ScreenStats(every: const Duration(seconds: 5));
    s.frame(const Duration(milliseconds: 2), const Duration(milliseconds: 3));
    expect(s.summary(at(10000)), isNull);
  });

  test('a line every 5 s with arrived and shown pictures', () {
    final s = ScreenStats(every: const Duration(seconds: 5));
    for (var i = 0; i < 50; i++) {
      s.arrived(at(i * 100));
      if (i.isEven) s.shown(at(i * 100 + 10), const Duration(milliseconds: 8), whole: i == 0);
    }
    s.frame(const Duration(milliseconds: 2), const Duration(milliseconds: 6));
    expect(s.summary(at(4000)), isNull, reason: 'not 5 s yet');
    final line = s.summary(at(5000))!;
    expect(line, contains('10.0 pictures/s arrived'));
    expect(line, contains('5.0/s shown (1 whole, 24 only the changed part)'));
    expect(line, contains('getting a picture ready avg 8 ms (max 8 ms)'));
    expect(line, contains('graphics chip avg 6 ms'));
    expect(s.summary(at(20000)), isNull, reason: 'starts over after a line');
  });

  test('key to screen counts the first key until the next picture', () {
    final s = ScreenStats(every: const Duration(seconds: 5));
    s.keyDown(at(0));
    s.keyDown(at(30)); // same wait: the first key counts
    s.shown(at(120), Duration.zero, whole: false);
    s.keyDown(at(1000));
    s.shown(at(4000), Duration.zero, whole: false); // too late: dropped
    expect(s.summary(at(4500)), isNull);
    final line = s.summary(at(4500), early: true)!;
    expect(line, contains('key to screen avg 120 ms (max 120 ms) (1 keys)'));
  });
}
