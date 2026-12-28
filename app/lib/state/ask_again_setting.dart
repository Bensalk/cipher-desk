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

/// When the person was confirmed last. Only in memory, so the app asks again
/// after it was closed.
class LastConfirmed {
  /// [clock] counts the time (it runs from the start).
  LastConfirmed([Stopwatch? clock]) : _clock = clock ?? (Stopwatch()..start());

  final Stopwatch _clock;
  Duration? _at;

  void now() => _at = _clock.elapsed;

  /// Whether that was less than [lasts] ago.
  bool within(Duration lasts) {
    final at = _at;
    return at != null && _clock.elapsed - at < lasts;
  }
}
