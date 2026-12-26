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

    test('the first place and one after a rest at once, always the exact end', () {
      final g = PointerGlide()..moved(100, 50, ms(0));
      expect(g.going, isFalse);
      expect(g.at(ms(0)), (x: 100.0, y: 50.0));
      g.moved(140, 10, ms(8));
      expect(g.going, isTrue);
      final half = g.at(ms(16));
      expect(half.x, inExclusiveRange(100, 140));
      expect(half.y, inExclusiveRange(10, 50));
      expect(g.at(ms(60)), (x: 140.0, y: 10.0));
      expect(g.going, isFalse);
      g.moved(5, 5, ms(500));
      expect(g.at(ms(500)), (x: 5.0, y: 5.0));
    });

    test('places that come unevenly give even steps on a 120 Hz screen', () {
      const late = [0, 9, 2, 14, 3, 11, 0, 6];
      final arrivals = <(double, int)>[];
      var last = 0.0;
      for (var n = 0; n < 400; n++) {
        final t = n * 8.0 + late[n % 8];
        if (t > last) last = t;
        arrivals.add((last, n * 24));
      }
      double uneven(bool glides) {
        final g = PointerGlide();
        var next = 0;
        var raw = 0.0, before = 0.0;
        final steps = <double>[];
        for (var t = 0.0; t < 3000; t += 8.333) {
          while (next < arrivals.length && arrivals[next].$1 <= t) {
            g.moved(arrivals[next].$2, 0, ms(arrivals[next].$1));
            raw = arrivals[next].$2.toDouble();
            next++;
          }
          final x = glides ? g.at(ms(t)).x : raw;
          if (t > 200) steps.add(x - before);
          before = x;
        }
        final mean = steps.reduce((a, b) => a + b) / steps.length;
        final sum = steps.fold<double>(0, (a, s) => a + (s - mean) * (s - mean));
        return sum / steps.length / (mean * mean);
      }

      expect(uneven(true), lessThan(uneven(false) / 4));
    });
  });
}
