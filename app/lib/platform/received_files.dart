import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// A file copied from the remote computer, now in "Download/Cipher Desk".
class SavedFile {
  const SavedFile({required this.uri, required this.name, required this.type});

  final String uri;

  /// Its name there: Android adds a number if there was one already.
  final String name;
  final String type;
}

/// Android only: brings files copied from the remote computer to a place the
/// person can open (the app's own folder is private there), and opens or
/// shares them. Elsewhere they are on the clipboard and pasted with Ctrl+V.
class ReceivedFiles {
  static const _channel = MethodChannel('rdpv/received');

  static bool get supported => !kIsWeb && defaultTargetPlatform == TargetPlatform.android;

  /// Moves the file at [path] to "Download/Cipher Desk". Null: that did not
  /// work, and it is still where it was.
  static Future<SavedFile?> save(String path) async {
    final m = await _call<Map<Object?, Object?>>('save', {'path': path});
    return switch (m) {
      {'uri': final String uri, 'name': final String name, 'type': final String type} =>
        SavedFile(uri: uri, name: name, type: type),
      _ => null,
    };
  }

  /// Opens [file] with another app. False: no app can open it.
  static Future<bool> open(SavedFile file) async =>
      await _call<bool>('open', {'uri': file.uri, 'type': file.type}) ?? false;

  /// Shows Android's share sheet for [files].
  static Future<bool> share(List<SavedFile> files) async =>
      await _call<bool>('share', {
        'uris': [for (final f in files) f.uri],
        'types': [for (final f in files) f.type],
      }) ??
      false;

  static Future<T?> _call<T>(String method, Map<String, Object> arguments) async {
    if (!supported) return null;
    try {
      return await _channel.invokeMethod<T>(method, arguments);
    } on PlatformException {
      return null;
    } on MissingPluginException {
      return null;
    }
  }
}
