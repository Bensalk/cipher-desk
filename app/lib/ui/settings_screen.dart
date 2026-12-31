import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../platform/app_window.dart';
import '../platform/password_vault.dart';
import '../platform/secure_window.dart';
import '../src/rust/api/errors.dart';
import '../src/rust/api/info.dart';
import '../src/rust/api/store.dart';
import '../state/ask_again_setting.dart';
import '../state/host_service.dart';
import '../state/persistence.dart';
import '../state/profiles.dart';
import '../state/settings.dart';
import '../state/touch_pointer_setting.dart';
import '../state/trusted_computers.dart';

/// Settings, saved connections tools and About. Settings are saved to disk by
/// `SettingsPersistence` whenever they change.
class SettingsScreen extends StatelessWidget {
  const SettingsScreen({
    super.key,
    required this.settings,
    required this.store,
    required this.paths,
    this.portableDir,
  });

  final AppSettings settings;
  final ProfileStore store;
  final Future<AppPaths> Function() paths;

  /// Set when running as a portable copy (SA-10): where its data is kept.
  final String? portableDir;

  static bool get _isAndroid => !kIsWeb && defaultTargetPlatform == TargetPlatform.android;
  static bool get _isWindows => !kIsWeb && defaultTargetPlatform == TargetPlatform.windows;

  static String _idleLabel(int m) => switch (m) {
        0 => 'Never',
        60 => '1 hour',
        120 => '2 hours',
        _ => '$m minutes',
      };

  /// The dropdown's value for "Never": Windows Hello is not asked at all.
  static const _neverAsk = -1;

  Future<void> _setAskAgain(BuildContext context, int seconds) async {
    if (seconds != _neverAsk) {
      settings.setAskAgain(ask: true, seconds: seconds);
      return;
    }
    if (!settings.confirmSavedPassword) return;
    // Turning it off: explain what that means first.
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        icon: const Icon(Icons.warning_amber_outlined),
        title: const Text('Stop asking for Windows Hello?'),
        content: const Text('Anyone who can use your Windows account could then connect with '
            'your saved passwords without confirming it is you. Keep this on unless the computer '
            'is only used by you and locks when you are away.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Keep asking')),
          FilledButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Stop asking')),
        ],
      ),
    );
    if (ok == true) settings.setAskAgain(ask: false, seconds: 0);
  }

  Future<void> _removeAllPasswords(BuildContext context) async {
    final count = store.profiles.where((p) => p.savePassword).length;
    if (count == 0) {
      _snack(context, 'No passwords are saved on this device.');
      return;
    }
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Remove all saved passwords?'),
        content: Text('$count saved password(s) will be deleted from this device. '
            'Your connections are kept; you will type the password when connecting.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Remove')),
        ],
      ),
    );
    if (ok != true || !context.mounted) return;
    final removed = await removeAllSavedPasswords(store);
    if (context.mounted) _snack(context, 'Removed $removed saved password(s).');
  }

  void _snack(BuildContext context, String text) =>
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));

  Future<void> _export(BuildContext context) async {
    final text = connectionsExport(
      connections: [for (final p in store.profiles) ProfilePersistence.toData(p)],
    );
    if (!context.mounted) return;
    if (_isAndroid) {
      await showDialog<void>(context: context, builder: (_) => _ExportTextDialog(text: text));
      return;
    }
    final location = await getSaveLocation(
      suggestedName: 'rdp-connections.json',
      acceptedTypeGroups: const [XTypeGroup(label: 'JSON', extensions: ['json'])],
    );
    if (location == null || !context.mounted) return;
    try {
      await File(location.path).writeAsString(text, flush: true);
      if (context.mounted) _snack(context, 'Exported ${store.profiles.length} connection(s). No passwords were included.');
    } on FileSystemException {
      if (context.mounted) _snack(context, 'The export file could not be written.');
    }
  }

  Future<void> _import(BuildContext context) async {
    String? text;
    if (_isAndroid) {
      text = await showDialog<String>(context: context, builder: (_) => const _ImportTextDialog());
    } else {
      final file = await openFile(
        acceptedTypeGroups: const [XTypeGroup(label: 'JSON', extensions: ['json'])],
      );
      if (file == null) return;
      // The Rust side also refuses anything over 4 MB.
      if (await file.length() > 4 * 1024 * 1024) {
        if (context.mounted) _snack(context, 'That file is too large to be a connections export.');
        return;
      }
      text = await file.readAsString();
    }
    if (text == null || !context.mounted) return;
    final r = connectionsImport(text: text);
    if (r.notAnExport) {
      _snack(context, 'That is not a Cipher Desk connections export.');
      return;
    }
    // Imported connections get fresh ids and never a saved password.
    final room = ProfileStore.maxConnections - store.profiles.length;
    final incoming = [
      for (final c in r.connections.take(room < 0 ? 0 : room))
        ProfilePersistence.fromData(c).copyWith(id: store.newId(), savePassword: false),
    ];
    store.addAll(incoming);
    if (incoming.length < r.connections.length) {
      _snack(context, 'Only ${incoming.length} connection(s) were imported: the limit is '
          '${ProfileStore.maxConnections} saved connections.');
      return;
    }
    final skipped = r.skipped > 0 ? ' ${r.skipped} invalid entr${r.skipped == 1 ? 'y was' : 'ies were'} skipped.' : '';
    _snack(context, 'Imported ${incoming.length} connection(s) with clipboard sharing off.$skipped');
  }

  @override
  Widget build(BuildContext context) {
    final isAndroid = _isAndroid;
    return ListenableBuilder(
      listenable: settings,
      builder: (context, _) => ListView(
        padding: const EdgeInsets.symmetric(vertical: 8),
        children: [
          const _Header('Appearance'),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
            child: SegmentedButton<ThemeMode>(
              segments: const [
                ButtonSegment(value: ThemeMode.system, label: Text('System'), icon: Icon(Icons.brightness_auto)),
                ButtonSegment(value: ThemeMode.light, label: Text('Light'), icon: Icon(Icons.light_mode)),
                ButtonSegment(value: ThemeMode.dark, label: Text('Dark'), icon: Icon(Icons.dark_mode)),
              ],
              selected: {settings.themeMode},
              onSelectionChanged: (s) => settings.themeMode = s.first,
            ),
          ),
          if (isAndroid)
            SwitchListTile(
              key: const Key('setting-hide-status-bar'),
              value: settings.hideStatusBar,
              onChanged: (v) {
                settings.hideStatusBar = v;
                AppWindow.hideStatusBar(v);
              },
              title: const Text('Hide the status bar'),
              subtitle: const Text('Hides the time and battery while Cipher Desk is open. '
                  'Swipe down from the top edge to see them for a moment.'),
            ),
          const _Header('Sound'),
          SwitchListTile(
            key: const Key('setting-play-sound'),
            value: settings.playSound,
            onChanged: (v) => settings.playSound = v,
            title: const Text('Play sound from the other computer'),
            subtitle: const Text('Share screen only, and only if the other computer allows it on its '
                'Share screen page. A speaker button in the session silences it. '
                'Used from the next connection on.'),
          ),
          const _Header('Touch pointer'),
          const ListTile(
            title: Text('Size of the arrow that shows where you touch'),
            subtitle: Text('Normal is the size of the Windows pointer in the picture. Choose Off if '
                'the other computer already shows its own pointer where you touch.'),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
            child: SegmentedButton<TouchPointerSize>(
              key: const Key('setting-touch-pointer'),
              segments: const [
                ButtonSegment(value: TouchPointerSize.off, label: Text('Off')),
                ButtonSegment(value: TouchPointerSize.normal, label: Text('Normal')),
                ButtonSegment(value: TouchPointerSize.larger, label: Text('Larger (1.5\u00d7)')),
              ],
              selected: {settings.touchPointer},
              onSelectionChanged: (s) => settings.touchPointer = s.first,
            ),
          ),
          const _Header('Privacy & security'),
          if (isAndroid || _isWindows)
            SwitchListTile(
              key: const Key('setting-block-screenshots'),
              value: settings.blockScreenshots,
              onChanged: (v) {
                settings.blockScreenshots = v;
                SecureWindow.setEnabled(v);
              },
              title: const Text('Block screenshots'),
              subtitle: Text(isAndroid
                  ? 'Hides the remote screen from screenshots, screen recording and the recent-apps view.'
                  : 'Hides the remote screen you are viewing from screenshots, screen recording and screen sharing.'),
            ),
          SwitchListTile(
            key: const Key('setting-clipboard-default'),
            value: settings.clipboardDefault,
            onChanged: (v) => settings.clipboardDefault = v,
            title: const Text('Copy and paste for new connections'),
            subtitle: const Text(
                'Text and files. New Share screen connections always start with it on. '
                'You can change it for each connection.'),
          ),
          if (_isWindows)
            ListTile(
              key: const Key('setting-ask-again-windows'),
              leading: const Icon(Icons.fingerprint),
              title: const Text('Ask again for saved passwords'),
              subtitle: const Text('Windows Hello (fingerprint, face or PIN) is asked before a saved '
                  'password is used. Until it asks again, anyone who has this PC unlocked can connect. '
                  'After a restart or a new sign-in to Windows it asks once again, except with Never.'),
              trailing: DropdownButton<int>(
                value: settings.confirmSavedPassword ? settings.askAgainSeconds : _neverAsk,
                items: [
                  for (final c in askAgainChoices.entries)
                    DropdownMenuItem(value: c.key, child: Text(c.value)),
                  const DropdownMenuItem(value: _neverAsk, child: Text('Never (trusted PC)')),
                ],
                onChanged: (v) {
                  if (v != null) _setAskAgain(context, v);
                },
              ),
            ),
          if (isAndroid) const AskAgainTile(),
          ListTile(
            key: const Key('setting-idle'),
            leading: const Icon(Icons.timer_outlined),
            title: const Text('Disconnect when idle'),
            subtitle: const Text('Ends a session when you have not used it for this long.'),
            trailing: DropdownButton<int>(
              value: idleMinuteChoices().contains(settings.idleMinutes) ? settings.idleMinutes : null,
              items: [
                for (final m in idleMinuteChoices())
                  DropdownMenuItem(value: m, child: Text(_idleLabel(m))),
              ],
              onChanged: (v) {
                if (v != null) settings.idleMinutes = v;
              },
            ),
          ),
          _VideoSupportTile(windows: _isWindows, android: _isAndroid),
          ListTile(
            key: const Key('button-remove-passwords'),
            leading: const Icon(Icons.key_off_outlined),
            title: const Text('Remove all saved passwords'),
            subtitle: const Text('Do this before uninstalling on Linux, or before giving the device away.'),
            onTap: () => _removeAllPasswords(context),
          ),
          ListTile(
            leading: const Icon(Icons.verified_outlined),
            title: const Text('Trusted computers'),
            subtitle: const Text('Certificates you have approved'),
            onTap: () async {
              final p = await paths();
              if (!context.mounted) return;
              await Navigator.of(context).push(
                MaterialPageRoute<void>(
                    builder: (_) => TrustedComputersScreen(pinsPath: p.pins, connections: store.profiles)),
              );
            },
          ),
          const _Header('Connections'),
          ListTile(
            leading: const Icon(Icons.history),
            title: const Text('Connection history'),
            onTap: () => Navigator.of(context).push(
              MaterialPageRoute<void>(builder: (_) => _HistoryScreen(store: store)),
            ),
          ),
          ListTile(
            key: const Key('button-export'),
            leading: const Icon(Icons.upload_file_outlined),
            title: const Text('Export connections'),
            subtitle: const Text('Names, addresses and usernames only. Passwords are never exported.'),
            onTap: () => _export(context),
          ),
          ListTile(
            key: const Key('button-import'),
            leading: const Icon(Icons.download_outlined),
            title: const Text('Import connections'),
            subtitle: const Text('Imported connections have clipboard sharing turned off.'),
            onTap: () => _import(context),
          ),
          const _Header('Security defaults'),
          for (final line in securityDefaultsSummary())
            ListTile(
              dense: true,
              leading: const Icon(Icons.verified_user_outlined),
              title: Text(line),
            ),
          ListTile(
            leading: const Icon(Icons.help_outline),
            title: const Text('What error messages mean'),
            onTap: () => Navigator.of(context).push(
              MaterialPageRoute(builder: (_) => const _ErrorHelpScreen()),
            ),
          ),
          const _Header('About'),
          if (portableDir != null)
            ListTile(
              key: const Key('portable-info'),
              leading: const Icon(Icons.usb_outlined),
              title: const Text('Portable copy'),
              subtitle: Text('Connections and settings are kept in $portableDir. '
                  'Passwords are never stored there.'),
            ),
          ListTile(
            leading: const Icon(Icons.info_outline),
            title: const Text('Version'),
            subtitle: Text(coreSummary()),
          ),
          const ListTile(
            leading: Icon(Icons.gavel_outlined),
            title: Text('Licence'),
            subtitle: Text('Apache-2.0. Open source.'),
          ),
          ListTile(
            leading: const Icon(Icons.description_outlined),
            title: const Text('Open-source licences'),
            onTap: () => showLicensePage(context: context, applicationName: 'Cipher Desk'),
          ),
          // Creator credit: last, plain and small (deliberately not highlighted).
          Padding(
            key: const Key('creator'),
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 16),
            child: Text(
              'Created by Bensal',
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: Theme.of(context).colorScheme.onSurfaceVariant,
                  ),
            ),
          ),
        ],
      ),
    );
  }
}

class _Header extends StatelessWidget {
  const _Header(this.text);

  final String text;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 16, 16, 4),
      child: Text(
        text,
        style: Theme.of(context).textTheme.labelLarge?.copyWith(
              color: Theme.of(context).colorScheme.primary,
            ),
      ),
    );
  }
}

class _ErrorHelpScreen extends StatelessWidget {
  const _ErrorHelpScreen();

  @override
  Widget build(BuildContext context) {
    final errors = allConnectionErrors();
    return Scaffold(
      appBar: AppBar(title: const Text('Error messages')),
      body: ListView.separated(
        itemCount: errors.length,
        separatorBuilder: (_, _) => const Divider(height: 1),
        itemBuilder: (context, i) {
          final e = errors[i];
          return ListTile(
            leading: Icon(e.securityWarning ? Icons.gpp_maybe_outlined : Icons.info_outline),
            title: Text(e.title),
            subtitle: Text(e.advice),
          );
        },
      ),
    );
  }
}

/// The computers this device has approved, by the names of their connections.
class TrustedComputersScreen extends StatefulWidget {
  const TrustedComputersScreen({super.key, required this.pinsPath, required this.connections});

  final String pinsPath;
  final List<ConnectionProfile> connections;

  @override
  State<TrustedComputersScreen> createState() => _TrustedComputersScreenState();
}

class _TrustedComputersScreenState extends State<TrustedComputersScreen> {
  late List<KnownComputer> _items = _read();

  List<KnownComputer> _read() =>
      knownComputers(trustedComputers(pinsPath: widget.pinsPath), widget.connections);

  Future<void> _forget(KnownComputer c) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Forget ${c.title}?'),
        content: const Text('Next time you connect you will be asked to check its certificate again.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Forget')),
        ],
      ),
    );
    if (ok != true) return;
    for (final p in c.places) {
      forgetTrustedComputer(pinsPath: widget.pinsPath, endpoint: p.endpoint);
    }
    if (mounted) setState(() => _items = _read());
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Trusted computers')),
      body: _items.isEmpty
          ? const Center(child: Text('No trusted computers yet.'))
          : ListView.separated(
              itemCount: _items.length,
              separatorBuilder: (_, _) => const Divider(height: 1),
              itemBuilder: (context, i) {
                final c = _items[i];
                return ListTile(
                  title: Text(c.title),
                  subtitle: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (c.names.isEmpty) const Text('No saved connection with a name'),
                      for (final p in c.places)
                        Text(p.ask ? '${p.endpoint} (Ask to connect)' : p.endpoint),
                      SelectableText(c.fingerprint,
                          style: const TextStyle(fontFamily: 'monospace', fontSize: 12)),
                    ],
                  ),
                  trailing: IconButton(
                    tooltip: 'Forget',
                    icon: const Icon(Icons.delete_outline),
                    onPressed: () => _forget(c),
                  ),
                );
              },
            ),
    );
  }
}

class _HistoryScreen extends StatelessWidget {
  const _HistoryScreen({required this.store});

  final ProfileStore store;

  static String _outcome(String o) => switch (o) {
        'connected' => 'Connected',
        'cancelled' => 'Cancelled before connecting',
        _ => allConnectionErrors().where((e) => e.id == o).map((e) => e.title).firstOrNull ?? o,
      };

  static String _time(DateTime t) {
    String two(int n) => n.toString().padLeft(2, '0');
    return '${t.year}-${two(t.month)}-${two(t.day)} ${two(t.hour)}:${two(t.minute)}';
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Connection history')),
      body: ListenableBuilder(
        listenable: store,
        builder: (context, _) {
          final items = store.history;
          if (items.isEmpty) return const Center(child: Text('No connections yet.'));
          return ListView.builder(
            itemCount: items.length,
            itemBuilder: (context, i) {
              final h = items[i];
              final ok = h.outcome == 'connected';
              return ListTile(
                leading: Icon(ok ? Icons.check_circle_outline : Icons.info_outline),
                title: Text(store.byId(h.connectionId)?.displayName ?? 'Deleted connection'),
                subtitle: Text('${_time(h.time)} · ${_outcome(h.outcome)}'),
              );
            },
          );
        },
      ),
    );
  }
}

/// Android: shows the export text so it can be copied (no file picker there).
class _ExportTextDialog extends StatelessWidget {
  const _ExportTextDialog({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Export connections'),
      content: SizedBox(
        width: 400,
        child: SingleChildScrollView(
          child: SelectableText(text, style: const TextStyle(fontFamily: 'monospace', fontSize: 12)),
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Close')),
        FilledButton(
          onPressed: () {
            Clipboard.setData(ClipboardData(text: text));
            Navigator.pop(context);
          },
          child: const Text('Copy'),
        ),
      ],
    );
  }
}

/// Android: paste the text of an export.
class _ImportTextDialog extends StatefulWidget {
  const _ImportTextDialog();

  @override
  State<_ImportTextDialog> createState() => _ImportTextDialogState();
}

class _ImportTextDialogState extends State<_ImportTextDialog> {
  final _controller = TextEditingController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Import connections'),
      content: TextField(
        controller: _controller,
        maxLines: 8,
        decoration: const InputDecoration(hintText: 'Paste the exported text here'),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(onPressed: () => Navigator.pop(context, _controller.text), child: const Text('Import')),
      ],
    );
  }
}

/// What this device can do for the "Smooth" picture level: the graphics chip
/// that shows video here and the ones that can send it (Share screen).
/// Android: how a saved password is unlocked on this device, and how long that
/// lasts before the device asks again.
class AskAgainTile extends StatefulWidget {
  const AskAgainTile({super.key});

  /// Seconds and their names; the same choices as in `PasswordVault.kt`.
  static const choices = {
    30: 'Every time',
    15 * 60: 'After 15 minutes',
    60 * 60: 'After 1 hour',
    8 * 60 * 60: 'After 8 hours',
  };

  @override
  State<AskAgainTile> createState() => _AskAgainTileState();
}

class _AskAgainTileState extends State<AskAgainTile> {
  ({int seconds, bool biometrics})? _now;
  bool _changing = false;

  @override
  void initState() {
    super.initState();
    _read();
  }

  Future<void> _read() async {
    final now = await PasswordVault.askAgain();
    if (mounted) setState(() => _now = now);
  }

  Future<void> _set(int seconds) async {
    if (seconds == _now?.seconds) return;
    setState(() => _changing = true);
    final outcome = await PasswordVault.setAskAgain(seconds);
    await _read();
    if (!mounted) return;
    setState(() => _changing = false);
    if (outcome == VaultOutcome.ok) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(
      content: Text(outcome == VaultOutcome.locked
          ? "Not changed: it wasn't confirmed that it's you."
          : 'This could not be changed.'),
    ));
  }

  @override
  Widget build(BuildContext context) {
    final now = _now;
    final how = now == null
        ? ''
        : now.biometrics
            ? 'This device asks for your fingerprint, face or screen lock before it uses a saved password. '
            : 'This device asks for its screen lock (PIN, pattern or password) before it uses a saved '
                'password; it has no fingerprint or secure face unlock set up. ';
    return ListTile(
      key: const Key('setting-ask-again'),
      leading: const Icon(Icons.fingerprint),
      title: const Text('Ask again for saved passwords'),
      subtitle: Text('${how}Until it asks again, anyone who has this device unlocked can connect.'),
      trailing: DropdownButton<int>(
        value: AskAgainTile.choices.containsKey(now?.seconds) ? now?.seconds : null,
        items: [
          for (final c in AskAgainTile.choices.entries)
            DropdownMenuItem(value: c.key, child: Text(c.value)),
        ],
        onChanged: now == null || _changing ? null : (v) => _set(v ?? 30),
      ),
    );
  }
}

class _VideoSupportTile extends StatefulWidget {
  const _VideoSupportTile({required this.windows, required this.android});

  final bool windows;
  final bool android;

  @override
  State<_VideoSupportTile> createState() => _VideoSupportTileState();
}

class _VideoSupportTileState extends State<_VideoSupportTile> {
  Future<VideoSupport?>? _info;
  Future<String?>? _decoder;

  @override
  void initState() {
    super.initState();
    if (widget.windows) _info = HostService.videoInfo();
    if (widget.android) _decoder = videoDecoder();
  }

  @override
  Widget build(BuildContext context) {
    if (widget.android) {
      return FutureBuilder<String?>(
        future: _decoder,
        builder: (context, snap) {
          final name = snap.data;
          return ListTile(
            key: const Key('setting-video-support'),
            leading: Icon(name != null ? Icons.videocam_outlined : Icons.videocam_off_outlined),
            title: const Text('Smooth pictures on this device'),
            subtitle: Text(snap.connectionState != ConnectionState.done
                ? 'Checking the graphics chip…'
                : name == null
                    ? "This device's graphics chip can't do it; Smooth gives Best quality."
                    : 'Showing: graphics chip ($name).'),
          );
        },
      );
    }
    if (!widget.windows) {
      return const ListTile(
        key: Key('setting-video-support'),
        leading: Icon(Icons.videocam_off_outlined),
        title: Text('Smooth pictures on this device'),
        subtitle: Text('Not available here yet: choosing Smooth gives Best quality.'),
      );
    }
    return FutureBuilder<VideoSupport?>(
      future: _info,
      builder: (context, snap) {
        final info = snap.data;
        final String text;
        if (snap.connectionState != ConnectionState.done) {
          text = 'Checking the graphics chip…';
        } else if (info == null) {
          text = 'Could not check (the Share screen program is missing).';
        } else {
          final show = info.decoder == null
              ? 'Showing: no graphics chip can do it here; Smooth gives Best quality.'
              : 'Showing: graphics chip (${displayVideoName(info.decoder!)}).';
          final send = info.encoders.isEmpty
              ? 'Sending (Share screen): no graphics chip encoder; viewers get Best quality.'
              : 'Sending (Share screen): ${info.encoders.map(displayVideoName).join(', ')}.';
          text = '$show\n$send';
        }
        final on = info?.decoder != null;
        return ListTile(
          key: const Key('setting-video-support'),
          leading: Icon(on ? Icons.videocam_outlined : Icons.videocam_off_outlined),
          title: const Text('Smooth pictures on this device'),
          subtitle: Text(text),
        );
      },
    );
  }
}
