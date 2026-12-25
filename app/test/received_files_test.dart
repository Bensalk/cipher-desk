import 'package:cipher_desk/platform/received_files.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannel('rdpv/received');
  final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
  tearDown(() {
    debugDefaultTargetPlatformOverride = null;
    messenger.setMockMethodCallHandler(channel, null);
  });

  test('a received file moves to Download on Android', () async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    final calls = <MethodCall>[];
    messenger.setMockMethodCallHandler(channel, (call) async {
      calls.add(call);
      if (call.method != 'save') return true;
      return {'uri': 'content://media/1', 'name': 'report (1).pdf', 'type': 'application/pdf'};
    });
    final file = await ReceivedFiles.save('/private/Received/report.pdf');
    expect(file?.name, 'report (1).pdf');
    expect(await ReceivedFiles.open(file!), isTrue);
    expect(await ReceivedFiles.share([file, file]), isTrue);
    expect(calls.map((c) => c.method), ['save', 'open', 'share']);
    expect((calls.last.arguments as Map)['uris'], ['content://media/1', 'content://media/1']);
  });

  test('a file that could not be moved, and other systems', () async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    messenger.setMockMethodCallHandler(channel, (call) async => null);
    expect(await ReceivedFiles.save('/private/Received/report.pdf'), isNull);
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    messenger.setMockMethodCallHandler(channel, (call) async => fail('not on Windows'));
    expect(await ReceivedFiles.save(r'C:\Received\report.pdf'), isNull);
  });
}
