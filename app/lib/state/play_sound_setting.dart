import 'dart:convert';
import 'dart:io';

/// Whether this device plays the sound of a shared computer that offers it.
/// Kept in its own small file in the app's data folder (the main settings file
/// belongs to the Rust core). Holds no personal data.

/// Reads the file at [path]. A missing or damaged file means no sound.
bool loadPlaySound(String path) {
  try {
    final file = File(path);
    if (!file.existsSync()) return false;
    final data = jsonDecode(file.readAsStringSync());
    return data is Map && data['play_sound'] == true;
  } on Object {
    return false;
  }
}

/// Writes the setting to [path]. Returns false if it could not be written.
bool savePlaySound(String path, {required bool play}) {
  try {
    File(path).writeAsStringSync(jsonEncode({'play_sound': play}));
    return true;
  } on FileSystemException {
    return false;
  }
}
