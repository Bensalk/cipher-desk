import 'dart:async';
import 'dart:io';

/// How long received files stay in the Received folder on Windows (the same
/// time as in `rust/core/src/xfer.rs`, which deletes them while the app runs).
const keepReceived = Duration(hours: 1);

/// Deletes what an earlier run of the app left in the Received folder at
/// [path], once nothing in it has changed for [keepReceived]. Returns how long
/// to wait when it is too early, or null when there is nothing more to do.
Future<Duration?> sweepReceived(String path, DateTime now) async {
  try {
    final dir = Directory(path);
    if (!await dir.exists()) return null;
    DateTime? newest;
    await for (final e in dir.list(recursive: true, followLinks: false)) {
      final changed = (await e.stat()).modified;
      if (newest == null || changed.isAfter(newest)) newest = changed;
    }
    if (newest == null) return null;
    final age = now.difference(newest);
    // (A time in the future, after a clock change, counts as just now.)
    if (age < keepReceived) return age.isNegative ? keepReceived : keepReceived - age;
    await for (final e in dir.list(followLinks: false)) {
      try {
        await e.delete(recursive: true);
      } on FileSystemException {
        // Open in another program: the next start tries again.
      }
    }
  } on FileSystemException {
    // Not readable now: the next start tries again.
  }
  return null;
}

/// Calls [sweepReceived] now, and again later while it is too early.
Future<void> sweepReceivedWhenDue(String path) async {
  final wait = await sweepReceived(path, DateTime.now());
  if (wait != null) {
    Timer(wait + const Duration(seconds: 5), () => sweepReceivedWhenDue(path));
  }
}
