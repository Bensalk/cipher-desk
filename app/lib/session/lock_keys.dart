// Keeps Caps Lock, Num Lock and Scroll Lock the same on both computers
// (Windows and Linux viewers). Pure logic, so it can be tested without a
// screen.
//
// A lock key is a toggle: if the two computers start out different, every
// press flips both and they stay opposite. So:
// - Lock key presses are sent to the remote computer like any other key, so
//   pressing one always changes the lock there (as before v1.2.0).
// - Before a normal key, the viewer checks whether the remote computer can be
//   out of step (start of a session, after the app comes back to the front,
//   or a lock changed without a press here) and, only then, tells it which
//   locks are on (an RDP "synchronize" message). The remote computer reads
//   its own locks and changes only those that differ, so this is never a
//   second flip of a press that was just sent.

import 'package:flutter/services.dart';

/// The lock keys' PC scancodes (none of them is an extended key).
const scCapsLock = 0x3A;
const scNumLock = 0x45;
const scScrollLock = 0x46;

bool isLockKey(int scancode, {required bool extended}) =>
    !extended && (scancode == scCapsLock || scancode == scNumLock || scancode == scScrollLock);

/// Which locks are on.
class LockKeysState {
  const LockKeysState({required this.caps, required this.num, required this.scroll});

  factory LockKeysState.from(Set<KeyboardLockMode> modes) => LockKeysState(
        caps: modes.contains(KeyboardLockMode.capsLock),
        num: modes.contains(KeyboardLockMode.numLock),
        scroll: modes.contains(KeyboardLockMode.scrollLock),
      );

  final bool caps;
  final bool num;
  final bool scroll;

  /// The state after the lock key [scancode] is pressed once.
  LockKeysState flipped(int scancode) => LockKeysState(
        caps: scancode == scCapsLock ? !caps : caps,
        num: scancode == scNumLock ? !num : num,
        scroll: scancode == scScrollLock ? !scroll : scroll,
      );

  @override
  bool operator ==(Object other) =>
      other is LockKeysState && other.caps == caps && other.num == num && other.scroll == scroll;

  @override
  int get hashCode => Object.hash(caps, num, scroll);

  @override
  String toString() => 'LockKeysState(caps: $caps, num: $num, scroll: $scroll)';
}

/// What to do with one physical key event.
class LockDecision {
  const LockDecision({this.sync, required this.forward});

  /// Send this lock state to the remote computer first (null: nothing to send).
  final LockKeysState? sync;

  /// Whether to send the key itself to the remote computer.
  final bool forward;
}

class LockKeySync {
  /// What the remote computer's locks should be now; null when unknown (a
  /// new session, or the app came back to the front).
  LockKeysState? _remote;

  /// Check again before the next key (the app came back to the front).
  void reset() => _remote = null;

  /// Decides what to do with a physical key [scancode] going [down] (or
  /// [repeat]ing, or up), given the locks that are on here now ([current]).
  LockDecision onKey(
    int scancode, {
    required bool extended,
    required bool down,
    required bool repeat,
    required LockKeysState current,
  }) {
    if (isLockKey(scancode, extended: extended)) {
      // Holding a lock key does not flip it again on a real keyboard.
      if (repeat) return const LockDecision(forward: false);
      // The press flips the lock on the remote computer too.
      if (down) _remote = _remote?.flipped(scancode);
      return const LockDecision(forward: true);
    }
    if (down && !repeat && _remote != current) {
      _remote = current;
      return LockDecision(sync: current, forward: true);
    }
    return const LockDecision(forward: true);
  }
}
