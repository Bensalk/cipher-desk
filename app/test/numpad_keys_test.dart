import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/session/numpad_keys.dart';

void main() {
  test('Num Lock on: number pad keys type digits whatever the remote Num Lock is', () {
    final n = NumpadKeys();
    const digits = {
      0x52: 0x0B, 0x4F: 0x02, 0x50: 0x03, 0x51: 0x04, 0x4B: 0x05, //
      0x4C: 0x06, 0x4D: 0x07, 0x47: 0x08, 0x48: 0x09, 0x49: 0x0A,
    };
    digits.forEach((pad, main) {
      expect(n.map(pad, extended: false, down: true, numLock: true), SentKey(main));
      expect(n.map(pad, extended: false, down: false, numLock: true), SentKey(main));
    });
    expect(n.map(0x53, extended: false, down: true, numLock: true), const SentKey(0x34)); // .
  });

  test('Num Lock off: number pad keys are arrows and Home/End/Page keys; 5 does nothing', () {
    final n = NumpadKeys();
    expect(n.map(0x4B, extended: false, down: true, numLock: false), const SentKey(0x4B, extended: true));
    expect(n.map(0x48, extended: false, down: true, numLock: false), const SentKey(0x48, extended: true));
    expect(n.map(0x53, extended: false, down: true, numLock: false), const SentKey(0x53, extended: true));
    expect(n.map(0x4C, extended: false, down: true, numLock: false), isNull);
    expect(n.map(0x4C, extended: false, down: false, numLock: false), isNull);
  });

  test('other keys, the real arrow keys and / * - + Enter are sent unchanged', () {
    final n = NumpadKeys();
    for (final numLock in [true, false]) {
      expect(n.map(0x1E, extended: false, down: true, numLock: numLock), const SentKey(0x1E)); // a
      expect(n.map(0x4B, extended: true, down: true, numLock: numLock), const SentKey(0x4B, extended: true));
      expect(n.map(0x37, extended: false, down: true, numLock: numLock), const SentKey(0x37)); // *
      expect(n.map(0x4A, extended: false, down: true, numLock: numLock), const SentKey(0x4A)); // -
      expect(n.map(0x4E, extended: false, down: true, numLock: numLock), const SentKey(0x4E)); // +
      expect(n.map(0x1C, extended: true, down: true, numLock: numLock), const SentKey(0x1C, extended: true));
    }
  });

  test('a key released after Num Lock changed is released as it was pressed (no stuck key)', () {
    final n = NumpadKeys();
    expect(n.map(0x4B, extended: false, down: true, numLock: true), const SentKey(0x05));
    // Repeats keep the first choice too.
    expect(n.map(0x4B, extended: false, down: true, numLock: false), const SentKey(0x05));
    expect(n.map(0x4B, extended: false, down: false, numLock: false), const SentKey(0x05));
    // Next press follows the new state.
    expect(n.map(0x4B, extended: false, down: true, numLock: false), const SentKey(0x4B, extended: true));
  });
}
