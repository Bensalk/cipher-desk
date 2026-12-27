import 'dart:io';

import 'package:cipher_desk/state/received_list.dart';
import 'package:cipher_desk/ui/received_screen.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  late Directory dir;
  late String path;

  setUp(() {
    dir = Directory.systemTemp.createTempSync('received_list_test');
    path = '${dir.path}${Platform.pathSeparator}received.json';
  });

  tearDown(() => dir.deleteSync(recursive: true));

  ReceivedItem item(int n, {String? place}) => ReceivedItem(
        name: 'file $n.pdf',
        place: place ?? 'content://media/external/downloads/$n',
        when: DateTime(2026, 12, 28, 10, n % 60),
        from: 'Office',
        type: 'application/pdf',
      );

  test('the newest is first, also after a restart', () {
    final list = ReceivedList(path)
      ..add(item(1))
      ..add(item(2));
    expect(list.items.map((i) => i.name), ['file 2.pdf', 'file 1.pdf']);
    final again = ReceivedList(path).items;
    expect(again.map((i) => i.toJson()), list.items.map((i) => i.toJson()));
    list.clear();
    expect(ReceivedList(path).items, isEmpty);
  });

  test('the list stays short and has each place once', () {
    final list = ReceivedList(path);
    for (var n = 0; n < ReceivedList.most + 5; n++) {
      list.add(item(n));
    }
    expect(list.items.length, ReceivedList.most);
    expect(list.items.last.name, 'file 5.pdf');
    list.add(item(200, place: list.items[3].place));
    expect(list.items.length, ReceivedList.most);
    expect(list.items.first.name, 'file 200.pdf');
  });

  test('a damaged file means an empty list', () {
    for (final text in ['{not json', '{"a":1}', '[1,{"name":"x"}]', '']) {
      File(path).writeAsStringSync(text);
      expect(ReceivedList(path).items, isEmpty);
    }
  });

  testWidgets('Android: a tap opens the file, and the list can be cleared', (t) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    const channel = MethodChannel('rdpv/received');
    final calls = <MethodCall>[];
    var works = true;
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (call) async {
      calls.add(call);
      return works;
    });
    final list = ReceivedList(path)..add(item(1));
    await t.pumpWidget(MaterialApp(home: ReceivedScreen(list: list)));
    expect(find.textContaining('from Office'), findsOneWidget);
    await t.tap(find.text('file 1.pdf'));
    await t.pump();
    expect(calls.single.method, 'open');
    expect((calls.single.arguments as Map)['uri'], 'content://media/external/downloads/1');
    expect(find.textContaining('did not work'), findsNothing);
    works = false;
    await t.tap(find.byIcon(Icons.share_outlined));
    await t.pumpAndSettle();
    expect(calls.last.method, 'share');
    expect(find.textContaining('did not work'), findsOneWidget);
    await t.tap(find.byKey(const Key('received-clear')));
    await t.pumpAndSettle();
    await t.tap(find.byKey(const Key('received-clear-confirm')));
    await t.pumpAndSettle();
    expect(list.items, isEmpty);
    expect(find.textContaining('No files yet'), findsOneWidget);
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, null);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('Windows: a file can be copied again while it is there', (t) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    const channel = MethodChannel('rdpv/file_clipboard');
    final copied = <Object?>[];
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (call) async {
      copied.add(call.arguments);
      return 42;
    });
    final here = '${dir.path}${Platform.pathSeparator}here.txt';
    File(here).writeAsStringSync('x');
    final list = ReceivedList(path)
      ..add(item(1, place: here))
      ..add(item(2, place: '$here.gone'));
    int? sequence;
    await t.pumpWidget(MaterialApp(
      home: ReceivedScreen(list: list, onCopied: (s) => sequence = s),
    ));
    expect(find.text('Copy'), findsOneWidget);
    expect(find.textContaining('a newer copy has replaced it'), findsOneWidget);
    await t.tap(find.text('Copy'));
    await t.pumpAndSettle();
    expect(copied, [
      [here],
    ]);
    expect(sequence, 42);
    expect(find.textContaining('Ctrl+V'), findsOneWidget);
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, null);
    debugDefaultTargetPlatformOverride = null;
  });
}
