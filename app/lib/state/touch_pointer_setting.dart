import 'dart:convert';
import 'dart:io';

/// The touch pointer setting, kept in its own small file in the app's data
/// folder (the main settings file belongs to the Rust core). Holds no
/// personal data.

/// Whether the tablet draws its own arrow where you touch, and how big.
enum TouchPointerSize { off, normal, larger }

/// Reads the file at [path]. A missing or damaged file means [TouchPointerSize.normal].
TouchPointerSize loadTouchPointerSize(String path) {
  try {
    final file = File(path);
    if (!file.existsSync()) return TouchPointerSize.normal;
    final data = jsonDecode(file.readAsStringSync());
    if (data is Map) {
      for (final v in TouchPointerSize.values) {
        if (data['touch_pointer'] == v.name) return v;
      }
    }
    return TouchPointerSize.normal;
  } on Object {
    return TouchPointerSize.normal;
  }
}

/// Writes the setting to [path]. Returns false if it could not be written.
bool saveTouchPointerSize(String path, TouchPointerSize size) {
  try {
    File(path).writeAsStringSync(jsonEncode({'touch_pointer': size.name}));
    return true;
  } on FileSystemException {
    return false;
  }
}
