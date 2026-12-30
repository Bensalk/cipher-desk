import 'dart:convert';
import 'dart:io';

/// Which view ("Fit to screen", "Original size", ...) was last chosen for each
/// connection, kept in its own small file in the app's data folder. Holds the
/// connections' internal ids and the names of views, nothing else. The switch
/// for the sound is kept the same way, in a file of its own ("on" or "off").
class ViewMemory {
  const ViewMemory(this.path);

  final String path;

  /// More than anyone has connections; a larger file is not ours.
  static const _most = 1000;

  Map<String, String> _read() {
    try {
      final file = File(path);
      if (!file.existsSync() || file.lengthSync() > 200000) return {};
      final data = jsonDecode(file.readAsStringSync());
      if (data is! Map || data.length > _most) return {};
      return {
        for (final e in data.entries)
          if (e.key is String && e.value is String) e.key as String: e.value as String,
      };
    } on Object {
      return {};
    }
  }

  bool _write(Map<String, String> views) {
    try {
      File(path).writeAsStringSync(jsonEncode(views), flush: true);
      return true;
    } on FileSystemException {
      return false;
    }
  }

  /// The view chosen for [connection]; null: none yet.
  String? of(String connection) => _read()[connection];

  /// Remembers [view] for [connection]. False: it could not be written.
  bool keep(String connection, String view) {
    final views = _read();
    if (views[connection] == view) return true;
    if (views.length >= _most) views.remove(views.keys.first);
    return _write(views..[connection] = view);
  }

  /// The connection was deleted.
  void forget(String connection) {
    final views = _read();
    if (views.remove(connection) != null) _write(views);
  }
}
