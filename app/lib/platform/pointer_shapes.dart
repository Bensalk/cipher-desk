import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../session/remote_pointer.dart';

/// This device's own mouse pointer in the shape of the remote one. The system
/// draws it (Android, Windows), so it follows the mouse with no delay at all.
class RemoteShapeCursor extends MouseCursor {
  /// [shape] as it is to appear on the screen, in screen pixels. Each new
  /// shape needs a new cursor object.
  const RemoteShapeCursor(this.shape);

  final PointerShape shape;

  /// Whether this system can do it. Turns false if it refuses.
  static bool get supported =>
      !_refused &&
      !kIsWeb &&
      (defaultTargetPlatform == TargetPlatform.android ||
          defaultTargetPlatform == TargetPlatform.windows);
  static bool _refused = false;

  static const _android = MethodChannel('rdpv/pointer');

  /// Android: [told] gets the speed the screen runs at while a mouse moves
  /// (for the Report Problem log); null ends that.
  static void onScreenSpeed(void Function(String text)? told) {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return;
    _android.setMethodCallHandler(told == null
        ? null
        : (call) async {
            final text = call.arguments;
            if (call.method == 'screenSpeed' && text is String) told(text);
          });
  }

  /// Android: someone moves the mouse at the remote computer, so the screen
  /// should run at its full speed here as well.
  static Future<void> remoteMouseMoves() async {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return;
    try {
      await _android.invokeMethod<void>('remoteMouseMoves');
    } on PlatformException {
      // Then the screen keeps its speed.
    } on MissingPluginException {
      // Not available (e.g. in tests).
    }
  }

  /// For the Report Problem log.
  static String get note => _refused
      ? 'refused by this device, it shows its usual arrow'
      : supported
          ? "this device's own, in the remote shape"
          : 'drawn by the app';
  static int _made = 0;

  /// Windows: the pointer in use, which it keeps until told to let go.
  static String? _kept;

  @override
  MouseCursorSession createSession(int device) => _ShapeSession(this, device);

  @override
  String get debugDescription => 'remote pointer ${shape.width}x${shape.height}';
}

class _ShapeSession extends MouseCursorSession {
  _ShapeSession(RemoteShapeCursor super.cursor, super.device);

  bool _over = false;

  @override
  Future<void> activate() async {
    final shape = (cursor as RemoteShapeCursor).shape;
    try {
      if (defaultTargetPlatform == TargetPlatform.android) {
        await RemoteShapeCursor._android.invokeMethod<void>('show', {
          'pixels': shape.premultiplied(),
          'width': shape.width,
          'height': shape.height,
          'hotX': shape.hotX,
          'hotY': shape.hotY,
        });
      } else {
        await _activateOnWindows(shape);
      }
    } on PlatformException {
      await _refuse();
    } on MissingPluginException {
      await _refuse();
    }
  }

  Future<void> _activateOnWindows(PointerShape shape) async {
    final channel = SystemChannels.mouseCursor;
    final name = 'remote-pointer-${RemoteShapeCursor._made++}';
    await channel.invokeMethod<void>('createCustomCursor/windows', {
      'name': name,
      'buffer': shape.bgra(),
      'width': shape.width,
      'height': shape.height,
      'hotX': shape.hotX.toDouble(),
      'hotY': shape.hotY.toDouble(),
    });
    if (_over) {
      // Another pointer is shown by now.
      await channel.invokeMethod<void>('deleteCustomCursor/windows', {'name': name});
      return;
    }
    await channel.invokeMethod<void>('setCustomCursor/windows', {'name': name});
    final old = RemoteShapeCursor._kept;
    RemoteShapeCursor._kept = name;
    if (old != null) {
      await channel.invokeMethod<void>('deleteCustomCursor/windows', {'name': old});
    }
  }

  /// The usual arrow, now and from now on.
  Future<void> _refuse() async {
    RemoteShapeCursor._refused = true;
    if (_over) return;
    try {
      await SystemChannels.mouseCursor.invokeMethod<void>(
        'activateSystemCursor',
        <String, dynamic>{'device': device, 'kind': SystemMouseCursors.basic.kind},
      );
    } on PlatformException {
      // Then the pointer stays as it is.
    } on MissingPluginException {
      // Not available (e.g. in tests).
    }
  }

  @override
  void dispose() => _over = true;
}
