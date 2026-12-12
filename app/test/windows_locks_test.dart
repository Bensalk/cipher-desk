import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/session/windows_locks.dart';

void main() {
  test('reading the lock lights from Windows never throws, and is skipped elsewhere', () {
    final result = readWindowsLockKeys();
    if (!Platform.isWindows) expect(result, isNull);
    // On Windows it may be null too (no window in front during tests);
    // calling it again must still be safe.
    readWindowsLockKeys();
  });
}
