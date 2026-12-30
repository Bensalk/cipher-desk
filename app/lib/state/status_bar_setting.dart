import 'dart:convert';
import 'dart:io';

/// Android: whether the status bar is hidden while Cipher Desk is open. Kept in
/// its own small file in the app's data folder (the main settings file belongs
/// to the Rust core). Holds no personal data.

/// Reads the file at [path]. A missing or damaged file means shown.
bool loadHideStatusBar(String path) {
  try {
    final file = File(path);
    if (!file.existsSync()) return false;
    final data = jsonDecode(file.readAsStringSync());
    return data is Map && data['hide_status_bar'] == true;
  } on Object {
    return false;
  }
}

/// Writes the setting to [path]. Returns false if it could not be written.
bool saveHideStatusBar(String path, {required bool hide}) {
  try {
    File(path).writeAsStringSync(jsonEncode({'hide_status_bar': hide}));
    return true;
  } on FileSystemException {
    return false;
  }
}
