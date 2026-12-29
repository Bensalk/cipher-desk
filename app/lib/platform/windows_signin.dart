import 'dart:ffi';
import 'dart:io';

import '../state/ask_again_setting.dart';

class _Windows {
  _Windows() {
    final kernel32 = DynamicLibrary.open('kernel32.dll');
    final advapi32 = DynamicLibrary.open('advapi32.dll');
    final ole32 = DynamicLibrary.open('ole32.dll');
    _ticks = kernel32.lookupFunction<Uint64 Function(), int Function()>('GetTickCount64');
    _tokenInformation = advapi32.lookupFunction<
        Int32 Function(Pointer<Void>, Int32, Pointer<Uint64>, Uint32, Pointer<Uint32>),
        int Function(Pointer<Void>, int, Pointer<Uint64>, int, Pointer<Uint32>)>('GetTokenInformation');
    _alloc = ole32.lookupFunction<Pointer<Void> Function(IntPtr), Pointer<Void> Function(int)>('CoTaskMemAlloc');
    _free = ole32.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>('CoTaskMemFree');
  }

  late final int Function() _ticks;
  late final int Function(Pointer<Void>, int, Pointer<Uint64>, int, Pointer<Uint32>) _tokenInformation;
  late final Pointer<Void> Function(int) _alloc;
  late final void Function(Pointer<Void>) _free;

  /// This process's own token (GetCurrentProcessToken).
  static final _ownToken = Pointer<Void>.fromAddress(-4);
  static const _tokenStatistics = 10;

  /// The size of TOKEN_STATISTICS; its second 8 bytes are the sign-in.
  static const _size = 56;

  int? _signIn() {
    final memory = _alloc(_size + 8);
    if (memory.address == 0) return null;
    try {
      final numbers = memory.cast<Uint64>();
      final length = Pointer<Uint32>.fromAddress(memory.address + _size);
      return _tokenInformation(_ownToken, _tokenStatistics, numbers, _size, length) == 0
          ? null
          : (numbers + 1).value;
    } finally {
      _free(memory);
    }
  }
}

_Windows? _api;

/// Windows: this moment, with how long the PC has been running and the number
/// Windows gave this sign-in (a new one after every sign-in and restart).
/// Null when it can't be read.
PcTime? readPcTime() {
  if (!Platform.isWindows) return null;
  try {
    final api = _api ??= _Windows();
    final signIn = api._signIn();
    if (signIn == null) return null;
    return PcTime(
      clock: DateTime.now().millisecondsSinceEpoch,
      running: api._ticks(),
      signIn: signIn,
    );
  } catch (_) {
    return null;
  }
}
