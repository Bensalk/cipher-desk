import 'dart:io';

import 'package:cipher_desk/state/received_cleanup.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('leftovers go once nothing has changed for an hour', () async {
    final tmp = Directory.systemTemp.createTempSync('received');
    addTearDown(() => tmp.deleteSync(recursive: true));
    final dir = '${tmp.path}/Received';
    final now = DateTime.now();
    expect(await sweepReceived(dir, now), isNull, reason: 'no folder yet');
    Directory('$dir/folder').createSync(recursive: true);
    File('$dir/folder/a.txt').writeAsStringSync('a');
    File('$dir/b.txt').writeAsStringSync('b');

    final wait = await sweepReceived(dir, now.add(const Duration(minutes: 20)));
    expect(wait!.inMinutes, inInclusiveRange(39, 40));
    expect(File('$dir/folder/a.txt').existsSync(), isTrue);

    expect(await sweepReceived(dir, now.add(const Duration(minutes: 61))), isNull);
    expect(Directory(dir).listSync(), isEmpty);
    expect(Directory(dir).existsSync(), isTrue);
  });
}
