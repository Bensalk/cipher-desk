import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/session/remote_pointer.dart';

PointerShape shapeOf(int width, int height, List<int> rgba, {int hotX = 0, int hotY = 0}) =>
    PointerShape(
      width: width,
      height: height,
      hotX: hotX,
      hotY: hotY,
      rgba: Uint8List.fromList(rgba),
    );

void main() {
  final arrow = shapeOf(1, 1, [255, 255, 255, 255]);

  test('nothing is drawn until the remote computer sends a shape', () {
    final p = RemotePointer()..movedHere(5, 6, mouse: false);
    expect(p.look, PointerLook.unknown);
    expect(p.drawAt, isNull);
    p.show(arrow);
    expect(p.look, PointerLook.picture);
    expect(p.drawAt, (x: 5, y: 6));
  });

  test('a real mouse shows it itself; touch and the remote side are drawn', () {
    final p = RemotePointer()..show(arrow);
    p.movedHere(1, 1, mouse: true);
    expect(p.drawAt, isNull);
    p.movedHere(2, 2, mouse: false);
    expect(p.drawAt, (x: 2, y: 2));
    p.movedHere(3, 3, mouse: true);
    p.movedThere(4, 4);
    expect(p.drawAt, (x: 4, y: 4));
  });

  test('hidden and shown again, and forgotten on a new connection', () {
    final p = RemotePointer()
      ..show(arrow)
      ..movedHere(2, 2, mouse: false)
      ..hide();
    expect(p.drawAt, isNull);
    expect(p.shape, isNull);
    p.showUsual();
    expect(p.drawAt, (x: 2, y: 2));
    expect(p.shape, isNull);
    p.reset();
    expect(p.look, PointerLook.unknown);
    expect(p.drawAt, isNull);
  });

  test('a damaged picture becomes the usual arrow', () {
    final p = RemotePointer()..show(shapeOf(2, 2, [1, 2, 3, 4]));
    expect(p.look, PointerLook.usual);
    p.show(shapeOf(1, 1, [1, 2, 3, 4], hotX: 1));
    expect(p.look, PointerLook.usual);
  });

  test('enlarging keeps the colours, the size and the tip right', () {
    final s = shapeOf(4, 4, List.filled(64, 255), hotX: 1, hotY: 2).scaled(2.5);
    expect((s.width, s.height, s.hotX, s.hotY), (10, 10, 3, 5));
    expect(s.complete, isTrue);
    final middle = (5 * 10 + 5) * 4;
    expect(s.rgba.sublist(middle, middle + 4), [255, 255, 255, 255]);
    // See-through pixels do not darken their neighbours.
    final edge = shapeOf(2, 1, [200, 100, 50, 255, 0, 0, 0, 0]).scaled(3);
    for (var i = 0; i < edge.rgba.length; i += 4) {
      if (edge.rgba[i + 3] == 0) continue;
      expect(edge.rgba[i], closeTo(200, 3));
      expect(edge.rgba[i + 1], closeTo(100, 3));
    }
  });

  test('shrinking keeps thin lines visible', () {
    final line = List.filled(8 * 8 * 4, 0);
    for (var y = 0; y < 8; y++) {
      line[(y * 8 + 3) * 4 + 3] = 255;
    }
    final s = shapeOf(8, 8, line).scaled(0.5);
    expect((s.width, s.height), (4, 4));
    expect([for (var x = 0; x < 4; x++) s.rgba[(1 * 4 + x) * 4 + 3]].any((a) => a > 60), isTrue);
  });

  test('pixels in the order each system wants', () {
    final s = shapeOf(1, 1, [200, 100, 50, 128]);
    expect(s.premultiplied(), [100, 50, 25, 128]);
    expect(s.bgra(), [50, 100, 200, 128]);
  });

  group('gliding', () {
    Duration ms(num v) => Duration(microseconds: (v * 1000).round());

    test('the first place at once, the others on their way, always the exact end', () {
      final g = PointerGlide()..moved(100, 50, ms(0));
      expect(g.going, isFalse);
      expect(g.at(ms(0)), (x: 100.0, y: 50.0));
      g.moved(140, 10, ms(8));
      expect(g.going, isTrue);
      expect(g.behind(ms(8)), closeTo(16, 0.1));
      final half = g.at(ms(20));
      expect(half.x, inExclusiveRange(100, 140));
      expect(half.y, inExclusiveRange(10, 50));
      expect(g.at(ms(60)), (x: 140.0, y: 10.0));
      expect(g.going, isFalse);
      expect(g.behind(ms(60)), 0);
      // After a rest: a short way, not a jump.
      g.moved(150, 10, ms(500));
      expect(g.at(ms(500)), (x: 140.0, y: 10.0));
      expect(g.at(ms(508)).x, inExclusiveRange(140, 150));
      expect(g.at(ms(517)), (x: 150.0, y: 10.0));
      // Moved here meanwhile: at once, whatever still waited.
      g
        ..moved(200, 10, ms(520))
        ..jump(5, 5);
      expect(g.at(ms(521)), (x: 5.0, y: 5.0));
      expect(g.going, isFalse);
    });

    /// Steps the drawn pointer makes on a 144 Hz screen while the hand moves
    /// evenly, 3 pixels every [every] ms, and [arrives] says when a place comes.
    List<double> steps(double Function(double sent) arrives, {double every = 8.4}) {
      final g = PointerGlide();
      final places = <(double, int)>[];
      var last = 0.0;
      for (var n = 0; n < 1000; n++) {
        final t = arrives(n * every);
        if (t > last) last = t;
        places.add((last, n * 3));
      }
      var next = 0;
      var before = 0.0;
      final out = <double>[];
      for (var t = 0.0; t < 8000; t += 1000 / 144) {
        while (next < places.length && places[next].$1 <= t) {
          g.moved(places[next].$2, 0, ms(places[next].$1));
          next++;
        }
        final x = g.at(ms(t)).x;
        if (t > 1000) out.add(x - before);
        before = x;
      }
      return out;
    }

    const even = 3 / 8.4 * 1000 / 144;

    test('a line with gaps now and then, also with a slower mouse: hardly a stop', () {
      for (final every in [8.4, 12.0, 16.5]) {
        // Every 400 ms the line brings nothing for 100 ms.
        final s = steps((sent) {
          final into = sent % 400;
          return into < 100 ? sent - into + 100 : sent;
        }, every: every)
            .skip(144) // it has to notice first
            .toList();
        final usual = 3 / every * 1000 / 144;
        final stops = s.where((step) => step < usual / 4).length;
        expect(stops / s.length, lessThan(0.02), reason: 'every $every ms');
        expect(s.reduce(math.max), lessThan(usual * 2.5), reason: 'every $every ms');
      }
    });

    test('an even line: no later than before', () {
      final g = PointerGlide();
      for (var n = 0; n < 500; n++) {
        g.moved(n, 0, ms(n * 8.4));
        expect(g.behind(ms(n * 8.4)), lessThan(17));
      }
    });

    test('places that come in bunches: hardly a stop and no jump', () {
      for (final every in [30, 50, 100]) {
        final s = steps((sent) => (sent / every).ceil() * every.toDouble());
        final stops = s.where((step) => step < even / 4).length;
        expect(stops / s.length, lessThan(0.02), reason: 'every $every ms');
        expect(s.reduce(math.max), lessThan(even * 2.5), reason: 'every $every ms');
      }
    });

    test('a long stop of the line is made up for soon', () {
      final g = PointerGlide()..moved(0, 0, ms(0));
      for (var n = 1; n <= 60; n++) {
        g.moved(n, 0, ms(500)); // half a second at once
      }
      expect(g.behind(ms(500)), lessThan(250));
      expect(g.at(ms(800)).x, 60);
    });

    test('the log line tells gaps and bunches', () {
      final times = PlaceTimes();
      String? line;
      for (var t = 0; t <= 5000 && line == null; t += 50) {
        line = times.came(ms(t), 10) ?? times.came(ms(t + 1), 40);
      }
      expect(line, contains('longest 49 ms'));
      expect(line, contains('gaps over 32 ms'));
      expect(line, contains('up to 40 ms later'));
      // Hardly any movement: nothing to tell.
      final still = PlaceTimes();
      expect(still.came(ms(0), 0), isNull);
      expect(still.came(ms(6000), 0), isNull);
    });
  });
}
