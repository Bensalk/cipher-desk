import 'dart:async';
import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:file_selector/file_selector.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';
import 'package:share_plus/share_plus.dart';

import '../platform/app_window.dart';
import '../platform/connection_info.dart';
import '../platform/file_clipboard.dart';
import '../platform/pointer_shapes.dart';
import '../platform/remote_clipboard.dart';
import '../platform/secure_window.dart';
import '../platform/received_files.dart';
import '../platform/session_service.dart';
import '../session/keyboard_layout.dart';
import '../session/screen_stats.dart';
import '../session/lock_keys.dart';
import '../session/numpad_keys.dart';
import '../session/remote_pointer.dart';
import '../session/windows_locks.dart';
import '../session/scancodes.dart';
import '../session/soft_keyboard.dart';
import '../session/touch_spot.dart';
import '../session/touch_taps.dart';
import '../session/video_colours.dart';
import '../src/rust/api/errors.dart';
import '../src/rust/api/info.dart' show coreSummary;
import '../src/rust/api/log.dart' as rust_log;
import '../src/rust/api/pins.dart';
import '../src/rust/api/session.dart';
import '../state/persistence.dart' show AppPaths;
import '../state/received_list.dart';
import '../state/touch_pointer_setting.dart';
import '../state/view_memory.dart';
import '../src/rust/api/store.dart' show ConnectionMethod;
import '../state/lockout_tracker.dart';
import '../state/profiles.dart';
import 'built_in_keyboard.dart';
import 'connection_methods.dart';
import 'error_banner.dart';
import 'picture_quality.dart';
import 'received_screen.dart';
import 'status_chip.dart';

/// The remote desktop size to ask for, in pixels (even numbers).
///
/// Computers: the size of this window, within 800×600 and 3840×2160.
/// Phones and tablets: always landscape (a portrait Windows desktop is awkward to use,
/// and the phone can be turned), at most 1920×1080 so text stays readable when zoomed.
(int, int) desktopSizeFor(Size physical, {required bool phoneOrTablet}) {
  var width = physical.width;
  var height = physical.height;
  double maxW = 3840, maxH = 2160;
  if (phoneOrTablet) {
    if (height > width) (width, height) = (height, width);
    maxW = 1920;
    maxH = 1080;
  }
  int even(double v, double lo, double hi) => (v.clamp(lo, hi) ~/ 2) * 2;
  return (even(width, 800, maxW), even(height, 600, maxH));
}

/// Shows a remote desktop session: connection progress, the certificate
/// prompt, the remote screen, keyboard/mouse/touch input (touch goes where you
/// tap), pinch-zoom and a small bar of special keys.
///
/// Pops with `true` when the user asks to connect again (the Reconnect button,
/// or after re-trusting a changed certificate).
class SessionScreen extends StatefulWidget {
  const SessionScreen({
    super.key,
    required this.profile,
    required this.pinsPath,
    this.password,
    this.useSavedPassword = false,
    this.idleMinutes = 30,
    this.touchPointer = TouchPointerSize.normal,
    this.playSound = false,
    this.onOutcome,
    this.onQualityChanged,
    this.onClipboardModeChanged,
    this.authCode = '',
    this.onAuthCode,
  });

  final ConnectionProfile profile;

  /// File holding trusted certificate fingerprints.
  final String pinsPath;

  /// Disconnect after this many idle minutes (0 = never).
  final int idleMinutes;

  /// Whether to draw the touch pointer, and how big (Settings).
  final TouchPointerSize touchPointer;

  /// Settings: play the sound of a shared computer that offers it.
  final bool playSound;

  /// Called once when the session ends, with "connected" (it was used and
  /// then closed), "cancelled" (closed before connecting) or an error id.
  final void Function(String outcome)? onOutcome;

  /// Saves a new picture quality for this connection. The screen then closes
  /// with `true`, so the caller connects again with the new setting.
  final void Function(PictureQuality quality)? onQualityChanged;

  /// Saves a new clipboard mode for this connection (from the "Turn on"
  /// button on the copy-and-paste-is-off notice). The screen then closes
  /// with `true`, so the caller connects again with the new setting.
  final void Function(ClipboardMode mode)? onClipboardModeChanged;

  /// Share screen with two-step verification: the 6-digit code the user
  /// typed for this attempt (empty if none).
  final String authCode;

  /// Called with a code the user typed after the host asked for one; the
  /// screen then closes with `true`, so the caller connects again with it.
  final void Function(String code)? onAuthCode;

  /// Typed (or, on Android, vault-read) password. Used once, never stored here.
  final String? password;

  /// Windows/Linux: the Rust core reads the saved password from the OS vault.
  final bool useSavedPassword;

  @override
  State<SessionScreen> createState() => _SessionScreenState();
}

class _SessionScreenState extends State<SessionScreen> with WidgetsBindingObserver {
  final RdpSession _session = RdpSession.create();
  StreamSubscription<SessionUpdate>? _sub;
  final FocusNode _focus = FocusNode(debugLabel: 'remote-desktop');

  // Android: the device's own on-screen keyboard, shown only after the
  // keyboard button is tapped. It types into a hidden text box; each change
  // there is sent to the remote computer (see soft_keyboard.dart).
  bool _softKeyboard = false;
  // Android: Cipher Desk's own floating Windows-style keyboard.
  bool _builtInKeyboard = false;
  // Whether the keyboard has appeared on screen since it was turned on, so
  // closing it with the back button can turn the button off again.
  bool _softKeyboardSeen = false;
  final FocusNode _kbFocus = FocusNode(debugLabel: 'soft-keyboard');
  final TextEditingController _kbText = TextEditingController(text: softKeyboardFiller);
  String _kbLast = softKeyboardFiller;

  /// Keeps Caps/Num/Scroll Lock the same on both computers (Windows, Linux).
  final LockKeySync _locks = LockKeySync();
  final NumpadKeys _numpad = NumpadKeys();

  /// Makes a finger double-tap a real double-click on the remote computer.
  final DoubleTapSnap _taps = DoubleTapSnap();
  final Stopwatch _clock = Stopwatch()..start();

  /// A small pointer under the finger while touching (not in Pointer mode),
  /// so it is easy to see where a tap lands. Drawn here; clicks are unchanged.
  final TouchSpot _spot = TouchSpot();
  Timer? _spotTimer;

  /// The remote computer's own pointer (see remote_pointer.dart).
  final RemotePointer _remotePointer = RemotePointer();

  /// The way of the drawn pointer while someone moves the remote mouse, and
  /// a signal for each new place: only the pointer is drawn again then.
  final PointerGlide _glide = PointerGlide();
  final ValueNotifier<int> _placeCame = ValueNotifier(0);
  final PlaceTimes _placeTimes = PlaceTimes();
  Duration? _fullSpeedAskedAt;

  /// The notice about an older Cipher Desk on the shared computer was shown.
  bool _olderHostTold = false;

  /// The remote computer moved its pointer.
  void _onPointerAt(int x, int y) {
    final before = _remotePointer.drawAt;
    _remotePointer.movedThere(x, y);
    final now = _clock.elapsed;
    if (before == null) {
      _glide.jump(x, y);
      setState(() {}); // it was not drawn until now
    } else {
      _glide.moved(x, y, now);
    }
    _placeCame.value++;
    // Android: the screen's full speed also while only that mouse moves.
    final asked = _fullSpeedAskedAt;
    if (asked == null || now - asked >= const Duration(seconds: 1)) {
      _fullSpeedAskedAt = now;
      unawaited(RemoteShapeCursor.remoteMouseMoves());
    }
    final line = _placeTimes.came(now, _glide.behind(now));
    if (line != null) _diag(line);
  }

  /// Its picture, for drawing it here (touch, or a system without its own
  /// pointers in any shape).
  ui.Image? _pointerImage;

  /// Where a real mouse is, only while the pointer is drawn here for it.
  final ValueNotifier<Offset?> _mouseAt = ValueNotifier(null);

  /// The pointer handed to the system, and what it was made from.
  RemoteShapeCursor? _shapeCursor;
  (PointerShape, double)? _shapeCursorFrom;

  /// A new shape from the remote computer.
  void _onPointer(SessionUpdate u) {
    final had = _remotePointer.look;
    if (u.rgba.isNotEmpty) {
      final shape = PointerShape(
        width: u.width,
        height: u.height,
        hotX: u.x,
        hotY: u.y,
        rgba: u.rgba,
      );
      _remotePointer.show(shape);
      if (shape.complete) {
        ui.decodeImageFromPixels(
          shape.premultiplied(),
          shape.width,
          shape.height,
          ui.PixelFormat.rgba8888,
          (image) {
            if (!mounted || !identical(_remotePointer.shape, shape)) {
              image.dispose();
              return;
            }
            final old = _pointerImage;
            setState(() => _pointerImage = image);
            old?.dispose();
          },
        );
      }
    } else if (u.label == 'hidden') {
      _remotePointer.hide();
    } else {
      _remotePointer.showUsual();
    }
    if (had == PointerLook.unknown) _diag('the remote pointer is drawn by this device');
    setState(() {});
  }

  /// This device moved the remote pointer. With touch the drawn pointer goes
  /// along; with a real mouse nothing needs to be drawn for it.
  void _pointerMoved((int, int) to, {required bool mouse}) {
    final before = _remotePointer.drawAt;
    _remotePointer.movedHere(to.$1, to.$2, mouse: mouse);
    _glide.jump(to.$1, to.$2);
    if (_drawsPointer && before != _remotePointer.drawAt) setState(() {});
  }

  /// Share screen leaves the pointer out of the picture: it is drawn here also
  /// while no mouse is used. (Other computers never had it in the picture.)
  bool get _drawsPointer => widget.profile.method == ConnectionMethod.shareScreen;

  /// The pointer shape for a real mouse over the picture.
  MouseCursor _mouseCursor(Size box) {
    // The other device's pointer is drawn; this one is only this mouse.
    if (_watching) return SystemMouseCursors.basic;
    switch (_remotePointer.look) {
      case PointerLook.unknown:
        return MouseCursor.defer;
      case PointerLook.usual:
        return SystemMouseCursors.basic;
      case PointerLook.hidden:
        return SystemMouseCursors.none;
      case PointerLook.picture:
        if (!RemoteShapeCursor.supported) return SystemMouseCursors.none;
        final shape = _remotePointer.shape!;
        // As large as in the picture, but never tiny: a tablet has very
        // small pixels.
        final least = _isAndroid ? _dpr * 0.75 : 1.0;
        final most = 256 / math.max(shape.width, shape.height);
        final wanted = math.min(math.max(_sx(box) * _dpr, least), most);
        final scale = (wanted * 20).round() / 20;
        final from = (shape, scale);
        if (_shapeCursor == null || _shapeCursorFrom != from) {
          _shapeCursorFrom = from;
          _shapeCursor = RemoteShapeCursor(shape.scaled(scale));
        }
        return _shapeCursor!;
    }
  }

  /// The remote pointer drawn with its tip at [at].
  Widget _pointerPicture(Offset at, double sx, double sy) {
    final shape = _remotePointer.shape;
    final image = _pointerImage;
    if (shape == null || image == null) {
      return Positioned(
        left: at.dx,
        top: at.dy,
        child: IgnorePointer(
          child: TouchPointerArrow(
            key: const Key('remote-pointer'),
            scale: TouchPointerArrow.scaleFor(sx, largerSize: false),
          ),
        ),
      );
    }
    return Positioned(
      left: at.dx - shape.hotX * sx,
      top: at.dy - shape.hotY * sy,
      width: shape.width * sx,
      height: shape.height * sy,
      child: IgnorePointer(
        child: CustomPaint(
          key: const Key('remote-pointer'),
          painter: _PointerPainter(image),
        ),
      ),
    );
  }

  /// Redraws now, and again when the touch pointer should disappear.
  void _spotChanged() {
    _spotTimer?.cancel();
    _spotTimer = null;
    final at = _spot.hideAt;
    if (at != null) {
      final wait = at - _clock.elapsed;
      _spotTimer = Timer(wait.isNegative ? Duration.zero : wait, () {
        if (!mounted) return;
        _spot.visibleAt(_clock.elapsed); // forgets it once its time is up
        _spotChanged();
      });
    }
    if (mounted) setState(() {});
  }

  /// One finger on the picture: the pointer goes under it. Two fingers (pinch
  /// or scroll): none.
  void _spotFromFinger(PointerEvent e, Size box) {
    if (_watching) return;
    if (!_touchKinds.contains(e.kind)) return;
    if (_touches != 1 || _pinched) {
      if (_spot.hideAt != null) {
        _spot.hide();
        _spotChanged();
      }
      return;
    }
    final p = _toRemote(e.localPosition, box);
    if (p == null) return;
    _spot.touch(p.$1, p.$2, _clock.elapsed);
    _spotChanged();
  }

  /// All fingers lifted: the pointer goes shortly after.
  void _spotLifted(PointerEvent e) {
    if (!_touchKinds.contains(e.kind) || _touches != 0) return;
    if (_spot.hideAt == null) return;
    _spot.lift(_clock.elapsed);
    _spotChanged();
  }

  /// Recent taps and lock-key syncs, added to Report Problem's log so a touch
  /// or lock-key problem can be seen. Positions and on/off states only: never
  /// typed text.
  final List<String> _diagLines = [];

  void _diag(String line) {
    final t = DateTime.now();
    String two(int v) => v.toString().padLeft(2, '0');
    final ms = t.millisecond.toString().padLeft(3, '0');
    _diagLines.add('${two(t.hour)}:${two(t.minute)}:${two(t.second)}.$ms $line');
    if (_diagLines.length > 80) _diagLines.removeAt(0);
  }

  RdpConnectionState _state = RdpConnectionState.connecting;
  String _statusLabel = 'Connecting…';
  // "Smooth" level only: what video is doing ("Smooth: on, graphics chip (…)").
  String? _videoNote;

  /// Pictures that reached the screen in the last second.
  final ValueNotifier<int> _perSecond = ValueNotifier(0);
  int _shownNow = 0;
  Timer? _perSecondTimer;
  ErrorInfo? _error;
  bool _ended = false;
  bool _wasConnected = false;
  /// When the session was first connected (for the wrong-password tracker).
  DateTime? _connectedAt;
  /// Share screen: what the wrong-password tracker says after this ending.
  String? _lockoutHint;

  // View: zoom and pan (pinch-zoom).
  double _zoom = 1;
  Offset _pan = Offset.zero;
  // Stretch the remote picture to fill the window (ignores aspect ratio);
  // off = fit the whole screen with correct proportions.
  // Phones and tablets have so many small pixels that an unenlarged picture
  // would fill only part of the screen.
  late _ViewMode _view = _rememberedView() ?? _viewOrder.first;

  /// The app's own files, beside the trusted certificates.
  late final AppPaths _paths = AppPaths(File(widget.pinsPath).parent.path);

  /// The view last chosen for this connection.
  _ViewMode? _rememberedView() =>
      _ViewMode.values.asNameMap()[ViewMemory(_paths.views).of(widget.profile.id)];

  /// Share screen: the computer lets this device play its sound. Only then,
  /// and only if the user wants sound at all (Settings), there is a button to
  /// silence it for this session.
  bool _soundOffered = false;
  late bool _soundOn = widget.playSound;
  bool get _soundButtonShown => widget.playSound && _soundOffered;

  void _setSound(bool on) {
    setState(() => _soundOn = on);
    _session.setSound(play: on);
  }

  Widget _soundButton() => IconButton(
        key: const Key('button-sound'),
        tooltip: _soundOn ? 'Sound of the computer: on' : 'Sound of the computer: off',
        isSelected: _soundOn,
        icon: const Icon(Icons.volume_off_outlined),
        selectedIcon: const Icon(Icons.volume_up_outlined),
        onPressed: () => _setSound(!_soundOn),
      );

  /// Screen pixels per logical pixel, for "Original size" (one remote pixel
  /// on one screen pixel).
  double _dpr = 1;
  // Immersive: hide the app bar and key bar so the remote screen fills the window.
  bool _immersive = false;
  double _startZoom = 1;
  Offset _startFocal = Offset.zero;
  Offset _startOrigin = Offset.zero;
  bool _dragging = false;
  // Touch fingers currently down, and whether this touch sequence included a
  // pinch: after a pinch, the finger that stays down must not click or drag.
  int _touches = 0;
  bool _pinched = false;
  // Two fingers either zoom (pinch) or scroll (move together up or down); which
  // one is decided by the first clear movement and kept until the fingers lift.
  _TwoFinger _twoFinger = _TwoFinger.undecided;
  double _scrollRest = 0; // finger movement not yet turned into wheel notches
  double _pinchScaleAtStart = 1; // the gesture's scale when zooming began

  static const _touchKinds = {
    PointerDeviceKind.touch,
    PointerDeviceKind.stylus,
    PointerDeviceKind.invertedStylus,
  };

  // Remote framebuffer (RGBA) and the image decoded from it.
  int _width = 0;
  int _height = 0;
  ui.Image? _image;
  bool _decoding = false;

  /// Changed parts received and not yet in [_image], oldest first. Each is
  /// handed to the graphics chip as it came, without copying it again.
  final List<_Patch> _pending = [];

  /// More parts of the newest picture are on their way; they are shown
  /// together, never half a picture.
  bool _morePartsFollow = false;

  /// Turns video pictures into screen colours on the graphics chip; null when
  /// it isn't needed or this device can't (then Rust does it).
  VideoColours? _colours;

  /// What reaches this device's screen, summed up every minute for Report
  /// Problem (numbers only).
  final ScreenStats _screenStats = ScreenStats();
  final List<String> _screenLines = [];

  /// Android: the kind of network, looked at every 30 s, for Report Problem.
  final ConnectionLines _connection = ConnectionLines();
  Timer? _connectionTimer;

  Future<void> _noteConnection() async =>
      _connection.note(DateTime.now(), await ConnectionInfo.read());

  void _noteScreen({bool early = false}) {
    final now = DateTime.now();
    final line = _screenStats.summary(now, early: early);
    if (line == null) return;
    // In UTC, like the session log above it.
    final t = now.toUtc();
    String two(int v) => v.toString().padLeft(2, '0');
    final ms = t.millisecond.toString().padLeft(3, '0');
    _screenLines.add('${two(t.hour)}:${two(t.minute)}:${two(t.second)}.$ms screen: $line');
    if (_screenLines.length > 400) _screenLines.removeAt(0);
  }

  void _onFrameTimings(List<ui.FrameTiming> timings) {
    for (final t in timings) {
      _screenStats.frame(t.buildDuration, t.rasterDuration);
    }
  }

  // Android background grace period (decision 8).
  Timer? _backgroundTimer;
  bool _serviceStarted = false;

  // Clipboard (S6).
  Timer? _clipTimer;
  String? _lastLocalClip;

  // Copy and paste of files with Explorer (Windows).
  // Files copied here go to the remote; files from the remote are put on
  // this computer's clipboard. `_fileSeq` is the last clipboard change seen,
  // `_ownFileSeq` the one made by putting received files there.
  int? _fileSeq;
  int? _ownFileSeq;
  String _receiveDir = '';

  /// Files arriving from the remote: fraction done (null when nothing is
  /// arriving) and "12.0 MB of 1.2 GB".
  double? _transferProgress;
  String _transferText = '';
  /// The bar shows files going TO the remote computer (it pulls them; there
  /// is nothing to cancel here).
  bool _transferSending = false;
  /// The bar can be folded into a small see-through chip so it does not cover
  /// the remote screen during a long copy. It stays as the person left it.
  bool _transferMinimized = false;
  /// Where the person dragged the progress box (null: top-left corner).
  Offset? _transferAt;
  /// When sending was stopped here; late progress from just before is ignored.
  DateTime? _sendCancelledAt;
  /// Hides the sending bar if the remote stops asking for more (its paste
  /// was cancelled there).
  Timer? _sendWatch;
  final List<String> _receivedBatch = [];
  DateTime? _lastReceived;
  Timer? _receivedBatchTimer;

  /// Another device is in control; this one only sees the screen.
  bool _watching = false;
  DateTime? _watchTold;

  /// Says why nothing happens there, now and then. (A mouse place, which goes
  /// no further, counts as use for the idle time.)
  void _onlyWatching((int, int)? at) {
    if (at != null) _session.mouseMove(x: at.$1, y: at.$2);
    final now = DateTime.now();
    final told = _watchTold;
    if (told != null && now.difference(told) < const Duration(seconds: 10)) return;
    _watchTold = now;
    _notice(const SnackBar(
      key: Key('only-watching'),
      content: Text('You are only watching: another device is in control. '
          'To use the computer, tap Take control.'),
      duration: Duration(seconds: 4),
    ));
  }

  /// Take control was tapped, and whether the new connection for it is there.
  bool _takes = false;
  bool _tookIt = false;

  /// The other device's user was asked, and kept control.
  bool _declined = false;

  void _takeControl() {
    if (_takes && !_tookIt) return;
    _takes = true;
    _tookIt = false;
    _session.takeControl();
  }

  /// Changes places with the device in control. Phones have room for the
  /// symbol only.
  Widget _takeControlButton(BuildContext context) =>
      MediaQuery.sizeOf(context).width < 700
          ? IconButton.filled(
              key: const Key('button-take-control'),
              tooltip: 'Take control',
              icon: const Icon(Icons.mouse_outlined),
              onPressed: _takeControl,
            )
          : FilledButton.icon(
              key: const Key('button-take-control'),
              icon: const Icon(Icons.mouse_outlined),
              label: const Text('Take control'),
              onPressed: _takeControl,
            );

  bool get _sendsClipboard =>
      !_watching &&
      widget.profile.method.supportsClipboard &&
      (widget.profile.clipboardMode == ClipboardMode.both ||
      widget.profile.clipboardMode == ClipboardMode.toRemoteOnly);
  static bool get _isAndroid => !kIsWeb && defaultTargetPlatform == TargetPlatform.android;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    WidgetsBinding.instance.addTimingsCallback(_onFrameTimings);
    // "Block screenshots" protects the remote screen while it is shown here.
    SecureWindow.setViewing(true);
    RemoteShapeCursor.onScreenSpeed(_diag);
    // Start after the first frame: _start reads the window size with View.of,
    // which must not be called from initState.
    WidgetsBinding.instance.addPostFrameCallback((_) => _start());
  }

  /// Desktop: check this device's clipboard every second while connected.
  /// Android: only when the app comes back to the foreground or on request,
  /// because Android shows a notice every time an app reads the clipboard.
  void _startClipboardSync() {
    _clipTimer?.cancel(); // also called again after an automatic reconnect
    if (!_sendsClipboard) return;
    // A new (or restored) session knows nothing yet: offer the current text again.
    _lastLocalClip = null;
    _offerLocalClipboard();
    if (!_isAndroid) {
      // Files already copied before connecting are not sent: only a new copy.
      _fileSeq = null;
      FileClipboard.sequence().then((seq) => _fileSeq ??= seq);
      _clipTimer = Timer.periodic(const Duration(seconds: 1), (_) {
        _offerLocalClipboard();
        _offerCopiedFiles();
      });
    }
  }

  /// Files copied in Explorer on this computer are sent to the remote, which
  /// puts them on its clipboard (Ctrl+V there pastes them).
  bool _checkingFiles = false;

  Future<void> _offerCopiedFiles() async {
    if (_ended || !_sendsClipboard || !FileClipboard.supported || _checkingFiles) return;
    _checkingFiles = true;
    try {
      await _checkCopiedFiles();
    } finally {
      _checkingFiles = false;
    }
  }

  Future<void> _checkCopiedFiles() async {
    final seq = await FileClipboard.sequence();
    if (seq == null) return;
    if (_fileSeq == null) {
      _fileSeq = seq;
      return;
    }
    if (seq == _fileSeq) return;
    // Explorer puts several formats on the clipboard one after another: let it
    // finish before reading the file list, or the copy could be missed.
    await Future<void>.delayed(const Duration(milliseconds: 150));
    final settled = await FileClipboard.sequence() ?? seq;
    _fileSeq = settled;
    if (settled == _ownFileSeq) return;
    final files = await FileClipboard.readFiles();
    if (files.isEmpty || _ended) return;
    // Files that just came from the remote: don't send them back.
    if (_receiveDir.isNotEmpty && files.every((f) => f.startsWith(_receiveDir))) return;
    _session.sendFiles(paths: files);
    if (!mounted) return;
    _notice(SnackBar(
      content: Text(files.length == 1
          ? 'Copying "${files.first.split(Platform.pathSeparator).last}" to the remote computer. '
              'Paste it there with Ctrl+V when it has arrived.'
          : 'Copying ${files.length} items to the remote computer. '
              'Paste them there with Ctrl+V when they have arrived.'),
    ));
  }

  /// For the list of received files.
  void _noteReceived(String name, String place, {String type = ''}) =>
      ReceivedList.at(_paths.received).add(ReceivedItem(
        name: name,
        place: place,
        when: DateTime.now(),
        from: widget.profile.displayName,
        type: type,
      ));

  Future<void> _showReceived() async {
    await Navigator.of(context).push<void>(
      MaterialPageRoute(
        builder: (_) => ReceivedScreen(
          list: ReceivedList.at(_paths.received),
          onCopied: (sequence) => _ownFileSeq = _fileSeq = sequence,
        ),
      ),
    );
    if (mounted) _refocus();
  }

  /// Files that arrived close together, now in Download/Cipher Desk.
  final List<SavedFile> _savedFiles = [];

  /// Android: the app's own folder can't be opened on the device, so a
  /// received file goes on to Download/Cipher Desk, with buttons to open or
  /// share it right away.
  Future<void> _moveToDownloads(String path, String name) async {
    final saved = await ReceivedFiles.save(path);
    if (saved != null) _noteReceived(saved.name, saved.uri, type: saved.type);
    if (!mounted) return;
    if (saved == null) {
      _notice(SnackBar(
        duration: const Duration(seconds: 10),
        content: Text('Received "$name", but it could not be put into Download.'),
        action: SnackBarAction(label: 'Share', onPressed: () => Share.shareXFiles([XFile(path)])),
      ));
      return;
    }
    final now = DateTime.now();
    final last = _lastReceived;
    if (last == null || now.difference(last) > const Duration(seconds: 5)) _savedFiles.clear();
    _lastReceived = now;
    _savedFiles.add(saved);
    final files = List.of(_savedFiles);
    final colour = Theme.of(context).colorScheme.inversePrimary;
    Widget button(String key, String label, Future<bool> Function() run) => TextButton(
          key: Key(key),
          style: TextButton.styleFrom(foregroundColor: colour),
          onPressed: () async {
            if (await run() || !mounted) return;
            _notice(const SnackBar(
              content: Text('No app on this device can do that. The file is in Download/Cipher Desk.'),
            ));
          },
          child: Text(label),
        );
    _notice(SnackBar(
      duration: const Duration(seconds: 15),
      content: Row(
        children: [
          Expanded(
            child: Text(files.length == 1
                ? 'Received "${saved.name}". It is in Download/Cipher Desk.'
                : 'Received ${files.length} files. They are in Download/Cipher Desk.'),
          ),
          if (files.length == 1)
            button('received-open', 'Open', () => ReceivedFiles.open(saved)),
          button('received-share', 'Share', () => ReceivedFiles.share(files)),
        ],
      ),
    ));
  }

  /// How long to wait, after the last file of a batch lands, before putting
  /// the batch on the clipboard. Several files (or a folder) arrive as
  /// separate events close together; writing the clipboard again for each one
  /// can land mid-paste if the user is quick, which Explorer shows as
  /// "The object invoked has disconnected from its clients." Waiting for the
  /// batch to go quiet first means Explorer only ever sees one, complete write.
  static const _receivedBatchSettle = Duration(milliseconds: 600);

  /// Puts files received from the remote on this computer's clipboard, so
  /// Ctrl+V in a folder pastes them. Files arriving close together form one
  /// batch, pasted together once no more have arrived for a short while.
  void _putReceivedOnClipboard(String path) {
    if (!FileClipboard.supported) return;
    final now = DateTime.now();
    final last = _lastReceived;
    if (last == null || now.difference(last) > const Duration(seconds: 5)) {
      _receivedBatch.clear();
    }
    _lastReceived = now;
    _receivedBatch.add(path);
    _receivedBatchTimer?.cancel();
    _receivedBatchTimer = Timer(_receivedBatchSettle, () async {
      if (!mounted) return;
      final seq = await FileClipboard.writeFiles(List.of(_receivedBatch));
      if (seq != null) {
        _ownFileSeq = seq;
        _fileSeq = seq;
      }
    });
  }

  Future<void> _offerLocalClipboard() async {
    if (_ended || !_sendsClipboard) return;
    final text = await RemoteClipboard.readText();
    if (text == null || text == _lastLocalClip || _ended) return;
    _lastLocalClip = text;
    _session.offerClipboardText(text: text);
  }

  bool get _sessionOpen =>
      _state == RdpConnectionState.connected || _state == RdpConnectionState.reconnecting;

  /// Android: the on-screen keyboard was closed with the back button (or
  /// otherwise by the system) — turn the keyboard button off to match.
  @override
  void didChangeMetrics() {
    if (!_softKeyboard) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_softKeyboard) return;
      final shown = View.of(context).viewInsets.bottom > 0;
      if (shown) {
        _softKeyboardSeen = true;
      } else if (_softKeyboardSeen) {
        _setSoftKeyboard(false);
      }
    });
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    switch (state) {
      case AppLifecycleState.resumed:
        _backgroundTimer?.cancel();
        _backgroundTimer = null;
        // A lock key may have been pressed in another app meanwhile.
        _locks.reset();
        if (_state == RdpConnectionState.connected) _offerLocalClipboard();
      case AppLifecycleState.paused:
      case AppLifecycleState.hidden:
        _armBackgroundTimer();
      case AppLifecycleState.inactive:
      case AppLifecycleState.detached:
        break;
    }
  }

  bool get _inBackground {
    final s = WidgetsBinding.instance.lifecycleState;
    return s == AppLifecycleState.paused || s == AppLifecycleState.hidden;
  }

  /// Android: end the session if the app stays in the background (decision 8).
  /// Also called when a connection completes while the app is already in the
  /// background, so such a session is never left open without a time limit.
  void _armBackgroundTimer() {
    if (!SessionService.isAndroid || !_sessionOpen || _ended) return;
    _backgroundTimer ??= Timer(SessionService.backgroundGrace, () {
      if (!_ended) _session.disconnectInBackground();
    });
  }

  Future<void> _start() async {
    rust_log.sessionLogClear(); // fresh log for each connection attempt
    SessionService.keepScreenOn(this, on: true);
    final pinsPath = widget.pinsPath;
    if (_isAndroid) {
      unawaited(_noteConnection());
      _connectionTimer ??= Timer.periodic(const Duration(seconds: 30), (_) => _noteConnection());
    }
    if (widget.profile.quality == PictureQuality.video) {
      _colours = await VideoColours.load();
    }
    if (!mounted) return;
    final (w, h) = desktopSizeFor(View.of(context).physicalSize, phoneOrTablet: _isAndroid);
    // Clipboard is text-only and off for VNC; the method decides.
    final clipboard =
        widget.profile.method.supportsClipboard ? widget.profile.clipboardMode : ClipboardMode.off;
    // Files the remote sends land in a "Received" folder beside the app data.
    // Empty turns file receiving off (when the clipboard is off).
    final downloadDir = clipboard == ClipboardMode.off
        ? ''
        : '${File(pinsPath).parent.path}${Platform.pathSeparator}Received';
    _receiveDir = downloadDir;
    // Copy and paste is off for this connection: offer to turn it on right
    // here, since copying text or files would otherwise silently do nothing.
    // (The global Settings default only applies to new connections, so an
    // already-saved one like this can still be off even after that is
    // turned on — this button fixes THIS connection, with no settings menu.)
    if (clipboard == ClipboardMode.off && widget.profile.method.supportsClipboard) {
      _notice(SnackBar(
        duration: const Duration(seconds: 60),
        content: const Text(
          'Copy and paste is off for this connection. '
          'Right-click copy / Ctrl+C will not sync between devices.',
        ),
        action: widget.onClipboardModeChanged == null
            ? null
            : SnackBarAction(
                label: 'Turn on now',
                onPressed: () {
                  widget.onClipboardModeChanged?.call(ClipboardMode.both);
                  // (The list of received files may be open on top.)
                  final here = ModalRoute.of(context);
                  Navigator.of(context)
                    ..popUntil((r) => r == here)
                    ..pop(true);
                },
              ),
      ));
    }
    final vnc = widget.profile.method == ConnectionMethod.vnc;
    final stream = vnc
        ? (widget.useSavedPassword
            ? _session.startVncWithSavedPassword(
                connectionId: widget.profile.id,
                host: widget.profile.host,
                port: widget.profile.port,
                idleMinutes: widget.idleMinutes,
              )
            : _session.startVnc(
                host: widget.profile.host,
                port: widget.profile.port,
                password: widget.password ?? '',
                idleMinutes: widget.idleMinutes,
              ))
        : widget.useSavedPassword
        ? _session.startWithSavedPassword(
            connectionId: widget.profile.id,
            host: widget.profile.host,
            port: widget.profile.port,
            username: widget.profile.username,
            width: w,
            height: h,
            pinsPath: pinsPath,
            clipboardDirection: clipboard,
            downloadDir: downloadDir,
            idleMinutes: widget.idleMinutes,
            quality: widget.profile.quality,
            shareScreen: widget.profile.method == ConnectionMethod.shareScreen,
            authCode: widget.authCode,
            chipColours: _colours != null,
          )
        : _session.start(
            host: widget.profile.host,
            port: widget.profile.port,
            username: widget.profile.username,
            password: widget.password ?? '',
            width: w,
            height: h,
            pinsPath: pinsPath,
            clipboardDirection: clipboard,
            downloadDir: downloadDir,
            idleMinutes: widget.idleMinutes,
            quality: widget.profile.quality,
            shareScreen: widget.profile.method == ConnectionMethod.shareScreen,
            authCode: widget.authCode,
            chipColours: _colours != null,
          );
    _sub = stream.listen(_onUpdate, onError: (_) => _onEnded(null));
    if (_soundOn) _session.setSound(play: true); // it starts once it is offered
  }

  void _onUpdate(SessionUpdate u) {
    switch (u.kind) {
      case UpdateKind.status when u.label == null && u.text != null:
        // "Smooth" level status line; the connection state is unchanged.
        setState(() => _videoNote = u.text);
      case UpdateKind.status:
        setState(() {
          _statusLabel = u.label ?? '';
          _state = u.connected
              ? RdpConnectionState.connected
              : (_statusLabel.startsWith('Check')
                  ? RdpConnectionState.checkIdentity
                  : RdpConnectionState.connecting);
          _watching = false; // else it is told next
          _soundOffered = false; // the same
        });
        if (u.connected) {
          _tookIt = _takes;
          if (_isAndroid) {
            _diag('connected');
          } else {
            String on(bool v) => v ? 'on' : 'off';
            String show(LockKeysState? l) =>
                l == null ? 'not readable' : 'Caps ${on(l.caps)}, Num ${on(l.num)}, Scroll ${on(l.scroll)}';
            _diag('connected; lock keys here: Windows says ${show(readWindowsLockKeys())}, '
                'Flutter says ${show(LockKeysState.from(HardwareKeyboard.instance.lockModesEnabled))}');
          }
          _wasConnected = true;
          _locks.reset(); // new (or reconnected) session: sync before the first key
          _remotePointer.reset();
          _connectedAt ??= DateTime.now();
          _perSecondTimer ??= Timer.periodic(const Duration(seconds: 1), (_) {
            _perSecond.value = _shownNow;
            _shownNow = 0;
          });
          if (!_serviceStarted) {
            _serviceStarted = true;
            SessionService.start();
          }
          if (_inBackground) _armBackgroundTimer();
          _refocus();
          _startClipboardSync();
        }
      case UpdateKind.certificateApproval:
        _askApproval(u.fingerprint ?? '');
      case UpdateKind.inUse:
        _askTakeOver(mayWatch: u.label != 'no-watching', declined: u.label == 'declined');
      case UpdateKind.controlAsked:
        if (u.label == 'over') {
          _closeControlQuestion();
        } else {
          _askGiveControl();
        }
      case UpdateKind.watching:
        if (_watching) return;
        _clipTimer?.cancel();
        _heldModifiers.clear();
        _dragging = false;
        _setSoftKeyboard(false);
        setState(() {
          _builtInKeyboard = false;
          _watching = true;
        });
        _watchTold = null;
        if (_tookIt) {
          _takes = _tookIt = false;
          _notice(_declined
              ? const SnackBar(
                  key: Key('control-declined'),
                  content: Text('The other device kept control (its user said no or did not '
                      'answer). You are still watching.'),
                  duration: Duration(seconds: 8),
                )
              : const SnackBar(
                  key: Key('no-control'),
                  content: Text('Taking control was not possible, you are still watching. '
                      'The shared computer needs the newest Cipher Desk: press Update there.'),
                  duration: Duration(seconds: 8),
                ));
        } else {
          _onlyWatching(null);
        }
      case UpdateKind.soundOffered:
        setState(() => _soundOffered = u.connected);
      case UpdateKind.certificateChanged:
        setState(() => _changedFingerprints = (u.pinned ?? '', u.fingerprint ?? ''));
      case UpdateKind.resized:
        setState(() {
          _width = u.width;
          _height = u.height;
          // The whole new screen follows as one part.
          _pending.clear();
          _morePartsFollow = false;
        });
      case UpdateKind.frame:
        _applyFrame(u);
      case UpdateKind.videoFrame:
        _applyFrame(u, colours: _colours);
      case UpdateKind.pointer:
        _onPointer(u);
      case UpdateKind.pointerAt:
        _onPointerAt(u.x, u.y);
      case UpdateKind.ended:
        _onEnded(u.error);
      case UpdateKind.remoteClipboard:
        final text = u.text;
        if (text != null && text.isNotEmpty) {
          _lastLocalClip = text; // don't send it straight back
          RemoteClipboard.setText(text);
        }
      case UpdateKind.reconnecting:
        // The network dropped; Rust is reconnecting (F13). Input is ignored meanwhile.
        // The new session starts with no keys held.
        _clipTimer?.cancel();
        if (_tookIt) _takes = _tookIt = false;
        _declined = u.text == 'declined';
        _closeControlQuestion();
        setState(() {
          _heldModifiers.clear();
          _state = RdpConnectionState.reconnecting;
          _statusLabel = u.label ?? RdpConnectionState.reconnecting.label;
        });
      case UpdateKind.remoteClipboardTooLarge:
        if (!mounted) return;
        _notice(const SnackBar(
          content: Text('Text copied on the remote computer was larger than 1 MB and was not copied.'),
        ));
      case UpdateKind.filesIncoming:
        if (!mounted) return;
        if (u.label == 'send-progress') {
          final stopped = _sendCancelledAt;
          if (stopped != null && DateTime.now().difference(stopped) < const Duration(seconds: 3)) {
            return;
          }
          _sendWatch?.cancel();
          final finished = u.x >= 100;
          setState(() {
            _transferSending = true;
            _transferProgress = finished ? null : u.x / 100;
            _transferText = u.text ?? '';
          });
          if (finished) {
            _notice(SnackBar(
              content: Text('Sent to the remote computer${u.text == null ? '' : ' (${u.text})'}.'),
              duration: const Duration(seconds: 4),
            ));
          } else {
            _sendWatch = Timer(const Duration(seconds: 15), () {
              if (mounted && _transferSending) setState(() => _transferProgress = null);
            });
          }
          return;
        }
        if (u.label == 'progress') {
          setState(() {
            _transferSending = false;
            _transferProgress = u.x >= 100 ? null : u.x / 100;
            _transferText = u.text ?? '';
          });
          return;
        }
        _sendWatch?.cancel();
        setState(() {
          _transferSending = false;
          _transferProgress = 0;
          _transferText = u.text ?? '';
        });
        _notice(SnackBar(
          content: Text('Receiving ${u.text ?? 'files'} from the remote computer…'),
          duration: const Duration(seconds: 6),
        ));
      case UpdateKind.fileReceived:
        if (!mounted) return;
        if (_transferProgress != null) setState(() => _transferProgress = null);
        final name = u.text ?? 'a file';
        final path = u.label;
        if (path != null && path.isNotEmpty) {
          if (ReceivedFiles.supported) {
            unawaited(_moveToDownloads(path, name));
            return;
          }
          _noteReceived(name, path);
          _putReceivedOnClipboard(path);
        }
        _notice(SnackBar(
          duration: const Duration(seconds: 10),
          content: Text(FileClipboard.supported
              ? 'Received "$name" — press Ctrl+V in any folder to place it there.'
              : 'Received "$name" into: $_receiveDir'),
        ));
      case UpdateKind.olderHost:
        if (!mounted || _olderHostTold) return;
        _olderHostTold = true; // not again after an automatic reconnect
        final version = u.text == null ? '' : ' (${u.text})';
        _notice(SnackBar(
          key: const Key('older-host'),
          content: Text('The shared computer has an older Cipher Desk$version than this device. '
              'Some things may not work yet. Update it when you are next to it.'),
          duration: const Duration(seconds: 10),
          showCloseIcon: true,
        ));
      case UpdateKind.filesCancelled:
        if (!mounted) return;
        setState(() => _transferProgress = null);
        _notice(const SnackBar(content: Text('Copy cancelled.')));
    }
  }

  /// Shows a short message at the bottom. A new message replaces the one on
  /// screen instead of queueing behind it, so a burst of transfers does not
  /// leave old notices playing for minutes afterwards.
  void _notice(SnackBar bar) {
    final messenger = ScaffoldMessenger.of(context);
    messenger.clearSnackBars();
    messenger.showSnackBar(bar);
  }

  /// Picks local files and sends them to the remote computer.
  Future<void> _sendFiles() async {
    final files = await openFiles();
    if (files.isEmpty) return;
    _session.sendFiles(paths: files.map((f) => f.path).toList());
    if (!mounted) return;
    final many = files.length > 1;
    _notice(SnackBar(
      duration: const Duration(seconds: 10),
      content: Text(many
          ? '${files.length} files ready — press Ctrl+V in a folder on the remote computer to paste them there.'
          : '"${files.first.name}" ready — press Ctrl+V in a folder on the remote computer to paste it there.'),
    ));
  }

  (String, String)? _changedFingerprints;

  /// [colours] for a video picture still in its own colours.
  void _applyFrame(SessionUpdate u, {VideoColours? colours}) {
    _morePartsFollow = u.more;
    if (_width == 0 || _height == 0) return;
    final patch = _Patch(u.x, u.y, u.width, u.height, u.rgba, colours);
    if (u.width > 0 && u.height > 0 && patch.complete) {
      // A part that covers the whole screen replaces everything before it.
      if (patch.covers(_width, _height)) _pending.clear();
      _pending.add(patch);
    }
    if (_morePartsFollow || _pending.isEmpty) return;
    _screenStats.arrived(DateTime.now());
    _decode();
  }

  /// Puts the changed parts on screen, one batch at a time: each part goes to
  /// the graphics chip as received, and the graphics chip draws them over the
  /// picture already shown, in the order they came.
  void _decode() {
    if (_decoding || _morePartsFollow || _pending.isEmpty) return;
    _decoding = true;
    final width = _width;
    final height = _height;
    final parts = List<_Patch>.of(_pending);
    _pending.clear();
    final started = Stopwatch()..start();
    final base = _image;
    final fresh = base == null || base.width != width || base.height != height;
    final whole = fresh || parts.any((p) => p.covers(width, height));
    Future.wait(parts.map((p) => p.decode())).then((images) {
      if (!mounted || width != _width || height != _height || !identical(_image, base)) {
        // The screen changed size meanwhile: the new whole screen follows.
        for (final img in images) {
          img.dispose();
        }
        _decoding = false;
        if (mounted) _decode();
        return;
      }
      final recorder = ui.PictureRecorder();
      final canvas = Canvas(recorder);
      final paint = Paint()
        ..blendMode = BlendMode.src
        ..filterQuality = FilterQuality.none;
      if (fresh) {
        canvas.drawRect(
          Rect.fromLTWH(0, 0, width.toDouble(), height.toDouble()),
          Paint()..color = const Color(0xFF000000),
        );
      } else if (!parts.first.covers(width, height)) {
        canvas.drawImage(base, Offset.zero, paint);
      }
      for (var i = 0; i < parts.length; i++) {
        parts[i].draw(canvas, images[i], paint);
      }
      final picture = recorder.endRecording();
      final img = picture.toImageSync(width, height);
      picture.dispose();
      for (final i in images) {
        i.dispose();
      }
      _show(img, started, whole: whole);
    }, onError: (Object _) {
      _decoding = false;
      if (mounted) _decode();
    });
  }

  /// Shows [img] (the newest picture) and sends what changed meanwhile.
  void _show(ui.Image img, Stopwatch started, {required bool whole}) {
    _decoding = false;
    if (!mounted) {
      img.dispose();
      return;
    }
    _screenStats.shown(DateTime.now(), started.elapsed, whole: whole);
    _shownNow++;
    _noteScreen();
    final old = _image;
    setState(() => _image = img);
    old?.dispose();
    _decode();
  }

  void _onEnded(ErrorInfo? error) {
    if (_immersive) _setImmersive(false);
    _heldModifiers.clear();
    _clipTimer?.cancel();
    _backgroundTimer?.cancel();
    _perSecondTimer?.cancel();
    if (_serviceStarted) SessionService.stop();
    SessionService.keepScreenOn(this, on: false);
    _closeControlQuestion();
    if (_ended) return;
    widget.onOutcome?.call(error?.id ?? (_wasConnected ? 'connected' : 'cancelled'));
    final hint = _trackLockout(error);
    setState(() {
      _lockoutHint = hint;
      _ended = true;
      _softKeyboard = false;
      _builtInKeyboard = false;
      _error = error;
      _state = error == null ? RdpConnectionState.disconnected : RdpConnectionState.failed;
      _statusLabel = _state.label;
    });
    // Two-step verification: ask for the authenticator code at once.
    if (error?.id == 'CodeNeeded' && widget.onAuthCode != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _askCode());
    }
  }

  /// Share screen computers refuse a device for a while after too many wrong
  /// passwords. Keeps count on this side and returns what to tell the user:
  /// how long the computer will refuse this device, or how many tries are
  /// left. `null` when there is nothing to say.
  String? _trackLockout(ErrorInfo? error) {
    final p = widget.profile;
    if (p.method != ConnectionMethod.shareScreen) return null;
    // "Ask to connect" goes to a door of its own (home_screen.dart `_ask`).
    if (p.username == 'ask' && (error?.id == 'HostRefused' || error?.id == 'Timeout')) {
      return 'That computer probably doesn\'t offer "Ask to connect". It works only where always-on '
          'sharing runs, with "Ask to connect" turned on there. Connect with the password instead.';
    }
    final key = LockoutTracker.keyFor(p.host, p.port);
    final started = _connectedAt;
    if (started != null) {
      lockoutTracker.sessionEnded(key, DateTime.now().difference(started));
    }
    if (error?.id == 'WrongCredentials') lockoutTracker.wrongPassword(key);
    if (error == null) return null;
    final until = lockoutTracker.lockedUntil(key);
    if (until != null) {
      final minutes = lockoutTracker.minutesLeft(key) ?? LockoutTracker.lockout.inMinutes;
      final at = '${until.hour.toString().padLeft(2, '0')}:'
          '${until.minute.toString().padLeft(2, '0')}';
      return 'Too many wrong passwords from this device. That computer refuses it '
          'for about $minutes more minute${minutes == 1 ? '' : 's'} (until $at). '
          'The person at that computer can let it try again now: right-click the '
          'Cipher Desk icon in the taskbar and choose Unblock.';
    }
    if (error.id == 'WrongCredentials') {
      final left = lockoutTracker.triesLeft(key);
      if (left <= 2) {
        return '$left more wrong password${left == 1 ? '' : 's'} and that computer '
            'refuses this device for ${LockoutTracker.lockout.inMinutes} minutes.';
      }
    }
    return null;
  }

  /// Exports the in-memory session log so the user can share it.
  /// Android: share sheet.  Windows/Linux: file-save dialog → Desktop.
  Future<void> _reportProblem() async {
    if (!mounted) return;
    // The app's own version, from the build summary ("Cipher Desk 1.1.0 …"),
    // so it never goes out of date.
    final version = RegExp(r'\d+\.\d+\.\d+(-t\d+)?').firstMatch(coreSummary())?.group(0) ?? 'unknown';
    var content = rust_log.sessionLogExport(appVersion: version);
    // Why the last attempt was blocked, as the viewer showed it (only what the
    // viewer already knows; nothing extra from the host).
    final hint = _lockoutHint;
    if (hint != null) {
      if (!content.endsWith('\n')) content += '\n';
      content += 'Viewer: $hint\n';
    }
    if (_connection.lines.isNotEmpty) {
      if (!content.endsWith('\n')) content += '\n';
      content += '\nConnection of this device (UTC):\n';
      content += '${_connection.lines.join('\n')}\n';
    }
    if (_diagLines.isNotEmpty) {
      if (!content.endsWith('\n')) content += '\n';
      if (_remotePointer.look != PointerLook.unknown) {
        content += '\nMouse pointer: ${RemoteShapeCursor.note}\n';
      }
      content += '\nTouch, mouse and lock keys on this device (newest last):\n';
      content += '${_diagLines.join('\n')}\n';
    }
    _noteScreen(early: true);
    if (_screenLines.isNotEmpty) {
      if (!content.endsWith('\n')) content += '\n';
      content += '\nVideo colours are made by: ${VideoColours.note}\n';
      content += '\nScreen on this device (UTC, every minute while pictures change):\n';
      content += '${_screenLines.join('\n')}\n';
    }
    final fileName = 'cipher-desk-log-${DateTime.now().millisecondsSinceEpoch}.txt';

    if (_isAndroid) {
      // Write to a temp file, then hand off to the OS share sheet.
      final tmp = await getTemporaryDirectory();
      final file = File('${tmp.path}/$fileName');
      await file.writeAsString(content);
      await Share.shareXFiles(
        [XFile(file.path, mimeType: 'text/plain')],
        subject: 'Cipher Desk connection log',
      );
    } else {
      // Desktop: file-save dialog.
      final location = await getSaveLocation(
        suggestedName: fileName,
        acceptedTypeGroups: [
          const XTypeGroup(label: 'Text files', extensions: ['txt']),
        ],
      );
      if (location == null || !mounted) return;
      final file = File(location.path);
      await file.writeAsString(content);
      if (!mounted) return;
      _notice(
        SnackBar(content: Text('Log saved to ${location.path}')),
      );
    }
  }

  /// Asks for the 6-digit authenticator code, then connects again with it.
  Future<void> _askCode() async {
    if (!mounted) return;
    final code = await showDialog<String>(
      context: context,
      builder: (_) => const _CodeDialog(),
    );
    if (code == null || !mounted) return;
    widget.onAuthCode?.call(code);
    Navigator.of(context).pop(true);
  }

  Future<void> _askApproval(String fingerprint) async {
    final approve = await showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (ctx) => AlertDialog(
        icon: const Icon(Icons.verified_user_outlined),
        title: const Text('Check this computer\'s identity'),
        content: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text('This is the first connection to ${widget.profile.displayName}. '
                  'Compare this certificate fingerprint with the one shown on that computer. '
                  'Only trust it if they match. Nothing has been sent to the computer yet.'),
              const SizedBox(height: 12),
              SelectableText(
                fingerprint,
                key: const Key('certificate-fingerprint'),
                style: const TextStyle(fontFamily: 'monospace', fontSize: 13),
              ),
            ],
          ),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Cancel')),
          FilledButton(
            key: const Key('button-trust'),
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('They match — trust'),
          ),
        ],
      ),
    );
    _session.approveCertificate(approve: approve ?? false);
  }

  /// Another device is connected to the shared computer. [mayWatch]: false
  /// when that was tried and isn't possible. [declined]: its user was asked,
  /// and kept control.
  Future<void> _askTakeOver({required bool mayWatch, bool declined = false}) async {
    if (!mounted) return;
    final choice = await showDialog<_InUseChoice>(
      context: context,
      barrierDismissible: false,
      builder: (ctx) => AlertDialog(
        icon: const Icon(Icons.devices_other_outlined),
        title: const Text('Computer in use'),
        content: Text(mayWatch
            ? '${declined ? 'The other device kept control: its user said no or did not answer.' : '${widget.profile.displayName} is in use by another device.'}\n\n'
                'Watch: you only see the screen, and that device stays in control.\n\n'
                'Take over: that device is disconnected.'
            : 'Watching is not possible now: another device is watching already, or '
                '${widget.profile.displayName} has an older Cipher Desk.\n\n'
                'Take over: the device in control is disconnected.'),
        actions: [
          TextButton(
            key: const Key('button-no-take-over'),
            onPressed: () => Navigator.pop(ctx, _InUseChoice.cancel),
            child: const Text('Cancel'),
          ),
          if (mayWatch)
            FilledButton.tonal(
              key: const Key('button-watch'),
              onPressed: () => Navigator.pop(ctx, _InUseChoice.watch),
              child: const Text('Watch'),
            ),
          FilledButton(
            key: const Key('button-take-over'),
            onPressed: () => Navigator.pop(ctx, _InUseChoice.takeOver),
            child: const Text('Take over'),
          ),
        ],
      ),
    );
    if (choice == _InUseChoice.watch) {
      _session.watch();
    } else {
      _session.approveCertificate(approve: choice == _InUseChoice.takeOver);
    }
  }

  /// The question whether another device may take control, while it is open.
  BuildContext? _controlQuestion;

  void _closeControlQuestion() {
    final open = _controlQuestion;
    _controlQuestion = null;
    // (Not while it slides out already: that would close this page.)
    if (open == null || !open.mounted || ModalRoute.of(open)?.isCurrent != true) return;
    Navigator.pop(open);
  }

  /// Another device wants to take control. No answer within 30 seconds is a
  /// no (the shared computer counts them).
  Future<void> _askGiveControl() async {
    if (!mounted || _controlQuestion != null) return;
    final yes = await showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (ctx) {
        _controlQuestion = ctx;
        return AlertDialog(
          icon: const Icon(Icons.mouse_outlined),
          title: const Text('Give control?'),
          content: TweenAnimationBuilder<double>(
            tween: Tween(begin: 30, end: 0),
            duration: const Duration(seconds: 30),
            onEnd: _closeControlQuestion,
            builder: (_, left, __) => Text(
              'Another device wants to control ${widget.profile.displayName}.\n\n'
              'Yes: it gets the mouse and keyboard, and you go on watching if it was watching.\n\n'
              'No answer in ${left.ceil()} seconds means No.',
            ),
          ),
          actions: [
            TextButton(
              key: const Key('button-keep-control'),
              onPressed: () => Navigator.pop(ctx, false),
              child: const Text('No'),
            ),
            FilledButton(
              key: const Key('button-give-control'),
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Yes'),
            ),
          ],
        );
      },
    );
    _controlQuestion = null;
    if (yes != null) _session.approveCertificate(approve: yes);
    if (mounted) _refocus();
  }

  /// After a certificate change: the user has checked the new fingerprint on
  /// the computer itself and wants to trust it.
  Future<void> _retrust() async {
    final changed = _changedFingerprints;
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        icon: const Icon(Icons.gpp_maybe_outlined),
        title: const Text('Trust the new certificate?'),
        content: const Text('Only do this if you know why the certificate changed (for example, '
            'Windows was reinstalled) and you have compared the new fingerprint with the one shown '
            'on the computer itself. Otherwise someone may be intercepting the connection.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Cancel')),
          FilledButton(
            key: const Key('button-retrust-confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('I checked — reconnect'),
          ),
        ],
      ),
    );
    if (ok != true || changed == null || !mounted) return;
    // Forget the old fingerprint; reconnecting shows the first-connection check again.
    forgetCertificate(pinsPath: widget.pinsPath, host: widget.profile.host, port: widget.profile.port);
    Navigator.of(context).pop(true);
  }

  @override
  void dispose() {
    if (_immersive) AppWindow.setFullScreen(false);
    SecureWindow.setViewing(false);
    WidgetsBinding.instance.removeObserver(this);
    WidgetsBinding.instance.removeTimingsCallback(_onFrameTimings);
    _clipTimer?.cancel();
    _connectionTimer?.cancel();
    _backgroundTimer?.cancel();
    _receivedBatchTimer?.cancel();
    _perSecondTimer?.cancel();
    _perSecond.dispose();
    _sendWatch?.cancel();
    _spotTimer?.cancel();
    RemoteShapeCursor.onScreenSpeed(null);
    if (_serviceStarted) SessionService.stop();
    SessionService.keepScreenOn(this, on: false);
    if (!_ended) {
      // Leaving the screen ends the session; record it before the stream is cancelled.
      // Deferred: listeners must not rebuild widgets while the tree is locked.
      final report = widget.onOutcome;
      final outcome = _wasConnected ? 'connected' : 'cancelled';
      if (report != null) Future.microtask(() => report(outcome));
      _releaseModifiers();
      _session.disconnect();
    }
    _sub?.cancel();
    _image?.dispose();
    _pointerImage?.dispose();
    _mouseAt.dispose();
    _placeCame.dispose();
    _focus.dispose();
    _kbFocus.dispose();
    _kbText.dispose();
    super.dispose();
  }

  /// Whether to offer "Reconnect" comes from the Rust error catalogue.
  bool get _canReconnect => _error?.canReconnect ?? false;

  // ---------------------------------------------------------------- input

  static const maxZoom = 4.0;

  /// Scale with zoom 1 = whole desktop visible (like BoxFit.contain).
  double _baseScale(Size box) {
    if (_width == 0 || _height == 0) return 0.0;
    final fit = math.min(box.width / _width, box.height / _height);
    return switch (_view) {
      // One remote pixel per screen pixel.
      _ViewMode.original => 1 / _dpr,
      // The whole screen, but never enlarged (enlarging only blurs it).
      _ViewMode.shrink => math.min(fit, 1 / _dpr),
      _ViewMode.fit || _ViewMode.stretch => fit,
    };
  }

  double _scale(Size box) => _baseScale(box) * _zoom;

  Offset _centred(Size box, double s) =>
      Offset((box.width - _width * s) / 2, (box.height - _height * s) / 2);

  /// Top-left of the remote desktop in view coordinates.
  Offset _origin(Size box) => _centred(box, _scale(box)) + _pan;

  // Per-axis scale and origin, so "stretch" can fill the window on each axis
  // independently. In fit mode both axes share the aspect-correct scale.
  bool get _stretch => _view == _ViewMode.stretch;
  double _sx(Size box) => _stretch && _width != 0 ? box.width / _width : _scale(box);
  double _sy(Size box) => _stretch && _height != 0 ? box.height / _height : _scale(box);
  Offset _origin2(Size box) {
    if (_stretch) return Offset.zero;
    final o = _origin(box);
    // On whole screen pixels, so 1:1 pixels stay sharp.
    return Offset((o.dx * _dpr).roundToDouble() / _dpr, (o.dy * _dpr).roundToDouble() / _dpr);
  }

  /// "Original size" with a remote screen larger than the window: the view
  /// follows the mouse, so moving it towards an edge shows that part.
  void _followMouse(Offset local, Size box) {
    if (_view != _ViewMode.original || _zoom != 1) return;
    final s = _scale(box);
    double axis(double pointer, double view, double content, double centred) {
      if (content <= view) return 0;
      final f = (pointer / view).clamp(0.0, 1.0);
      return -f * (content - view) - centred;
    }

    final c = _centred(box, s);
    final pan = Offset(
      axis(local.dx, box.width, _width * s, c.dx),
      axis(local.dy, box.height, _height * s, c.dy),
    );
    if ((pan - _pan).distance >= 0.5) setState(() => _pan = pan);
  }

  /// Keeps the zoomed desktop covering the view (no empty margins when zoomed in).
  Offset _clampPan(Size box, double s, Offset pan) {
    final c = _centred(box, s);
    double axis(double centred, double p, double content, double view) {
      if (content <= view) return 0;
      final o = (centred + p).clamp(view - content, 0.0);
      return o - centred;
    }

    return Offset(
      axis(c.dx, pan.dx, _width * s, box.width),
      axis(c.dy, pan.dy, _height * s, box.height),
    );
  }

  /// Converts a position in the view to remote-desktop coordinates.
  (int, int)? _toRemote(Offset local, Size box) {
    final sx = _sx(box);
    final sy = _sy(box);
    if (sx <= 0 || sy <= 0) return null;
    final o = _origin2(box);
    final x = ((local.dx - o.dx) / sx).round().clamp(0, _width - 1);
    final y = ((local.dy - o.dy) / sy).round().clamp(0, _height - 1);
    return (x, y);
  }

  void _onScaleStart(ScaleStartDetails d, Size box) {
    _startZoom = _zoom;
    _startFocal = d.localFocalPoint;
    _startOrigin = _origin(box);
    _dragging = false;
    if (d.pointerCount >= 2) _pinched = true;
    _taps.reset();
    if (d.pointerCount == 1 && !_pinched && !_watching) {
      final p = _toRemote(d.localFocalPoint, box);
      if (p != null) {
        _diag('drag started at ${p.$1},${p.$2}');
        _session.mouseButton(x: p.$1, y: p.$2, button: 0, down: true);
        _pointerMoved(p, mouse: false);
        _dragging = true;
      }
    }
  }

  void _onScaleUpdate(ScaleUpdateDetails d, Size box) {
    if (d.pointerCount >= 2) {
      _pinched = true;
      if (_dragging) _endDrag(box, d.localFocalPoint);
      if (_twoFinger == _TwoFinger.undecided) {
        _scrollRest += d.focalPointDelta.dy;
        if (_watching || (d.scale - 1).abs() > 0.08) {
          _twoFinger = _TwoFinger.zoom;
          // Zoom from here, so the view does not jump.
          _startZoom = _zoom;
          _startFocal = d.localFocalPoint;
          _startOrigin = _origin(box);
          _pinchScaleAtStart = d.scale;
        } else if (_scrollRest.abs() > 16) {
          _twoFinger = _TwoFinger.scroll;
          _scrollRest = 0;
          return;
        } else {
          return;
        }
      }
      if (_twoFinger == _TwoFinger.scroll) {
        // Two-finger scroll: fingers up = page moves up, like scrolling on a phone.
        _scrollRest += d.focalPointDelta.dy;
        const step = 40.0; // finger movement per wheel notch
        while (_scrollRest.abs() >= step) {
          final up = _scrollRest > 0;
          _session.wheel(vertical: true, delta: up ? 120 : -120);
          _scrollRest += up ? -step : step;
        }
        return;
      }
      // Pinch: zoom and move the view; nothing is sent to the remote computer.
      final base = _baseScale(box);
      if (base <= 0) return;
      final zoom = (_startZoom * d.scale / _pinchScaleAtStart).clamp(1.0, maxZoom);
      final s = base * zoom;
      // Keep the desktop point that was under the fingers under them.
      final remotePt = (_startFocal - _startOrigin) / (base * _startZoom);
      final origin = d.localFocalPoint - remotePt * s;
      setState(() {
        _zoom = zoom;
        _pan = _clampPan(box, s, origin - _centred(box, s));
      });
      return;
    }
    if (_pinched) return; // finishing a pinch with one finger still down
    if (_dragging) {
      final p = _toRemote(d.localFocalPoint, box);
      if (p != null) {
        _session.mouseMove(x: p.$1, y: p.$2);
        _pointerMoved(p, mouse: false);
      }
    }
  }

  void _endDrag(Size box, Offset at) {
    _dragging = false;
    final p = _toRemote(at, box);
    if (p != null) {
      _session.mouseButton(x: p.$1, y: p.$2, button: 0, down: false);
      _pointerMoved(p, mouse: false);
    }
  }

  Offset _lastFocal = Offset.zero;

  void _touchEnded(PointerEvent e) {
    if (!_touchKinds.contains(e.kind)) return;
    if (_touches > 0) _touches--;
    if (_touches == 0) {
      _pinched = false;
      _twoFinger = _TwoFinger.undecided;
      _scrollRest = 0;
    }
  }

  void _resetZoom() => setState(() {
        _zoom = 1;
        _pan = Offset.zero;
      });

  int _buttonFor(int buttons) {
    if (buttons & kSecondaryMouseButton != 0) return 1;
    if (buttons & kMiddleMouseButton != 0) return 2;
    return 0;
  }

  int _lastButtons = 0;

  /// Mouse input (touch and pen are handled by the gesture detector, which only
  /// accepts those, so a mouse click is never sent twice).
  void _pointer(PointerEvent e, Size box, {bool? down}) {
    if (_touchKinds.contains(e.kind)) return;
    if (down == null) _followMouse(e.localPosition, box);
    final p = _toRemote(e.localPosition, box);
    if (p == null) return;
    if (_watching) {
      if (down == true) _onlyWatching(p);
      return;
    }
    if (down == null) {
      _session.mouseMove(x: p.$1, y: p.$2);
    } else if (down) {
      _lastButtons = e.buttons;
      _session.mouseButton(x: p.$1, y: p.$2, button: _buttonFor(e.buttons), down: true);
    } else {
      _session.mouseButton(x: p.$1, y: p.$2, button: _buttonFor(_lastButtons), down: false);
    }
    _pointerMoved(p, mouse: true);
    _mouseAt.value = RemoteShapeCursor.supported ? null : e.localPosition;
  }

  void _touchClick(Offset local, Size box, int button) {
    var p = _toRemote(local, box);
    if (p == null) return;
    if (_watching) return _onlyWatching(p);
    if (button == 0) {
      final t = _taps.place(
        localX: local.dx,
        localY: local.dy,
        x: p.$1,
        y: p.$2,
        now: _clock.elapsed,
      );
      p = (t.x, t.y);
      final since = t.sinceLast == null ? '' : ' +${t.sinceLast!.inMilliseconds} ms';
      _diag('tap at ${t.x},${t.y}$since${t.snapped ? ' (same spot as last tap: double-click)' : ''}');
    } else {
      _taps.reset();
      _diag('long press: right-click at ${p.$1},${p.$2}');
    }
    _session.mouseButton(x: p.$1, y: p.$2, button: button, down: true);
    _session.mouseButton(x: p.$1, y: p.$2, button: button, down: false);
    _pointerMoved(p, mouse: false);
    // Show the exact spot the click went to (for the second tap of a
    // double-tap, the first tap's spot).
    _spot.clicked(p.$1, p.$2, _clock.elapsed, fingerDown: _touches > 0);
    _spotChanged();
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent e) {
    if (_ended) return KeyEventResult.ignored;
    final sc = scancodeFor(e.physicalKey);
    if (sc == null) return KeyEventResult.ignored;
    if (_watching) {
      if (e is KeyDownEvent) _onlyWatching(null);
      return KeyEventResult.handled;
    }
    final down = e is KeyDownEvent || e is KeyRepeatEvent;
    if (e is KeyDownEvent) _screenStats.keyDown(DateTime.now());
    var code = sc.code;
    var extended = sc.extended;
    if (!_isAndroid) {
      // Windows knows the real lock lights; Flutter's copy can be wrong there
      // until a lock key is pressed in the app.
      final flutterLocks = LockKeysState.from(HardwareKeyboard.instance.lockModesEnabled);
      final windowsLocks = readWindowsLockKeys();
      final locks = windowsLocks ?? flutterLocks;
      String on(bool v) => v ? 'on' : 'off';
      String show(LockKeysState l) => 'Caps ${on(l.caps)}, Num ${on(l.num)}, Scroll ${on(l.scroll)}';
      // Which source was used, and whether they disagreed (on/off only).
      String source() => windowsLocks == null
          ? ' [from Flutter; Windows not readable]'
          : windowsLocks == flutterLocks
              ? ''
              : ' [Windows; Flutter said ${show(flutterLocks)}]';
      final d = _locks.onKey(
        sc.code,
        extended: sc.extended,
        down: down,
        repeat: e is KeyRepeatEvent,
        current: locks,
      );
      final sync = d.sync;
      if (sync != null) {
        _session.syncLockKeys(capsLock: sync.caps, numLock: sync.num, scrollLock: sync.scroll);
        _diag('lock keys sent to the remote computer: ${show(sync)}${source()}');
      }
      if (!d.forward) return KeyEventResult.handled;
      if (isLockKey(sc.code, extended: sc.extended) && e is KeyDownEvent) {
        _diag('lock key pressed and sent (0x${sc.code.toRadixString(16)}); now ${show(locks)}${source()}');
      }
      // The number pad follows this computer's Num Lock, not the remote's.
      final k = _numpad.map(sc.code, extended: sc.extended, down: down, numLock: locks.num);
      if (k == null) return KeyEventResult.handled;
      code = k.code;
      extended = k.extended;
    }
    _session.key(scancode: code, extended: extended, down: down);
    return KeyEventResult.handled;
  }

  /// Gives keyboard focus back to the remote picture — or, while the
  /// on-screen keyboard is on, to its hidden text box so it stays open.
  void _refocus() {
    if (_softKeyboard && !_ended) {
      _kbFocus.requestFocus();
    } else {
      _focus.requestFocus();
    }
  }

  /// Shows or hides the device's on-screen keyboard (Android). It only ever
  /// opens from the keyboard button, never by itself.
  void _setSoftKeyboard(bool on) {
    if (_softKeyboard == on) return;
    _softKeyboardSeen = false;
    _kbText.value = const TextEditingValue(
      text: softKeyboardFiller,
      selection: TextSelection.collapsed(offset: softKeyboardFiller.length),
    );
    _kbLast = softKeyboardFiller;
    setState(() => _softKeyboard = on);
    // On: the hidden text box is built with autofocus, which opens the
    // keyboard. Off: it is removed, which closes the keyboard.
    if (!on) _focus.requestFocus();
  }

  /// The hidden text box behind the on-screen keyboard changed: send the
  /// difference to the remote computer as key presses and typed text.
  void _onSoftKeyboardText(String value) {
    if (_ended) return;
    for (final action in softKeyboardActions(_kbLast, value)) {
      final code = action.scancode;
      if (code != null) {
        _pressKey(code);
      } else if (_heldModifiers.isNotEmpty) {
        // Ctrl/Alt/Shift held on the key bar: send letters as keys so
        // shortcuts such as Ctrl+C work.
        for (final rune in action.text!.runes) {
          final ch = String.fromCharCode(rune);
          final sc = letterScancode(ch);
          if (sc != null) {
            _pressKey(sc);
          } else {
            _session.typeText(text: ch);
          }
        }
      } else {
        _session.typeText(text: action.text!);
      }
    }
    if (softKeyboardNeedsReset(value)) {
      _kbText.value = const TextEditingValue(
        text: softKeyboardFiller,
        selection: TextSelection.collapsed(offset: softKeyboardFiller.length),
      );
      _kbLast = softKeyboardFiller;
    } else {
      _kbLast = value;
    }
  }

  /// The hidden text box the on-screen keyboard types into. Keys from a
  /// physical keyboard still go through [_onKey] (and so are never typed
  /// twice); only what the on-screen keyboard types arrives as text.
  Widget _softKeyboardField() => Focus(
        onKeyEvent: _onKey,
        skipTraversal: true,
        child: IgnorePointer(
          child: Opacity(
            opacity: 0,
            child: TextField(
              key: const Key('soft-keyboard-input'),
              controller: _kbText,
              focusNode: _kbFocus,
              autofocus: true,
              keyboardType: TextInputType.multiline,
              maxLines: null,
              autocorrect: false,
              enableSuggestions: false,
              enableIMEPersonalizedLearning: false,
              textCapitalization: TextCapitalization.none,
              enableInteractiveSelection: false,
              showCursor: false,
              // Tapping the remote picture must not close the keyboard.
              onTapOutside: (_) {},
              onChanged: _onSoftKeyboardText,
            ),
          ),
        ),
      );

  /// The keyboard button: opens Cipher Desk's own keyboard; if any keyboard
  /// is open, closes it.
  Widget _softKeyboardButton() => IconButton(
        key: const Key('button-soft-keyboard'),
        tooltip: (_softKeyboard || _builtInKeyboard) ? 'Hide keyboard' : 'Show keyboard',
        isSelected: _softKeyboard || _builtInKeyboard,
        icon: const Icon(Icons.keyboard_alt_outlined),
        selectedIcon: const Icon(Icons.keyboard_hide_outlined),
        onPressed: () {
          if (_softKeyboard || _builtInKeyboard) {
            _closeBuiltInKeyboard();
            _setSoftKeyboard(false);
          } else {
            setState(() => _builtInKeyboard = true);
          }
        },
      );

  void _closeBuiltInKeyboard() {
    if (!_builtInKeyboard) return;
    // Nothing stays held on the remote computer once the keyboard is gone.
    _releaseModifiers();
    setState(() => _builtInKeyboard = false);
    _refocus();
  }

  Widget _builtInKeyboardPanel(Size bounds) => BuiltInKeyboard(
        bounds: bounds,
        held: _heldModifiers,
        onKeyDown: (k) => _session.key(scancode: k.scancode, extended: k.extended, down: true),
        onKeyUp: (k) {
          _session.key(scancode: k.scancode, extended: k.extended, down: false);
          // Like the Windows on-screen keyboard: Ctrl, Alt, Shift and Win
          // let go after the next ordinary key.
          // (Redrawn after this frame: a key can also be let go while the
          // keyboard itself is being removed.)
          if (_heldModifiers.isNotEmpty) {
            _releaseModifiers();
            WidgetsBinding.instance.addPostFrameCallback((_) {
              if (mounted) setState(() {});
            });
          }
        },
        onModifier: (k) => _toggleModifier(k.scancode),
        onClose: _closeBuiltInKeyboard,
        // Only phones and tablets have a device keyboard to switch to.
        onDeviceKeyboard: !_isAndroid
            ? null
            : () {
                _closeBuiltInKeyboard();
                _setSoftKeyboard(true);
              },
      );

  /// Ctrl, Alt and Shift from the key bar stay held until tapped again, so key
  /// combinations (Ctrl+C, Alt+Tab, Shift+F10) work on touch screens.
  final Set<int> _heldModifiers = {};

  void _toggleModifier(int code) {
    final down = !_heldModifiers.contains(code);
    setState(() => down ? _heldModifiers.add(code) : _heldModifiers.remove(code));
    _session.key(scancode: code, extended: isExtendedModifier(code), down: down);
    _refocus();
  }

  void _releaseModifiers() {
    for (final code in _heldModifiers) {
      _session.key(scancode: code, extended: isExtendedModifier(code), down: false);
    }
    _heldModifiers.clear();
  }

  void _pressKey(int code, {bool extended = false}) {
    _session.key(scancode: code, extended: extended, down: true);
    _session.key(scancode: code, extended: extended, down: false);
  }

  // ---------------------------------------------------------------- UI

  /// "Smooth" level: is video on, and on which graphics chip (full text on hover
  /// or long press).
  /// A phone held upright: little room in the top bar.
  bool get _narrow => MediaQuery.sizeOf(context).width < 600;

  /// The top bar's buttons, closer together on a phone. Otherwise they would
  /// cover the back arrow.
  List<Widget> _packed(List<Widget> actions) => !_narrow
      ? actions
      : [
          IconButtonTheme(
            data: const IconButtonThemeData(
              style: ButtonStyle(
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                visualDensity: VisualDensity.standard,
                minimumSize: WidgetStatePropertyAll(Size(40, 48)),
                padding: WidgetStatePropertyAll(EdgeInsets.zero),
              ),
            ),
            child: Row(mainAxisSize: MainAxisSize.min, children: actions),
          ),
        ];

  Widget _videoIndicator(String note) {
    final on = note.startsWith('Smooth: on');
    final starting = note.startsWith('Smooth: starting');
    // The numbers have room in the bar on tablets and computers; elsewhere a
    // tap shows them.
    final wide = MediaQuery.sizeOf(context).width >= 1100;
    return ValueListenableBuilder<int>(
      valueListenable: _perSecond,
      builder: (_, perSecond, _) {
        final now = '$_width × $_height, $perSecond pictures per second';
        return Tooltip(
          key: const Key('video-indicator'),
          message: on ? '$note\nNow: $now (fewer when little moves)' : note,
          triggerMode: TooltipTriggerMode.tap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 6),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(on ? Icons.videocam : Icons.videocam_off_outlined, size: 20),
                if (!_narrow) const SizedBox(width: 4),
                if (!_narrow) Text(on
                    ? (wide ? 'Smooth $_width × $_height, $perSecond/s' : 'Smooth')
                    : (starting ? 'Smooth…' : 'Smooth off')),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _remoteView() {
    final image = _image;
    if (image == null) {
      return Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const CircularProgressIndicator(),
            const SizedBox(height: 12),
            Text(_statusLabel),
          ],
        ),
      );
    }
    return LayoutBuilder(
      builder: (context, constraints) {
        final box = constraints.biggest;
        final view = Focus(
          focusNode: _focus,
          autofocus: true,
          onKeyEvent: _onKey,
          child: GestureDetector(
            supportedDevices: _touchKinds,
            onTapUp: (d) => _touchClick(d.localPosition, box, 0),
            onLongPressStart: (d) => _touchClick(d.localPosition, box, 1),
            onScaleStart: (d) {
              _lastFocal = d.localFocalPoint;
              _onScaleStart(d, box);
            },
            onScaleUpdate: (d) {
              _lastFocal = d.localFocalPoint;
              _onScaleUpdate(d, box);
            },
            onScaleEnd: (_) {
              if (_dragging) _endDrag(box, _lastFocal);
            },
            child: Listener(
              onPointerHover: (e) => _pointer(e, box),
              onPointerMove: (e) {
                _spotFromFinger(e, box);
                _pointer(e, box);
              },
              onPointerDown: (e) {
                _refocus();
                if (_touchKinds.contains(e.kind)) _touches++;
                _spotFromFinger(e, box);
                _pointer(e, box, down: true);
              },
              onPointerUp: (e) {
                _touchEnded(e);
                _spotLifted(e);
                _pointer(e, box, down: false);
              },
              onPointerCancel: (e) {
                _touchEnded(e);
                _spotLifted(e);
              },
              onPointerSignal: (e) {
                if (e is PointerScrollEvent && e.scrollDelta.dy != 0 && !_watching) {
                  _session.wheel(vertical: true, delta: e.scrollDelta.dy > 0 ? -120 : 120);
                }
              },
              child: MouseRegion(
                cursor: _mouseCursor(box),
                // Touches beside the picture go nowhere, as without this.
                hitTestBehavior: HitTestBehavior.deferToChild,
                onExit: (_) => _mouseAt.value = null,
                child: _state == RdpConnectionState.reconnecting
                  ? Stack(
                      fit: StackFit.expand,
                      children: [
                        _desktop(image, box),
                        // Blocks input while the connection is being restored.
                        AbsorbPointer(
                          child: ColoredBox(
                            color: Colors.black54,
                            child: Center(
                              child: Card(
                                child: Padding(
                                  padding: const EdgeInsets.all(16),
                                  child: Row(
                                    mainAxisSize: MainAxisSize.min,
                                    children: [
                                      const SizedBox(
                                        width: 20,
                                        height: 20,
                                        child: CircularProgressIndicator(strokeWidth: 2),
                                      ),
                                      const SizedBox(width: 12),
                                      Flexible(
                                        child: Text(_statusLabel, key: const Key('reconnecting-label')),
                                      ),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ),
                      ],
                    )
                  : _desktop(image, box),
              ),
            ),
          ),
        );
        // The copy progress sits above the picture, outside the input
        // listener, so tapping or dragging it never reaches the remote.
        if (_transferProgress == null) return view;
        return Stack(
          fit: StackFit.expand,
          children: [view, _transferOverlay(box)],
        );
      },
    );
  }

  static const _transferStart = Offset(8, 8);

  /// Keeps the progress box (or chip) at least partly on screen.
  Offset _clampTransfer(Offset at, Size box) => Offset(
        at.dx.clamp(0.0, math.max(0.0, box.width - 90)),
        at.dy.clamp(0.0, math.max(0.0, box.height - 44)),
      );

  void _cancelTransfer() {
    if (_transferSending) _sendCancelledAt = DateTime.now();
    _sendWatch?.cancel();
    _session.cancelIncomingFiles();
    setState(() => _transferProgress = null);
  }

  /// The copy progress: a small see-through box that can be dragged anywhere,
  /// or folded into a smaller chip. Both have a cancel button.
  Widget _transferOverlay(Size box) {
    final at = _clampTransfer(_transferAt ?? _transferStart, box);
    final scheme = Theme.of(context).colorScheme;
    final percent = '${(_transferProgress! * 100).round()}%';
    Widget small(String key, IconData icon, String tip, VoidCallback onTap) => IconButton(
          key: Key(key),
          icon: Icon(icon),
          tooltip: tip,
          iconSize: 18,
          padding: EdgeInsets.zero,
          constraints: const BoxConstraints(minWidth: 30, minHeight: 30),
          onPressed: onTap,
        );
    final cancelTip = _transferSending ? 'Stop sending' : 'Cancel this copy';
    final Widget body;
    if (_transferMinimized) {
      body = Material(
        key: const Key('transfer-progress-min'),
        color: scheme.surface.withAlpha(110),
        borderRadius: BorderRadius.circular(18),
        child: InkWell(
          borderRadius: BorderRadius.circular(18),
          onTap: () => setState(() => _transferMinimized = false),
          child: Padding(
            padding: const EdgeInsets.only(left: 10, right: 2),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                SizedBox(
                  width: 16,
                  height: 16,
                  child: CircularProgressIndicator(value: _transferProgress, strokeWidth: 2.5),
                ),
                const SizedBox(width: 8),
                Text(percent),
                small('transfer-expand', Icons.open_in_full, 'Show more', () {
                  setState(() => _transferMinimized = false);
                }),
                small('transfer-cancel', Icons.close, cancelTip, _cancelTransfer),
              ],
            ),
          ),
        ),
      );
    } else {
      body = Material(
        key: const Key('transfer-progress'),
        color: scheme.surface.withAlpha(130),
        borderRadius: BorderRadius.circular(12),
        child: ConstrainedBox(
          constraints: BoxConstraints(maxWidth: math.min(380.0, math.max(160.0, box.width - 16))),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(12, 6, 2, 8),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Flexible(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        '${_transferSending ? 'Sending files' : 'Receiving files'}… $percent'
                        '${_transferText.isEmpty ? '' : ' ($_transferText)'}',
                      ),
                      const SizedBox(height: 4),
                      LinearProgressIndicator(value: _transferProgress),
                    ],
                  ),
                ),
                small('transfer-minimize', Icons.close_fullscreen, 'Make smaller', () {
                  setState(() => _transferMinimized = true);
                }),
                small('transfer-cancel', Icons.close, cancelTip, _cancelTransfer),
              ],
            ),
          ),
        ),
      );
    }
    return Positioned(
      left: at.dx,
      top: at.dy,
      child: GestureDetector(
        key: const Key('transfer-drag'),
        onPanUpdate: (d) => setState(() {
          _transferAt = _clampTransfer((_transferAt ?? _transferStart) + d.delta, box);
        }),
        child: body,
      ),
    );
  }

  /// The remote desktop at the current zoom and pan.
  /// Full screen: hides the toolbar and, on Windows and Android, the taskbar
  /// or system bars too.
  void _setImmersive(bool on) {
    if (_immersive == on) return;
    if (mounted) setState(() => _immersive = on);
    AppWindow.setFullScreen(on);
    _refocus();
  }

  /// The default comes first.
  static List<_ViewMode> get _viewOrder => _isAndroid
      ? const [_ViewMode.fit, _ViewMode.shrink, _ViewMode.original, _ViewMode.stretch]
      : const [_ViewMode.shrink, _ViewMode.fit, _ViewMode.original, _ViewMode.stretch];

  Widget _viewMenu() => PopupMenuButton<_ViewMode>(
        key: const Key('button-view-mode'),
        tooltip: 'View: ${_view.label}',
        icon: Icon(_view.icon),
        initialValue: _view,
        onSelected: (v) => setState(() {
          _view = v;
          ViewMemory(_paths.views).keep(widget.profile.id, v.name);
          _zoom = 1;
          _pan = Offset.zero;
          _refocus();
        }),
        itemBuilder: (_) => [
          for (final v in _viewOrder)
            CheckedPopupMenuItem(
              value: v,
              checked: v == _view,
              child: ListTile(
                contentPadding: EdgeInsets.zero,
                title: Text(v.label),
                subtitle: Text(v.description),
              ),
            ),
        ],
      );

  Widget _qualityMenu() => PopupMenuButton<PictureQuality>(
        key: const Key('button-quality'),
        tooltip: 'Picture quality: ${widget.profile.quality.label}',
        icon: Icon(widget.profile.quality.icon),
        initialValue: widget.profile.quality,
        onSelected: (q) {
          if (q == widget.profile.quality) return;
          // The quality is agreed when connecting: save it and connect again.
          widget.onQualityChanged?.call(q);
          Navigator.of(context).pop(true);
        },
        itemBuilder: (_) => [
          for (final q in pictureQualityOrder)
            CheckedPopupMenuItem(
              value: q,
              checked: q == widget.profile.quality,
              child: ListTile(
                contentPadding: EdgeInsets.zero,
                title: Text(q.label),
                subtitle: Text(q.description),
              ),
            ),
          const PopupMenuDivider(),
          const PopupMenuItem<PictureQuality>(
            enabled: false,
            child: Text('Changing it reconnects.'),
          ),
        ],
      );

  Widget _desktop(ui.Image image, Size box) {
    final sx = _sx(box);
    final sy = _sy(box);
    final o = _origin2(box);
    final at = _remotePointer.drawAt;
    final spot = widget.touchPointer == TouchPointerSize.off ? null : _spot.visibleAt(_clock.elapsed);
    return ClipRect(
      child: SizedBox.expand(
        child: Stack(
          children: [
            Positioned(
              left: o.dx,
              top: o.dy,
              width: _width * sx,
              height: _height * sy,
              child: RawImage(
                image: image,
                fit: BoxFit.fill,
                // 1:1 pixels need no smoothing; scaled views do.
                filterQuality: _view == _ViewMode.original && _zoom == 1
                    ? FilterQuality.none
                    : FilterQuality.medium,
              ),
            ),
            // The remote pointer, while no mouse here shows it.
            if (_drawsPointer && at != null)
              Positioned.fill(
                child: _Gliding(
                  signal: _placeCame,
                  still: () => !_glide.going,
                  builder: () {
                    final p = _glide.at(_clock.elapsed);
                    return _pointerPicture(Offset(o.dx + p.x * sx, o.dy + p.y * sy), sx, sy);
                  },
                ),
              ),
            // For a real mouse where the system can't show the shape itself.
            if (_remotePointer.look == PointerLook.picture)
              ValueListenableBuilder<Offset?>(
                valueListenable: _mouseAt,
                builder: (_, mouse, _) => mouse == null
                    ? const SizedBox.shrink()
                    : Stack(children: [_pointerPicture(mouse, sx, sy)]),
              ),
            // The touch pointer: its tip is exactly on the touched spot.
            if (spot != null)
              Positioned(
                left: o.dx + spot.x * sx,
                top: o.dy + spot.y * sy,
                child: IgnorePointer(
                  child: TouchPointerArrow(
                    key: const Key('touch-pointer'),
                    scale: TouchPointerArrow.scaleFor(sx, largerSize: widget.touchPointer == TouchPointerSize.larger),
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }

  Widget _keysBar() {
    return Material(
      elevation: 2,
      borderRadius: BorderRadius.circular(8),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (_zoom > 1)
              IconButton(
                tooltip: 'Show the whole screen',
                icon: const Icon(Icons.zoom_out_map),
                onPressed: _resetZoom,
              ),
            if (_soundButtonShown && _narrow) _soundButton(),
            if (_isAndroid && _sendsClipboard)
              IconButton(
                tooltip: 'Send clipboard to the remote computer',
                icon: const Icon(Icons.content_paste_go_outlined),
                onPressed: _offerLocalClipboard,
              ),
            IconButton(
              key: const Key('button-send-file'),
              tooltip: _sendsClipboard
                  ? 'Send a file to the remote computer'
                  : _watching
                  ? 'Send a file (not while you only watch)'
                  : 'Send a file (off: Copy and paste is off for this connection)',
              icon: Icon(
                Icons.upload_file_outlined,
                color: _sendsClipboard ? null : Theme.of(context).disabledColor,
              ),
              onPressed: _sendsClipboard
                  ? _sendFiles
                  : _watching
                  ? null
                  : _explainSendOff,
            ),
            IconButton(
              key: const Key('button-received-session'),
              tooltip: 'Received files',
              icon: const Icon(Icons.download_done_outlined),
              onPressed: _showReceived,
            ),
            IconButton(
              key: const Key('button-report-problem-keys'),
              tooltip: 'Report Problem (save the log)',
              icon: const Icon(Icons.bug_report_outlined),
              onPressed: _reportProblem,
            ),
          ],
        ),
      ),
    );
  }

  /// Send a file needs Copy and paste on; say so instead of hiding the button.
  void _explainSendOff() => _notice(const SnackBar(
        content: Text(
          'Sending files is off for this connection. To use it, turn on Copy and paste '
          'in the connection settings (pencil icon), then connect again.',
        ),
        duration: Duration(seconds: 6),
      ));

  /// Back button / back gesture while connected: ask first, because on phones
  /// a stray swipe would otherwise end the session.
  Future<void> _confirmLeave() async {
    final leave = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Disconnect from ${widget.profile.displayName}?'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Stay connected')),
          FilledButton(
            key: const Key('button-leave-confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Disconnect'),
          ),
        ],
      ),
    );
    if (leave == true && mounted) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) {
    _dpr = MediaQuery.devicePixelRatioOf(context);
    final changed = _changedFingerprints;
    return PopScope(
      canPop: !_sessionOpen,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _confirmLeave();
      },
      child: Scaffold(
      appBar: _immersive
          ? null
          : AppBar(
        title: Text(widget.profile.displayName),
        actions: _packed([
          if (!_ended && _state == RdpConnectionState.connected) ...[
            if (_watching) _takeControlButton(context),
            _viewMenu(),
            if (widget.profile.method != ConnectionMethod.vnc && widget.onQualityChanged != null)
              _qualityMenu(),
            if (!_watching) _softKeyboardButton(),
            // Phones have no room in the top bar; there these are in the keys panel.
            if (_soundButtonShown && !_narrow) _soundButton(),
            if (!_isAndroid)
              IconButton(
                key: const Key('button-report-problem-live'),
                tooltip: 'Report Problem (save the log)',
                icon: const Icon(Icons.bug_report_outlined),
                onPressed: _reportProblem,
              ),
            IconButton(
              key: const Key('button-fullscreen'),
              tooltip: 'Full screen',
              icon: const Icon(Icons.fullscreen),
              onPressed: () => _setImmersive(true),
            ),
          ],
          if (widget.profile.clipboardEnabled && !_watching && _state == RdpConnectionState.connected)
            Tooltip(
              message: switch (widget.profile.clipboardMode) {
                ClipboardMode.toRemoteOnly => 'Clipboard sharing on: this device → remote only',
                ClipboardMode.fromRemoteOnly => 'Clipboard sharing on: remote → this device only',
                _ => 'Clipboard sharing on (both directions)',
              },
              child: const Padding(
                padding: EdgeInsets.symmetric(horizontal: 4),
                child: Icon(Icons.content_paste_outlined, key: Key('clipboard-indicator')),
              ),
            ),
          if (_videoNote != null && _state == RdpConnectionState.connected) _videoIndicator(_videoNote!),
          Padding(
            padding: EdgeInsets.only(right: _narrow && _state == RdpConnectionState.connected ? 0 : 8),
            child: StatusChip(
              state: _state,
              watching: _watching,
              // The buttons need the room.
              small: _narrow && _state == RdpConnectionState.connected,
            ),
          ),
          if (!_ended)
            IconButton(
              key: const Key('button-disconnect'),
              tooltip: 'Disconnect',
              icon: const Icon(Icons.link_off),
              onPressed: () {
                setState(() => _state = RdpConnectionState.disconnecting);
                _session.disconnect();
              },
            ),
        ]),
      ),
      body: Column(
        children: [
          if (_error != null)
            Padding(
              padding: const EdgeInsets.all(12),
              child: ErrorBanner(error: _error!),
            ),
          if (_error != null && _lockoutHint != null)
            Padding(
              padding: const EdgeInsets.fromLTRB(12, 0, 12, 12),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  const Icon(Icons.lock_clock, size: 20),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(_lockoutHint!, key: const Key('lockout-hint')),
                  ),
                ],
              ),
            ),
          if (changed != null)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12),
              child: _FingerprintCompare(pinned: changed.$1, presented: changed.$2),
            ),
          if (_ended && _error?.id == 'CodeNeeded' && widget.onAuthCode != null)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: FilledButton.icon(
                key: const Key('button-enter-code'),
                onPressed: _askCode,
                icon: const Icon(Icons.pin_outlined),
                label: const Text('Enter authenticator code'),
              ),
            ),
          if (changed != null && _ended && _error?.id == 'CertificateChanged')
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: TextButton.icon(
                key: const Key('button-retrust'),
                onPressed: _retrust,
                icon: const Icon(Icons.gpp_maybe_outlined),
                label: const Text('I know why it changed — trust the new certificate'),
              ),
            ),
          if (_ended)
            Padding(
              padding: const EdgeInsets.all(12),
              child: Wrap(
                spacing: 12,
                runSpacing: 8,
                alignment: WrapAlignment.center,
                children: [
                  if (_canReconnect)
                    FilledButton.icon(
                      key: const Key('button-reconnect'),
                      onPressed: () => Navigator.of(context).pop(true),
                      icon: const Icon(Icons.refresh),
                      label: const Text('Reconnect'),
                    ),
                  FilledButton.tonal(
                    onPressed: () => Navigator.of(context).pop(),
                    child: const Text('Back to connections'),
                  ),
                  // Also after a normal disconnect: the log of the session
                  // just ended is kept until the next connection.
                  OutlinedButton.icon(
                    key: const Key('button-report-problem'),
                    onPressed: _reportProblem,
                    icon: const Icon(Icons.bug_report_outlined),
                    label: const Text('Report Problem'),
                  ),
                ],
              ),
            ),
          if (!_ended)
            Expanded(
              child: LayoutBuilder(
                builder: (context, constraints) {
                  final bounds = constraints.biggest;
                  return Stack(
                    children: [
                      Positioned.fill(child: _remoteView()),
                      if (_isAndroid && _softKeyboard)
                        Positioned(left: 0, bottom: 0, width: 1, height: 1, child: _softKeyboardField()),
                      // Full-screen controls: a small draggable button so you can
                      // move it off whatever it's covering; tap to show the view
                      // and exit-full-screen buttons, tap again to hide them.
                      // Each button gets its own key: without it, leaving full
                      // screen hands this button's state (open, position) to the
                      // clipboard button below, which then shows up already open.
                      if (_immersive)
                        _FloatingToggle(
                          key: const ValueKey('floating-fullscreen-controls'),
                          icon: Icons.more_horiz,
                          tooltip: 'Full-screen controls',
                          bounds: bounds,
                          initial: Offset(bounds.width - 56, 16),
                          panelAbove: false,
                          panelBuilder: (context) => SafeArea(
                            child: Material(
                              color: Colors.black54,
                              shape: const StadiumBorder(),
                              child: IconTheme(
                                data: const IconThemeData(color: Colors.white),
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: [
                                    if (_watching) _takeControlButton(context),
                                    _viewMenu(),
                                    if (!_watching) _softKeyboardButton(),
                                    if (_soundButtonShown) _soundButton(),
                                    IconButton(
                                      key: const Key('button-exit-fullscreen'),
                                      tooltip: 'Exit full screen',
                                      icon: const Icon(Icons.fullscreen_exit),
                                      onPressed: () => _setImmersive(false),
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                      // Clipboard, files and Report Problem: same idea — a draggable button instead
                      // of a bar that always takes up space across the bottom.
                      if (!_immersive && _state == RdpConnectionState.connected)
                        _FloatingToggle(
                          key: const ValueKey('floating-clipboard-files'),
                          icon: Icons.keyboard_outlined,
                          tooltip: 'Clipboard, files and Report Problem',
                          bounds: bounds,
                          initial: Offset((bounds.width - 560).clamp(0.0, double.infinity) / 2, bounds.height - 64),
                          panelAbove: true,
                          // Only as wide as its few buttons.
                          panelBuilder: (context) => _keysBar(),
                        ),
                      if (_builtInKeyboard && _state == RdpConnectionState.connected)
                        _builtInKeyboardPanel(bounds),
                    ],
                  );
                },
              ),
            ),
        ],
      ),
    ),
    );
  }
}

/// The answer when another device is connected.
enum _InUseChoice { cancel, watch, takeOver }

enum _TwoFinger { undecided, zoom, scroll }

/// Draws the remote pointer again with every picture of this screen while it
/// is on its way, and nothing else.
class _Gliding extends StatefulWidget {
  const _Gliding({required this.signal, required this.still, required this.builder});

  /// Changes with every new place.
  final Listenable signal;

  /// Whether the pointer has arrived.
  final bool Function() still;

  /// The pointer where it belongs now.
  final Widget Function() builder;

  @override
  State<_Gliding> createState() => _GlidingState();
}

class _GlidingState extends State<_Gliding> with SingleTickerProviderStateMixin {
  late final Ticker _ticker = createTicker((_) {
    // One more time when it has arrived, exactly at its place.
    setState(() {});
    if (widget.still()) _ticker.stop();
  });

  @override
  void initState() {
    super.initState();
    widget.signal.addListener(_moved);
  }

  @override
  void didUpdateWidget(_Gliding old) {
    super.didUpdateWidget(old);
    if (!identical(old.signal, widget.signal)) {
      old.signal.removeListener(_moved);
      widget.signal.addListener(_moved);
    }
  }

  void _moved() {
    if (!_ticker.isActive) _ticker.start();
  }

  @override
  void dispose() {
    widget.signal.removeListener(_moved);
    _ticker.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      IgnorePointer(child: RepaintBoundary(child: Stack(children: [widget.builder()])));
}

/// Draws the remote pointer's picture into its place.
class _PointerPainter extends CustomPainter {
  const _PointerPainter(this.image);

  final ui.Image image;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawImageRect(
      image,
      Rect.fromLTWH(0, 0, image.width.toDouble(), image.height.toDouble()),
      Offset.zero & size,
      Paint()..filterQuality = FilterQuality.medium,
    );
  }

  @override
  bool shouldRepaint(_PointerPainter old) => !identical(old.image, image);
}

/// A small round button that floats over the remote picture. Drag it
/// anywhere so it isn't covering something on the remote screen. Tap it to
/// open a panel next to it (the keyboard shortcuts, or the full-screen
/// controls); tap again to close the panel. The button itself always stays
/// on screen — only the panel can be closed — so full screen and disconnect
/// are never out of reach.
class _FloatingToggle extends StatefulWidget {
  const _FloatingToggle({
    super.key,
    required this.icon,
    required this.tooltip,
    required this.bounds,
    required this.initial,
    required this.panelBuilder,
    required this.panelAbove,
  });

  final IconData icon;
  final String tooltip;
  final Size bounds;
  final Offset initial;
  final Widget Function(BuildContext context) panelBuilder;

  /// Whether the panel opens above the button (for a button near the bottom
  /// of the screen) or below it (for a button near the top).
  final bool panelAbove;

  @override
  State<_FloatingToggle> createState() => _FloatingToggleState();
}

class _FloatingToggleState extends State<_FloatingToggle> {
  static const double _size = 44;
  // Idle opacity: visible enough to find, unobtrusive over the remote picture.
  static const double _opacityIdle = 0.25;
  static const double _opacityActive = 1.0;

  late Offset _pos = _clamp(widget.initial, widget.bounds);
  bool _open = false;
  bool _hovering = false;
  bool _dragging = false;

  bool get _active => _open || _hovering || _dragging;

  static Offset _clamp(Offset p, Size bounds) {
    final maxX = (bounds.width - _size).clamp(0.0, double.infinity);
    final maxY = (bounds.height - _size).clamp(0.0, double.infinity);
    return Offset(p.dx.clamp(0.0, maxX), p.dy.clamp(0.0, maxY));
  }

  @override
  void didUpdateWidget(covariant _FloatingToggle old) {
    super.didUpdateWidget(old);
    // The window was resized or rotated: keep the button on screen.
    if (old.bounds != widget.bounds) _pos = _clamp(_pos, widget.bounds);
  }

  @override
  Widget build(BuildContext context) {
    final button = MouseRegion(
      onEnter: (_) => setState(() => _hovering = true),
      onExit: (_) => setState(() => _hovering = false),
      child: GestureDetector(
        onPanStart: (_) => setState(() => _dragging = true),
        onPanUpdate: (d) => setState(() => _pos = _clamp(_pos + d.delta, widget.bounds)),
        onPanEnd: (_) => setState(() => _dragging = false),
        onPanCancel: () => setState(() => _dragging = false),
        onTap: () => setState(() => _open = !_open),
        child: AnimatedOpacity(
          opacity: _active ? _opacityActive : _opacityIdle,
          duration: const Duration(milliseconds: 200),
          child: Tooltip(
            message: widget.tooltip,
            child: Material(
              color: Colors.black54,
              shape: const CircleBorder(),
              elevation: 4,
              child: SizedBox(
                width: _size,
                height: _size,
                child: Icon(_open ? Icons.close : widget.icon, color: Colors.white, size: 22),
              ),
            ),
          ),
        ),
      ),
    );
    // The button stays exactly where it is; the panel opens above or below it
    // and grows towards the middle of the screen, so neither the panel nor
    // the close button is pushed off the screen.
    final onRight = _pos.dx + _size / 2 > widget.bounds.width / 2;
    final column = Column(
      crossAxisAlignment: onRight ? CrossAxisAlignment.end : CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      children: widget.panelAbove
          ? [
              if (_open) Padding(padding: const EdgeInsets.only(bottom: 6), child: widget.panelBuilder(context)),
              button,
            ]
          : [
              button,
              if (_open) Padding(padding: const EdgeInsets.only(top: 6), child: widget.panelBuilder(context)),
            ],
    );
    return Positioned(
      left: onRight ? null : _pos.dx,
      right: onRight ? widget.bounds.width - _pos.dx - _size : null,
      top: widget.panelAbove ? null : _pos.dy,
      bottom: widget.panelAbove ? widget.bounds.height - _pos.dy - _size : null,
      child: column,
    );
  }
}

class _FingerprintCompare extends StatelessWidget {
  const _FingerprintCompare({required this.pinned, required this.presented});

  final String pinned;
  final String presented;

  @override
  Widget build(BuildContext context) {
    const mono = TextStyle(fontFamily: 'monospace', fontSize: 12);
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text('Trusted fingerprint:'),
            SelectableText(pinned, style: mono),
            const SizedBox(height: 8),
            const Text('Fingerprint presented now:'),
            SelectableText(presented, style: mono),
          ],
        ),
      ),
    );
  }
}

/// How the remote screen fits the window.
enum _ViewMode {
  original,
  shrink,
  fit,
  stretch;

  String get label => switch (this) {
        _ViewMode.original => 'Original size',
        _ViewMode.shrink => 'Shrink to fit',
        _ViewMode.fit => 'Fit to screen',
        _ViewMode.stretch => 'Stretch to fill',
      };

  String get description => switch (this) {
        _ViewMode.original => 'Sharpest: one remote pixel per screen pixel. Move the mouse to an edge to see more.',
        _ViewMode.shrink => 'The whole screen, never enlarged.',
        _ViewMode.fit => 'The whole screen, as large as it goes.',
        _ViewMode.stretch => 'Fills everything; the shape can change.',
      };

  IconData get icon => switch (this) {
        _ViewMode.original => Icons.crop_original,
        _ViewMode.shrink => Icons.fit_screen_outlined,
        _ViewMode.fit => Icons.zoom_out_map,
        _ViewMode.stretch => Icons.aspect_ratio_outlined,
      };
}

/// Asks for the 6-digit code from the authenticator app.
class _CodeDialog extends StatefulWidget {
  const _CodeDialog();

  @override
  State<_CodeDialog> createState() => _CodeDialogState();
}

class _CodeDialogState extends State<_CodeDialog> {
  final _controller = TextEditingController();

  bool get _valid => RegExp(r'^\d{6}$').hasMatch(_controller.text.trim());

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _submit() {
    if (_valid) Navigator.pop(context, _controller.text.trim());
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Authenticator code'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text('Open Google Authenticator on your phone and type the '
              '6-digit code for Cipher Desk. This computer is then remembered '
              'for 30 days.'),
          const SizedBox(height: 12),
          TextField(
            key: const Key('field-auth-code'),
            controller: _controller,
            autofocus: true,
            keyboardType: TextInputType.number,
            maxLength: 6,
            inputFormatters: [FilteringTextInputFormatter.digitsOnly],
            decoration: const InputDecoration(labelText: '6-digit code'),
            onChanged: (_) => setState(() {}),
            onSubmitted: (_) => _submit(),
          ),
        ],
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(onPressed: _valid ? _submit : null, child: const Text('Connect')),
      ],
    );
  }
}

/// One changed part of the remote screen, as received.
class _Patch {
  _Patch(this.x, this.y, this.width, this.height, this.bytes, this.colours);

  final int x;
  final int y;
  final int width;
  final int height;

  /// Screen colours (RGBA), or the video's own colours when [colours] is set.
  final Uint8List bytes;
  final VideoColours? colours;

  late final VideoPlanes _planes = VideoPlanes(x, y, width, height);

  /// All bytes for its size are there.
  bool get complete => bytes.length >= (colours == null ? width * height * 4 : _planes.bytes);

  bool covers(int screenWidth, int screenHeight) =>
      x <= 0 && y <= 0 && x + width >= screenWidth && y + height >= screenHeight;

  /// Puts the bytes on the graphics chip.
  Future<ui.Image> decode() {
    if (colours != null) return VideoColours.upload(_planes, bytes);
    final done = Completer<ui.Image>();
    ui.decodeImageFromPixels(bytes, width, height, ui.PixelFormat.rgba8888, done.complete);
    return done.future;
  }

  /// Draws this part at its place; [image] comes from [decode].
  void draw(Canvas canvas, ui.Image image, Paint paint) {
    final colours = this.colours;
    if (colours != null) {
      colours.draw(canvas, _planes, image);
    } else {
      canvas.drawImage(image, Offset(x.toDouble(), y.toDouble()), paint);
    }
  }
}
