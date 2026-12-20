// Keeps track of the part of the remote picture that changed since the screen
// last showed it, so only that part is handed to the graphics chip instead of
// the whole picture each time. On a big screen (2560 x 1440 is 14 MB a
// picture) with a slow graphics chip, that is what keeps the picture smooth.
// Pure logic here, so it can be tested without a screen.

import 'dart:typed_data';

/// A rectangle on the remote screen (remote pixels).
typedef Area = ({int x, int y, int width, int height});

class ChangedArea {
  /// Above this share of the screen the whole picture is sent instead.
  static const wholeAbove = 0.6;

  Area? _area;

  /// What changed since [take], or null if nothing did.
  Area? get area => _area;

  /// Adds the [x], [y], [width] x [height] rectangle, cut to a
  /// [screenWidth] x [screenHeight] screen.
  void add(int x, int y, int width, int height, int screenWidth, int screenHeight) {
    final left = x.clamp(0, screenWidth);
    final top = y.clamp(0, screenHeight);
    final right = (x + width).clamp(0, screenWidth);
    final bottom = (y + height).clamp(0, screenHeight);
    if (right <= left || bottom <= top) return;
    final a = _area;
    if (a == null) {
      _area = (x: left, y: top, width: right - left, height: bottom - top);
      return;
    }
    final l = left < a.x ? left : a.x;
    final t = top < a.y ? top : a.y;
    final r = right > a.x + a.width ? right : a.x + a.width;
    final b = bottom > a.y + a.height ? bottom : a.y + a.height;
    _area = (x: l, y: t, width: r - l, height: b - t);
  }

  /// Returns what changed and starts over.
  Area? take() {
    final a = _area;
    _area = null;
    return a;
  }

  /// Forgets what changed (the whole picture is sent anyway).
  void clear() => _area = null;

  /// Whether sending [a] is barely cheaper than the whole screen.
  static bool nearlyWhole(Area a, int screenWidth, int screenHeight) =>
      a.width * a.height >= wholeAbove * screenWidth * screenHeight;

  /// The pixels of [a] from a [screenWidth]-wide RGBA picture, row by row.
  static Uint8List copy(Uint8List pixels, int screenWidth, Area a) {
    final out = Uint8List(a.width * a.height * 4);
    final rowBytes = a.width * 4;
    for (var row = 0; row < a.height; row++) {
      final src = ((a.y + row) * screenWidth + a.x) * 4;
      out.setRange(row * rowBytes, row * rowBytes + rowBytes, pixels, src);
    }
    return out;
  }
}
