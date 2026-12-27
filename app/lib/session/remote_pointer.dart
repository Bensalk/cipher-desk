// The remote computer's mouse pointer: its shape and its place. The computer
// sends the shape beside the picture, and this device draws it. With a real
// mouse it is drawn right at the mouse, without the way to the remote computer
// and back; with touch it is drawn where the last touch moved it, as it used
// to be inside the picture.
//
// Pure logic here, so it can be tested without a screen.

import 'dart:collection';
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
/// It sends one about every 8 ms, but the line often brings none for a moment
/// and then several at once; drawn as they come, the pointer would stop and
/// jump. So each place gets its turn: they are shown in the rhythm they were
/// sent in, a little later. On an uneven line the pointer stays as far behind
/// as the longest gaps need, so the next gap is not seen; on an even line it
/// follows at once.
class PointerGlide {
  /// Between two places that wait (ms) on an even line: slightly less than the
  /// remote computer takes, so what has piled up melts away.
  static const _beat = 7.7;

  /// The slowest rhythm (ms) taken for the hand's own.
  static const _slowest = 17.0;

  /// Everything is shown this much later (ms), so the next place is usually
  /// here before the pointer has arrived at the last one.
  static const _later = 16.0;

  /// A longer time without a place (ms) is a rest of the hand.
  static const _rest = 400.0;

  /// The longest gap and the least that waited are kept this long (ms), up to
  /// twice.
  static const _window = 1500.0;

  final ListQueue<_Way> _ways = ListQueue();
  double _atX = 0, _atY = 0;
  double _toX = 0, _toY = 0;

  /// When the last place has its turn (ms).
  double? _last;

  /// When the last place came (ms).
  double _came = 0;

  /// The rhythm lately: time and places, older ones count less and less.
  double _time = _beat * 20, _places = 20;

  /// How far behind the pointer usually is (ms), for after a rest.
  double _usual = 0;

  /// In this window and the one before: the least that still waited when a
  /// place came, and the longest gap that ended with several places at once.
  double _windowFrom = 0;
  double _least = double.infinity, _leastBefore = double.infinity;
  double _gap = 0, _longest = 0, _longestBefore = 0;

  /// Whether there is still some way to go.
  bool get going => _ways.isNotEmpty;

  /// How long (ms) after [now] the pointer arrives at the last place.
  double behind(Duration now) {
    final last = _last;
    if (_ways.isEmpty || last == null) return 0;
    return math.max(0, last + _later - now.inMicroseconds / 1000);
  }

  /// When a place that comes at [came] has its turn, after the one at [last].
  double _turn(double came, double last) {
    final gap = came - _came;
    _came = came;
    final waiting = last - came;
    if (gap > _rest) {
      _newWindow(came);
      _leastBefore = double.infinity;
      _longestBefore = 0;
      _gap = 0;
      return math.max(last, came + math.min(_usual, 100));
    }
    _time = _time * 0.95 + gap;
    _places = _places * 0.95 + 1;
    _usual += (math.max(0, waiting) - _usual) * 0.03;
    if (came - _windowFrom > _window) _newWindow(came);
    _least = math.min(_least, waiting);
    if (gap > 3) {
      _gap = gap;
    } else if (_gap > 24) {
      // Several at once after a gap: that was the line, not the hand.
      _longest = math.max(_longest, _gap);
    }
    final longest = math.max(_longest, _longestBefore);
    var beat = _beat;
    var enough = 90.0;
    if (longest > 0) {
      beat = (_time / _places).clamp(_beat, _slowest);
      enough = math.min(200, 60 + longest);
      final least = math.min(_least, _leastBefore);
      if (least > 8) {
        beat *= 1 - math.min(0.08, (least - 8) / 300);
      } else if (least < 4) {
        beat *= 1.03;
      }
    }
    // Too far behind: faster.
    if (waiting > enough) beat *= math.max(0.25, 1 - (waiting - enough) / 100);
    return math.max(came, last + beat);
  }

  void _newWindow(double from) {
    _windowFrom = from;
    _leastBefore = _least;
    _least = double.infinity;
    _longestBefore = _longest;
    _longest = 0;
  }

  /// The remote computer moved the pointer to ([x], [y]).
  void moved(int x, int y, Duration now) {
    final came = now.inMicroseconds / 1000;
    final last = _last;
    if (last == null) {
      jump(x, y);
      _last = _came = came;
      return;
    }
    final turn = _turn(came, last);
    _ways.add(_Way(
      begins: math.max(last, turn - _later),
      ends: turn,
      fromX: _toX,
      fromY: _toY,
      toX: x.toDouble(),
      toY: y.toDouble(),
    ));
    _toX = x.toDouble();
    _toY = y.toDouble();
    _last = turn;
  }

  /// To ([x], [y]) at once.
  void jump(int x, int y) {
    _ways.clear();
    _atX = _toX = x.toDouble();
    _atY = _toY = y.toDouble();
    _last = null;
  }

  /// Where the pointer belongs at [now].
  ({double x, double y}) at(Duration now) {
    final t = now.inMicroseconds / 1000 - _later;
    while (_ways.isNotEmpty && _ways.first.ends <= t) {
      final done = _ways.removeFirst();
      _atX = done.toX;
      _atY = done.toY;
    }
    if (_ways.isNotEmpty && t > _ways.first.begins) {
      final way = _ways.first;
      final part = (t - way.begins) / (way.ends - way.begins);
      _atX = way.fromX + (way.toX - way.fromX) * part;
      _atY = way.fromY + (way.toY - way.fromY) * part;
    }
    return (x: _atX, y: _atY);
  }
}

/// From one place to the next, with its times (ms).
class _Way {
  const _Way({
    required this.begins,
    required this.ends,
    required this.fromX,
    required this.fromY,
    required this.toX,
    required this.toY,
  });

  final double begins;
  final double ends;
  final double fromX;
  final double fromY;
  final double toX;
  final double toY;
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
