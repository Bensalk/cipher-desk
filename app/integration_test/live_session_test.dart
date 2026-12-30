// A real remote desktop session from the app, on any platform (CI runs it on an
// Android emulator against the local test host). Skipped unless the host is given:
//   flutter test integration_test/live_session_test.dart -d <device> \
//     --dart-define-from-file=<private JSON file with RDPV_HOST, RDPV_PORT, RDPV_USER, RDPV_PASSWORD>
// A file, never a command line, carries the password (a random test-host password
// created for each CI run).

import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:cipher_desk/main.dart';
import 'package:cipher_desk/src/rust/frb_generated.dart';
import 'package:cipher_desk/state/persistence.dart';
import 'package:cipher_desk/state/profiles.dart';
import 'package:cipher_desk/state/settings.dart';
import 'package:cipher_desk/ui/status_chip.dart';

const host = String.fromEnvironment('RDPV_HOST');
const port = int.fromEnvironment('RDPV_PORT', defaultValue: 3389);
const user = String.fromEnvironment('RDPV_USER');
const password = String.fromEnvironment('RDPV_PASSWORD');
// CI sets this, so a missing host makes the test fail instead of being skipped.
const requireLive = bool.fromEnvironment('RDPV_REQUIRE_LIVE');

/// The status says Connected (on a phone only its picture is shown).
final connected = find.byWidgetPredicate(
    (w) => w is StatusChip && w.state == RdpConnectionState.connected);

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => RustLib.init());

  Future<void> pumpUntil(WidgetTester t, Finder f, {int seconds = 60}) async {
    final end = DateTime.now().add(Duration(seconds: seconds));
    while (f.evaluate().isEmpty) {
      if (DateTime.now().isAfter(end)) throw TestFailure('Timed out waiting for $f');
      await Future<void>.delayed(const Duration(milliseconds: 200));
      await t.pump();
    }
  }

  testWidgets('connects, checks the certificate, shows the desktop and disconnects',
      skip: !requireLive && (host.isEmpty || password.isEmpty), (t) async {
    if (host.isEmpty || password.isEmpty) fail('RDPV_HOST and RDPV_PASSWORD must be set');
    final dir = await Directory.systemTemp.createTemp('cipher-desk-live-');
    addTearDown(() => dir.delete(recursive: true));
    final store = ProfileStore()
      ..upsert(const ConnectionProfile(
        id: 'live-test',
        name: 'Test computer',
        host: host,
        port: port,
        username: user,
      ));
    await t.pumpWidget(CipherDeskApp(store: store, settings: AppSettings(), paths: AppPaths(dir.path)));
    await t.pumpAndSettle();

    // Connect: type the password, then trust the certificate on first use.
    await t.tap(find.text('Test computer'));
    await t.pumpAndSettle();
    await t.enterText(find.byKey(const Key('connect-password')), password);
    await t.tap(find.byKey(const Key('button-connect')));
    await pumpUntil(t, find.byKey(const Key('certificate-fingerprint')));
    await t.tap(find.byKey(const Key('button-trust')));

    // The remote screen appears and the status says Connected.
    await pumpUntil(t, find.byType(RawImage));
    await pumpUntil(t, connected);
    expect(find.byKey(const Key('button-disconnect')), findsOneWidget);

    // A real mouse over the picture (its pointer takes the remote shape), then
    // touch again.
    final mouse = await t.createGesture(kind: PointerDeviceKind.mouse);
    final middle = t.getCenter(find.byType(RawImage));
    await mouse.addPointer(location: middle);
    for (var i = 0; i < 20; i++) {
      await mouse.moveTo(middle + Offset(i * 3.0, i.toDouble()));
      await Future<void>.delayed(const Duration(milliseconds: 20));
      await t.pump();
    }
    await mouse.removePointer();
    await t.pump();
    expect(connected, findsOneWidget);

    // Touch input reaches the session without errors: a tap and the key bar.
    await t.tap(find.byType(RawImage), warnIfMissed: false);
    await t.pump();

    // Android only: the keyboard button opens the device's own keyboard, and
    // typing reaches the session; it never opens by itself, and tapping the
    // remote picture keeps it open. Tapping the button again closes it.
    final kbButton = find.byKey(const Key('button-soft-keyboard'));
    final kbField = find.byKey(const Key('soft-keyboard-input'));
    expect(kbField, findsNothing);
    final builtIn = find.byKey(const Key('built-in-keyboard'));
    expect(builtIn, findsNothing);
    if (Platform.isAndroid) {
      // The keyboard button opens Cipher Desk's own keyboard; its keys reach
      // the session (Ctrl is held, then let go after the next key).
      await t.tap(kbButton);
      await t.pump();
      expect(builtIn, findsOneWidget);
      expect(kbField, findsNothing);
      await t.tap(find.byKey(const Key('key-Ctrl-29')).first);
      await t.pump();
      await t.tap(find.byKey(const Key('key-a-30')));
      await t.pump();
      await t.tap(find.byKey(const Key('key-⌫-14')));
      await t.pump();
      expect(connected, findsOneWidget);
      // From there, the phone's own keyboard is one tap away.
      await t.tap(find.byKey(const Key('button-device-keyboard')));
      await t.pump();
      expect(builtIn, findsNothing);
      expect(kbField, findsOneWidget);
      await t.enterText(kbField, '  hello');
      await t.pump();
      await t.enterText(kbField, '  hell'); // Backspace
      await t.pump();
      await t.enterText(kbField, '  hell\n'); // Enter: the box starts over
      await t.pump();
      expect(t.widget<TextField>(kbField).controller!.text, '  ');
      await t.tap(find.byType(RawImage), warnIfMissed: false);
      await t.pump();
      expect(kbField, findsOneWidget);
      expect(connected, findsOneWidget);
      await t.tap(kbButton);
      await t.pump();
      expect(kbField, findsNothing);
      expect(builtIn, findsNothing);
    } else {
      // Windows and Linux: the same built-in keyboard opens from the button;
      // its keys reach the session, and there is no device keyboard to switch to.
      await t.tap(kbButton);
      await t.pump();
      expect(builtIn, findsOneWidget);
      expect(find.byKey(const Key('button-device-keyboard')), findsNothing);
      await t.tap(find.byKey(const Key('key-a-30')));
      await t.pump();
      expect(connected, findsOneWidget);
      await t.tap(kbButton);
      await t.pump();
      expect(builtIn, findsNothing);
    }

    // Disconnect cleanly.
    await t.tap(find.byKey(const Key('button-disconnect')));
    await pumpUntil(t, find.text('Back to connections'), seconds: 30);
    expect(store.history.isNotEmpty, isTrue);
  });
}
