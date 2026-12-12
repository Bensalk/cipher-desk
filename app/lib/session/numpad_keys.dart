// Makes the number pad of a physical keyboard follow THIS computer's Num Lock,
// whatever the remote computer's Num Lock is (Windows and Linux viewers).
//
// Num Lock on: the number keys and '.' are sent as the main digit keys, so
// they always type numbers. Num Lock off: they are sent as the arrow, Home,
// End, Page Up/Down, Insert and Delete keys, and '5' does nothing — the same
// as a real keyboard. / * - + and Enter are not affected by Num Lock.

/// A key as it is sent to the remote computer.
class SentKey {
  const SentKey(this.code, {this.extended = false});
  final int code;
  final bool extended;

  @override
  bool operator ==(Object other) => other is SentKey && other.code == code && other.extended == extended;

  @override
  int get hashCode => Object.hash(code, extended);

  @override
  String toString() => 'SentKey(0x${code.toRadixString(16)}, extended: $extended)';
}

// Number pad scancode → (main digit key, key with Num Lock off).
// null for '5' with Num Lock off: no key.
const Map<int, (int, SentKey?)> _numpad = {
  0x47: (0x08, SentKey(0x47, extended: true)), // 7 / Home
  0x48: (0x09, SentKey(0x48, extended: true)), // 8 / Up
  0x49: (0x0A, SentKey(0x49, extended: true)), // 9 / Page Up
  0x4B: (0x05, SentKey(0x4B, extended: true)), // 4 / Left
  0x4C: (0x06, null), // 5
  0x4D: (0x07, SentKey(0x4D, extended: true)), // 6 / Right
  0x4F: (0x02, SentKey(0x4F, extended: true)), // 1 / End
  0x50: (0x03, SentKey(0x50, extended: true)), // 2 / Down
  0x51: (0x04, SentKey(0x51, extended: true)), // 3 / Page Down
  0x52: (0x0B, SentKey(0x52, extended: true)), // 0 / Insert
  0x53: (0x34, SentKey(0x53, extended: true)), // . / Delete
};

class NumpadKeys {
  // What each held number pad key was sent as, so its release matches its
  // press even if Num Lock changes in between (no stuck keys).
  final Map<int, SentKey?> _held = {};

  /// The key to send for a physical key [code] going [down] or up, given
  /// whether Num Lock is on here; null means send nothing.
  SentKey? map(int code, {required bool extended, required bool down, required bool numLock}) {
    final entry = extended ? null : _numpad[code];
    if (entry == null) return SentKey(code, extended: extended);
    if (down) {
      // A repeat keeps what the first press was sent as.
      return _held.putIfAbsent(code, () => numLock ? SentKey(entry.$1) : entry.$2);
    }
    if (_held.containsKey(code)) return _held.remove(code);
    return numLock ? SentKey(entry.$1) : entry.$2;
  }
}
