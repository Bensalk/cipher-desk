// Counts what happens on this device's screen during a session, for the
// Report Problem log: how many pictures arrive from the session, how many
// actually reach the screen, how long each takes to get ready, how long the
// graphics chip takes per screen frame, and how long a key press takes to
// show. Numbers only: never what is on the screen or what was typed.
// Pure logic here, so it can be tested without a screen.

class ScreenStats {
  ScreenStats({this.every = const Duration(minutes: 1)});

  /// How often a summary line is made (while something happens).
  final Duration every;

  /// A key press longer ago than this without a new picture is dropped (the
  /// key changed nothing on screen).
  static const keyGivesUpAfter = Duration(seconds: 2);

  DateTime? _since;
  int _arrived = 0;
  int _shown = 0;
  int _whole = 0;
  final _ready = _Times();
  final _build = _Times();
  final _raster = _Times();
  final _key = _Times();
  DateTime? _keyAt;

  void _start(DateTime now) => _since ??= now;

  /// A changed picture arrived from the session.
  void arrived(DateTime now) {
    _start(now);
    _arrived++;
  }

  /// A new picture reached the screen; it took [ready] to prepare.
  /// [whole] when the whole picture was handed to the graphics chip.
  void shown(DateTime now, Duration ready, {required bool whole}) {
    _start(now);
    _shown++;
    if (whole) _whole++;
    _ready.add(ready);
    final k = _keyAt;
    if (k != null) {
      final took = now.difference(k);
      if (took <= keyGivesUpAfter) _key.add(took);
      _keyAt = null;
    }
  }

  /// A key went down (the first one since the last picture counts).
  void keyDown(DateTime now) {
    final k = _keyAt;
    if (k == null || now.difference(k) > keyGivesUpAfter) _keyAt = now;
  }

  /// One screen frame: [build] to lay it out, [raster] for the graphics chip.
  void frame(Duration build, Duration raster) {
    _build.add(build);
    _raster.add(raster);
  }

  /// A summary of the last period once [every] has passed, else null.
  /// [early]: also of a shorter one, for a report that is made now.
  /// Starts a new period after a summary.
  String? summary(DateTime now, {bool early = false}) {
    final since = _since;
    if (since == null) return null;
    final secs = now.difference(since).inMilliseconds / 1000;
    if (secs < (early ? 1 : every.inMilliseconds / 1000)) return null;
    String rate(int n) => (n / secs).toStringAsFixed(1);
    final parts = <String>[
      '${rate(_arrived)} pictures/s arrived',
      '${rate(_shown)}/s shown ($_whole whole, ${_shown - _whole} only the changed part)',
      if (_ready.count > 0) 'getting a picture ready ${_ready.show()}',
      if (_raster.count > 0) 'screen frames: layout ${_build.show()}, graphics chip ${_raster.show()}',
      if (_key.count > 0) 'key to screen ${_key.show()} (${_key.count} keys)',
    ];
    _since = null;
    _arrived = 0;
    _shown = 0;
    _whole = 0;
    _ready.clear();
    _build.clear();
    _raster.clear();
    _key.clear();
    return parts.join(', ');
  }
}

class _Times {
  int count = 0;
  int _totalUs = 0;
  int _maxUs = 0;

  void add(Duration d) {
    count++;
    _totalUs += d.inMicroseconds;
    if (d.inMicroseconds > _maxUs) _maxUs = d.inMicroseconds;
  }

  void clear() {
    count = 0;
    _totalUs = 0;
    _maxUs = 0;
  }

  String show() => 'avg ${(_totalUs / count / 1000).round()} ms (max ${(_maxUs / 1000).round()} ms)';
}
