import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/session/keyboard_layout.dart';
import 'package:cipher_desk/ui/built_in_keyboard.dart';

void main() {
  group('keyboard layout', () {
    test('every row is exactly 15 key units wide', () {
      for (final row in keyboardRows) {
        final w = row.fold<double>(0, (sum, k) => sum + k.width);
        expect(w, keyboardUnits, reason: row.map((k) => k.label).join(' '));
      }
    });

    test('has every letter, digit and the keys a Windows PC needs', () {
      final labels = keyboardRows.expand((r) => r).map((k) => k.label).toSet()
        ..addAll(navigationKeys.map((k) => k.label));
      for (final c in 'abcdefghijklmnopqrstuvwxyz0123456789'.split('')) {
        expect(labels, contains(c));
      }
      for (final name in [
        'Esc', 'Tab', 'Caps', 'Shift', 'Ctrl', 'Win', 'Alt', 'Space', 'Enter', '⌫', 'Del',
        '←', '↑', '↓', '→', 'Home', 'End', 'PgUp', 'PgDn', 'Ins',
        for (var i = 1; i <= 12; i++) 'F$i',
      ]) {
        expect(labels, contains(name));
      }
    });

    test('letters use the right PC scancodes', () {
      final byLabel = {for (final k in keyboardRows.expand((r) => r)) k.label: k};
      expect(byLabel['a']!.scancode, 0x1E);
      expect(byLabel['c']!.scancode, 0x2E);
      expect(byLabel['z']!.scancode, 0x2C);
      expect(byLabel['F12']!.scancode, 0x58);
      expect(byLabel['Win']!.extended, isTrue);
      expect(byLabel['←']!.extended, isTrue);
      expect(byLabel['a']!.extended, isFalse);
    });

    test('Ctrl, Alt, Shift and Win are held keys, nothing else is', () {
      for (final k in keyboardRows.expand((r) => r)) {
        final isMod = {scCtrl, scAlt, scShift, scWin}.contains(k.scancode) &&
            ['Ctrl', 'Alt', 'Shift', 'Win'].contains(k.label);
        expect(k.kind == KeyKind.modifier, isMod, reason: k.label);
      }
    });

    test('every number-pad row is exactly 4 key units wide, same rows as the keyboard', () {
      expect(numpadRows.length, keyboardRows.length);
      for (final row in numpadRows) {
        final w = row.fold<double>(0, (sum, k) => sum + k.width);
        expect(w, numpadUnits, reason: row.map((k) => k.label).join(' '));
      }
    });

    test('number-pad digits type numbers whatever Num Lock is set to', () {
      final byLabel = {for (final k in numpadRows.expand((r) => r)) k.label: k};
      // Main-row digit and point keys, not the Num Lock-dependent pad keys.
      for (var d = 1; d <= 9; d++) {
        expect(byLabel['$d']!.scancode, 0x01 + d, reason: '$d');
        expect(byLabel['$d']!.extended, isFalse);
      }
      expect(byLabel['0']!.scancode, 0x0B);
      expect(byLabel['.']!.scancode, 0x34);
      // Operators and Enter are pad keys (they never depend on Num Lock).
      expect(byLabel['+']!.scancode, 0x4E);
      expect(byLabel['-']!.scancode, 0x4A);
      expect(byLabel['*']!.scancode, 0x37);
      expect(byLabel['*']!.extended, isFalse); // extended 0x37 is Print Screen
      expect(byLabel['/']!.scancode, 0x35);
      expect(byLabel['/']!.extended, isTrue);
      expect(byLabel['Enter']!.extended, isTrue);
      expect(numpadRows.expand((r) => r).any((k) => k.kind == KeyKind.modifier), isFalse);
    });

    test('Shift shows the shifted character', () {
      final one = keyboardRows[1][1];
      expect(one.labelFor(shift: false), '1');
      expect(one.labelFor(shift: true), '!');
      expect(keyboardRows[2][1].labelFor(shift: true), 'Q');
      expect(keyboardRows[0][0].labelFor(shift: true), 'Esc');
    });
  });

  group('BuiltInKeyboard', () {
    late List<String> events;
    late Set<int> held;
    var closed = false;

    Widget host({bool numpad = false}) => MaterialApp(
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, setState) => Stack(
                children: [
                  BuiltInKeyboard(
                    bounds: const Size(800, 600),
                    held: held,
                    onKeyDown: (k) => events.add('down ${k.label}'),
                    onKeyUp: (k) => events.add('up ${k.label}'),
                    onModifier: (k) => setState(() {
                      events.add('mod ${k.label}');
                      held.contains(k.scancode) ? held.remove(k.scancode) : held.add(k.scancode);
                    }),
                    onCtrlAltDel: () => events.add('cad'),
                    onClose: () => closed = true,
                    numpadAtStart: numpad,
                  ),
                ],
              ),
            ),
          ),
        );

    setUp(() {
      events = [];
      held = {};
      closed = false;
    });

    testWidgets('a tapped key goes down then up', (t) async {
      await t.binding.setSurfaceSize(const Size(800, 600));
      await t.pumpWidget(host());
      await t.tap(find.byKey(const Key('key-a-30')));
      await t.pump();
      expect(events, ['down a', 'up a']);
    });

    testWidgets('a held key repeats, and goes up when let go', (t) async {
      await t.binding.setSurfaceSize(const Size(800, 600));
      await t.pumpWidget(host());
      final g = await t.startGesture(t.getCenter(find.byKey(const Key('key-⌫-14'))));
      await t.pump(const Duration(milliseconds: 700));
      await g.up();
      await t.pump();
      final downs = events.where((e) => e == 'down ⌫').length;
      expect(downs, greaterThan(2));
      expect(events.last, 'up ⌫');
    });

    testWidgets('Shift is a held key and changes the labels', (t) async {
      await t.binding.setSurfaceSize(const Size(800, 600));
      await t.pumpWidget(host());
      expect(find.text('!'), findsNothing);
      await t.tap(find.byKey(const Key('key-Shift-42')).first);
      await t.pump();
      expect(events, ['mod Shift']);
      expect(find.text('!'), findsOneWidget);
      expect(find.text('Q'), findsOneWidget);
    });

    testWidgets('Ctrl+Alt+Del, close and drag work', (t) async {
      await t.binding.setSurfaceSize(const Size(800, 600));
      await t.pumpWidget(host());
      await t.tap(find.byKey(const Key('key-ctrl-alt-del')));
      expect(events, ['cad']);
      final before = t.getTopLeft(find.byKey(const Key('built-in-keyboard')));
      await t.drag(find.byKey(const Key('keyboard-drag-handle')), const Offset(0, -200));
      await t.pump();
      final after = t.getTopLeft(find.byKey(const Key('built-in-keyboard')));
      expect(after.dy, lessThan(before.dy));
      await t.tap(find.byKey(const Key('button-close-keyboard')));
      expect(closed, isTrue);
    });

    testWidgets('starts small; the size button cycles through four sizes', (t) async {
      await t.binding.setSurfaceSize(const Size(800, 600));
      await t.pumpWidget(host());
      double width() => t.getSize(find.byKey(const Key('built-in-keyboard'))).width;
      final widths = [width()];
      for (var i = 0; i < 4; i++) {
        await t.tap(find.byKey(const Key('button-keyboard-size')));
        await t.pump();
        widths.add(width());
      }
      // small → medium → large → extra small → small again
      expect(widths[0], lessThan(widths[1]));
      expect(widths[1], lessThan(widths[2]));
      expect(widths[3], lessThan(widths[0]));
      expect(widths[4], widths[0]);
      // Starts at 55% of the room it has.
      expect(widths[0], closeTo((800 - 8) * 0.55, 1));
      expect(t.takeException(), isNull);
    });

    testWidgets('dragging keeps up with the finger', (t) async {
      await t.binding.setSurfaceSize(const Size(800, 600));
      await t.pumpWidget(host());
      final before = t.getTopLeft(find.byKey(const Key('built-in-keyboard')));
      final g = await t.startGesture(t.getCenter(find.byKey(const Key('keyboard-drag-handle'))));
      // Several moves between two frames must all count.
      for (var i = 0; i < 5; i++) {
        await g.moveBy(const Offset(-20, -20));
      }
      await t.pump();
      await g.up();
      await t.pump();
      final after = t.getTopLeft(find.byKey(const Key('built-in-keyboard')));
      expect(before.dx - after.dx, closeTo(100, 1));
      expect(before.dy - after.dy, closeTo(100, 1));
    });

    testWidgets('the number pad shows when the keyboard opens', (t) async {
      await t.binding.setSurfaceSize(const Size(800, 600));
      await t.pumpWidget(MaterialApp(
        home: Scaffold(
          body: Stack(
            children: [
              BuiltInKeyboard(
                bounds: const Size(800, 600),
                held: const {},
                onKeyDown: (_) {},
                onKeyUp: (_) {},
                onModifier: (_) {},
                onCtrlAltDel: () {},
                onClose: () {},
              ),
            ],
          ),
        ),
      ));
      expect(find.byKey(const Key('keyboard-numpad')), findsOneWidget);
      final box = t.getRect(find.byKey(const Key('built-in-keyboard')));
      expect(box.left, greaterThanOrEqualTo(0));
      expect(box.right, lessThanOrEqualTo(800));
      expect(t.takeException(), isNull);
      final fullWidth = box.width;

      // First tap: the number pad alone, a small pad on the same spot.
      await t.tap(find.byKey(const Key('button-numpad')));
      await t.pump();
      expect(find.byKey(const Key('keyboard-numpad')), findsOneWidget);
      expect(find.byKey(const Key('keyboard-letters')), findsNothing);
      final pad = t.getRect(find.byKey(const Key('built-in-keyboard')));
      expect(pad.width, lessThan(fullWidth / 2));
      expect(pad.right, closeTo(box.right, 1)); // stays where the number pad was
      expect(pad.left, greaterThanOrEqualTo(0));
      expect(t.takeException(), isNull);

      // Second tap: the keyboard alone.
      await t.tap(find.byKey(const Key('button-numpad')));
      await t.pump();
      expect(find.byKey(const Key('keyboard-numpad')), findsNothing);
      expect(find.byKey(const Key('keyboard-letters')), findsOneWidget);

      // Third tap: both again.
      await t.tap(find.byKey(const Key('button-numpad')));
      await t.pump();
      expect(find.byKey(const Key('keyboard-numpad')), findsOneWidget);
      expect(find.byKey(const Key('keyboard-letters')), findsOneWidget);
      expect(t.takeException(), isNull);
    });

    testWidgets('the number pad alone types, can be dragged and stays on screen', (t) async {
      await t.binding.setSurfaceSize(const Size(800, 600));
      await t.pumpWidget(host(numpad: true));
      await t.tap(find.byKey(const Key('button-numpad'))); // → number pad only
      await t.pump();
      await t.tap(find.byKey(const Key('numpad-7-8')));
      await t.tap(find.byKey(const Key('numpad-Enter-28')).first, warnIfMissed: false);
      await t.pump();
      expect(events.take(2), ['down 7', 'up 7']);
      for (var i = 0; i < 3; i++) {
        await t.tap(find.byKey(const Key('button-keyboard-size'))); // every size
        await t.pump();
        final r = t.getRect(find.byKey(const Key('built-in-keyboard')));
        expect(r.left, greaterThanOrEqualTo(0));
        expect(r.right, lessThanOrEqualTo(800));
        expect(t.takeException(), isNull);
      }
      final before = t.getTopLeft(find.byKey(const Key('built-in-keyboard')));
      final g = await t.startGesture(t.getCenter(find.byKey(const Key('keyboard-drag-handle'))));
      await g.moveBy(const Offset(-50, -50));
      await t.pump();
      await g.up();
      await t.pump();
      final after = t.getTopLeft(find.byKey(const Key('built-in-keyboard')));
      expect(before.dx - after.dx, closeTo(50, 1));
      expect(before.dy - after.dy, closeTo(50, 1));
    });

    testWidgets('number pad shows and hides, and its keys type', (t) async {
      await t.binding.setSurfaceSize(const Size(800, 600));
      await t.pumpWidget(host());
      expect(find.byKey(const Key('keyboard-numpad')), findsNothing);
      await t.tap(find.byKey(const Key('button-numpad')));
      await t.pump();
      expect(find.byKey(const Key('keyboard-numpad')), findsOneWidget);
      // Still fits on the screen at the largest size.
      final box = t.getRect(find.byKey(const Key('built-in-keyboard')));
      expect(box.left, greaterThanOrEqualTo(0));
      expect(box.right, lessThanOrEqualTo(800));
      expect(t.takeException(), isNull);

      await t.tap(find.byKey(const Key('numpad-7-8')));
      await t.tap(find.byKey(const Key('numpad-+-78')));
      await t.pump();
      expect(events, ['down 7', 'up 7', 'down +', 'up +']);

      await t.tap(find.byKey(const Key('button-numpad'))); // → number pad only
      await t.pump();
      expect(find.byKey(const Key('keyboard-numpad')), findsOneWidget);
      await t.tap(find.byKey(const Key('button-numpad'))); // → keyboard only
      await t.pump();
      expect(find.byKey(const Key('keyboard-numpad')), findsNothing);
    });

    testWidgets('number pad makes a small keyboard wider, never off screen', (t) async {
      await t.binding.setSurfaceSize(const Size(800, 600));
      await t.pumpWidget(host());
      for (var i = 0; i < 3; i++) {
        await t.tap(find.byKey(const Key('button-keyboard-size'))); // → extra small
        await t.pump();
      }
      final w1 = t.getSize(find.byKey(const Key('built-in-keyboard'))).width;
      await t.tap(find.byKey(const Key('button-numpad')));
      await t.pump();
      final box = t.getRect(find.byKey(const Key('built-in-keyboard')));
      expect(box.width, greaterThan(w1));
      expect(box.right, lessThanOrEqualTo(800));
      expect(t.takeException(), isNull);
    });
  });
}
