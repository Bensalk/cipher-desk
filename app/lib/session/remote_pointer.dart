// The remote computer's mouse pointer: its shape and its place. The computer
// sends the shape beside the picture, and this device draws it. With a real
// mouse it is drawn right at the mouse, without the way to the remote computer
// and back; with touch it is drawn where the last touch moved it, as it used
// to be inside the picture.
//
// Pure logic here, so it can be tested without a screen.

import 'dart:math' as math;
import 'dart:typed_data';

import 'touch_spot.dart' show RemotePoint;

/// What the remote pointer looks like now.
enum PointerLook {
  /// Not told by this computer: the pointer is inside the picture (or, with a
  /// Windows Remote Desktop, not known yet).
  unknown,

  /// This device's own arrow.
  usual,
  hidden,

  /// [RemotePointer.shape].
  picture,
}

/// A pointer picture: RGBA, not premultiplied, its tip at ([hotX], [hotY]).
class PointerShape {
  const PointerShape({
    required this.width,
    required this.height,
    required this.hotX,
    required this.hotY,
    required this.rgba,
  });

  final int width;
  final int height;
  final int hotX;
  final int hotY;
  final Uint8List rgba;

  /// Whether the numbers fit together.
  bool get complete =>
      width > 0 &&
      height > 0 &&
      hotX >= 0 &&
      hotX < width &&
      hotY >= 0 &&
      hotY < height &&
      rgba.length == width * height * 4;

  /// The same picture [scale] times as large, smooth.
  PointerShape scaled(double scale) {
    final w = math.max(1, (width * scale).round());
    final h = math.max(1, (height * scale).round());
    if (w == width && h == height) return this;
    final from = premultiplied();
    final out = Uint8List(w * h * 4);
    // Shrinking: the average of everything a new pixel covers. Enlarging:
    // mixed from the four pixels around.
    final stepX = width / w, stepY = height / h;
    final reachX = math.max(1.0, stepX), reachY = math.max(1.0, stepY);
    for (var y = 0; y < h; y++) {
      final cy = (y + 0.5) * stepY - 0.5;
      for (var x = 0; x < w; x++) {
        final cx = (x + 0.5) * stepX - 0.5;
        var total = 0.0, r = 0.0, g = 0.0, b = 0.0, a = 0.0;
        for (var sy = (cy - reachY).ceil(); sy <= (cy + reachY).floor(); sy++) {
          final wy = 1 - (sy - cy).abs() / reachY;
          if (wy <= 0) continue;
          for (var sx = (cx - reachX).ceil(); sx <= (cx + reachX).floor(); sx++) {
            final weight = wy * (1 - (sx - cx).abs() / reachX);
            if (weight <= 0) continue;
            total += weight;
            // Outside the picture there is nothing: see-through.
            if (sx < 0 || sy < 0 || sx >= width || sy >= height) continue;
            final i = (sy * width + sx) * 4;
            r += from[i] * weight;
            g += from[i + 1] * weight;
            b += from[i + 2] * weight;
            a += from[i + 3] * weight;
          }
        }
        if (total <= 0 || a <= 0) continue;
        final i = (y * w + x) * 4;
        out[i] = (r * 255 / a).round().clamp(0, 255);
        out[i + 1] = (g * 255 / a).round().clamp(0, 255);
        out[i + 2] = (b * 255 / a).round().clamp(0, 255);
        out[i + 3] = (a / total).round().clamp(0, 255);
      }
    }
    return PointerShape(
      width: w,
      height: h,
      hotX: (hotX * w / width).round().clamp(0, w - 1),
      hotY: (hotY * h / height).round().clamp(0, h - 1),
      rgba: out,
    );
  }

  /// The pixels with their colours multiplied by how solid they are, as
  /// Flutter and Android want them.
  Uint8List premultiplied() {
    final out = Uint8List(rgba.length);
    for (var i = 0; i + 3 < rgba.length; i += 4) {
      final a = rgba[i + 3];
      out[i] = (rgba[i] * a + 127) ~/ 255;
      out[i + 1] = (rgba[i + 1] * a + 127) ~/ 255;
      out[i + 2] = (rgba[i + 2] * a + 127) ~/ 255;
      out[i + 3] = a;
    }
    return out;
  }

  /// The pixels in blue, green, red order, as Windows wants them.
  Uint8List bgra() {
    final out = Uint8List(rgba.length);
    for (var i = 0; i + 3 < rgba.length; i += 4) {
      out[i] = rgba[i + 2];
      out[i + 1] = rgba[i + 1];
      out[i + 2] = rgba[i];
      out[i + 3] = rgba[i + 3];
    }
    return out;
  }
}

/// Keeps the remote pointer's shape and place.
class RemotePointer {
  PointerLook _look = PointerLook.unknown;
  PointerShape? _shape;
  RemotePoint? _at;
  bool _mouse = false;

  PointerLook get look => _look;

  /// The picture while [look] is [PointerLook.picture].
  PointerShape? get shape => _look == PointerLook.picture ? _shape : null;

  /// A new connection: nothing known yet.
  void reset() {
    _look = PointerLook.unknown;
    _shape = null;
    _at = null;
    _mouse = false;
  }

  void show(PointerShape shape) {
    _look = shape.complete ? PointerLook.picture : PointerLook.usual;
    _shape = shape.complete ? shape : null;
  }

  void showUsual() => _look = PointerLook.usual;

  void hide() => _look = PointerLook.hidden;

  /// This device moved it to [x], [y]: with a real [mouse], or by touch.
  void movedHere(int x, int y, {required bool mouse}) {
    _at = (x: x, y: y);
    _mouse = mouse;
  }

  /// The remote computer (someone sitting there) moved it.
  void movedThere(int x, int y) {
    _at = (x: x, y: y);
    _mouse = false;
  }

  /// Where to draw it on the picture; null while a real mouse here shows it
  /// already, or when there is nothing to draw.
  RemotePoint? get drawAt =>
      _mouse || _look == PointerLook.unknown || _look == PointerLook.hidden ? null : _at;
}

/// Lets the drawn pointer glide to the newest place the remote computer sent.
/// It sends one about every 8 ms, and the screen draws at other moments: drawn
/// just as they come, the pointer would move unevenly. When the line brings
/// none for a moment and then several at once, the pointer goes straight to
/// the newest one. Showing the whole way later would look smoother, but the
/// pointer would then still move after the hand has stopped.
class PointerGlide {
  /// The pointer is at the newest place after this time (ms).
  static const _takes = 24.0;

  double _fromX = 0, _fromY = 0;
  double _toX = 0, _toY = 0;

  /// When the newest place came (ms); null: the pointer is there.
  double? _came;
  bool _placed = false;

  /// Whether there is still some way to go.
  bool get going => _came != null;

  /// How long (ms) after [now] the pointer arrives at the newest place.
  double behind(Duration now) {
    final came = _came;
    if (came == null) return 0;
    return math.max(0, came + _takes - now.inMicroseconds / 1000);
  }

  /// The remote computer moved the pointer to ([x], [y]).
  void moved(int x, int y, Duration now) {
    if (!_placed) return jump(x, y);
    final from = at(now);
    _fromX = from.x;
    _fromY = from.y;
    _toX = x.toDouble();
    _toY = y.toDouble();
    _came = now.inMicroseconds / 1000;
  }

  /// To ([x], [y]) at once.
  void jump(int x, int y) {
    _placed = true;
    _toX = x.toDouble();
    _toY = y.toDouble();
    _came = null;
  }

  /// Where the pointer belongs at [now].
  ({double x, double y}) at(Duration now) {
    final came = _came;
    if (came == null) return (x: _toX, y: _toY);
    final part = (now.inMicroseconds / 1000 - came) / _takes;
    if (part >= 1) {
      _came = null;
      return (x: _toX, y: _toY);
    }
    if (part <= 0) return (x: _fromX, y: _fromY);
    return (x: _fromX + (_toX - _fromX) * part, y: _fromY + (_toY - _fromY) * part);
  }
}

/// How evenly the places come, for the Report Problem log.
class PlaceTimes {
  static const _every = Duration(seconds: 5);

  /// A longer gap is a rest of the hand, not of the line.
  static const _rest = Duration(milliseconds: 400);

  Duration? _since;
  Duration? _last;
  int _places = 0;
  int _together = 0;
  int _gaps = 0;
  int _longest = 0;
  double _behind = 0;

  /// A place came at [now]; the drawn pointer is [behind] ms away from it.
  /// Returns a line for the log every 5 seconds of movement.
  String? came(Duration now, double behind) {
    final since = _since ??= now;
    final last = _last;
    _last = now;
    _places++;
    if (behind > _behind) _behind = behind;
    if (last != null) {
      final gap = now - last;
      if (gap < const Duration(milliseconds: 3)) _together++;
      if (gap <= _rest) {
        if (gap > const Duration(milliseconds: 32)) _gaps++;
        if (gap.inMilliseconds > _longest) _longest = gap.inMilliseconds;
      }
    }
    final took = now - since;
    if (took < _every) return null;
    final line = _places > 50
        ? 'the mouse of the other computer: ${(_places * 1000 / took.inMilliseconds).round()} '
            'places a second came, $_together of $_places together with the one before, '
            '$_gaps gaps over 32 ms (longest $_longest ms), '
            'drawn up to ${_behind.round()} ms later'
        : null;
    _since = now;
    _places = _together = _gaps = _longest = 0;
    _behind = 0;
    return line;
  }
}
