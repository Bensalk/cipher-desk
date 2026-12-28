import 'package:cipher_desk/state/trusted_device.dart';
import 'package:cipher_desk/ui/trusted_devices_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  final hash = 'ab' * 32;

  test('the list of the service program is read', () {
    final list = TrustedDevice.parseAll({
      'TRUSTED': '3',
      'TRUSTED_1': 'ask:100.64.0.1\t1700000000\t100.64.0.1\ttablet.example.com',
      'TRUSTED_2': 'code:$hash\t1700000000\t\t',
      'TRUSTED_3': 'something else',
    })!;
    expect(list, hasLength(2));
    expect(list[0].name, 'tablet.example.com');
    expect(list[0].byCode, isFalse);
    expect(list[0].added, DateTime.fromMillisecondsSinceEpoch(1700000000000));
    expect(list[1].byCode, isTrue);
    expect((list[1].name, list[1].address), (null, null));
    expect(TrustedDevice.parseAll({'TRUSTED': '0'}), isEmpty);
    expect(TrustedDevice.parseAll({'ERROR': 'no'}), isNull);
  });

  test('only plain ids reach the command line', () {
    for (final id in ['all', 'ask:100.64.0.1', 'ask:fd7a:115c:a1e0::1', 'code:$hash']) {
      expect(TrustedDevice.isSafeId(id), isTrue, reason: id);
    }
    for (final id in ['', 'ask:', 'ask:1 2', 'code:"', 'x', 'all ', 'ask:1\n']) {
      expect(TrustedDevice.isSafeId(id), isFalse, reason: id);
    }
  });

  test('old and new entries of the own file are kept', () {
    final list = TrustedDevice.parseFile('100.64.0.1\n\n100.64.0.2\t1700000000\tlaptop\n');
    expect(list.map((d) => d.address), ['100.64.0.1', '100.64.0.2']);
    expect(list[0].added, isNull);
    expect(list[1].name, 'laptop');
    expect(TrustedDevice.fileText(list), '100.64.0.1\n100.64.0.2\t1700000000\tlaptop\n');
  });

  testWidgets('a device can be removed, and all of them', (t) async {
    var left = [
      const TrustedDevice(id: 'ask:100.64.0.1', address: '100.64.0.1', name: 'tablet'),
      TrustedDevice(id: 'code:$hash', address: '100.64.0.2', added: DateTime(2026, 12, 29)),
      const TrustedDevice(id: 'ask:100.64.0.3', address: '100.64.0.3'),
    ];
    var works = false;
    await t.pumpWidget(MaterialApp(
      home: TrustedDevicesDialog(
        devices: left,
        remove: (id) async {
          if (!works) return null;
          return left = id == 'all' ? [] : left.where((d) => d.id != id).toList();
        },
      ),
    ));
    expect(find.text('tablet'), findsOneWidget);
    expect(find.text('100.64.0.2'), findsOneWidget);
    expect(find.textContaining('6-digit code'), findsOneWidget);
    expect(find.textContaining('Dec 29, 2026'), findsOneWidget);

    await t.tap(find.text('Remove').first);
    await t.pumpAndSettle();
    expect(find.text('tablet'), findsOneWidget, reason: 'it did not work');
    works = true;
    await t.tap(find.text('Remove').first);
    await t.pumpAndSettle();
    expect(find.text('tablet'), findsNothing);
    expect(find.text('100.64.0.2'), findsOneWidget);
    await t.tap(find.byKey(const Key('trusted-remove-all')));
    await t.pumpAndSettle();
    expect(find.textContaining('No device is trusted'), findsOneWidget);
    expect(find.text('Remove'), findsNothing);
  });
}
