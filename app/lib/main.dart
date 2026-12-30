import 'dart:io';

import 'package:flutter/material.dart';

import 'platform/app_window.dart';
import 'platform/secure_window.dart';
import 'src/rust/api/log.dart' as rust_log;
import 'src/rust/frb_generated.dart';
import 'state/host_service.dart';
import 'state/persistence.dart';
import 'state/profiles.dart';
import 'state/received_cleanup.dart';
import 'state/settings.dart';
import 'ui/home_screen.dart';

/// Lets start-up code show messages before any screen exists.
final messengerKey = GlobalKey<ScaffoldMessengerState>();

/// Run by the Windows uninstaller: removes this user's saved passwords from
/// the vault, then exits without showing a window.
const removePasswordsFlag = '--remove-saved-passwords';

Future<void> main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  rust_log.initLogging(); // set up Rust tracing subscriber + in-memory log
  final paths = await AppPaths.resolve();
  if (args.contains(removePasswordsFlag)) {
    final store = ProfileStore();
    ProfilePersistence(paths, store).start();
    await removeAllSavedPasswords(store);
    exit(0);
  }
  void saveFailed() => messengerKey.currentState?.showSnackBar(const SnackBar(
        content: Text("Your changes couldn't be saved to this device's storage."),
      ));
  final settings = AppSettings();
  SettingsPersistence(paths, settings, onSaveFailed: saveFailed).start();
  final store = ProfileStore();
  final notice = ProfilePersistence(paths, store, onSaveFailed: saveFailed).start();
  await SecureWindow.setEnabled(settings.blockScreenshots);
  if (settings.hideStatusBar) await AppWindow.hideStatusBar(true);
  runApp(CipherDeskApp(store: store, settings: settings, paths: paths, startupNotice: notice));
  // Opening the app turns screen sharing back on after "Exit" in the tray
  // icon (if the background service is installed). No prompt, no waiting.
  HostService.goOnlineQuietly();
  // A previous run that crashed or was closed mid-setup may have left a
  // result or pending-password file behind; neither should sit on disk
  // longer than it has to.
  HostService.cleanupLeftoverSecrets();
  // Received files stay an hour, also when the app was closed meanwhile.
  if (Platform.isWindows) {
    sweepReceivedWhenDue('${paths.dir}${Platform.pathSeparator}Received');
  }
}

class CipherDeskApp extends StatelessWidget {
  const CipherDeskApp({
    super.key,
    required this.store,
    required this.settings,
    this.paths,
    this.startupNotice,
  });

  final ProfileStore store;
  final AppSettings settings;

  /// App data paths; null in tests that do not touch the disk.
  final AppPaths? paths;
  final LoadNotice? startupNotice;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: settings,
      builder: (context, _) => MaterialApp(
        scaffoldMessengerKey: messengerKey,
        title: 'Cipher Desk',
        debugShowCheckedModeBanner: false,
        theme: ThemeData(colorSchemeSeed: Colors.teal, brightness: Brightness.light),
        darkTheme: ThemeData(colorSchemeSeed: Colors.teal, brightness: Brightness.dark),
        themeMode: settings.themeMode,
        home: HomeScreen(
          store: store,
          settings: settings,
          paths: paths,
          startupNotice: startupNotice?.message,
        ),
      ),
    );
  }
}
