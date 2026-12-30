// What the session screen sends for each touch gesture, the built-in keyboard
// and a real mouse, against a stand-in for the Rust side that writes it down.

import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/platform/app_window.dart';
import 'package:cipher_desk/platform/pointer_shapes.dart';
import 'package:cipher_desk/src/rust/api/session.dart';
import 'package:cipher_desk/src/rust/api/store.dart' show ConnectionMethod;
import 'package:cipher_desk/src/rust/frb_generated.dart';
import 'package:cipher_desk/state/profiles.dart';
import 'package:cipher_desk/state/received_list.dart';
import 'package:cipher_desk/ui/session_screen.dart';
import 'package:cipher_desk/ui/status_chip.dart';

class FakeSession implements RdpSession {
  final updates = StreamController<SessionUpdate>();
  final List<String> sent = [];

  @override
  void mouseMove({required int x, required int y}) => sent.add('move $x,$y');

  @override
  void mouseButton({
    required int x,
    required int y,
    required int button,
    required bool down,
  }) =>
      sent.add('button $button ${down ? 'down' : 'up'} $x,$y');

  @override
  void watch() => sent.add('watch');

  @override
  void takeControl() => sent.add('take control');

  @override
  void setSound({required bool play}) => sent.add('sound $play');

  @override
  void approveCertificate({required bool approve}) => sent.add('answer $approve');

  @override
  void wheel({required bool vertical, required int delta}) => sent.add('wheel $delta');

  @override
  void key({required int scancode, required bool extended, required bool down}) =>
      sent.add('key $scancode ${down ? 'down' : 'up'}');

  @override
  dynamic noSuchMethod(Invocation invocation) =>
      invocation.memberName == #start ? updates.stream : null;
}

class FakeApi implements RustLibApi {
  FakeSession session = FakeSession();

  @override
  RdpSession crateApiSessionRdpSessionCreate() => session;

  @override
  dynamic noSuchMethod(Invocation invocation) => null;
}

SessionUpdate update(
  UpdateKind kind, {
  String? label,
  bool connected = false,
  int x = 0,
  int y = 0,
  int width = 0,
  int height = 0,
  Uint8List? rgba,
  String? text,
}) =>
    SessionUpdate(
      kind: kind,
      label: label,
      connected: connected,
      x: x,
      y: y,
      width: width,
      height: height,
      rgba: rgba ?? Uint8List(0),
      text: text,
      more: false,
    );

void main() {
  final api = FakeApi();
  final shown = <Map<Object?, Object?>>[];

  setUpAll(() => RustLib.initMock(api: api));

  setUp(() {
    api.session = FakeSession();
    shown.clear();
    final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    for (final name in ['session_service', 'connection', 'secure_window']) {
      messenger.setMockMethodCallHandler(MethodChannel('rdpv/$name'), (_) async => null);
    }
    messenger.setMockMethodCallHandler(const MethodChannel('rdpv/pointer'), (call) async {
      shown.add(call.arguments as Map<Object?, Object?>);
      return null;
    });
  });

  /// Lets pictures be decoded (that is real work outside the test's clock).
  Future<void> settle(WidgetTester t) async {
    for (var i = 0; i < 5; i++) {
      await t.pump();
      await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 20)));
    }
    await t.pump();
  }

  /// A connected session with a 640x400 screen. [pointer]: the computer sends
  /// its pointer's shape (8x8, tip at 2,3) beside the picture.
  Future<FakeSession> open(WidgetTester t, {bool pointer = true, String dir = '/nowhere'}) async {
    t.view.physicalSize = const Size(1280, 800);
    t.view.devicePixelRatio = 1;
    addTearDown(t.view.reset);
    await t.pumpWidget(MaterialApp(
      home: SessionScreen(
        pinsPath: '$dir/pins.json',
        password: 'x',
        profile: const ConnectionProfile(
          id: 'test',
          name: 'Test computer',
          host: 'pc.example.com',
          port: 3390,
          username: 'viewer',
          method: ConnectionMethod.shareScreen,
          clipboardMode: ClipboardMode.fromRemoteOnly,
        ),
      ),
    ));
    await t.pump();
    final s = api.session;
    s.updates
      ..add(update(UpdateKind.resized, width: 640, height: 400))
      ..add(update(UpdateKind.status, label: 'Connected', connected: true))
      ..add(update(UpdateKind.frame, width: 640, height: 400, rgba: Uint8List(640 * 400 * 4)));
    if (pointer) {
      s.updates
        ..add(update(
          UpdateKind.pointer,
          x: 2,
          y: 3,
          width: 8,
          height: 8,
          rgba: Uint8List.fromList(List.filled(8 * 8 * 4, 255)),
        ))
        ..add(update(UpdateKind.pointerAt, x: 320, y: 200));
    }
    await settle(t);
    expect(find.byType(RawImage), findsOneWidget);
    return s;
  }

  /// Ends the screen, so no timer is left.
  Future<void> close(WidgetTester t) async {
    await t.pumpWidget(const SizedBox());
    await t.pump(const Duration(seconds: 1));
  }

  Rect picture(WidgetTester t) => t.getRect(find.byType(RawImage));

  /// The place on the screen of a point of the remote screen.
  Offset at(WidgetTester t, double x, double y) {
    final r = picture(t);
    return r.topLeft + Offset(x * r.width / 640, y * r.height / 400);
  }

  final drawn = find.byKey(const Key('remote-pointer'));

  /// Checks that the drawn pointer has its tip at a remote point.
  void expectPointerAt(WidgetTester t, double x, double y) {
    final scale = picture(t).width / 640;
    final tip = t.getTopLeft(drawn) + Offset(2 * scale, 3 * scale);
    expect((tip - at(t, x, y)).distance, lessThan(2), reason: '$tip');
  }

  for (final pointer in [true, false]) {
    final what = pointer ? 'pointer beside the picture' : 'pointer inside the picture';

    testWidgets('one finger: tap, long press and drag ($what)', (t) async {
      final s = await open(t, pointer: pointer);
      await t.tapAt(at(t, 100, 100));
      await t.pump();
      expect(s.sent, ['button 0 down 100,100', 'button 0 up 100,100']);
      s.sent.clear();

      await t.longPressAt(at(t, 200, 100));
      await t.pump();
      expect(s.sent, ['button 1 down 200,100', 'button 1 up 200,100']);
      s.sent.clear();

      final finger = await t.startGesture(at(t, 100, 100));
      for (var x = 110; x <= 200; x += 10) {
        await finger.moveTo(at(t, x.toDouble(), 100));
        await t.pump();
      }
      await finger.up();
      await t.pump();
      expect(s.sent.first, startsWith('button 0 down '));
      expect(s.sent.last, 'button 0 up 200,100');
      expect(s.sent.where((l) => l.startsWith('move ')), isNotEmpty);
      expect(s.sent.where((l) => l.startsWith('button ')).length, 2);
      if (pointer) {
        expectPointerAt(t, 200, 100);
      } else {
        expect(drawn, findsNothing);
      }
      await close(t);
    });

    testWidgets('two fingers: scroll and zoom ($what)', (t) async {
      final s = await open(t, pointer: pointer);
      var one = await t.startGesture(at(t, 250, 100), pointer: 11);
      var two = await t.startGesture(at(t, 350, 100), pointer: 12);
      for (var y = 105; y <= 200; y += 5) {
        await one.moveTo(at(t, 250, y.toDouble()));
        await two.moveTo(at(t, 350, y.toDouble()));
        await t.pump();
      }
      await one.up();
      await two.up();
      await t.pump();
      expect(s.sent, isNotEmpty);
      expect(s.sent.toSet(), {'wheel 120'});
      s.sent.clear();

      final before = picture(t).width;
      final centre = at(t, 320, 200);
      one = await t.startGesture(centre - const Offset(40, 0), pointer: 13);
      two = await t.startGesture(centre + const Offset(40, 0), pointer: 14);
      for (var d = 50.0; d <= 160; d += 10) {
        await one.moveTo(centre - Offset(d, 0));
        await two.moveTo(centre + Offset(d, 0));
        await t.pump();
      }
      await one.up();
      await two.up();
      await t.pump();
      expect(s.sent, isEmpty, reason: 'zooming stays on this device');
      expect(picture(t).width, greaterThan(before * 1.5));
      await close(t);
    });
  }

  testWidgets('touches beside the picture go nowhere', (t) async {
    final s = await open(t);
    final r = picture(t);
    expect(r.left, greaterThan(20));
    await t.tapAt(Offset(r.left - 10, r.center.dy));
    await t.pump();
    expect(s.sent, isEmpty);
    await close(t);
  });

  testWidgets('the speaker button: only when offered, and remembered', (t) async {
    final dir = Directory.systemTemp.createTempSync('sound');
    addTearDown(() => dir.deleteSync(recursive: true));
    final button = find.byKey(const Key('button-sound'));
    var s = await open(t, dir: dir.path);
    expect(button, findsNothing);
    s.updates.add(update(UpdateKind.soundOffered, connected: true));
    await settle(t);
    expect(s.sent, isEmpty, reason: 'off until the user wants it');
    await t.tap(button);
    await t.pump();
    expect(s.sent, ['sound true']);
    // No longer allowed at the computer.
    s.updates.add(update(UpdateKind.soundOffered));
    await settle(t);
    expect(button, findsNothing);
    await close(t);

    // The next time it is on by itself, and can be switched off.
    api.session = FakeSession();
    s = await open(t, dir: dir.path);
    expect(s.sent, ['sound true']);
    s.updates.add(update(UpdateKind.soundOffered, connected: true));
    await settle(t);
    await t.tap(button);
    await t.pump();
    expect(s.sent, ['sound true', 'sound false']);
    await close(t);
  });

  testWidgets('the built-in keyboard types', (t) async {
    final s = await open(t);
    await t.tap(find.byKey(const Key('button-soft-keyboard')));
    await t.pump();
    await t.tap(find.byKey(const Key('key-a-30')));
    await t.pump();
    expect(s.sent, ['key 30 down', 'key 30 up']);
    await close(t);
  });

  testWidgets('a real mouse gets the remote shape, and touch works right after it', (t) async {
    final s = await open(t);
    // Nobody moved it here yet: drawn where the remote computer has it.
    expectPointerAt(t, 320, 200);

    final mouse = await t.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: at(t, 50, 50));
    await mouse.moveTo(at(t, 60, 50));
    await t.pump();
    expect(s.sent.last, 'move 60,50');
    expect(drawn, findsNothing, reason: 'one pointer only');
    final tracker = RendererBinding.instance.mouseTracker;
    expect(tracker.debugDeviceActiveCursor(1), isA<RemoteShapeCursor>());
    // As large as in the picture (1.85 times 8), with its tip in place.
    expect(shown.single['width'], 15);
    expect((shown.single['hotX'], shown.single['hotY']), (4, 6));
    expect((shown.single['pixels']! as Uint8List).length, 15 * 15 * 4);

    // Hidden on the remote computer, for example during a film.
    s.updates.add(update(UpdateKind.pointer, label: 'hidden'));
    await settle(t);
    expect(tracker.debugDeviceActiveCursor(1), SystemMouseCursors.none);
    s.updates.add(update(UpdateKind.pointer, label: 'usual'));
    await settle(t);
    expect(tracker.debugDeviceActiveCursor(1), SystemMouseCursors.basic);

    // The mouse clicks where it is.
    s.sent.clear();
    await mouse.down(at(t, 60, 50));
    await mouse.up();
    await t.pump();
    expect(s.sent, ['button 0 down 60,50', 'button 0 up 60,50']);

    // Touch in the same session.
    s.sent.clear();
    await t.tapAt(at(t, 400, 300));
    await t.pump();
    expect(s.sent, ['button 0 down 400,300', 'button 0 up 400,300']);
    expect(drawn, findsOneWidget);
    await mouse.removePointer();
    await close(t);
  });

  testWidgets('an older sharing computer: the mouse stays as it was', (t) async {
    final s = await open(t, pointer: false);
    final mouse = await t.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: at(t, 50, 50));
    await mouse.moveTo(at(t, 60, 50));
    await t.pump();
    expect(s.sent.last, 'move 60,50');
    expect(shown, isEmpty);
    expect(drawn, findsNothing);
    await mouse.removePointer();
    await close(t);
  });

  testWidgets('the screen is kept on from connecting until the end', (t) async {
    final asked = <Object?>[];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('rdpv/session_service'),
      (call) async {
        if (call.method == 'keepScreenOn') asked.add(call.arguments);
        return null;
      },
    );
    await open(t);
    expect(asked, [true]);
    await close(t);
    expect(asked, [true, false]);
  });

  testWidgets('an older Cipher Desk on the other computer is told once', (t) async {
    final s = await open(t);
    s.updates.add(update(UpdateKind.olderHost, text: '1.2.66'));
    await settle(t);
    expect(find.textContaining('older Cipher Desk (1.2.66)'), findsOneWidget);
    for (final seconds in [1, 11, 1, 1]) {
      await t.pump(Duration(seconds: seconds));
    }
    expect(find.textContaining('older Cipher Desk'), findsNothing);
    // After an automatic reconnect: not again.
    s.updates.add(update(UpdateKind.olderHost));
    await settle(t);
    expect(find.textContaining('older Cipher Desk'), findsNothing);
    await close(t);
  });

  testWidgets('a computer in use: watch, take over or cancel, as the user says', (t) async {
    Future<void> asked(String? label) async {
      api.session = FakeSession();
      await t.pumpWidget(MaterialApp(
        key: UniqueKey(),
        home: const SessionScreen(
          pinsPath: '/nowhere/pins.json',
          password: 'x',
          profile: ConnectionProfile(
            id: 'test',
            name: 'Test computer',
            host: 'pc.example.com',
            port: 3390,
            username: 'viewer',
            method: ConnectionMethod.shareScreen,
          ),
        ),
      ));
      await t.pump();
      api.session.updates.add(update(UpdateKind.inUse, label: label));
      await settle(t);
      expect(api.session.sent, isEmpty);
    }

    for (final (button, answer) in [
      ('button-take-over', 'answer true'),
      ('button-no-take-over', 'answer false'),
      ('button-watch', 'watch'),
    ]) {
      await asked(null);
      expect(find.textContaining('Test computer is in use by another device'), findsOneWidget);
      await t.tap(find.byKey(Key(button)));
      await settle(t);
      expect(api.session.sent, [answer]);
      await close(t);
    }
    // The other device's user was asked.
    await asked('declined');
    expect(find.textContaining('The other device kept control'), findsOneWidget);
    await t.tap(find.byKey(const Key('button-watch')));
    await settle(t);
    expect(api.session.sent, ['watch']);
    await close(t);
    // Watching was tried and isn't possible.
    await asked('no-watching');
    expect(find.textContaining('Watching is not possible now'), findsOneWidget);
    expect(find.byKey(const Key('button-watch')), findsNothing);
    await t.tap(find.byKey(const Key('button-no-take-over')));
    await settle(t);
    await close(t);
  });

  testWidgets('another device asks for control: yes, no, no answer and too late', (t) async {
    final s = await open(t);
    Future<void> slide() async {
      for (var i = 0; i < 4; i++) {
        await t.pump(const Duration(milliseconds: 300));
      }
    }

    for (final (button, answer) in [
      ('button-give-control', 'answer true'),
      ('button-keep-control', 'answer false'),
    ]) {
      s.sent.clear();
      s.updates.add(update(UpdateKind.controlAsked));
      await settle(t);
      await slide();
      expect(find.text('Give control?'), findsOneWidget);
      // Keys go nowhere meanwhile, and Enter is no answer.
      await t.sendKeyEvent(LogicalKeyboardKey.enter);
      expect(s.sent, isEmpty);
      await t.tap(find.byKey(Key(button)));
      await settle(t);
      await slide();
      expect(find.text('Give control?'), findsNothing);
      expect(s.sent, contains(answer));
    }

    // The other one went away.
    s.sent.clear();
    s.updates.add(update(UpdateKind.controlAsked));
    await settle(t);
    await slide();
    s.updates.add(update(UpdateKind.controlAsked, label: 'over'));
    await settle(t);
    await slide();
    expect(find.text('Give control?'), findsNothing);

    // Nobody answers.
    s.updates.add(update(UpdateKind.controlAsked));
    await settle(t);
    await slide();
    expect(find.textContaining('seconds means No'), findsOneWidget);
    await t.pump(const Duration(seconds: 30));
    await slide();
    expect(find.text('Give control?'), findsNothing);
    expect(s.sent.where((e) => e.startsWith('answer')), isEmpty);
    await close(t);
  });

  testWidgets('Take control while watching, and what is said when it is not possible', (t) async {
    final s = await open(t);
    final button = find.byKey(const Key('button-take-control'));
    expect(button, findsNothing);
    s.updates.add(update(UpdateKind.watching));
    await settle(t);
    s.sent.clear();
    await t.tap(button);
    await t.tap(button);
    await settle(t);
    expect(s.sent.where((e) => e == 'take control').length, 1);
    s.updates.add(update(UpdateKind.reconnecting, label: 'Taking control…'));
    await t.pump(const Duration(milliseconds: 100));
    expect(find.text('Taking control…'), findsOneWidget);
    s.updates.add(update(UpdateKind.status, label: 'Connected', connected: true));
    await settle(t);
    expect(button, findsNothing);

    // Another device takes it back: this one goes on watching.
    s.updates.add(update(UpdateKind.reconnecting, label: 'Another device takes control.'));
    await t.pump(const Duration(milliseconds: 100));
    s.updates.add(update(UpdateKind.status, label: 'Connected', connected: true));
    s.updates.add(update(UpdateKind.watching));
    await settle(t);
    expect(find.byKey(const Key('no-control')), findsNothing);

    // An older shared computer: still watching after the try.
    await t.tap(button);
    s.updates.add(update(UpdateKind.reconnecting, label: 'Taking control…'));
    await t.pump(const Duration(milliseconds: 100));
    s.updates.add(update(UpdateKind.status, label: 'Connected', connected: true));
    s.updates.add(update(UpdateKind.watching));
    await settle(t);
    // (The message before it slides out first.)
    for (var i = 0; i < 4; i++) {
      await t.pump(const Duration(milliseconds: 300));
    }
    expect(find.byKey(const Key('no-control')), findsOneWidget);
    expect(button, findsOneWidget);

    // The other device's user said no.
    await t.tap(button);
    s.updates.add(update(UpdateKind.reconnecting, label: 'Taking control…'));
    s.updates.add(update(UpdateKind.reconnecting, label: 'It kept control.', text: 'declined'));
    await settle(t);
    s.updates.add(update(UpdateKind.status, label: 'Connected', connected: true));
    s.updates.add(update(UpdateKind.watching));
    await settle(t);
    for (var i = 0; i < 4; i++) {
      await t.pump(const Duration(milliseconds: 300));
    }
    expect(find.byKey(const Key('control-declined')), findsOneWidget);
    await close(t);
  });

  testWidgets('while watching nothing is sent, and in control again it is', (t) async {
    final s = await open(t);
    expect(find.text('Watching'), findsNothing);
    s.updates.add(update(UpdateKind.watching));
    await settle(t);
    expect(find.text('Watching'), findsOneWidget);
    expect(find.textContaining('You are only watching'), findsOneWidget);
    expect(find.byKey(const Key('button-soft-keyboard')), findsNothing);
    s.sent.clear();
    const at = Offset(640, 400);
    // A tap, a long press, a drag, two fingers, a mouse and a key.
    await t.tapAt(at);
    await t.pump(const Duration(milliseconds: 400));
    await t.longPressAt(at);
    await t.dragFrom(at, const Offset(60, 40));
    final one = await t.startGesture(at, pointer: 11);
    final two = await t.startGesture(at + const Offset(80, 0), pointer: 12);
    for (var i = 0; i < 5; i++) {
      await one.moveBy(const Offset(0, 25));
      await two.moveBy(const Offset(0, 25));
      await t.pump();
    }
    await one.up();
    await two.up();
    final mouse = await t.startGesture(at, kind: PointerDeviceKind.mouse);
    await mouse.moveBy(const Offset(10, 10));
    await mouse.up();
    await t.sendKeyEvent(LogicalKeyboardKey.keyA);
    await t.pump(const Duration(milliseconds: 400));
    // (Places only count as use for the idle time; they go no further.)
    expect(s.sent.where((e) => !e.startsWith('move')), isEmpty);

    // After a reconnect this device may be in control.
    s.updates.add(update(UpdateKind.status, label: 'Connected', connected: true));
    await settle(t);
    expect(find.text('Watching'), findsNothing);
    s.sent.clear();
    await t.tapAt(at);
    await t.pump(const Duration(milliseconds: 400));
    expect(s.sent.where((e) => e.startsWith('button 0')), isNotEmpty);
    await t.pump(const Duration(seconds: 10));
    await close(t);
  });

  testWidgets('the chosen view is there again next time', (t) async {
    final dir = Directory.systemTemp.createTempSync('session_view_test');
    addTearDown(() => dir.deleteSync(recursive: true));
    final button = find.byKey(const Key('button-view-mode'));
    String view() => t.widget<PopupMenuButton<dynamic>>(button).tooltip!;
    await open(t, dir: dir.path);
    final first = view();
    await t.tap(button);
    await t.pumpAndSettle();
    await t.tap(find.text('Stretch to fill'));
    await t.pumpAndSettle();
    expect(view(), isNot(first));
    await close(t);
    api.session = FakeSession();
    await open(t, dir: dir.path);
    expect(view(), 'View: Stretch to fill');
    await close(t);
  });

  testWidgets('a received file is put on the list', (t) async {
    final dir = Directory.systemTemp.createTempSync('session_received_test');
    addTearDown(() => dir.deleteSync(recursive: true));
    const channel = MethodChannel('rdpv/received');
    final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(
      channel,
      (_) async => {'uri': 'content://media/1', 'name': 'a (1).txt', 'type': 'text/plain'},
    );
    addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
    final s = await open(t, dir: dir.path);
    s.updates.add(update(UpdateKind.fileReceived, text: 'a.txt', label: '/private/Received/a.txt'));
    await settle(t);
    final paths = Directory(dir.path).listSync().map((f) => f.path.split(Platform.pathSeparator).last);
    expect(paths, contains('received.json'));
    final item = ReceivedList('${dir.path}${Platform.pathSeparator}received.json').items.single;
    expect(item.name, 'a (1).txt');
    expect(item.from, 'Test computer');
    await close(t);
  });

  testWidgets('the mouse of the other computer: drawn on its way, exact at the end', (t) async {
    final s = await open(t);
    for (var x = 330; x <= 420; x += 10) {
      s.updates.add(update(UpdateKind.pointerAt, x: x, y: 100));
      await t.pump(const Duration(milliseconds: 8));
      expect(drawn, findsOneWidget);
    }
    // Goes on to the newest one.
    await settle(t);
    await settle(t);
    expectPointerAt(t, 420, 100);
    // Then touch: at once at the touched place.
    await t.tapAt(at(t, 100, 300));
    await t.pump();
    expectPointerAt(t, 100, 300);
    expect(s.sent, ['button 0 down 100,300', 'button 0 up 100,300']);
    await close(t);
  });

  testWidgets('on a phone the top bar leaves the back arrow free', (t) async {
    t.view.physicalSize = const Size(360, 780);
    t.view.devicePixelRatio = 1;
    addTearDown(t.view.reset);
    final navigator = GlobalKey<NavigatorState>();
    await t.pumpWidget(MaterialApp(navigatorKey: navigator, home: const Scaffold()));
    unawaited(navigator.currentState!.push(MaterialPageRoute<void>(
      builder: (_) => SessionScreen(
        pinsPath: '/nowhere/pins.json',
        password: 'x',
        onQualityChanged: (_) {},
        profile: const ConnectionProfile(
          id: 'test',
          name: 'Test computer',
          host: 'pc.example.com',
          port: 3390,
          username: 'viewer',
          method: ConnectionMethod.shareScreen,
          clipboardMode: ClipboardMode.both,
        ),
      ),
    )));
    await t.pump();
    await t.pump(const Duration(seconds: 1)); // the page has slid in
    await settle(t);
    final s = api.session;
    s.updates
      ..add(update(UpdateKind.status, label: 'Connected', connected: true))
      ..add(update(UpdateKind.status, connected: true, text: 'Smooth: on'));
    await settle(t);

    void allFits() {
      final back = t.getRect(find.byType(BackButton));
      final bar = find.byType(AppBar);
      final buttons = find.descendant(
        of: bar,
        matching: find.byWidgetPredicate((w) => w is IconButton || w is Icon || w is StatusChip),
      );
      for (final e in buttons.evaluate()) {
        final icon = find.byElementPredicate((x) => x == e);
        // (The back arrow is a button itself.)
        if (e.widget is BackButton) continue;
        if (find.ancestor(of: icon, matching: find.byType(BackButton)).evaluate().isNotEmpty) continue;
        final rect = t.getRect(icon);
        expect(rect.left, greaterThanOrEqualTo(back.right - 8), reason: '${e.widget}');
        expect(rect.right, lessThanOrEqualTo(360), reason: '${e.widget}');
      }
      expect(t.takeException(), isNull);
    }

    expect(find.byKey(const Key('clipboard-indicator')), findsOneWidget);
    expect(find.byKey(const Key('video-indicator')), findsOneWidget);
    allFits();
    s.updates.add(update(UpdateKind.watching));
    await settle(t);
    expect(find.byKey(const Key('button-take-control')), findsOneWidget);
    allFits();
    await t.pumpWidget(const SizedBox());
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('leaving full screen keeps the status bar hidden', (t) async {
    final calls = <String>[];
    final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(const MethodChannel('rdpv/window'), (call) async {
      calls.add('${call.method} ${call.arguments}');
      return null;
    });
    // The mode for both bars goes through Flutter's own channel.
    messenger.setMockMethodCallHandler(SystemChannels.platform, (_) async => null);
    addTearDown(() {
      messenger.setMockMethodCallHandler(const MethodChannel('rdpv/window'), null);
      messenger.setMockMethodCallHandler(SystemChannels.platform, null);
    });
    await AppWindow.setFullScreen(true);
    await AppWindow.setFullScreen(false);
    expect(calls, isEmpty, reason: 'the status bar is wanted');
    await AppWindow.hideStatusBar(true);
    await AppWindow.setFullScreen(true);
    await AppWindow.setFullScreen(false);
    expect(calls, ['hideStatusBar true', 'hideStatusBar true']);
    await AppWindow.hideStatusBar(false);
  });
}
