import 'package:flutter_test/flutter_test.dart';
import 'package:cipher_desk/session/soft_keyboard.dart';

const f = softKeyboardFiller;
const bs = SoftKeyAction.key(scancodeBackspace);
const enter = SoftKeyAction.key(scancodeEnter);
const tab = SoftKeyAction.key(scancodeTab);
SoftKeyAction t(String s) => SoftKeyAction.text(s);

void main() {
  group('softKeyboardActions', () {
    test('a typed letter is sent as text', () {
      expect(softKeyboardActions(f, '${f}a'), [t('a')]);
    });

    test('nothing changed sends nothing', () {
      expect(softKeyboardActions('${f}ab', '${f}ab'), isEmpty);
    });

    test('Backspace on an empty box deletes the filler and sends Backspace', () {
      expect(softKeyboardActions(f, ' '), [bs]);
    });

    test('Backspace after typing sends Backspace', () {
      expect(softKeyboardActions('${f}abc', '${f}ab'), [bs]);
    });

    test('a corrected word sends Backspaces then the new word', () {
      expect(softKeyboardActions('${f}teh', '${f}the'), [bs, bs, t('he')]);
    });

    test('a whole word typed at once (swipe, voice) is sent as one text', () {
      expect(softKeyboardActions(f, '${f}hello '), [t('hello ')]);
    });

    test('a new line becomes Enter, a tab becomes Tab', () {
      expect(softKeyboardActions(f, '${f}ok\n'), [t('ok'), enter]);
      expect(softKeyboardActions(f, '$f\r'), [enter]);
      expect(softKeyboardActions(f, '${f}a\tb'), [t('a'), tab, t('b')]);
    });

    test('other control characters are dropped', () {
      expect(softKeyboardActions(f, '$f\u0007x\u007f'), [t('x')]);
    });

    test('an emoji is never split or counted twice', () {
      expect(softKeyboardActions(f, '$f😀'), [t('😀')]);
      expect(softKeyboardActions('$f😀', f), [bs]);
      // Two different emoji sharing the same first half.
      expect(softKeyboardActions('$f😀', '$f😁'), [bs, t('😁')]);
    });

    test('long text is sent in pieces the core accepts', () {
      final long = 'x' * 450;
      final actions = softKeyboardActions(f, '$f$long');
      expect(actions.length, 3);
      expect(actions.map((a) => a.text!.length), [200, 200, 50]);
      expect(actions.map((a) => a.text).join(), long);
    });
  });

  group('softKeyboardNeedsReset', () {
    test('keeps the box while typing a line', () {
      expect(softKeyboardNeedsReset('${f}hello'), isFalse);
    });
    test('resets when the filler is damaged, after Enter, or when long', () {
      expect(softKeyboardNeedsReset(' '), isTrue);
      expect(softKeyboardNeedsReset(''), isTrue);
      expect(softKeyboardNeedsReset('${f}a\n'), isTrue);
      expect(softKeyboardNeedsReset('$f${'a' * 70}'), isTrue);
    });
  });

  group('letterScancode', () {
    test('letters and digits map to US-layout scancodes', () {
      expect(letterScancode('c'), 0x2E);
      expect(letterScancode('C'), 0x2E);
      expect(letterScancode('v'), 0x2F);
      expect(letterScancode('a'), 0x1E);
      expect(letterScancode('z'), 0x2C);
      expect(letterScancode('1'), 0x02);
      expect(letterScancode('0'), 0x0B);
    });
    test('anything else has no scancode', () {
      expect(letterScancode('@'), isNull);
      expect(letterScancode('ab'), isNull);
      expect(letterScancode('é'), isNull);
    });
  });
}
