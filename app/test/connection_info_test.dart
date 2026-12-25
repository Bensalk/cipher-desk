import 'package:cipher_desk/platform/connection_info.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('only real changes of the connection get a line', () {
    final c = ConnectionLines();
    final at = DateTime.utc(2026, 1, 2, 3, 4, 5);
    c.note(at, null);
    expect(c.lines, isEmpty);
    c.note(at, 'Wi-Fi, 866 Mbit/s, signal -58 dBm');
    c.note(at, 'Wi-Fi, 780 Mbit/s, signal -61 dBm');
    expect(c.lines, ['03:04:05 Wi-Fi, 866 Mbit/s, signal -58 dBm']);
    c.note(at, 'Wi-Fi, 400 Mbit/s, signal -70 dBm');
    c.note(at, 'mobile data');
    c.note(at, 'mobile data');
    expect(c.lines.length, 3);
    expect(c.lines.last, '03:04:05 mobile data');
  });
}
