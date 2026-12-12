import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/session/touch_taps.dart';

void main() {
  Duration ms(int v) => Duration(milliseconds: v);

  test('a quick second tap close to the first goes to the same spot', () {
    final s = DoubleTapSnap();
    final a = s.place(localX: 100, localY: 100, x: 500, y: 400, now: ms(1000));
    expect(a.snapped, isFalse);
    expect((a.x, a.y), (500, 400));
    final b = s.place(localX: 108, localY: 95, x: 512, y: 393, now: ms(1250));
    expect(b.snapped, isTrue);
    expect((b.x, b.y), (500, 400));
    expect(b.sinceLast, ms(250));
  });

  test('a slow second tap is a separate click where it lands', () {
    final s = DoubleTapSnap();
    s.place(localX: 100, localY: 100, x: 500, y: 400, now: ms(1000));
    final b = s.place(localX: 102, localY: 101, x: 503, y: 401, now: ms(1700));
    expect(b.snapped, isFalse);
    expect((b.x, b.y), (503, 401));
  });

  test('a quick tap somewhere else is not moved', () {
    final s = DoubleTapSnap();
    s.place(localX: 100, localY: 100, x: 500, y: 400, now: ms(1000));
    final b = s.place(localX: 300, localY: 100, x: 800, y: 400, now: ms(1200));
    expect(b.snapped, isFalse);
    expect((b.x, b.y), (800, 400));
  });

  test('a triple-tap stays on the first spot', () {
    final s = DoubleTapSnap();
    s.place(localX: 100, localY: 100, x: 500, y: 400, now: ms(1000));
    s.place(localX: 110, localY: 100, x: 515, y: 400, now: ms(1200));
    final c = s.place(localX: 95, localY: 108, x: 493, y: 411, now: ms(1400));
    expect(c.snapped, isTrue);
    expect((c.x, c.y), (500, 400));
  });

  test('reset forgets the last tap', () {
    final s = DoubleTapSnap();
    s.place(localX: 100, localY: 100, x: 500, y: 400, now: ms(1000));
    s.reset();
    final b = s.place(localX: 104, localY: 100, x: 506, y: 400, now: ms(1100));
    expect(b.snapped, isFalse);
    expect(b.sinceLast, isNull);
  });
}
