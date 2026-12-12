// Reads Caps Lock, Num Lock and Scroll Lock straight from Windows.
//
// Flutter's own lock state (HardwareKeyboard.lockModesEnabled) can say "off"
// on Windows until a lock key is pressed inside the app, so a viewer started
// with Caps or Num Lock on told the remote computer the opposite (seen in a
// v1.2.2 log). Windows itself knows the real state.
//
// A thread's key state only follows the keyboard if that thread reads the
// keyboard messages, and Dart's thread may not be the one that does. The
// window in front (this app's own window while you type) belongs to the thread
// that does, so this borrows its key state for a moment (AttachThreadInput),
// the same way the host does since v1.2.1. Returns null when it can't (not
// Windows, no window in front, or Windows refused); callers then fall back to
// Flutter's state.

import 'dart:ffi';
import 'dart:io';

import 'lock_keys.dart';

const _vkCapital = 0x14;
const _vkNumLock = 0x90;
const _vkScroll = 0x91;

class _User32 {
  _User32() {
    final user32 = DynamicLibrary.open('user32.dll');
    final kernel32 = DynamicLibrary.open('kernel32.dll');
    getKeyState = user32.lookupFunction<Int16 Function(Int32), int Function(int)>('GetKeyState');
    getForegroundWindow =
        user32.lookupFunction<Pointer<Void> Function(), Pointer<Void> Function()>('GetForegroundWindow');
    getWindowThreadProcessId = user32.lookupFunction<Uint32 Function(Pointer<Void>, Pointer<Uint32>),
        int Function(Pointer<Void>, Pointer<Uint32>)>('GetWindowThreadProcessId');
    attachThreadInput = user32
        .lookupFunction<Int32 Function(Uint32, Uint32, Int32), int Function(int, int, int)>('AttachThreadInput');
    getCurrentThreadId = kernel32.lookupFunction<Uint32 Function(), int Function()>('GetCurrentThreadId');
  }

  late final int Function(int) getKeyState;
  late final Pointer<Void> Function() getForegroundWindow;
  late final int Function(Pointer<Void>, Pointer<Uint32>) getWindowThreadProcessId;
  late final int Function(int, int, int) attachThreadInput;
  late final int Function() getCurrentThreadId;

  LockKeysState read() {
    bool on(int vk) => (getKeyState(vk) & 1) != 0;
    return LockKeysState(caps: on(_vkCapital), num: on(_vkNumLock), scroll: on(_vkScroll));
  }
}

_User32? _api;
bool _unavailable = false;

/// The lock keys as Windows sees them, or null (see above).
LockKeysState? readWindowsLockKeys() {
  if (_unavailable || !Platform.isWindows) return null;
  try {
    final api = _api ??= _User32();
    final window = api.getForegroundWindow();
    if (window.address == 0) return null;
    final front = api.getWindowThreadProcessId(window, nullptr);
    if (front == 0) return null;
    final me = api.getCurrentThreadId();
    if (front == me) return api.read();
    if (api.attachThreadInput(me, front, 1) == 0) return null;
    try {
      return api.read();
    } finally {
      api.attachThreadInput(me, front, 0);
    }
  } catch (_) {
    _unavailable = true;
    return null;
  }
}
