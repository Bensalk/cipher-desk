import 'package:flutter/foundation.dart';

import '../src/rust/api/store.dart' show ConnectionMethod, TrustedComputer;
import 'profiles.dart';

/// One computer whose certificate the person approved, with every address it
/// was reached at (the certificate is the same, so it is the same computer).
@immutable
class KnownComputer {
  const KnownComputer({required this.fingerprint, required this.places, required this.names});

  final String fingerprint;

  /// "host:port", and whether that is its "Ask to connect" port.
  final List<({String endpoint, bool ask})> places;

  /// Names of the saved connections to it; empty when there are none.
  final List<String> names;

  String get title => names.isEmpty ? places.first.endpoint : names.join(', ');
}

/// Puts the approved certificates of the same computer together and finds the
/// names in the saved connections. The ones with a name come first.
List<KnownComputer> knownComputers(
  List<TrustedComputer> trusted,
  List<ConnectionProfile> connections,
) {
  final groups = <String, List<TrustedComputer>>{};
  for (final t in trusted) {
    groups.putIfAbsent(t.fingerprint.toUpperCase(), () => []).add(t);
  }
  final all = [
    for (final g in groups.values) _known(g, connections),
  ];
  return [
    ...all.where((c) => c.names.isNotEmpty),
    ...all.where((c) => c.names.isEmpty),
  ];
}

KnownComputer _known(List<TrustedComputer> group, List<ConnectionProfile> connections) {
  final names = <String>{};
  final places = <({String endpoint, bool ask})>[];
  for (final t in group) {
    var ask = false;
    for (final c in connections) {
      final direct = c.endpoint.toLowerCase() == t.endpoint.toLowerCase();
      // "Ask to connect" uses the port beside the connection's own one
      // (see `_ask` in home_screen.dart).
      final asking = !direct &&
          c.method == ConnectionMethod.shareScreen &&
          c.copyWith(port: askPort(c.port)).endpoint.toLowerCase() == t.endpoint.toLowerCase();
      if (!direct && !asking) continue;
      if (asking) ask = true;
      if (c.name.trim().isNotEmpty) names.add(c.name.trim());
    }
    places.add((endpoint: t.endpoint, ask: ask));
  }
  return KnownComputer(
    fingerprint: group.first.fingerprint,
    places: places,
    names: names.toList(),
  );
}

/// The port for "Ask to connect" on a computer that shares on [port]
/// (`rdpv_host::request_port`).
int askPort(int port) => port < 65535 ? port + 1 : port - 1;
