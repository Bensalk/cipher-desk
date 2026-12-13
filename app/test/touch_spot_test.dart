import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/session/touch_spot.dart';

void main() {
  Duration ms(int v) => Duration(milliseconds: v);

  test('nothing is shown before a touch', () {
    final s = TouchSpot();
    expect(s.visibleAt(ms(0)), isNull);
    expect(s.hideAt, isNull);
  });

  test('the pointer shows exactly where the finger is and follows it', () {
    final s = TouchSpot();
    s.touch(500, 400, ms(1000));
    expect(s.visibleAt(ms(1000)), (x: 500, y: 400));
    s.touch(520, 410, ms(1100));
    expect(s.visibleAt(ms(1100)), (x: 520, y: 410));
  });

  test('it goes about a second after the finger is lifted', () {
    final s = TouchSpot();
    s.touch(500, 400, ms(1000));
    s.lift(ms(1200));
    expect(s.visibleAt(ms(2100)), (x: 500, y: 400));
    expect(s.visibleAt(ms(2200)), isNull);
    expect(s.hideAt, isNull);
  });

  test('a resting finger hides it after about five seconds', () {
    final s = TouchSpot();
    s.touch(500, 400, ms(1000));
    expect(s.visibleAt(ms(5900)), isNotNull);
    expect(s.visibleAt(ms(6000)), isNull);
    // Moving again brings it back.
    s.touch(501, 400, ms(7000));
    expect(s.visibleAt(ms(7000)), (x: 501, y: 400));
  });

  test('a tap shows the spot the click was sent to, then goes', () {
    final s = TouchSpot();
    s.touch(512, 393, ms(1000)); // finger down
    s.lift(ms(1050)); // finger up (comes before the tap is handled)
    // The second tap of a double-tap is sent to the first tap's spot.
    s.clicked(500, 400, ms(1050), fingerDown: false);
    expect(s.visibleAt(ms(1060)), (x: 500, y: 400));
    expect(s.visibleAt(ms(2050)), isNull);
  });

  test('a long press keeps it while the finger stays down', () {
    final s = TouchSpot();
    s.touch(300, 200, ms(0));
    s.clicked(300, 200, ms(500), fingerDown: true);
    expect(s.visibleAt(ms(3000)), (x: 300, y: 200));
    s.lift(ms(3000));
    expect(s.visibleAt(ms(4000)), isNull);
  });

  test('lifting never keeps it longer than the resting limit', () {
    final s = TouchSpot();
    s.touch(10, 10, ms(0));
    s.lift(ms(4900)); // would be 5900, later than the 5000 limit
    expect(s.visibleAt(ms(5000)), isNull);
  });

  test('two fingers hide it at once', () {
    final s = TouchSpot();
    s.touch(10, 10, ms(0));
    s.hide();
    expect(s.visibleAt(ms(1)), isNull);
  });

  testWidgets('the pointer is drawn with its tip in the top-left corner', (t) async {
    await t.pumpWidget(
      const Directionality(
        textDirection: TextDirection.ltr,
        child: Stack(
          children: [
            Positioned(left: 40, top: 30, child: TouchPointerArrow(key: Key('p'))),
          ],
        ),
      ),
    );
    final box = t.getRect(find.byKey(const Key('p')));
    expect(box.topLeft, const Offset(40, 30));
    expect(box.size, TouchPointerArrow.baseSize);
  });

  testWidgets('a larger scale makes a larger pointer, tip still in the corner', (t) async {
    await t.pumpWidget(
      const Directionality(
        textDirection: TextDirection.ltr,
        child: Stack(
          children: [
            Positioned(left: 40, top: 30, child: TouchPointerArrow(key: Key('p'), scale: 1.5)),
          ],
        ),
      ),
    );
    final box = t.getRect(find.byKey(const Key('p')));
    expect(box.topLeft, const Offset(40, 30));
    expect(box.size, const Size(18, 28.5));
  });

  test('normal size follows the picture; Larger is 1.5 times; never tiny', () {
    expect(TouchPointerArrow.scaleFor(1, largerSize: false), 1);
    expect(TouchPointerArrow.scaleFor(0.8, largerSize: false), 0.8);
    expect(TouchPointerArrow.scaleFor(0.8, largerSize: true), closeTo(1.2, 1e-9));
    expect(TouchPointerArrow.scaleFor(0.2, largerSize: false), TouchPointerArrow.smallest);
    expect(TouchPointerArrow.scaleFor(2, largerSize: true), 3);
  });
}
