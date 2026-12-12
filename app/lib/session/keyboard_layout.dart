// The layout of Cipher Desk's built-in Windows-style keyboard (Android):
// US English, with every key a Windows PC needs. Pure data, so it can be
// tested without a screen.

/// What a key does when tapped.
enum KeyKind {
  /// An ordinary key: pressed and released (and repeated while held).
  normal,

  /// Ctrl, Alt, Shift or Win: stays held until the next ordinary key, or
  /// until tapped again (so Ctrl+C, Alt+Tab and Win+E work).
  modifier,
}

class KeyDef {
  const KeyDef(
    this.label,
    this.scancode, {
    this.shifted,
    this.extended = false,
    this.width = 1,
    this.kind = KeyKind.normal,
  });

  /// Text on the key.
  final String label;

  /// Text on the key while Shift is held (null: same as [label], or the
  /// upper-case letter for a single letter).
  final String? shifted;

  /// The PC (set 1) scancode sent to the remote computer.
  final int scancode;
  final bool extended;

  /// Width in key units (an ordinary letter key is 1).
  final double width;
  final KeyKind kind;

  String labelFor({required bool shift}) {
    if (!shift) return label;
    if (shifted != null) return shifted!;
    if (label.length == 1) return label.toUpperCase();
    return label;
  }
}

/// Scancodes of the keys that work as held modifiers.
const scCtrl = 0x1D;
const scAlt = 0x38;
const scShift = 0x2A;
const scWin = 0x5B; // extended

/// Whether [scancode] is the Win key, which is sent as an extended key.
bool isExtendedModifier(int scancode) => scancode == scWin;

const _m = KeyKind.modifier;

/// Every row is 15 key units wide.
const keyboardRows = <List<KeyDef>>[
  [
    KeyDef('Esc', 0x01),
    KeyDef('F1', 0x3B), KeyDef('F2', 0x3C), KeyDef('F3', 0x3D), KeyDef('F4', 0x3E),
    KeyDef('F5', 0x3F), KeyDef('F6', 0x40), KeyDef('F7', 0x41), KeyDef('F8', 0x42),
    KeyDef('F9', 0x43), KeyDef('F10', 0x44), KeyDef('F11', 0x57), KeyDef('F12', 0x58),
    KeyDef('Del', 0x53, extended: true, width: 2),
  ],
  [
    KeyDef('`', 0x29, shifted: '~'),
    KeyDef('1', 0x02, shifted: '!'), KeyDef('2', 0x03, shifted: '@'),
    KeyDef('3', 0x04, shifted: '#'), KeyDef('4', 0x05, shifted: r'$'),
    KeyDef('5', 0x06, shifted: '%'), KeyDef('6', 0x07, shifted: '^'),
    KeyDef('7', 0x08, shifted: '&'), KeyDef('8', 0x09, shifted: '*'),
    KeyDef('9', 0x0A, shifted: '('), KeyDef('0', 0x0B, shifted: ')'),
    KeyDef('-', 0x0C, shifted: '_'), KeyDef('=', 0x0D, shifted: '+'),
    KeyDef('⌫', 0x0E, width: 2),
  ],
  [
    KeyDef('Tab', 0x0F, width: 1.5),
    KeyDef('q', 0x10), KeyDef('w', 0x11), KeyDef('e', 0x12), KeyDef('r', 0x13),
    KeyDef('t', 0x14), KeyDef('y', 0x15), KeyDef('u', 0x16), KeyDef('i', 0x17),
    KeyDef('o', 0x18), KeyDef('p', 0x19),
    KeyDef('[', 0x1A, shifted: '{'), KeyDef(']', 0x1B, shifted: '}'),
    KeyDef(r'\', 0x2B, shifted: '|', width: 1.5),
  ],
  [
    KeyDef('Caps', 0x3A, width: 1.75),
    KeyDef('a', 0x1E), KeyDef('s', 0x1F), KeyDef('d', 0x20), KeyDef('f', 0x21),
    KeyDef('g', 0x22), KeyDef('h', 0x23), KeyDef('j', 0x24), KeyDef('k', 0x25),
    KeyDef('l', 0x26),
    KeyDef(';', 0x27, shifted: ':'), KeyDef("'", 0x28, shifted: '"'),
    KeyDef('Enter', 0x1C, width: 2.25),
  ],
  [
    KeyDef('Shift', scShift, width: 2.25, kind: _m),
    KeyDef('z', 0x2C), KeyDef('x', 0x2D), KeyDef('c', 0x2E), KeyDef('v', 0x2F),
    KeyDef('b', 0x30), KeyDef('n', 0x31), KeyDef('m', 0x32),
    KeyDef(',', 0x33, shifted: '<'), KeyDef('.', 0x34, shifted: '>'),
    KeyDef('/', 0x35, shifted: '?'),
    KeyDef('Shift', scShift, width: 1.75, kind: _m),
    KeyDef('↑', 0x48, extended: true),
  ],
  [
    KeyDef('Ctrl', scCtrl, width: 1.25, kind: _m),
    KeyDef('Win', scWin, extended: true, width: 1.25, kind: _m),
    KeyDef('Alt', scAlt, width: 1.25, kind: _m),
    KeyDef('Space', 0x39, width: 6.25),
    KeyDef('Alt', scAlt, kind: _m),
    KeyDef('Ctrl', scCtrl, kind: _m),
    KeyDef('←', 0x4B, extended: true),
    KeyDef('↓', 0x50, extended: true),
    KeyDef('→', 0x4D, extended: true),
  ],
];

/// The small keys in the keyboard's top strip.
const navigationKeys = <KeyDef>[
  KeyDef('Ins', 0x52, extended: true),
  KeyDef('Home', 0x47, extended: true),
  KeyDef('End', 0x4F, extended: true),
  KeyDef('PgUp', 0x49, extended: true),
  KeyDef('PgDn', 0x51, extended: true),
  KeyDef('PrtSc', 0x37, extended: true),
];

/// Width of every row, in key units.
const keyboardUnits = 15.0;

/// The number pad, shown beside the keyboard when asked for. Same number of
/// rows as the keyboard; every row is [numpadUnits] wide.
///
/// The digits and the point send the main-row keys, so they always type
/// numbers whatever Num Lock is set to on the remote computer. The operators
/// and Enter are the real number-pad keys, which never depend on Num Lock.
const numpadRows = <List<KeyDef>>[
  [
    KeyDef('/', 0x35, extended: true), KeyDef('*', 0x37), KeyDef('-', 0x4A),
    KeyDef('⌫', 0x0E),
  ],
  [
    KeyDef('7', 0x08, shifted: '&'), KeyDef('8', 0x09, shifted: '*'),
    KeyDef('9', 0x0A, shifted: '('), KeyDef('+', 0x4E),
  ],
  [
    KeyDef('4', 0x05, shifted: r'$'), KeyDef('5', 0x06, shifted: '%'),
    KeyDef('6', 0x07, shifted: '^'), KeyDef('=', 0x0D, shifted: '+'),
  ],
  [
    KeyDef('1', 0x02, shifted: '!'), KeyDef('2', 0x03, shifted: '@'),
    KeyDef('3', 0x04, shifted: '#'), KeyDef('Tab', 0x0F),
  ],
  [
    KeyDef('0', 0x0B, shifted: ')', width: 2), KeyDef('.', 0x34, shifted: '>'),
    KeyDef('Enter', 0x1C, extended: true),
  ],
  [
    KeyDef('←', 0x4B, extended: true), KeyDef('↑', 0x48, extended: true),
    KeyDef('↓', 0x50, extended: true), KeyDef('→', 0x4D, extended: true),
  ],
];

/// Width of every number-pad row, in key units.
const numpadUnits = 4.0;

/// Space between the keyboard and the number pad, in key units.
const numpadGap = 0.25;
