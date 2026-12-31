import 'dart:io';

import 'package:flutter/material.dart';
import 'package:path_provider/path_provider.dart';

import '../platform/password_vault.dart';
import '../src/rust/api/store.dart';
import 'ask_again_setting.dart';
import 'profiles.dart';
import 'settings.dart';
import 'play_sound_setting.dart';
import 'status_bar_setting.dart';
import 'touch_pointer_setting.dart';

/// Where the app keeps its private files (no passwords in any of them).
class AppPaths {
  AppPaths(this.dir, {this.portable = false});

  final String dir;

  /// Running as a portable copy (SA-10): [dir] is next to the program, e.g. on
  /// a USB drive. Passwords are never stored there.
  final bool portable;

  String get connections => '$dir${Platform.pathSeparator}connections.json';
  String get settings => '$dir${Platform.pathSeparator}settings.json';
  String get pins => '$dir${Platform.pathSeparator}certificate_pins.json';
  String get askAgain => '$dir${Platform.pathSeparator}ask_again.json';
  String get lastConfirmed => '$dir${Platform.pathSeparator}last_confirmed.json';
  String get touchPointer => '$dir${Platform.pathSeparator}touch_pointer.json';
  String get statusBar => '$dir${Platform.pathSeparator}status_bar.json';
  String get views => '$dir${Platform.pathSeparator}views.json';

  /// Connections whose computer is heard here (see `view_memory.dart`).
  String get playSound => '$dir${Platform.pathSeparator}play_sound.json';
  String get received => '$dir${Platform.pathSeparator}received.json';

  static Future<AppPaths> resolve() async {
    final portableDir = portableDataDir();
    if (portableDir != null) {
      try {
        await Directory(portableDir).create(recursive: true);
        return AppPaths(portableDir, portable: true);
      } on FileSystemException {
        // Read-only drive: fall back to the normal folders rather than failing.
      }
    }
    return AppPaths((await getApplicationSupportDirectory()).path);
  }
}

/// Deletes every saved password from this device's vault and clears the
/// "password saved" flags. Used by Settings and by the Windows uninstaller
/// (`--remove-saved-passwords`). Returns how many passwords were removed.
Future<int> removeAllSavedPasswords(ProfileStore store) async {
  var removed = 0;
  for (final p in store.profiles.where((p) => p.savePassword)) {
    final outcome = await PasswordVault.delete(p.id);
    if (outcome == VaultOutcome.ok) removed++;
  }
  store.clearSavedPasswordFlags();
  return removed;
}

/// What happened when the saved connections were loaded, for a startup notice.
class LoadNotice {
  const LoadNotice(this.message);
  final String message;
}

/// Loads connections into [store] and saves them whenever they change.
class ProfilePersistence {
  ProfilePersistence(this.paths, this.store, {this.onSaveFailed});

  final AppPaths paths;
  final ProfileStore store;

  /// Called when a change could not be written to disk.
  final void Function()? onSaveFailed;

  /// Loads from disk and starts saving changes. Returns a notice if the user
  /// should be told something (damaged file, skipped entries).
  LoadNotice? start() {
    final r = connectionsLoad(path: paths.connections);
    store.replaceAll(
      [for (final c in r.connections) fromData(c)],
      [
        for (final h in r.history)
          HistoryItem(
            connectionId: h.connectionId,
            time: DateTime.fromMillisecondsSinceEpoch(h.time * 1000),
            outcome: h.outcome,
          ),
      ],
    );
    if (r.readError) {
      // The file exists but could not be read (for example, permissions). Saving
      // now would overwrite it with an empty list, so nothing is saved this time.
      return const LoadNotice("Saved connections couldn't be read. To protect them, changes "
          "made now won't be saved. Restart the app to try again.");
    }
    store.addListener(_saveOrReport);
    if (r.damagedAndReset) {
      return const LoadNotice('The saved connections file was damaged. It was kept aside and '
          'the list was started again.');
    }
    if (r.restoredFromBackup) {
      return const LoadNotice('The saved connections file was damaged; the previous version was restored.');
    }
    if (r.skipped > 0) {
      return LoadNotice('${r.skipped} saved connection(s) were invalid and were skipped.');
    }
    return null;
  }

  void _saveOrReport() {
    if (!save()) onSaveFailed?.call();
  }

  bool save() => connectionsSave(
        path: paths.connections,
        connections: [for (final p in store.storageList) toData(p)],
        history: [
          for (final h in store.storageHistory)
            HistoryData(
              connectionId: h.connectionId,
              time: h.time.millisecondsSinceEpoch ~/ 1000,
              outcome: h.outcome,
            ),
        ],
      );

  static ConnectionData toData(ConnectionProfile p) => ConnectionData(
        id: p.id,
        name: p.name,
        host: p.host,
        port: p.port,
        username: p.username,
        savePassword: p.savePassword,
        clipboard: p.clipboardMode,
        lastUsed: p.lastUsed == null ? null : p.lastUsed!.millisecondsSinceEpoch ~/ 1000,
        wakeMac: p.wakeMac,
        method: p.method,
        quality: p.quality,
      );

  static ConnectionProfile fromData(ConnectionData c) => ConnectionProfile(
        id: c.id,
        name: c.name,
        host: c.host,
        port: c.port,
        username: c.username,
        savePassword: c.savePassword,
        clipboardMode: c.clipboard,
        lastUsed: c.lastUsed == null ? null : DateTime.fromMillisecondsSinceEpoch(c.lastUsed! * 1000),
        wakeMac: c.wakeMac,
        method: c.method,
        quality: c.quality,
      );
}

/// Loads settings into [settings] and saves them whenever they change.
class SettingsPersistence {
  SettingsPersistence(this.paths, this.settings, {this.onSaveFailed});

  final AppPaths paths;
  final AppSettings settings;
  final void Function()? onSaveFailed;

  void start() {
    final s = settingsLoad(path: paths.settings);
    settings.load(
      themeMode: switch (s.theme) {
        AppTheme.light => ThemeMode.light,
        AppTheme.dark => ThemeMode.dark,
        AppTheme.system => ThemeMode.system,
      },
      blockScreenshots: s.blockScreenshots,
      clipboardDefault: s.clipboardDefault,
      confirmSavedPassword: s.confirmSavedPassword,
      idleMinutes: s.idleMinutes,
    );
    settings.loadTouchPointer(loadTouchPointerSize(paths.touchPointer));
    _savedTouchPointer = settings.touchPointer;
    settings.loadHideStatusBar(loadHideStatusBar(paths.statusBar));
    _savedHideStatusBar = settings.hideStatusBar;
    settings.loadPlaySound(loadPlaySound(paths.playSound));
    _savedPlaySound = settings.playSound;
    settings.loadAskAgain(loadAskAgainSeconds(paths.askAgain));
    PasswordVault.rememberConfirmedIn(paths.lastConfirmed);
    _savedAskAgain = settings.askAgainSeconds;
    settings.addListener(() {
      if (!save()) onSaveFailed?.call();
    });
  }

  TouchPointerSize _savedTouchPointer = TouchPointerSize.normal;

  int _savedAskAgain = 0;

  bool _savedHideStatusBar = false;

  bool _savedPlaySound = false;

  bool save() =>
      _saveTouchPointer() &&
      _saveStatusBar() &&
      _savePlaySound() &&
      _saveAskAgain() && _saveMain();

  /// Writes its file only when that setting changed.
  bool _saveStatusBar() {
    if (settings.hideStatusBar == _savedHideStatusBar) return true;
    if (!saveHideStatusBar(paths.statusBar, hide: settings.hideStatusBar)) return false;
    _savedHideStatusBar = settings.hideStatusBar;
    return true;
  }

  /// Writes its file only when that setting changed.
  bool _savePlaySound() {
    if (settings.playSound == _savedPlaySound) return true;
    if (!savePlaySound(paths.playSound, play: settings.playSound)) return false;
    _savedPlaySound = settings.playSound;
    return true;
  }

  /// Writes its file only when that setting changed.
  bool _saveAskAgain() {
    if (settings.askAgainSeconds == _savedAskAgain) return true;
    if (!saveAskAgainSeconds(paths.askAgain, settings.askAgainSeconds)) return false;
    _savedAskAgain = settings.askAgainSeconds;
    return true;
  }

  /// Writes the touch pointer file only when that setting changed.
  bool _saveTouchPointer() {
    if (settings.touchPointer == _savedTouchPointer) return true;
    if (!saveTouchPointerSize(paths.touchPointer, settings.touchPointer)) return false;
    _savedTouchPointer = settings.touchPointer;
    return true;
  }

  bool _saveMain() => settingsSave(
        path: paths.settings,
        data: SettingsData(
          theme: switch (settings.themeMode) {
            ThemeMode.light => AppTheme.light,
            ThemeMode.dark => AppTheme.dark,
            ThemeMode.system => AppTheme.system,
          },
          blockScreenshots: settings.blockScreenshots,
          clipboardDefault: settings.clipboardDefault,
          confirmSavedPassword: settings.confirmSavedPassword,
          idleMinutes: settings.idleMinutes,
        ),
      );
}
