// Makes a finger double-tap work as a double-click on the remote computer.
// Pure logic, so it can be tested without a screen.
//
// Windows only counts two clicks as a double-click when they land within a
// few pixels of each other (about 4) and within about half a second. Two
// finger taps on the same icon are usually 5 to 20 pixels apart once scaled
// to the remote screen, so Windows saw two single clicks — and a slow second
// click on a selected file starts renaming it. A quick second tap close to
// the first is therefore sent at exactly the first tap's spot.

/// The remote-screen point a tap is sent to, and whether it was moved there.
class TapPlacement {
  const TapPlacement(this.x, this.y, {required this.snapped, required this.sinceLast});

  final int x;
  final int y;

  /// Moved onto the previous tap's spot (the second tap of a double-tap).
  final bool snapped;

  /// Time since the previous tap (null: none before).
  final Duration? sinceLast;
}

class DoubleTapSnap {
  DoubleTapSnap({
    this.window = const Duration(milliseconds: 500),
    this.radius = 40,
  });

  /// A second tap must come within this time of the first...
  final Duration window;

  /// ...and this close to it on this screen (logical pixels, about a fingertip).
  final double radius;

  Duration? _lastAt;
  double? _lastLocalX;
  double? _lastLocalY;
  int? _lastX;
  int? _lastY;

  /// Forget the previous tap (after a right-click, a drag or a zoom).
  void reset() => _lastAt = null;

  /// Decides where a tap at [localX], [localY] on this screen (which maps to
  /// [x], [y] on the remote screen) is sent. [now] is a steady clock.
  TapPlacement place({
    required double localX,
    required double localY,
    required int x,
    required int y,
    required Duration now,
  }) {
    final last = _lastAt;
    final since = last == null ? null : now - last;
    var outX = x;
    var outY = y;
    var snapped = false;
    if (since != null && since <= window && _lastX != null) {
      final dx = localX - _lastLocalX!;
      final dy = localY - _lastLocalY!;
      if (dx * dx + dy * dy <= radius * radius) {
        outX = _lastX!;
        outY = _lastY!;
        snapped = true;
      }
    }
    // Remember where this click really went, so a triple-tap stays on one spot.
    _lastAt = now;
    if (!snapped) {
      _lastLocalX = localX;
      _lastLocalY = localY;
    }
    _lastX = outX;
    _lastY = outY;
    return TapPlacement(outX, outY, snapped: snapped, sinceLast: since);
  }
}
