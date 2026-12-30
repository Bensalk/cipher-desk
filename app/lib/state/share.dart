import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../src/rust/api/host.dart';
import '../src/rust/api/store.dart' show defaultPortFor, ConnectionMethod;
import '../src/rust/api/vault.dart' show VaultResult;
import 'host_service.dart';
import 'persistence.dart';
import 'trusted_device.dart';

/// Where sharing stands, for the Share page and the "being shared" banner.
enum ShareStatus {
  off,
  starting,
  waiting,
  approvalPending,
  viewing,
  lockedOut,
  failed
}

/// "Share this screen" (Windows only): settings, the running Host and its
/// status. Lives as long as the app, so sharing keeps going on other pages.
///
/// The sharing password is kept in the OS vault by Rust; Dart only sees it when
/// the user taps "Show password".
class ShareController extends ChangeNotifier {
  ShareController(this._paths);

  final Future<AppPaths> Function() _paths;

  /// This is a portable copy, maybe beside an installed Cipher Desk.
  bool portable = false;

  /// Only Windows can share its own screen.
  static bool get supported => Platform.isWindows;

  /// Sign-in name the viewer types (not a Windows account).
  String username = 'cipher';
  int port = defaultPortFor(method: ConnectionMethod.shareScreen);

  /// Start sharing as soon as Cipher Desk opens.
  bool startWhenAppOpens = false;

  /// Open Cipher Desk when this Windows user signs in.
  bool openAtSignIn = false;

  /// Ask for a tap on this PC before a viewer is let in. Off by default so
  /// an away-from-home connection still works with no one at the host.
  bool askBeforeConnecting = false;

  /// Lets the viewer in control hear this PC, once its user switches the
  /// sound on there. Off by default.
  bool allowSound = false;

  ShareStatus status = ShareStatus.off;
  String? message;

  /// Address of the device asking to connect (while [approvalPending]).
  String? askingAddress;

  /// Tick "Always allow this device" on the allow prompt.
  bool alwaysAllow = false;
  String? fingerprint;
  bool hasPassword = false;

  ShareHost? _host;
  StreamSubscription<HostUpdate>? _sub;

  bool get isOn => status == ShareStatus.starting ||
      status == ShareStatus.waiting ||
      status == ShareStatus.approvalPending ||
      status == ShareStatus.viewing ||
      status == ShareStatus.lockedOut;

  Future<String> _file() async {
    final p = await _paths();
    return '${p.dir}${Platform.pathSeparator}share_screen.json';
  }

  /// Loads the saved settings (no secrets in that file) and the identity code.
  Future<void> load() async {
    if (!supported) return;
    portable = (await _paths()).portable;
    try {
      final f = File(await _file());
      if (await f.exists()) {
        final j = jsonDecode(await f.readAsString()) as Map<String, dynamic>;
        final u = j['username'];
        final p = j['port'];
        if (u is String && u.trim().isNotEmpty) username = u.trim();
        if (p is int && p > 0 && p < 65536) port = p;
        startWhenAppOpens = j['start_when_app_opens'] == true;
        openAtSignIn = j['open_at_sign_in'] == true;
        askBeforeConnecting = j['ask_before_connecting'] == true;
        allowSound = j['allow_sound'] == true;
      }
    } on Object {
      // A damaged file falls back to the defaults.
    }
    hasPassword = hostHasPassword() == VaultResult.ok;
    if (!hasPassword && hostNewPassword() == VaultResult.ok) hasPassword = true;
    fingerprint = hostFingerprint(dataDir: (await _paths()).dir);
    notifyListeners();
    if (startWhenAppOpens) await start();
  }

  Future<void> _save() async {
    try {
      await File(await _file()).writeAsString(jsonEncode({
        'username': username,
        'port': port,
        'start_when_app_opens': startWhenAppOpens,
        'open_at_sign_in': openAtSignIn,
        'ask_before_connecting': askBeforeConnecting,
        'allow_sound': allowSound,
      }));
    } on FileSystemException {
      // Settings stay in memory for this run.
    }
  }

  Future<void> update({
    String? username,
    int? port,
    bool? startWhenAppOpens,
    bool? askBeforeConnecting,
    bool? allowSound,
  }) async {
    final before = (this.username, this.port, this.askBeforeConnecting);
    if (username != null && username.trim().isNotEmpty) this.username = username.trim();
    if (port != null && port > 0 && port < 65536) this.port = port;
    if (startWhenAppOpens != null) this.startWhenAppOpens = startWhenAppOpens;
    if (askBeforeConnecting != null) {
      this.askBeforeConnecting = askBeforeConnecting;
      // Turning asking off forgets the always-allowed devices.
      if (!askBeforeConnecting) forgetAllowedDevices();
    }
    if (allowSound != null) {
      this.allowSound = allowSound;
      _host?.allowSound(allowed: allowSound); // at once, also while connected
    }
    await _save();
    if (before != (this.username, this.port, this.askBeforeConnecting)) await _useNow();
    notifyListeners();
  }

  /// Changed settings wait for the connected device to leave.
  bool get restartsLater => _restartsLater;
  bool _restartsLater = false;

  /// The host reads its settings when it starts: starts it again if it runs.
  /// A connected device isn't thrown out for it, except by a new password
  /// ([throwOut]).
  Future<void> _useNow({bool throwOut = false}) async {
    if (!isOn) return;
    if (status == ShareStatus.viewing && !throwOut) {
      _restartsLater = true;
      return;
    }
    stop();
    await start();
  }

  /// Adds or removes Cipher Desk from this user's sign-in programs.
  /// Returns false if Windows refused.
  Future<bool> setOpenAtSignIn(bool on) async {
    const key = r'HKCU\Software\Microsoft\Windows\CurrentVersion\Run';
    final args = on
        ? ['add', key, '/v', 'Cipher Desk', '/t', 'REG_SZ', '/d', '"${Platform.resolvedExecutable}"', '/f']
        : ['delete', key, '/v', 'Cipher Desk', '/f'];
    final r = await Process.run('reg', args);
    final ok = r.exitCode == 0 || !on; // deleting a missing entry is fine
    if (ok) {
      openAtSignIn = on;
      await _save();
      notifyListeners();
    }
    return ok;
  }

  /// Replaces the sharing password with a new random one. Anyone using the
  /// old one is refused, and disconnected, at once.
  Future<void> newPassword() async {
    hasPassword = hostNewPassword() == VaultResult.ok;
    notifyListeners();
    if (hasPassword) await _useNow(throwOut: true);
  }

  /// Sets a password the user typed (the caller checks strength first).
  /// Returns true if it was saved; the old one is refused from now on.
  Future<bool> setOwnPassword(String password) async {
    final ok = hostSetPassword(password: password) == VaultResult.ok;
    if (ok) {
      hasPassword = true;
      notifyListeners();
      await _useNow(throwOut: true);
    }
    return ok;
  }

  /// The sharing password, to show on screen.
  String? revealPassword() => hostRevealPassword();

  /// Answers a waiting "allow this connection?" prompt. [allow] false refuses
  /// the viewer; sharing goes back to waiting for the next one.
  void approve(bool allow) {
    if (status != ShareStatus.approvalPending) return;
    _host?.approve(allow: allow);
    final address = askingAddress;
    if (allow && alwaysAllow && address != null && canAlwaysAllow(address)) {
      _remember(address);
    }
    alwaysAllow = false;
    if (!allow) {
      status = ShareStatus.waiting;
      notifyListeners();
    }
  }

  Future<void> start() async {
    if (!supported || isOn) return;
    status = ShareStatus.starting;
    message = null;
    notifyListeners();
    // The always-on background service listens on the same port. While it
    // runs, viewers can already connect, and a second copy here could only
    // fail with "port in use", so say so instead of trying.
    // (A portable copy is a second Cipher Desk on this PC: it shares beside the
    // service, on a port of its own.)
    final paths = await _paths();
    final beside = await _serviceRunning();
    if (beside && !paths.portable) {
      status = ShareStatus.off;
      message = 'Always-on sharing is already running on this PC, so viewers '
          'can connect now. You don\'t need to start sharing here.';
      notifyListeners();
      return;
    }
    if (beside && port == defaultPortFor(method: ConnectionMethod.shareScreen)) port += 10;
    final host = _host ??= ShareHost.create();
    await _sub?.cancel();
    _sub = host
        .start(
          port: port,
          username: username,
          dataDir: paths.dir,
          requireApproval: askBeforeConnecting,
          allowSound: allowSound,
        )
        .listen(_onUpdate, onDone: () {
      if (isOn) {
        status = ShareStatus.off;
        notifyListeners();
      }
    });
  }

  /// Only Tailscale addresses (100.64.0.0/10, fd7a:115c:a1e0::/48) belong
  /// to one device for sure, so only they can be always allowed.
  static bool canAlwaysAllow(String address) {
    final a = address.toLowerCase();
    if (a.startsWith('fd7a:115c:a1e0:')) return true;
    final parts = a.split('.');
    if (parts.length != 4 || parts[0] != '100') return false;
    final second = int.tryParse(parts[1]) ?? -1;
    return second >= 64 && second <= 127;
  }

  Future<File> _allowedFile() async =>
      File('${(await _paths()).dir}${Platform.pathSeparator}allowed-devices.txt');

  /// The always-allowed devices.
  Future<List<TrustedDevice>> trustedDevices() async {
    try {
      final f = await _allowedFile();
      return await f.exists() ? TrustedDevice.parseFile(await f.readAsString()) : [];
    } on FileSystemException {
      return [];
    }
  }

  Future<bool> _isRemembered(String address) async =>
      (await trustedDevices()).any((d) => d.address == address);

  Future<void> _remember(String address) async {
    final list = await trustedDevices();
    if (list.any((d) => d.address == address)) return;
    String? name;
    try {
      name = (await InternetAddress(address).reverse().timeout(const Duration(seconds: 3))).host;
    } on Object {
      // No name: the list shows the address.
    }
    if (name == address) name = null;
    try {
      final device =
          TrustedDevice(id: 'ask:$address', address: address, name: name, added: DateTime.now());
      await (await _allowedFile())
          .writeAsString(TrustedDevice.fileText([...list, device]), flush: true);
    } on FileSystemException {
      // It will be asked for again.
    }
  }

  /// Stops always allowing a device, or all of them (`all`). If one of
  /// them is connected, sharing stops, which disconnects it. Returns the ones
  /// left, or null if that did not work.
  Future<List<TrustedDevice>?> removeTrusted(String id) async {
    final before = await trustedDevices();
    final left = id == 'all' ? <TrustedDevice>[] : before.where((d) => d.id != id).toList();
    try {
      await (await _allowedFile()).writeAsString(TrustedDevice.fileText(left), flush: true);
    } on FileSystemException {
      return null;
    }
    final address = askingAddress;
    if (status == ShareStatus.viewing &&
        askBeforeConnecting &&
        before.any((d) => d.address == address) &&
        !left.any((d) => d.address == address)) {
      stop();
    }
    return left;
  }

  void setAlwaysAllow(bool on) {
    alwaysAllow = on;
    notifyListeners();
  }

  /// Forgets every always-allowed device.
  Future<void> forgetAllowedDevices() async {
    try {
      final f = await _allowedFile();
      if (await f.exists()) await f.delete();
    } catch (_) {}
  }

  static Future<bool> _serviceRunning() async {
    if (!HostService.supported) return false;
    try {
      return (await HostService.status()).running;
    } catch (_) {
      return false;
    }
  }

  /// Called with the file name when a file sent by the viewer finishes
  /// arriving, so the page can show a brief notice. Set by the UI.
  void Function(String name)? onFileReceived;

  void _onUpdate(HostUpdate u) {
    switch (u.kind) {
      case HostUpdateKind.listening:
        status = ShareStatus.waiting;
        message = null;
      case HostUpdateKind.approvalRequested:
        askingAddress = u.message;
        alwaysAllow = false;
        final address = u.message;
        if (address != null && canAlwaysAllow(address)) {
          _isRemembered(address).then((yes) {
            if (yes && status == ShareStatus.approvalPending && askingAddress == address) {
              approve(true);
            }
          });
        }
        status = ShareStatus.approvalPending;
        message = null;
      case HostUpdateKind.viewerConnected:
        status = ShareStatus.viewing;
      case HostUpdateKind.viewerDisconnected:
        if (status == ShareStatus.viewing ||
            status == ShareStatus.approvalPending) {
          status = ShareStatus.waiting;
          if (_restartsLater) _useNow();
        }
      case HostUpdateKind.lockedOut:
        status = ShareStatus.lockedOut;
        message = 'Too many wrong passwords. New connections are refused for '
            '${u.minutes} minutes. To let them try again now, turn sharing off '
            'and on.';
      case HostUpdateKind.fileReceived:
        onFileReceived?.call(u.message ?? 'a file');
        return; // a one-off notice, not a status change
      case HostUpdateKind.failed:
        status = ShareStatus.failed;
        message = u.message;
    }
    notifyListeners();
  }

  /// Offers files to the connected viewer, which downloads them.
  void sendFiles(List<String> paths) {
    if (paths.isNotEmpty) _host?.sendFiles(paths: paths);
  }

  /// Where files the viewer sends are written, for the UI to show.
  Future<String> receivedFolder() async =>
      '${(await _paths()).dir}${Platform.pathSeparator}Received';

  /// Returns the contents of the Share screen diagnostic log, combined from
  /// the in-app log and the background-service log (both Windows only).
  /// Returns an empty string if no log exists yet.
  Future<String> diagnosticLog() async {
    final sep = Platform.pathSeparator;
    final appDir = (await _paths()).dir;
    final serviceDir = '${Platform.environment['ProgramData'] ?? r'C:\ProgramData'}'
        '${sep}Cipher Desk${sep}host-service';

    final parts = <String>[];
    for (final path in [
      '$appDir${sep}share-screen-log.txt',
      '$serviceDir${sep}share-screen-log.txt',
    ]) {
      try {
        final f = File(path);
        if (await f.exists()) {
          final text = await f.readAsString();
          if (text.isNotEmpty) parts.add(text.trim());
        }
      } on FileSystemException {
        // Skip unreadable files.
      }
    }
    return parts.join('\n\n--- (service log) ---\n\n');
  }

  void stop() {
    _restartsLater = false;
    _host?.stop();
    _sub?.cancel();
    _sub = null;
    status = ShareStatus.off;
    message = null;
    notifyListeners();
  }

  @override
  void dispose() {
    stop();
    super.dispose();
  }
}
