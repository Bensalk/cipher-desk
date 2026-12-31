import 'package:flutter/material.dart';

import 'touch_pointer_setting.dart';

/// App-wide settings. Pure Dart; saving to disk is done by `SettingsPersistence`
/// (lib/state/persistence.dart), which listens for changes.
class AppSettings extends ChangeNotifier {
  ThemeMode _themeMode = ThemeMode.system;
  bool _blockScreenshots = true; // S10: on by default
  bool _clipboardDefault = true; // S3/S6: on by default for new connections
  bool _confirmSavedPassword = true; // S5/S13: on by default
  int _idleMinutes = 30; // S7; 0 = never
  TouchPointerSize _touchPointer = TouchPointerSize.normal; // Windows size by default

  ThemeMode get themeMode => _themeMode;
  bool get blockScreenshots => _blockScreenshots;
  bool get clipboardDefault => _clipboardDefault;
  bool get confirmSavedPassword => _confirmSavedPassword;

  /// Windows: seconds until Windows Hello is asked again (0: every time).
  int get askAgainSeconds => _askAgainSeconds;
  int _askAgainSeconds = 0;

  /// Sets it without notifying (used when loading from disk; it is kept in
  /// its own file, see `ask_again_setting.dart`).
  void loadAskAgain(int seconds) => _askAgainSeconds = seconds;

  /// Whether, and how often, a saved password needs Windows Hello.
  void setAskAgain({required bool ask, required int seconds}) {
    if (ask == _confirmSavedPassword && seconds == _askAgainSeconds) return;
    _confirmSavedPassword = ask;
    _askAgainSeconds = seconds;
    notifyListeners();
  }
  int get idleMinutes => _idleMinutes;

  /// Whether the tablet draws its own pointer where you touch, and its size.
  TouchPointerSize get touchPointer => _touchPointer;

  /// Sets the touch pointer size without notifying (used when loading from
  /// disk; it is kept in its own file, see `touch_pointer_setting.dart`).
  void loadTouchPointer(TouchPointerSize size) => _touchPointer = size;

  /// Whether this device plays the sound of a shared computer that offers it.
  bool get playSound => _playSound;
  bool _playSound = false;

  /// Sets it without notifying (used when loading from disk; it is kept in
  /// its own file, see `play_sound_setting.dart`).
  void loadPlaySound(bool play) => _playSound = play;

  set playSound(bool value) {
    if (value == _playSound) return;
    _playSound = value;
    notifyListeners();
  }

  /// Android: whether the status bar is hidden while the app is open.
  bool get hideStatusBar => _hideStatusBar;
  bool _hideStatusBar = false;

  /// Sets it without notifying (used when loading from disk; it is kept in
  /// its own file, see `status_bar_setting.dart`).
  void loadHideStatusBar(bool hide) => _hideStatusBar = hide;

  set hideStatusBar(bool value) {
    if (value == _hideStatusBar) return;
    _hideStatusBar = value;
    notifyListeners();
  }

  /// Sets every value at once without notifying (used when loading from disk).
  void load({
    required ThemeMode themeMode,
    required bool blockScreenshots,
    required bool clipboardDefault,
    required bool confirmSavedPassword,
    required int idleMinutes,
  }) {
    _themeMode = themeMode;
    _blockScreenshots = blockScreenshots;
    _clipboardDefault = clipboardDefault;
    _confirmSavedPassword = confirmSavedPassword;
    _idleMinutes = idleMinutes;
  }

  set themeMode(ThemeMode value) {
    if (value == _themeMode) return;
    _themeMode = value;
    notifyListeners();
  }

  set blockScreenshots(bool value) {
    if (value == _blockScreenshots) return;
    _blockScreenshots = value;
    notifyListeners();
  }

  set clipboardDefault(bool value) {
    if (value == _clipboardDefault) return;
    _clipboardDefault = value;
    notifyListeners();
  }

  set confirmSavedPassword(bool value) {
    if (value == _confirmSavedPassword) return;
    _confirmSavedPassword = value;
    notifyListeners();
  }

  set idleMinutes(int value) {
    if (value == _idleMinutes || value < 0) return;
    _idleMinutes = value;
    notifyListeners();
  }

  set touchPointer(TouchPointerSize value) {
    if (value == _touchPointer) return;
    _touchPointer = value;
    notifyListeners();
  }
}
