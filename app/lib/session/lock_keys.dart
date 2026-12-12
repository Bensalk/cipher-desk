// Keeps Caps Lock, Num Lock and Scroll Lock the same on both computers
// (Windows and Linux viewers). Pure logic, so it can be tested without a
// screen.
//
// A lock key is a toggle: if the two computers start out different, every
// press flips both and they stay opposite. So the viewer never forwards the
// lock keys themselves. Instead it tells the remote computer which locks are
// on (an RDP "synchronize" message) — before the first key of a session, after
// the app comes back to the front (a lock may have been pressed in another
// app), and whenever a lock key here changes a lock. Only a change is sent, so
// one press never makes the remote computer flip a lock twice.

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
  bool _pending = true;
  LockKeysState? _sent;

  /// Sync again before the next key (the app came back to the front).
  void reset() {
    _pending = true;
    _sent = null;
  }

  LockKeysState _send(LockKeysState s) {
    _pending = false;
    _sent = s;
    return s;
  }

  /// Decides what to do with a physical key [scancode] going down, repeating
  /// or up, given the locks that are on here now ([current]).
  LockDecision onKey(
    int scancode, {
    required bool extended,
    required bool repeat,
    required LockKeysState current,
  }) {
    if (isLockKey(scancode, extended: extended)) {
      // Never forward the lock key: the remote computer follows this one.
      // Checked on both press and release, so the change is sent whichever
      // moment this computer updates its own lock state — but only once.
      if (repeat || (!_pending && current == _sent)) return const LockDecision(forward: false);
      return LockDecision(sync: _send(current), forward: false);
    }
    if (_pending) return LockDecision(sync: _send(current), forward: true);
    return const LockDecision(forward: true);
  }
}
