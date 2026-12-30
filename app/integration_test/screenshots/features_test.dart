// README screenshots of what needs a second device or a Windows computer:
// Share screen with two devices, the Smooth level, trusted devices and received
// files. The app's own pages, with a stand-in for the shared computer that shows
// a drawn sample desktop. Taken like the others, see screenshots_test.dart.

import 'dart:async';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:cipher_desk/src/rust/api/session.dart';
import 'package:cipher_desk/src/rust/api/store.dart' show ConnectionMethod;
import 'package:cipher_desk/src/rust/frb_generated.dart';
import 'package:cipher_desk/state/profiles.dart';
import 'package:cipher_desk/state/received_list.dart';
import 'package:cipher_desk/state/trusted_device.dart';
import 'package:cipher_desk/ui/received_screen.dart';
import 'package:cipher_desk/ui/session_screen.dart';
import 'package:cipher_desk/ui/trusted_devices_dialog.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';

const shotDir = String.fromEnvironment('SHOT_DIR');
const desktop = Size(1280, 800);
const phone = Size(412, 915);

class SampleSession implements RdpSession {
  final updates = StreamController<SessionUpdate>();

  @override
  dynamic noSuchMethod(Invocation invocation) =>
      invocation.memberName == #start ? updates.stream : null;
}

class SampleApi implements RustLibApi {
  SampleSession session = SampleSession();

  @override
  RdpSession crateApiSessionRdpSessionCreate() => session;

  @override
  dynamic noSuchMethod(Invocation invocation) => null;
}

SessionUpdate update(
  UpdateKind kind, {
  String? label,
  bool connected = false,
  int width = 0,
  int height = 0,
  Uint8List? rgba,
  String? text,
}) =>
    SessionUpdate(
      kind: kind,
      label: label,
      connected: connected,
      x: 0,
      y: 0,
      width: width,
      height: height,
      rgba: rgba ?? Uint8List(0),
      text: text,
      more: false,
    );

/// A made-up desktop with one window.
Future<Uint8List> sampleDesktop(int width, int height) async {
  final recorder = ui.PictureRecorder();
  final c = Canvas(recorder);
  final all = Rect.fromLTWH(0, 0, width.toDouble(), height.toDouble());
  c.drawRect(all, Paint()..color = const Color(0xFF0F4C5C));
  c.drawCircle(all.bottomRight, height * 0.9, Paint()..color = const Color(0xFF2A6F77));
  c.drawCircle(all.bottomRight, height * 0.55, Paint()..color = const Color(0xFF5B9A8B));
  void text(String s, Offset at, double size, Color colour, {bool bold = false}) {
    (TextPainter(
      text: TextSpan(
        text: s,
        style: TextStyle(
          fontSize: size,
          color: colour,
          fontWeight: bold ? FontWeight.w600 : FontWeight.normal,
        ),
      ),
      textDirection: TextDirection.ltr,
    )..layout())
        .paint(c, at);
  }

  final window = Rect.fromLTWH(width * 0.17, height * 0.1, width * 0.66, height * 0.72);
  c.drawRRect(RRect.fromRectAndRadius(window.shift(const Offset(0, 8)), const Radius.circular(10)),
      Paint()..color = const Color(0x55000000));
  c.drawRRect(
      RRect.fromRectAndRadius(window, const Radius.circular(10)), Paint()..color = Colors.white);
  final x = window.left + 36;
  text('Garden plan', window.topLeft + const Offset(20, 12), 15, const Color(0xFF455A64));
  c.drawLine(window.topLeft + const Offset(0, 44), window.topRight + const Offset(0, 44),
      Paint()..color = const Color(0xFFCFD8DC));
  text('Spring garden plan', Offset(x, window.top + 66), 30, const Color(0xFF263238), bold: true);
  const lines = [
    'March: prepare the beds, order seeds, repair the fence.',
    'April: sow carrots, peas and lettuce. Plant the apple tree.',
    'May: tomatoes and beans outside, water every evening.',
  ];
  for (final (i, line) in lines.indexed) {
    text(line, Offset(x, window.top + 122 + i * 30), 17, const Color(0xFF37474F));
  }
  const bars = [0.35, 0.55, 0.8, 1.0, 0.7, 0.45];
  final floor = window.bottom - 58;
  for (final (i, tall) in bars.indexed) {
    c.drawRRect(
      RRect.fromRectAndRadius(
          Rect.fromLTRB(x + i * 90, floor - 190 * tall, x + i * 90 + 58, floor),
          const Radius.circular(4)),
      Paint()..color = i.isEven ? const Color(0xFF00796B) : const Color(0xFFE0A458),
    );
    text(const ['Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug'][i], Offset(x + i * 90 + 14, floor + 10),
        15, const Color(0xFF546E7A));
  }
  c.drawRect(Rect.fromLTRB(0, height - 46, width.toDouble(), height.toDouble()),
      Paint()..color = const Color(0xE6102A30));
  for (var i = 0; i < 5; i++) {
    c.drawRRect(
      RRect.fromRectAndRadius(
          Rect.fromLTWH(width / 2 - 130 + i * 54, height - 38, 30, 30), const Radius.circular(7)),
      Paint()..color = [Colors.teal, Colors.amber, Colors.lightBlue, Colors.white70, Colors.lime][i],
    );
  }
  final image = await recorder.endRecording().toImage(width, height);
  final data = await image.toByteData(format: ui.ImageByteFormat.rawStraightRgba);
  image.dispose();
  return data!.buffer.asUint8List();
}

void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  final api = SampleApi();
  final boundary = GlobalKey();
  const skip = shotDir == '';

  setUpAll(() => RustLib.initMock(api: api));

  Future<void> pumpFor(WidgetTester t, int ms) async {
    final end = DateTime.now().add(Duration(milliseconds: ms));
    while (DateTime.now().isBefore(end)) {
      await Future<void>.delayed(const Duration(milliseconds: 15));
      await t.pump();
    }
  }

  Future<void> show(WidgetTester t, Size size, Widget page) async {
    final ratio = size == phone ? 2.0 : 1.5;
    await Directory(shotDir).create(recursive: true);
    await binding.setSurfaceSize(size);
    t.view.devicePixelRatio = ratio;
    t.view.physicalSize = size * ratio;
    addTearDown(() async {
      t.view.reset();
      await binding.setSurfaceSize(null);
    });
    await t.pumpWidget(RepaintBoundary(
      key: boundary,
      child: MaterialApp(
        key: UniqueKey(),
        debugShowCheckedModeBanner: false,
        theme: ThemeData(colorSchemeSeed: Colors.teal, brightness: Brightness.light),
        home: page,
      ),
    ));
    await pumpFor(t, 500);
  }

  Future<void> shot(WidgetTester t, Size size, String name) async {
    await pumpFor(t, 900);
    final picture = boundary.currentContext!.findRenderObject()! as RenderRepaintBoundary;
    final image = await picture.toImage(pixelRatio: size == phone ? 2.0 : 1.5);
    final png = await image.toByteData(format: ui.ImageByteFormat.png);
    image.dispose();
    await File('$shotDir/${size == phone ? 'phone' : 'desktop'}-$name.png')
        .writeAsBytes(png!.buffer.asUint8List());
    // ignore: avoid_print
    print('saved $name');
  }

  Future<SampleSession> session(WidgetTester t, {bool connected = true}) async {
    api.session = SampleSession();
    await show(
      t,
      desktop,
      SessionScreen(
        pinsPath: '/nowhere/pins.json',
        password: 'x',
        onQualityChanged: (_) {},
        profile: const ConnectionProfile(
          id: 'office',
          name: 'Office PC',
          host: 'office.example.com',
          port: 3395,
          username: 'alice',
          method: ConnectionMethod.shareScreen,
          clipboardMode: ClipboardMode.both,
          quality: PictureQuality.video,
        ),
      ),
    );
    final s = api.session;
    if (connected) {
      s.updates
        ..add(update(UpdateKind.resized, width: 1280, height: 720))
        ..add(update(UpdateKind.status, label: 'Connected', connected: true))
        ..add(update(UpdateKind.status, text: 'Smooth: on, graphics chip'));
      // Again and again, so the bar has pictures to count.
      final picture = await sampleDesktop(1280, 720);
      final again = Timer.periodic(const Duration(milliseconds: 33), (_) {
        s.updates.add(update(UpdateKind.frame, width: 1280, height: 720, rgba: picture));
      });
      addTearDown(again.cancel);
      await pumpFor(t, 2500);
    }
    return s;
  }

  Future<void> close(WidgetTester t) async {
    await t.pumpWidget(const SizedBox());
    await pumpFor(t, 300);
  }

  testWidgets('two devices on one shared computer', skip: skip, (t) async {
    var s = await session(t, connected: false);
    s.updates.add(update(UpdateKind.inUse));
    await shot(t, desktop, 'computer-in-use');
    await close(t);

    s = await session(t);
    s.updates.add(update(UpdateKind.watching));
    await shot(t, desktop, 'watching');
    await close(t);

    s = await session(t);
    s.updates.add(update(UpdateKind.controlAsked));
    await shot(t, desktop, 'give-control');
    s.updates.add(update(UpdateKind.controlAsked, label: 'over'));
    await pumpFor(t, 600);
    await close(t);
  });

  testWidgets('the Smooth level', skip: skip, (t) async {
    // As on Windows, where a new Share screen connection starts with it.
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    try {
      await session(t);
      await t.tap(find.byKey(const Key('button-quality')));
      await shot(t, desktop, 'smooth');
      await t.tapAt(const Offset(5, 400));
      await pumpFor(t, 500);
      await close(t);
    } finally {
      debugDefaultTargetPlatformOverride = null;
    }
  });

  testWidgets('trusted devices and received files', skip: skip, (t) async {
    await show(
      t,
      phone,
      Scaffold(
        body: TrustedDevicesDialog(
          devices: [
            TrustedDevice(
              id: 'ask:100.64.0.12',
              name: "Alice's tablet",
              address: '100.64.0.12',
              added: DateTime(2026, 12, 20),
            ),
            TrustedDevice(
              id: 'code:0a1b2c',
              name: 'Studio laptop',
              address: '100.64.0.15',
              added: DateTime(2026, 12, 28),
            ),
          ],
          remove: (_) async => null,
        ),
      ),
    );
    await shot(t, phone, 'trusted-devices');

    final dir = await Directory.systemTemp.createTemp('cipher-desk-shots-');
    addTearDown(() => dir.delete(recursive: true));
    final received = Directory('/tmp/Received');
    await received.create();
    addTearDown(() => received.delete(recursive: true));
    final list = ReceivedList('${dir.path}/received.json');
    for (final (i, name) in ['Holiday photos.zip', 'Invoice 1042.pdf', 'Garden plan.docx'].indexed) {
      final file = await File('${received.path}/$name').create();
      list.add(ReceivedItem(
        name: name,
        place: file.path,
        when: DateTime(2026, 12, 28 + i, 9 + i, 15),
        from: 'Office PC',
      ));
    }
    await show(t, phone, ReceivedScreen(list: list));
    await shot(t, phone, 'received-files');
    await close(t);
  });
}
