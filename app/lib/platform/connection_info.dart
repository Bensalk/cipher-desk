import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Android only: what kind of network this device uses, for the Report
/// Problem log ("Wi-Fi, 866 Mbit/s, signal -58 dBm"). Never the network's
/// name. Windows and Linux are read in Rust (rust/media/src/device.rs).
class ConnectionInfo {
  static const _channel = MethodChannel('rdpv/connection');

  static Future<String?> read() async {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return null;
    try {
      return await _channel.invokeMethod<String>('read');
    } on PlatformException {
      return null;
    } on MissingPluginException {
      return null;
    }
  }
}

/// Keeps the lines that say something new: another kind of network, or a
/// signal that changed clearly. (It moves a little all the time.)
class ConnectionLines {
  final List<String> lines = [];
  String? _last;

  void note(DateTime now, String? text) {
    if (text == null || !_isNew(text)) return;
    _last = text;
    lines.add('${now.toUtc().toIso8601String().substring(11, 19)} $text');
    if (lines.length > 100) lines.removeAt(0);
  }

  bool _isNew(String text) {
    final last = _last;
    if (last == null) return true;
    if (text.split(',').first != last.split(',').first) return true;
    final (a, b) = (_signal(text), _signal(last));
    if (a == null || b == null) return a != b;
    return (a - b).abs() >= 6;
  }

  static int? _signal(String text) {
    final m = RegExp(r'signal (-?\d+) dBm').firstMatch(text);
    return m == null ? null : int.tryParse(m.group(1)!);
  }
}
