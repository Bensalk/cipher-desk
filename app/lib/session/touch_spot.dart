// Shows where a finger touches the remote picture: a small mouse pointer under
// the finger, so it is easy to see exactly where a tap or drag lands. Pure
// timing logic here, so it can be tested without a screen; the screen draws
// the pointer at [TouchSpot.visibleAt].
//
// The pointer is drawn by this device, not by the remote computer, so it shows
// at once and whatever the remote computer does with its own pointer. It is a
// picture only: clicks are sent exactly as before.

import 'package:flutter/widgets.dart';

/// A point on the remote screen (remote pixels).
typedef RemotePoint = ({int x, int y});

class TouchSpot {
  TouchSpot({
    this.afterLift = const Duration(seconds: 1),
    this.whileResting = const Duration(seconds: 5),
  });

  /// How long the pointer stays after the finger is lifted, so the spot of a
  /// tap can still be seen.
  final Duration afterLift;

  /// How long it stays while a finger rests without moving.
  final Duration whileResting;

  RemotePoint? _at;
  Duration _hideAt = Duration.zero;

  /// The finger is on the screen at [x], [y] (touched or moved there).
  void touch(int x, int y, Duration now) {
    _at = (x: x, y: y);
    _hideAt = now + whileResting;
  }

  /// A tap or long press was sent to [x], [y] (the exact spot the click went,
  /// which for the second tap of a double-tap is the first tap's spot).
  /// [fingerDown]: a long press, where the finger is still on the screen.
  void clicked(int x, int y, Duration now, {required bool fingerDown}) {
    _at = (x: x, y: y);
    _hideAt = now + (fingerDown ? whileResting : afterLift);
  }

  /// All fingers were lifted.
  void lift(Duration now) {
    if (_at == null) return;
    final soon = now + afterLift;
    if (soon < _hideAt) _hideAt = soon;
  }

  /// Hide at once (two fingers: pinch or scroll; pointer mode switched on).
  void hide() => _at = null;

  /// Where to draw the pointer now, or null to draw none.
  RemotePoint? visibleAt(Duration now) {
    final at = _at;
    if (at == null) return null;
    if (now >= _hideAt) {
      _at = null;
      return null;
    }
    return at;
  }

  /// When the pointer should next disappear (null: nothing shown), so the
  /// screen can redraw then.
  Duration? get hideAt => _at == null ? null : _hideAt;
}

/// A classic arrow mouse pointer whose tip is at the top-left corner (0, 0),
/// so placing the widget's corner on a point puts the tip exactly there.
class TouchPointerArrow extends StatelessWidget {
  const TouchPointerArrow({super.key});

  static const size = Size(14, 21);

  @override
  Widget build(BuildContext context) =>
      const CustomPaint(size: size, painter: _ArrowPainter());
}

class _ArrowPainter extends CustomPainter {
  const _ArrowPainter();

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width;
    final h = size.height;
    // Outline of the usual pointer: tip, down the left edge, the tail, back up.
    final path = Path()
      ..moveTo(0, 0)
      ..lineTo(0, h * 0.80)
      ..lineTo(w * 0.30, h * 0.62)
      ..lineTo(w * 0.52, h)
      ..lineTo(w * 0.70, h * 0.92)
      ..lineTo(w * 0.48, h * 0.56)
      ..lineTo(w, h * 0.56)
      ..close();
    canvas.drawPath(
      path,
      Paint()
        ..color = const Color(0xFFFFFFFF)
        ..style = PaintingStyle.fill,
    );
    canvas.drawPath(
      path,
      Paint()
        ..color = const Color(0xFF000000)
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.2
        ..strokeJoin = StrokeJoin.round,
    );
  }

  @override
  bool shouldRepaint(_ArrowPainter oldDelegate) => false;
}
