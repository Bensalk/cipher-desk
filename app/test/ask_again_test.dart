import 'package:cipher_desk/ui/settings_screen.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  testWidgets('a choice counts only once the vault has accepted it', (t) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    const channel = MethodChannel('rdpv/vault');
    var seconds = 30;
    var confirmed = false;
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (call) async {
      if (call.method == 'askAgain') return {'seconds': seconds, 'biometrics': false};
      expect(call.method, 'setAskAgain');
      if (!confirmed) return {'code': 'locked'};
      seconds = (call.arguments as Map)['seconds'] as int;
      return {'code': 'ok'};
    });
    await t.pumpWidget(const MaterialApp(home: Scaffold(body: AskAgainTile())));
    await t.pumpAndSettle();
    int? shown() => t.widget<DropdownButton<int>>(find.byType(DropdownButton<int>)).value;
    expect(shown(), 30);
    expect(find.textContaining('PIN'), findsOneWidget);
    Future<void> choose(String name) async {
      await t.tap(find.byType(DropdownButton<int>));
      await t.pumpAndSettle();
      await t.tap(find.text(name).last);
      await t.pumpAndSettle();
    }

    await choose('After 8 hours');
    expect(shown(), 30);
    expect(find.textContaining('Not changed'), findsOneWidget);
    confirmed = true;
    await choose('After 8 hours');
    expect(shown(), 28800);
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, null);
    debugDefaultTargetPlatformOverride = null;
  });
}
