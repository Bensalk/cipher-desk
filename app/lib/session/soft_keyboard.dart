// Typing with the device's on-screen keyboard (Android).
//
// On-screen keyboards type into a text box, not as key presses. The session
// screen keeps a hidden text box focused while the keyboard is shown, and
// this file turns each change in that box into what the remote computer
// should receive: Backspace presses, Enter/Tab presses and typed text.
//
// The box always starts with [softKeyboardFiller], so a Backspace from the
// keyboard always has something to delete and is seen as a change here.

/// What the hidden text box contains after every reset.
const softKeyboardFiller = '  ';

/// PC scancodes used for keys an on-screen keyboard produces.
const scancodeBackspace = 0x0E;
const scancodeEnter = 0x1C;
const scancodeTab = 0x0F;

/// One thing to send to the remote computer: either a key press ([scancode])
/// or text to type ([text]).
class SoftKeyAction {
  const SoftKeyAction.key(int this.scancode) : text = null;
  const SoftKeyAction.text(String this.text) : scancode = null;

  final int? scancode;
  final String? text;

  @override
  bool operator ==(Object other) =>
      other is SoftKeyAction && other.scancode == scancode && other.text == text;

  @override
  int get hashCode => Object.hash(scancode, text);

  @override
  String toString() => scancode != null ? 'key(0x${scancode!.toRadixString(16)})' : 'text($text)';
}

/// Longest text sent in one go (the Rust core types at most 256 characters
/// per call).
const _maxChunk = 200;

/// Turns a change of the hidden text box from [before] to [after] into
/// actions, in order: first one Backspace per deleted character, then the
/// added characters (Enter for a new line, Tab for a tab, text for the rest).
List<SoftKeyAction> softKeyboardActions(String before, String after) {
  // Length of the part that stayed the same at the start.
  final n = before.length < after.length ? before.length : after.length;
  var same = 0;
  while (same < n && before.codeUnitAt(same) == after.codeUnitAt(same)) {
    same++;
  }
  // Never split an emoji or other two-part character in half.
  if (same > 0 && _isHighSurrogate(before.codeUnitAt(same - 1))) same--;

  final actions = <SoftKeyAction>[];
  final deleted = before.substring(same).runes.length;
  for (var i = 0; i < deleted; i++) {
    actions.add(const SoftKeyAction.key(scancodeBackspace));
  }

  final text = StringBuffer();
  void flush() {
    if (text.isEmpty) return;
    final s = text.toString();
    var i = 0;
    while (i < s.length) {
      var end = i + _maxChunk < s.length ? i + _maxChunk : s.length;
      if (end < s.length && _isHighSurrogate(s.codeUnitAt(end - 1))) end--;
      actions.add(SoftKeyAction.text(s.substring(i, end)));
      i = end;
    }
    text.clear();
  }

  for (final rune in after.substring(same).runes) {
    final ch = String.fromCharCode(rune);
    if (ch == '\n' || ch == '\r') {
      flush();
      actions.add(const SoftKeyAction.key(scancodeEnter));
    } else if (ch == '\t') {
      flush();
      actions.add(const SoftKeyAction.key(scancodeTab));
    } else if (rune < 0x20 || rune == 0x7F) {
      // Other control characters: nothing sensible to send.
    } else {
      text.write(ch);
    }
  }
  flush();
  return actions;
}

/// Whether the hidden text box should be emptied back to [softKeyboardFiller]
/// after [text] was handled: the filler was (partly) deleted, a new line was
/// typed, or the box is getting long.
bool softKeyboardNeedsReset(String text) =>
    !text.startsWith(softKeyboardFiller) || text.contains('\n') || text.length > 64;

/// The US-layout scancode for a single letter or digit, used when Ctrl, Alt
/// or Shift is held on the key bar so shortcuts such as Ctrl+C work when the
/// letter comes from the on-screen keyboard. Null for anything else.
int? letterScancode(String ch) {
  if (ch.length != 1) return null;
  final c = ch.toLowerCase();
  final i = _letters.indexOf(c);
  if (i >= 0) return _letterCodes[i];
  final d = '1234567890'.indexOf(c);
  if (d >= 0) return 0x02 + d;
  return null;
}

const _letters = 'abcdefghijklmnopqrstuvwxyz';
const _letterCodes = [
  0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, // a–m
  0x31, 0x18, 0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C, // n–z
];

bool _isHighSurrogate(int unit) => unit >= 0xD800 && unit <= 0xDBFF;
