import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/state/host_service.dart';

void main() {
  test('garbled ® and ™ in a driver name are shown cleaned up', () {
    expect(displayVideoName('Intel\u00c2\u00ae Quick Sync Video H.264 Encoder MFT'),
        'Intel\u00ae Quick Sync Video H.264 Encoder MFT');
    expect(displayVideoName('Example\u00e2\u201e\u00a2 Encoder'), 'Example\u2122 Encoder');
  });

  test('a normal name stays as it is', () {
    expect(displayVideoName('Intel(R) HD Graphics 520'), 'Intel(R) HD Graphics 520');
  });
}
