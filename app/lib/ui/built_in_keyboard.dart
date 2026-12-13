import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart' show DragStartBehavior;
import 'package:flutter/material.dart';

import '../session/keyboard_layout.dart';

/// Cipher Desk's own floating Windows-style keyboard (used on Android).
///
/// It floats over the remote picture instead of pushing it up, so the
/// picture never gets smaller; drag it by its top strip. It sends PC key
/// presses directly, so it needs no phone keyboard at all.
///
/// Must be placed inside a [Stack] that fills [bounds].
class BuiltInKeyboard extends StatefulWidget {
  const BuiltInKeyboard({
    super.key,
    required this.bounds,
    required this.held,
    required this.onKeyDown,
    required this.onKeyUp,
    required this.onModifier,
    required this.onCtrlAltDel,
    required this.onClose,
    this.onDeviceKeyboard,
    this.numpadAtStart = true,
  });

  final Size bounds;

  /// Modifier scancodes currently held (Ctrl, Alt, Shift, Win).
  final Set<int> held;

  final void Function(KeyDef key) onKeyDown;
  final void Function(KeyDef key) onKeyUp;
  final void Function(KeyDef key) onModifier;
  final VoidCallback onCtrlAltDel;
  final VoidCallback onClose;

  /// Switches to the phone's own keyboard (for other languages, voice or
  /// emoji). Null hides that button.
  final VoidCallback? onDeviceKeyboard;

  /// Whether the number pad shows when the keyboard opens (its button hides
  /// it). Shown by default: Bensal types numbers most.
  final bool numpadAtStart;

  @override
  State<BuiltInKeyboard> createState() => _BuiltInKeyboardState();
}

class _BuiltInKeyboardState extends State<BuiltInKeyboard> {
  static const _headerHeight = 34.0;
  static const _pad = 4.0;

  /// Share of the available width the keyboard uses: extra small, small,
  /// medium, large.
  static const _sizes = [0.4, 0.55, 0.75, 1.0];
  int _size = 1; // starts small; the size button goes up from here
  late _Layout _layout = widget.numpadAtStart ? _Layout.both : _Layout.keysOnly;
  Offset? _pos;

  bool get _numpad => _layout != _Layout.keysOnly;
  bool get _letters => _layout != _Layout.numpadOnly;

  /// The number-pad button: keyboard and number pad → number pad only →
  /// keyboard only → back. The pad keeps its place on the screen: going to
  /// the number pad alone keeps the right edge (where the number pad was).
  void _nextLayout() {
    final old = _clamp(_pos ?? _defaultPos);
    final oldWidth = _width;
    final next = switch (_layout) {
      _Layout.both => _Layout.numpadOnly,
      _Layout.numpadOnly => _Layout.keysOnly,
      _Layout.keysOnly => _Layout.both,
    };
    setState(() {
      _layout = next;
      _pos = next == _Layout.both ? old : Offset(old.dx + oldWidth - _width, old.dy);
    });
  }

  double get _avail => (widget.bounds.width - 8).clamp(200.0, double.infinity);

  /// Width of the letter keys' part at the chosen size.
  double get _mainWidth => (_avail * _sizes[_size]).clamp(200.0, 1100.0);

  double get _units => switch (_layout) {
        _Layout.both => keyboardUnits + numpadGap + numpadUnits,
        _Layout.numpadOnly => numpadUnits,
        _Layout.keysOnly => keyboardUnits,
      };

  // The number pad makes the keyboard wider, never the keys bigger; on a
  // narrow screen the keys get smaller so everything still fits.
  double get _unit => math.min(
        (_mainWidth - 2 * _pad) / keyboardUnits,
        (_avail - 2 * _pad) / _units,
      );

  // The number pad alone keeps the keys the size they were, but never gets
  // narrower than its top strip's buttons.
  double get _width => math.max(_unit * _units + 2 * _pad, _layout == _Layout.numpadOnly ? 190.0 : 0.0);

  // Keys are a little shorter than wide, and never too tall on a big screen.
  double get _keyHeight => (_unit * 0.85).clamp(22.0, 56.0);

  double get _height => _headerHeight + keyboardRows.length * _keyHeight + 2 * _pad;

  Offset _clamp(Offset p) {
    final maxX = (widget.bounds.width - _width).clamp(0.0, double.infinity);
    final maxY = (widget.bounds.height - _height).clamp(0.0, double.infinity);
    return Offset(p.dx.clamp(0.0, maxX), p.dy.clamp(0.0, maxY));
  }

  Offset get _defaultPos => Offset(
        (widget.bounds.width - _width) / 2,
        widget.bounds.height - _height - 8,
      );

  @override
  Widget build(BuildContext context) {
    final pos = _clamp(_pos ?? _defaultPos);
    final scheme = Theme.of(context).colorScheme;
    final shift = widget.held.contains(scShift);
    return Positioned(
      left: pos.dx,
      top: pos.dy,
      width: _width,
      // Moving the keyboard only moves this picture; the keys are not redrawn.
      // Never takes the keyboard focus, so a real keyboard keeps typing into
      // the remote session after a key here is clicked (Windows and Linux).
      child: RepaintBoundary(
        child: ExcludeFocus(
          child: Material(
            key: const Key('built-in-keyboard'),
            elevation: 8,
            color: scheme.surfaceContainerHighest.withValues(alpha: 0.94),
            borderRadius: BorderRadius.circular(10),
            clipBehavior: Clip.antiAlias,
            child: Padding(
              padding: const EdgeInsets.all(_pad),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  _header(pos),
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (_letters)
                        KeyedSubtree(
                          key: const Key('keyboard-letters'),
                          child: _keys(keyboardRows, keyboardUnits, 'key', shift),
                        ),
                      if (_numpad) ...[
                        if (_letters) SizedBox(width: numpadGap * _unit),
                        KeyedSubtree(
                          key: const Key('keyboard-numpad'),
                          child: _keys(numpadRows, numpadUnits, 'numpad', shift),
                        ),
                      ],
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _keys(List<List<KeyDef>> rows, double units, String prefix, bool shift) => SizedBox(
        width: units * _unit,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            for (final row in rows)
              SizedBox(
                height: _keyHeight,
                child: Row(
                  children: [
                    for (final k in row)
                      SizedBox(
                        width: k.width * _unit,
                        child: _Key(
                          def: k,
                          keyPrefix: prefix,
                          label: k.labelFor(shift: shift),
                          held: k.kind == KeyKind.modifier && widget.held.contains(k.scancode),
                          fontSize: (_keyHeight * 0.36).clamp(10.0, 18.0),
                          onDown: widget.onKeyDown,
                          onUp: widget.onKeyUp,
                          onModifier: widget.onModifier,
                        ),
                      ),
                  ],
                ),
              ),
          ],
        ),
      );

  Widget _header(Offset pos) {
    final small = (_keyHeight * 0.32).clamp(10.0, 14.0);
    Widget strip(String label, VoidCallback onTap, {Key? key}) => Padding(
          padding: const EdgeInsets.symmetric(horizontal: 2),
          child: TextButton(
            key: key,
            style: TextButton.styleFrom(
              padding: const EdgeInsets.symmetric(horizontal: 6),
              minimumSize: const Size(0, 28),
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              textStyle: TextStyle(fontSize: small),
            ),
            onPressed: onTap,
            child: Text(label),
          ),
        );
    Widget icon(IconData i, String tip, VoidCallback onTap, {Key? key}) => IconButton(
          key: key,
          tooltip: tip,
          visualDensity: VisualDensity.compact,
          padding: EdgeInsets.zero,
          constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
          iconSize: 18,
          icon: Icon(i),
          onPressed: onTap,
        );
    return SizedBox(
      height: _headerHeight,
      child: Row(
        children: [
          // Drag here to move the keyboard.
          GestureDetector(
            key: const Key('keyboard-drag-handle'),
            behavior: HitTestBehavior.opaque,
            // Starts moving from where the finger first touched, and adds
            // every move to the latest position, so it keeps up with the finger.
            dragStartBehavior: DragStartBehavior.down,
            onPanUpdate: (d) => setState(() => _pos = _clamp(_clamp(_pos ?? _defaultPos) + d.delta)),
            child: const Padding(
              padding: EdgeInsets.symmetric(horizontal: 6),
              child: Icon(Icons.drag_indicator, size: 20),
            ),
          ),
          // The number pad alone has no room for these keys.
          if (!_letters) const Spacer() else Expanded(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  strip('Ctrl+Alt+Del', widget.onCtrlAltDel, key: const Key('key-ctrl-alt-del')),
                  for (final k in navigationKeys)
                    strip(k.label, () {
                      widget.onKeyDown(k);
                      widget.onKeyUp(k);
                    }),
                ],
              ),
            ),
          ),
          if (widget.onDeviceKeyboard != null)
            icon(Icons.language, 'Use the phone keyboard (other languages, voice)',
                widget.onDeviceKeyboard!,
                key: const Key('button-device-keyboard')),
          IconButton(
            key: const Key('button-numpad'),
            tooltip: switch (_layout) {
              _Layout.both => 'Number pad only',
              _Layout.numpadOnly => 'Keyboard only',
              _Layout.keysOnly => 'Keyboard and number pad',
            },
            visualDensity: VisualDensity.compact,
            padding: EdgeInsets.zero,
            constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
            iconSize: 18,
            isSelected: _numpad,
            icon: const Icon(Icons.dialpad),
            onPressed: _nextLayout,
          ),
          icon(Icons.photo_size_select_large, 'Keyboard size', () {
            setState(() => _size = (_size + 1) % _sizes.length);
          }, key: const Key('button-keyboard-size')),
          icon(Icons.close, 'Close keyboard', widget.onClose, key: const Key('button-close-keyboard')),
        ],
      ),
    );
  }
}

/// What the built-in keyboard shows.
enum _Layout { both, numpadOnly, keysOnly }

/// One key. Ordinary keys go down when touched and up when let go, and
/// repeat while held (like Backspace or the arrows on a real keyboard).
class _Key extends StatefulWidget {
  const _Key({
    required this.def,
    this.keyPrefix = 'key',
    required this.label,
    required this.held,
    required this.fontSize,
    required this.onDown,
    required this.onUp,
    required this.onModifier,
  });

  final KeyDef def;

  /// Start of the widget key used to find it in tests: 'key' for the
  /// keyboard, 'numpad' for the number pad.
  final String keyPrefix;
  final String label;
  final bool held;
  final double fontSize;
  final void Function(KeyDef) onDown;
  final void Function(KeyDef) onUp;
  final void Function(KeyDef) onModifier;

  @override
  State<_Key> createState() => _KeyState();
}

class _KeyState extends State<_Key> {
  static const _repeatDelay = Duration(milliseconds: 450);
  static const _repeatEvery = Duration(milliseconds: 60);

  bool _pressed = false;
  Timer? _repeat;

  void _down() {
    if (widget.def.kind == KeyKind.modifier) {
      widget.onModifier(widget.def);
      return;
    }
    if (_pressed) return;
    setState(() => _pressed = true);
    widget.onDown(widget.def);
    _repeat = Timer(_repeatDelay, () {
      _repeat = Timer.periodic(_repeatEvery, (_) {
        if (_pressed) widget.onDown(widget.def);
      });
    });
  }

  void _up() {
    _repeat?.cancel();
    _repeat = null;
    if (!_pressed) return;
    if (mounted) setState(() => _pressed = false);
    widget.onUp(widget.def);
  }

  @override
  void dispose() {
    // Never leave a key held down on the remote computer.
    _repeat?.cancel();
    if (_pressed) {
      _pressed = false;
      widget.onUp(widget.def);
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final active = _pressed || widget.held;
    return Padding(
      padding: const EdgeInsets.all(1.5),
      child: Listener(
        behavior: HitTestBehavior.opaque,
        onPointerDown: (_) => _down(),
        onPointerUp: (_) => _up(),
        onPointerCancel: (_) => _up(),
        child: DecoratedBox(
          key: Key('${widget.keyPrefix}-${widget.def.label}-${widget.def.scancode}'),
          decoration: BoxDecoration(
            color: active ? scheme.primary : scheme.surface,
            borderRadius: BorderRadius.circular(6),
            border: Border.all(color: scheme.outlineVariant),
          ),
          child: Center(
            child: FittedBox(
              fit: BoxFit.scaleDown,
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 2),
                child: Text(
                  widget.label,
                  style: TextStyle(
                    fontSize: widget.fontSize,
                    color: active ? scheme.onPrimary : scheme.onSurface,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
