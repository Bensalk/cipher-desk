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

/// The Windows arrow pointer, with its tip at the top-left corner (0, 0), so
/// placing the widget's corner on a point puts the tip exactly there.
///
/// [scale] 1 is the Windows pointer at normal size (12 x 19 pixels).
class TouchPointerArrow extends StatelessWidget {
  const TouchPointerArrow({super.key, this.scale = 1});

  final double scale;

  /// The size at [scale] 1, the size of the normal Windows pointer.
  static const baseSize = Size(12, 19);

  /// How much bigger the "Larger" setting makes it.
  static const larger = 1.5;

  /// Never drawn smaller than this, so it stays visible on a small picture.
  static const smallest = 0.5;

  /// The scale for a picture drawn [pictureScale] screen points per remote
  /// pixel: the same size as the Windows pointer in the picture, 1.5 times
  /// that for the "Larger" setting.
  static double scaleFor(double pictureScale, {required bool largerSize}) =>
      (pictureScale < smallest ? smallest : pictureScale) * (largerSize ? larger : 1);

  Size get size => baseSize * scale;

  @override
  Widget build(BuildContext context) =>
      CustomPaint(size: size, painter: _ArrowPainter(scale));
}

class _ArrowPainter extends CustomPainter {
  const _ArrowPainter(this.scale);

  final double scale;

  @override
  void paint(Canvas canvas, Size size) {
    // The Windows arrow on its 12 x 19 grid: tip, down the left edge, in to
    // the notch, down the tail and back up, out to the right point.
    final path = Path()
      ..moveTo(0, 0)
      ..lineTo(0, 16)
      ..lineTo(4, 12)
      ..lineTo(7, 18)
      ..lineTo(9, 17)
      ..lineTo(6, 11)
      ..lineTo(11, 11)
      ..close();
    canvas.scale(scale);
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
        ..strokeWidth = 1
        ..strokeJoin = StrokeJoin.miter,
    );
  }

  @override
  bool shouldRepaint(_ArrowPainter oldDelegate) => oldDelegate.scale != scale;
}
