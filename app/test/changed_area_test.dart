import 'dart:typed_data';

import 'package:cipher_desk/session/changed_area.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('changes add up to the rectangle around them, cut to the screen', () {
    final c = ChangedArea();
    expect(c.area, isNull);
    c.add(10, 20, 30, 40, 100, 100);
    expect(c.area, (x: 10, y: 20, width: 30, height: 40));
    c.add(70, 5, 50, 10, 100, 100);
    expect(c.area, (x: 10, y: 5, width: 90, height: 55));
    expect(c.take(), (x: 10, y: 5, width: 90, height: 55));
    expect(c.area, isNull);
  });

  test('a change outside the screen is ignored', () {
    final c = ChangedArea();
    c.add(120, 0, 10, 10, 100, 100);
    c.add(-20, -20, 10, 10, 100, 100);
    expect(c.area, isNull);
    c.add(-5, 95, 10, 10, 100, 100);
    expect(c.area, (x: 0, y: 95, width: 5, height: 5));
    c.clear();
    expect(c.take(), isNull);
  });

  test('most of the screen counts as the whole screen', () {
    expect(ChangedArea.nearlyWhole((x: 0, y: 0, width: 100, height: 59), 100, 100), isFalse);
    expect(ChangedArea.nearlyWhole((x: 0, y: 0, width: 100, height: 60), 100, 100), isTrue);
  });

  test('the changed part is copied row by row', () {
    const w = 4, h = 3;
    final pixels = Uint8List(w * h * 4);
    for (var i = 0; i < pixels.length; i++) {
      pixels[i] = i;
    }
    final part = ChangedArea.copy(pixels, w, (x: 1, y: 1, width: 2, height: 2));
    expect(part.length, 2 * 2 * 4);
    // Row 1, pixels 1-2, then row 2, pixels 1-2.
    expect(part.sublist(0, 8), pixels.sublist((1 * w + 1) * 4, (1 * w + 3) * 4));
    expect(part.sublist(8, 16), pixels.sublist((2 * w + 1) * 4, (2 * w + 3) * 4));
  });
}
