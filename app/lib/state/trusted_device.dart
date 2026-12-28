import 'package:flutter/foundation.dart';

/// A device this PC trusts.
@immutable
class TrustedDevice {
  const TrustedDevice({required this.id, this.name, this.address, this.added});

  /// `ask:<address>` (always allowed without asking) or `code:<hash>`
  /// (remembered after the 6-digit code).
  final String id;

  /// Null on some entries made by older versions.
  final String? name;
  final String? address;
  final DateTime? added;

  bool get byCode => id.startsWith('code:');

  static final _safeId = RegExp(r'^(all|(ask|code):[0-9a-fA-F:.]{1,64})$');

  /// Whether [id] may go into the service program's command (`all`: every
  /// device).
  static bool isSafeId(String id) => _safeId.hasMatch(id);

  /// One line: id, seconds since 1970, address, name, with tabs between them.
  static TrustedDevice? parse(String line) {
    final parts = line.split('\t');
    if (parts[0] == 'all' || !isSafeId(parts[0])) return null;
    String? at(int i) {
      final v = i < parts.length ? parts[i].trim() : '';
      return v.isEmpty ? null : v;
    }

    final seconds = int.tryParse(at(1) ?? '');
    return TrustedDevice(
      id: parts[0],
      added: seconds == null || seconds < 0 || seconds > 8640000000000
          ? null
          : DateTime.fromMillisecondsSinceEpoch(seconds * 1000),
      address: at(2),
      name: at(3),
    );
  }

  /// The service program's result: `TRUSTED=<count>`, `TRUSTED_1=…`. Null
  /// when the command failed.
  static List<TrustedDevice>? parseAll(Map<String, String> result) {
    final count = int.tryParse(result['TRUSTED'] ?? '');
    if (count == null) return null;
    return [
      for (var i = 1; i <= count && i <= 1000; i++) parse(result['TRUSTED_$i'] ?? ''),
    ].nonNulls.toList();
  }

  /// Reads the file for sharing without the background service: an address,
  /// then maybe the time (seconds) and a name, with tabs between them.
  static List<TrustedDevice> parseFile(String text) => [
        for (final line in text.split('\n').map((l) => l.trim()))
          if (line.isNotEmpty)
            switch (line.split('\t')) {
              [final address] => parse('ask:$address\t\t$address'),
              [final address, final time, ...final rest] =>
                parse('ask:$address\t$time\t$address\t${rest.isEmpty ? '' : rest.first}'),
              _ => null,
            },
      ].nonNulls.toList();

  /// That file's text for [list].
  static String fileText(List<TrustedDevice> list) => [
        for (final d in list)
          d.added == null
              ? '${d.address}\n'
              : '${d.address}\t${d.added!.millisecondsSinceEpoch ~/ 1000}\t${d.name ?? ''}\n',
      ].join();
}
