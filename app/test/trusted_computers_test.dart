import 'package:cipher_desk/src/rust/api/store.dart' show ConnectionMethod, TrustedComputer;
import 'package:cipher_desk/state/profiles.dart';
import 'package:cipher_desk/state/trusted_computers.dart';
import 'package:flutter_test/flutter_test.dart';

ConnectionProfile _connection(String name, String host, int port, ConnectionMethod method) =>
    ConnectionProfile(id: '$host$port', name: name, host: host, port: port, username: 'u', method: method);

void main() {
  const share = ConnectionMethod.shareScreen;

  test('one line for each computer, with the names of its connections', () {
    final list = knownComputers(const [
      TrustedComputer(endpoint: '100.64.0.1:3395', fingerprint: 'AA'),
      TrustedComputer(endpoint: '100.64.0.2:3395', fingerprint: 'BB'),
      TrustedComputer(endpoint: '100.64.0.2:3396', fingerprint: 'BB'),
      TrustedComputer(endpoint: '192.0.2.49:3395', fingerprint: 'BB'),
      TrustedComputer(endpoint: 'office-pc:3389', fingerprint: 'CC'),
    ], [
      _connection('Server', '100.64.0.2', 3395, share),
      _connection('', '100.64.0.1', 3395, share),
      _connection('Office', 'Office-PC', 3389, ConnectionMethod.privateRemoteDesktop),
    ]);
    expect(list.map((c) => c.title), ['Server', 'Office', '100.64.0.1:3395']);
    expect(list[0].places, [
      (endpoint: '100.64.0.2:3395', ask: false),
      (endpoint: '100.64.0.2:3396', ask: true),
      (endpoint: '192.0.2.49:3395', ask: false),
    ]);
    expect(list[2].names, isEmpty);
  });

  test('a name is only taken from a connection to that very address', () {
    final list = knownComputers(const [
      TrustedComputer(endpoint: '100.64.0.1:3390', fingerprint: 'AA'),
      TrustedComputer(endpoint: '[fd7a::1]:3396', fingerprint: 'BB'),
    ], [
      // Only Share screen has an "Ask to connect" port.
      _connection('Other', '100.64.0.1', 3389, ConnectionMethod.privateRemoteDesktop),
      _connection('Six', 'fd7a::1', 3395, share),
      _connection('Six', 'fd7a::1', 3396, share),
    ]);
    expect(list.map((c) => c.title), ['Six', '100.64.0.1:3390']);
  });
}
