import 'dart:convert';
import 'dart:io';

/// The touch pointer size setting, kept in its own small file in the app's
/// data folder (the main settings file belongs to the Rust core). Holds no
/// personal data.

/// Reads the file at [path]: true for "larger". A missing or damaged file
/// means the normal size.
bool loadLargerTouchPointer(String path) {
  try {
    final file = File(path);
    if (!file.existsSync()) return false;
    final data = jsonDecode(file.readAsStringSync());
    return data is Map && data['touch_pointer'] == 'larger';
  } on Object {
    return false;
  }
}

/// Writes the setting to [path]. Returns false if it could not be written.
bool saveLargerTouchPointer(String path, {required bool larger}) {
  try {
    File(path).writeAsStringSync(jsonEncode({'touch_pointer': larger ? 'larger' : 'normal'}));
    return true;
  } on FileSystemException {
    return false;
  }
}
