import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Real full screen for remote sessions. Windows: the window loses its frame
/// and covers the whole monitor, so the taskbar is hidden. Android: the status
/// and navigation bars are hidden (swipe from an edge to see them briefly).
/// Linux: the app only hides its own toolbar.
class AppWindow {
  static const _channel = MethodChannel('rdpv/window');

  static Future<void> setFullScreen(bool on) async {
    if (kIsWeb) return;
    switch (defaultTargetPlatform) {
      case TargetPlatform.windows:
        try {
          await _channel.invokeMethod<void>('setFullScreen', on);
        } on PlatformException {
          // The window stays as it is; the toolbar is still hidden.
        } on MissingPluginException {
          // Not available (e.g. in tests).
        }
      case TargetPlatform.android:
        await SystemChrome.setEnabledSystemUIMode(
            on ? SystemUiMode.immersiveSticky : SystemUiMode.edgeToEdge);
        // Leaving full screen brings back both bars.
        if (!on && _statusBarHidden) await hideStatusBar(true);
      default:
        break;
    }
  }

  static bool _statusBarHidden = false;

  /// Android: hides the status bar (time, battery) while the app is open. A
  /// swipe down from the top edge shows it for a moment.
  static Future<void> hideStatusBar(bool hide) async {
    _statusBarHidden = hide;
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return;
    try {
      await _channel.invokeMethod<void>('hideStatusBar', hide);
    } on PlatformException {
      // The bar stays as it is.
    } on MissingPluginException {
      // Not available (e.g. in tests).
    }
  }
}
