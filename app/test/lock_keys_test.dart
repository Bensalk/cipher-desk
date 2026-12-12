import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/session/lock_keys.dart';

void main() {
  const numOn = LockKeysState(caps: false, num: true, scroll: false);
  const allOff = LockKeysState(caps: false, num: false, scroll: false);

  test('reads the lock state from the keyboard', () {
    expect(LockKeysState.from({KeyboardLockMode.numLock}), numOn);
    expect(LockKeysState.from({}), allOff);
    expect(
      LockKeysState.from({KeyboardLockMode.capsLock, KeyboardLockMode.scrollLock}),
      const LockKeysState(caps: true, num: false, scroll: true),
    );
  });

  test('only Caps, Num and Scroll Lock are lock keys', () {
    expect(isLockKey(0x3A, extended: false), isTrue);
    expect(isLockKey(0x45, extended: false), isTrue);
    expect(isLockKey(0x46, extended: false), isTrue);
    expect(isLockKey(0x1E, extended: false), isFalse); // a
    expect(isLockKey(0x45, extended: true), isFalse);
  });

  test('syncs once before the first key, then forwards keys as usual', () {
    final s = LockKeySync();
    final first = s.onKey(0x1E, extended: false, repeat: false, current: numOn);
    expect(first.sync, numOn);
    expect(first.forward, isTrue);
    final next = s.onKey(0x1E, extended: false, repeat: false, current: numOn);
    expect(next.sync, isNull);
    expect(next.forward, isTrue);
  });

  test('a lock key is never forwarded; the state is sent instead', () {
    final s = LockKeySync();
    s.onKey(0x1E, extended: false, repeat: false, current: numOn);
    final down = s.onKey(0x45, extended: false, repeat: false, current: allOff);
    expect(down.forward, isFalse);
    expect(down.sync, allOff);
    final repeat = s.onKey(0x45, extended: false, repeat: true, current: allOff);
    expect(repeat.forward, isFalse);
    expect(repeat.sync, isNull);
    // Already sent: the release sends nothing more.
    final up = s.onKey(0x45, extended: false, repeat: false, current: allOff);
    expect(up.forward, isFalse);
    expect(up.sync, isNull);
  });

  test('if the lock changes only at release, it is sent then', () {
    final s = LockKeySync();
    s.onKey(0x1E, extended: false, repeat: false, current: allOff);
    final down = s.onKey(0x45, extended: false, repeat: false, current: allOff);
    expect(down.sync, isNull);
    expect(down.forward, isFalse);
    final up = s.onKey(0x45, extended: false, repeat: false, current: numOn);
    expect(up.sync, numOn);
  });

  test('a lock key as the very first key still syncs', () {
    final s = LockKeySync();
    final d = s.onKey(0x3A, extended: false, repeat: false, current: allOff);
    expect(d.sync, allOff);
    expect(d.forward, isFalse);
  });

  test('syncs again after reset (the app came back to the front)', () {
    final s = LockKeySync();
    s.onKey(0x1E, extended: false, repeat: false, current: numOn);
    s.reset();
    final d = s.onKey(0x1E, extended: false, repeat: false, current: allOff);
    expect(d.sync, allOff);
    expect(d.forward, isTrue);
  });
}
