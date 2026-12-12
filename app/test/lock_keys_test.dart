import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/session/lock_keys.dart';

void main() {
  const numOn = LockKeysState(caps: false, num: true, scroll: false);
  const allOff = LockKeysState(caps: false, num: false, scroll: false);
  const capsOn = LockKeysState(caps: true, num: false, scroll: false);

  LockDecision press(LockKeySync s, int code, LockKeysState now) =>
      s.onKey(code, extended: false, down: true, repeat: false, current: now);
  LockDecision release(LockKeySync s, int code, LockKeysState now) =>
      s.onKey(code, extended: false, down: false, repeat: false, current: now);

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
    final first = press(s, 0x1E, numOn);
    expect(first.sync, numOn);
    expect(first.forward, isTrue);
    expect(release(s, 0x1E, numOn).sync, isNull);
    final next = press(s, 0x1E, numOn);
    expect(next.sync, isNull);
    expect(next.forward, isTrue);
  });

  test('a lock key press is sent to the remote computer, and no sync follows it', () {
    final s = LockKeySync();
    press(s, 0x1E, allOff); // first key: synced to all off
    final down = press(s, 0x45, numOn);
    expect(down.forward, isTrue);
    expect(down.sync, isNull);
    expect(release(s, 0x45, numOn).forward, isTrue);
    // The press already turned Num Lock on there: the next key sends nothing.
    expect(press(s, 0x1E, numOn).sync, isNull);
    // And off again.
    press(s, 0x45, allOff);
    release(s, 0x45, allOff);
    expect(press(s, 0x1E, allOff).sync, isNull);
  });

  test('holding a lock key does not flip it again', () {
    final s = LockKeySync();
    press(s, 0x1E, allOff);
    press(s, 0x3A, capsOn);
    final repeat = s.onKey(0x3A, extended: false, down: true, repeat: true, current: capsOn);
    expect(repeat.forward, isFalse);
    expect(press(s, 0x1E, capsOn).sync, isNull);
  });

  test('a lock key as the very first key is sent, then the next key syncs', () {
    final s = LockKeySync();
    final d = press(s, 0x45, numOn);
    expect(d.forward, isTrue);
    expect(d.sync, isNull);
    release(s, 0x45, numOn);
    // Unknown how the remote computer started: make sure now.
    expect(press(s, 0x1E, numOn).sync, numOn);
  });

  test('a lock changed without a press here is corrected at the next key', () {
    final s = LockKeySync();
    press(s, 0x1E, allOff);
    expect(press(s, 0x1E, capsOn).sync, capsOn);
  });

  test('syncs again after reset (the app came back to the front)', () {
    final s = LockKeySync();
    press(s, 0x1E, numOn);
    s.reset();
    final d = press(s, 0x1E, numOn);
    expect(d.sync, numOn);
    expect(d.forward, isTrue);
  });
}
