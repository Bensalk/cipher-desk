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

/// Lets the drawn pointer glide between the places the remote computer sends.
/// They come about 120 times a second and unevenly over Wi-Fi; drawn as they
/// come, the pointer would jump.
class PointerGlide {
  /// After a rest this long it goes to a new place at once.
  static const _rest = Duration(milliseconds: 80);

  /// A way takes twice the usual time between two places, so one that comes
  /// late leaves no stop, within these limits (ms).
  static const _shortest = 8.0;
  static const _longest = 32.0;

  double _fromX = 0, _fromY = 0;
  double _toX = 0, _toY = 0;
  double _atX = 0, _atY = 0;
  Duration _began = Duration.zero;
  double _takes = 0;
  double _usual = 8;
  Duration? _last;

  /// Whether there is still some way to go.
  bool get going => _takes > 0;

  /// The remote computer moved the pointer to ([x], [y]).
  void moved(int x, int y, Duration now) {
    final since = _last == null ? null : now - _last!;
    _last = now;
    if (since == null || since > _rest) {
      _usual = 8;
      jump(x, y);
      return;
    }
    _usual += (since.inMicroseconds / 1000 - _usual) * 0.1;
    at(now); // from where it is now
    _fromX = _atX;
    _fromY = _atY;
    _toX = x.toDouble();
    _toY = y.toDouble();
    _began = now;
    _takes = (_usual * 2).clamp(_shortest, _longest);
  }

  /// To ([x], [y]) at once.
  void jump(int x, int y) {
    _atX = _toX = x.toDouble();
    _atY = _toY = y.toDouble();
    _takes = 0;
  }

  /// Where the pointer belongs at [now].
  ({double x, double y}) at(Duration now) {
    if (_takes > 0) {
      final part = (now - _began).inMicroseconds / 1000 / _takes;
      if (part >= 1) {
        _atX = _toX;
        _atY = _toY;
        _takes = 0;
      } else if (part > 0) {
        _atX = _fromX + (_toX - _fromX) * part;
        _atY = _fromY + (_toY - _fromY) * part;
      }
    }
    return (x: _atX, y: _atY);
  }
}
