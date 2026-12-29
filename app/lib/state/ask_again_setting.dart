import 'dart:convert';
import 'dart:io';

/// Windows: for how long Windows Hello is not asked again after it was
/// confirmed, kept in its own small file in the app's data folder (the main
/// settings file belongs to the Rust core). "Never ask" is the main setting
/// `confirmSavedPassword`. Holds no personal data.

/// Seconds and their names. 0: every time.
const askAgainChoices = {
  0: 'Every time',
  15 * 60: 'After 15 minutes',
  60 * 60: 'After 1 hour',
  8 * 60 * 60: 'After 8 hours',
};

/// Reads the file at [path]. A missing or damaged file means every time.
int loadAskAgainSeconds(String path) {
  try {
    final file = File(path);
    if (!file.existsSync()) return 0;
    final data = jsonDecode(file.readAsStringSync());
    final seconds = data is Map ? data['ask_again_seconds'] : null;
    return seconds is int && askAgainChoices.containsKey(seconds) ? seconds : 0;
  } on Object {
    return 0;
  }
}

/// Writes the setting to [path]. Returns false if it could not be written.
bool saveAskAgainSeconds(String path, int seconds) {
  try {
    File(path).writeAsStringSync(jsonEncode({'ask_again_seconds': seconds}));
    return true;
  } on FileSystemException {
    return false;
  }
}

/// One moment on this PC.
class PcTime {
  const PcTime({required this.clock, required this.running, required this.signIn});

  /// The PC's clock, and how long it has been running (both milliseconds;
  /// the second also counts while it sleeps and can't be changed by hand).
  final int clock;
  final int running;

  /// Which sign-in to Windows this is.
  final int signIn;
}

/// When Windows Hello said yes last. Only that moment is written down (never a
/// PIN or password), so that it still counts after the app was closed. After a
/// restart, a new sign-in or a change of the clock it doesn't count any more.
class LastConfirmed {
  LastConfirmed(this._now);

  final PcTime? Function() _now;

  /// The file for it. Without one it is only kept while the app runs.
  String? path;
  PcTime? _at;

  /// The clock is corrected a little now and then.
  static const _clockMayDiffer = 2 * 60 * 1000;

  void now() {
    final at = _at = _now();
    final path = this.path;
    if (path == null) return;
    try {
      if (at == null) {
        final file = File(path);
        if (file.existsSync()) file.deleteSync();
        return;
      }
      File(path).writeAsStringSync(
        jsonEncode({'clock': at.clock, 'running': at.running, 'sign_in': at.signIn}),
      );
    } on FileSystemException {
      // Then it asks again after the app was closed.
    }
  }

  PcTime? _saved() {
    final path = this.path;
    if (path == null) return null;
    try {
      final data = jsonDecode(File(path).readAsStringSync());
      if (data case {'clock': final int clock, 'running': final int running, 'sign_in': final int signIn}) {
        return PcTime(clock: clock, running: running, signIn: signIn);
      }
    } on Object {
      // Missing or damaged: ask.
    }
    return null;
  }

  /// Whether that was less than [lasts] ago.
  bool within(Duration lasts) {
    if (lasts <= Duration.zero) return false;
    final at = _at ?? _saved();
    final now = _now();
    if (at == null || now == null || at.signIn != now.signIn) return false;
    final since = now.running - at.running;
    final byClock = now.clock - at.clock;
    return since >= 0 && since < lasts.inMilliseconds && (byClock - since).abs() < _clockMayDiffer;
  }
}
