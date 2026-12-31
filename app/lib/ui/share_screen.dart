import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../state/host_service.dart';
import '../state/share.dart';
import '../state/trusted_device.dart';
import 'trusted_devices_dialog.dart';

/// "Share this screen" (Windows): lets a phone or another computer see and
/// control this screen with the Share screen method, while it stays visible
/// and usable here.
class ShareScreenPage extends StatefulWidget {
  const ShareScreenPage({super.key, required this.share});

  final ShareController share;

  @override
  State<ShareScreenPage> createState() => _ShareScreenPageState();
}

class _ShareScreenPageState extends State<ShareScreenPage> {
  late final _user = TextEditingController(text: widget.share.username);
  late final _port = TextEditingController(text: '${widget.share.port}');
  String? _shownPassword;
  List<String> _addresses = const [];

  // Sign-in-screen service state.
  HostServiceStatus _service = HostServiceStatus.none;
  bool _serviceBusy = false;
  String? _serviceFingerprint;
  String? _serviceShownPassword;

  @override
  void initState() {
    super.initState();
    _loadAddresses();
    _refreshService();
    widget.share.onFileReceived = (name) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(
        content: Text('Received "$name" from the viewer into the Received folder.'),
      ));
    };
  }

  /// Picks files on this computer and offers them to the viewer to download.
  Future<void> _sendFiles() async {
    final files = await openFiles();
    if (files.isEmpty) return;
    widget.share.sendFiles(files.map((f) => f.path).toList());
    if (!mounted) return;
    final many = files.length > 1;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(
      content: Text(many
          ? 'Offering ${files.length} files to the viewer…'
          : 'Offering "${files.first.name}" to the viewer…'),
    ));
  }

  Future<void> _refreshService() async {
    if (!HostService.supported) return;
    final status = await HostService.status();
    final fp = status.installed ? await HostService.fingerprint() : null;
    if (mounted) {
      setState(() {
        _service = status;
        _serviceFingerprint = fp;
      });
    }
  }

  @override
  void dispose() {
    widget.share.onFileReceived = null;
    _user.dispose();
    _port.dispose();
    super.dispose();
  }

  Future<void> _loadAddresses() async {
    try {
      final list = await NetworkInterface.list(type: InternetAddressType.IPv4);
      final found = <String>[
        for (final i in list)
          for (final a in i.addresses)
            if (!a.isLoopback) '${a.address}  (${i.name})',
      ];
      // Tailscale first: it is the one to use away from home.
      found.sort((a, b) => (b.startsWith('100.') ? 1 : 0) - (a.startsWith('100.') ? 1 : 0));
      if (mounted) setState(() => _addresses = found);
    } on Object {
      // Addresses are only a hint.
    }
  }

  void _snack(String text) =>
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));

  Future<void> _copy(String label, String text) async {
    await Clipboard.setData(ClipboardData(text: text));
    _snack('$label copied');
  }

  Future<void> _confirmNewPassword() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Make a new password?'),
        content: const Text(
            'The old one stops working at once. A connected device is disconnected, and phones '
            'and computers that saved the old password will need the new one.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          FilledButton(
            key: const Key('share-new-password-confirm'),
            onPressed: () => Navigator.pop(context, true),
            child: const Text('New password'),
          ),
        ],
      ),
    );
    if (ok == true) {
      await widget.share.newPassword();
      if (mounted) setState(() => _shownPassword = null);
    }
  }

  /// Asks the user to type their own sharing password. Returns it, or null if
  /// cancelled. A short one can't be saved.
  Future<String?> _askCustomPassword() async {
    final result = await showDialog<String>(
      context: context,
      builder: (_) => const _CustomPasswordDialog(),
    );
    return (result != null && result.isNotEmpty) ? result : null;
  }

  Future<void> _setOwnInSessionPassword() async {
    final pw = await _askCustomPassword();
    if (pw == null) return;
    if (await widget.share.setOwnPassword(pw)) {
      if (mounted) setState(() => _shownPassword = null);
      _snack('Password saved. The old one no longer works.');
    } else {
      _snack("That password couldn't be saved.");
    }
  }

  Future<void> _setOwnServicePassword() async {
    final pw = await _askCustomPassword();
    if (pw == null) return;
    await _runService(() async {
      if (await HostService.setOwnPassword(pw)) {
        if (mounted) setState(() => _serviceShownPassword = null);
      } else {
        _snack("That password couldn't be saved.");
      }
    }, 'The admin prompt was declined.');
  }

  Future<void> _saveSettings() async {
    final port = int.tryParse(_port.text.trim());
    if (_user.text.trim().isEmpty || port == null || port < 1 || port > 65535) {
      _snack('Enter a username and a port from 1 to 65535.');
      return;
    }
    await widget.share.update(username: _user.text, port: port);
    _snack(widget.share.restartsLater
        ? 'Saved. Used as soon as the connected device has left.'
        : 'Saved');
  }

  /// The devices the background service trusts. Showing and removing them
  /// needs the admin prompt: the list is kept in its locked folder.
  Future<void> _serviceTrustedDevices() async {
    Future<List<TrustedDevice>?> ask(Future<List<TrustedDevice>?> Function() action) async {
      try {
        final list = await action();
        if (list == null) _snack('That did not work. Update the background service, then try again.');
        return list;
      } on ElevationCancelled {
        _snack('The admin prompt was declined.');
        return null;
      }
    }

    setState(() => _serviceBusy = true);
    final devices = await ask(HostService.trustedDevices);
    if (!mounted) return;
    setState(() => _serviceBusy = false);
    if (devices == null) return;
    await showDialog<void>(
      context: context,
      builder: (_) => TrustedDevicesDialog(
        devices: devices,
        remove: (id) => ask(() => HostService.removeTrusted(id)),
      ),
    );
  }

  /// The devices always allowed when sharing is started by hand.
  Future<void> _ownTrustedDevices() async {
    final devices = await widget.share.trustedDevices();
    if (!mounted) return;
    await showDialog<void>(
      context: context,
      builder: (_) => TrustedDevicesDialog(
        devices: devices,
        remove: (id) async {
          final left = await widget.share.removeTrusted(id);
          if (left == null) _snack('That did not work. Please try again.');
          return left;
        },
      ),
    );
  }

  /// "Smooth" picture level: which graphics chip makes the video here.
  Widget _videoEncoderTile() {
    final encoders = _service.videoEncoders;
    final chosen = _service.videoEncoder;
    if (encoders.isEmpty) {
      return const ListTile(
        key: Key('service-video-encoder'),
        contentPadding: EdgeInsets.zero,
        leading: Icon(Icons.videocam_off_outlined),
        title: Text('Video encoder'),
        subtitle: Text('This PC has no graphics chip that makes video. Viewers who '
            'choose Smooth get Best quality instead.'),
      );
    }
    // A chosen encoder that is no longer on this PC shows as automatic.
    final value = chosen != null && encoders.contains(chosen) ? chosen : null;
    return ListTile(
      key: const Key('service-video-encoder'),
      contentPadding: EdgeInsets.zero,
      leading: const Icon(Icons.videocam_outlined),
      title: const Text('Video encoder'),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text('For viewers who choose Smooth. Graphics chip only: '
              'if it can\'t be used, they get Best quality.'),
          DropdownButton<String?>(
            key: const Key('service-video-encoder-choice'),
            isExpanded: true,
            value: value,
            items: [
              const DropdownMenuItem<String?>(
                value: null,
                child: Text('Automatic (best graphics chip)'),
              ),
              for (final name in encoders)
                DropdownMenuItem<String?>(
                  value: name,
                  child: Text(displayVideoName(name), overflow: TextOverflow.ellipsis),
                ),
            ],
            onChanged: _serviceBusy
                ? null
                : (name) {
                    if (name == value) return;
                    final number = name == null ? null : encoders.indexOf(name) + 1;
                    _runService(() => HostService.setVideoEncoder(number),
                        'Not changed (the admin prompt was declined).');
                  },
          ),
        ],
      ),
    );
  }

  Future<void> _runService(Future<void> Function() action, String cancelled) async {
    setState(() => _serviceBusy = true);
    try {
      await action();
      await _refreshService();
    } on ElevationCancelled {
      _snack(cancelled);
    } finally {
      if (mounted) setState(() => _serviceBusy = false);
    }
  }

  /// Turns on two-step verification: shows the key to add to Google
  /// Authenticator, then asks for a code to confirm it works.
  Future<void> _setUpTwoStep() async {
    (String, String, List<String>)? setup;
    try {
      setup = await HostService.beginTwoStep();
    } on ElevationCancelled {
      _snack('Two-step verification was not turned on (the admin prompt was declined).');
      return;
    }
    if (setup == null || !mounted) {
      _snack('Two-step verification could not be set up. Please try again.');
      return;
    }
    final (key, account, qr) = setup;
    while (mounted) {
      final code = await showDialog<String>(
        context: context,
        barrierDismissible: false,
        builder: (_) => _TwoStepSetupDialog(setupKey: key, account: account, qr: qr),
      );
      if (code == null) return;
      bool ok;
      try {
        ok = await HostService.finishTwoStep(code);
      } on ElevationCancelled {
        _snack('The admin prompt was declined.');
        return;
      }
      if (ok) {
        await _refreshService();
        _snack('Two-step verification is on. Each new device asks for a code once.');
        return;
      }
      _snack('That code did not match. Check the phone\'s time and try the new code.');
    }
  }

  Future<void> _turnOffTwoStep() async {
    await _runService(HostService.twoStepOff, 'The admin prompt was declined.');
  }

  Future<void> _installService() async {
    // Sharing on the same port in this window would clash with the service.
    if (widget.share.isOn) widget.share.stop();
    await _runService(() async {
      final (status, password) = await HostService.install();
      if (!status.installed) {
        final why = status.error;
        _snack(why == null
            ? 'Sign-in screen access could not be turned on. Please try again.'
            : 'Sign-in screen access could not be turned on: $why');
        return;
      }
      if (password != null && mounted) {
        setState(() => _serviceShownPassword = password);
        await _serviceInstalledDialog(password);
      }
    }, 'Sign-in screen access was not turned on (the admin prompt was declined).');
  }

  Future<void> _serviceInstalledDialog(String password) async {
    await showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Sign-in screen access is on'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              'From the other device, connect with method "Share screen" using this '
              'password. It is also shown on this page. Keep it safe.',
            ),
            const SizedBox(height: 12),
            SelectableText(password, style: const TextStyle(fontFamily: 'monospace', fontSize: 16)),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () {
              Clipboard.setData(ClipboardData(text: password));
              Navigator.pop(context);
            },
            child: const Text('Copy'),
          ),
          FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Done')),
        ],
      ),
    );
  }

  Future<void> _removeService() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Turn off sign-in screen access?'),
        content: const Text(
          'This removes the background service. You can still share this screen the '
          'normal way while signed in.',
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('Turn off')),
        ],
      ),
    );
    if (ok != true) return;
    setState(() => _serviceShownPassword = null);
    await _runService(HostService.uninstall,
        'It was not turned off (the admin prompt was declined).');
  }

  /// The "sign in from home" section: install/remove the background service
  /// that lets Share screen reach the Windows sign-in and lock screens.
  Widget _signInScreenCard(ColorScheme scheme) {
    final missing = HostService.exePath() == null;
    final installed = _service.installed;
    // A portable copy leaves another version's service alone (a test copy
    // must not change the installed Cipher Desk).
    if (widget.share.portable && installed && _service.needsUpdate) {
      return const Card(
        child: ListTile(
          key: Key('service-of-the-installed'),
          leading: Icon(Icons.verified_user_outlined),
          title: Text('Always-on sharing belongs to the installed Cipher Desk'),
          subtitle: Text('It goes on as before. This portable copy can share beside it, with its '
              'own port and its own password: press Start sharing and use the ones shown below. '
              '"Ask to connect" always goes to the installed one.'),
        ),
      );
    }
    final children = <Widget>[
      // The primary control: one switch that makes this PC always available to
      // connect without anyone clicking Start Sharing — it runs
      // a background service that also reaches the Windows sign-in/lock screen.
      SwitchListTile(
        key: const Key('service-always-allow'),
        contentPadding: EdgeInsets.zero,
        value: installed,
        onChanged: (missing || _serviceBusy)
            ? null
            : (on) => on ? _installService() : _removeService(),
        secondary: Icon(installed ? Icons.verified_user : Icons.vpn_key_outlined,
            color: installed ? scheme.primary : null),
        title: const Text('Always allow connections to this PC'),
        subtitle: const Text(
          'Stay ready to connect without pressing Start Sharing — even at the '
          'Windows sign-in or lock screen. Asks for administrator approval once.',
        ),
      ),
    ];

    if (missing) {
      children.add(const Padding(
        padding: EdgeInsets.only(top: 12),
        child: Text('Available in the installed app (not in this build).'),
      ));
    } else if (_serviceBusy) {
      children.add(const Padding(
        padding: EdgeInsets.only(top: 16),
        child: Center(child: CircularProgressIndicator()),
      ));
    } else if (!installed) {
      children.add(const Padding(
        padding: EdgeInsets.only(top: 4),
        child: Text('Off — you start sharing manually below each time.'),
      ));
    } else {
      children.addAll([
        if (_service.needsUpdate) ...[
          const SizedBox(height: 8),
          Card(
            color: scheme.tertiaryContainer,
            child: ListTile(
              leading: const Icon(Icons.system_update_alt),
              title: const Text('Update the background service'),
              subtitle: const Text(
                'This app was updated. Update the background part too, so it gets '
                'the same fixes. Asks for administrator approval once.',
              ),
              trailing: FilledButton(
                key: const Key('service-update'),
                onPressed: () => _runService(() async {
                  final status = await HostService.update();
                  if (!status.installed) {
                    final why = status.error;
                    _snack(why == null
                        ? 'The update did not finish. Please try again.'
                        : 'The update did not finish: $why');
                  } else {
                    _snack('The background service is up to date.');
                  }
                }, 'Not updated (the admin prompt was declined).'),
                child: const Text('Update'),
              ),
            ),
          ),
        ],
        const SizedBox(height: 8),
        ListTile(
          contentPadding: EdgeInsets.zero,
          leading: Icon(_service.running ? Icons.check_circle_outline : Icons.pause_circle_outline,
              color: _service.running ? Colors.green : null),
          title: Text(_service.running
              ? 'On — the sign-in screen can be reached'
              : 'Installed, starting…'),
          subtitle: const Text('On the other device: New connection, method Share, with these:'),
        ),
        ListTile(
          contentPadding: EdgeInsets.zero,
          leading: const Icon(Icons.lan_outlined),
          title: const Text('Computer address'),
          subtitle: Text(_addresses.isEmpty ? 'Not connected to a network' : _addresses.join('\n')),
          isThreeLine: _addresses.length > 1,
        ),
        ListTile(
          key: const Key('service-user-port'),
          contentPadding: EdgeInsets.zero,
          leading: const Icon(Icons.person_outline),
          title: const Text('Username and port'),
          subtitle: Text('Username ${_service.username ?? 'cipher'} · port ${_service.port ?? 3395}'),
        ),
        ListTile(
          contentPadding: EdgeInsets.zero,
          leading: const Icon(Icons.password),
          title: const Text('Sign-in sharing password'),
          subtitle: Text(_serviceShownPassword ?? '•••• •••• •••• ••••'),
          trailing: Wrap(children: [
            IconButton(
              key: const Key('service-show-password'),
              tooltip: _serviceShownPassword == null ? 'Show' : 'Hide',
              icon: Icon(_serviceShownPassword == null ? Icons.visibility : Icons.visibility_off),
              onPressed: () async {
                if (_serviceShownPassword != null) {
                  setState(() => _serviceShownPassword = null);
                  return;
                }
                try {
                  final p = await HostService.showPassword();
                  if (mounted) setState(() => _serviceShownPassword = p);
                } on ElevationCancelled {
                  _snack('The admin prompt was declined.');
                }
              },
            ),
            IconButton(
              key: const Key('service-set-password'),
              tooltip: 'Set your own password',
              icon: const Icon(Icons.edit_outlined),
              onPressed: _setOwnServicePassword,
            ),
            IconButton(
              key: const Key('service-new-password'),
              tooltip: 'Make a random password',
              icon: const Icon(Icons.refresh),
              onPressed: () => _runService(() async {
                final p = await HostService.newPassword();
                if (mounted) setState(() => _serviceShownPassword = p);
              }, 'The admin prompt was declined.'),
            ),
          ]),
        ),
        if (_serviceFingerprint case final code?)
          ListTile(
            key: const Key('service-fingerprint'),
            contentPadding: EdgeInsets.zero,
            leading: const Icon(Icons.verified_user_outlined),
            title: const Text('Identity code (certificate fingerprint)'),
            subtitle: Text(
              '$code\nThe first time, connect only if the other device shows the same one.',
              style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
            ),
            trailing: IconButton(
              tooltip: 'Copy identity code',
              icon: const Icon(Icons.copy),
              onPressed: () => _copy('Identity code', code),
            ),
          ),
        SwitchListTile(
          key: const Key('service-two-step'),
          contentPadding: EdgeInsets.zero,
          secondary: const Icon(Icons.phonelink_lock_outlined),
          title: const Text('Two-step verification (Google Authenticator)'),
          subtitle: Text(_service.twoStep
              ? 'On — a new device also needs the 6-digit code from your phone '
                  '(then it is remembered for 30 days).'
              : 'Off — the password is enough.'),
          value: _service.twoStep,
          onChanged: (on) => on ? _setUpTwoStep() : _turnOffTwoStep(),
        ),
        SwitchListTile(
          key: const Key('service-ask'),
          contentPadding: EdgeInsets.zero,
          secondary: const Icon(Icons.front_hand_outlined),
          title: const Text('Ask to connect'),
          subtitle: Text(_service.ask
              ? 'On — anyone who reaches this PC can ask without a password; '
                  'someone here must click Allow.'
              : 'Off — only the password works. Turn on when someone here will '
                  'allow you in.'),
          value: _service.ask,
          onChanged: (on) => _runService(() => HostService.setAsk(on),
              'Not changed (the admin prompt was declined).'),
        ),
        SwitchListTile(
          key: const Key('service-ask-control'),
          contentPadding: EdgeInsets.zero,
          secondary: const Icon(Icons.mouse_outlined),
          title: const Text('Ask before another device takes control'),
          subtitle: Text(_service.askControl
              ? 'On — whoever is in control is asked first; no answer in 30 seconds means No. '
                  'Turn off if you use this PC alone from several devices: nobody can answer on '
                  'a device you left connected.'
              : 'Off — a device that knows the password can take control at once.'),
          value: _service.askControl,
          onChanged: (on) => _runService(() => HostService.setAskControl(on),
              'Not changed (the admin prompt was declined).'),
        ),
        SwitchListTile(
          key: const Key('service-sound'),
          contentPadding: EdgeInsets.zero,
          secondary: const Icon(Icons.volume_up_outlined),
          title: const Text('Let the other device hear this PC'),
          subtitle: Text(_service.sound
              ? 'On — the device in control can play what this PC plays (never a microphone), once '
                  'its user turned on the sound in the settings there. This PC\'s own speakers stay on.'
              : 'Off — no sound leaves this PC.'),
          value: _service.sound,
          onChanged: (on) => _runService(() => HostService.setSound(on),
              'Not changed (the admin prompt was declined).'),
        ),
        ListTile(
          key: const Key('service-trusted'),
          contentPadding: EdgeInsets.zero,
          leading: const Icon(Icons.devices_outlined),
          title: const Text('Trusted devices'),
          subtitle: const Text('Devices always allowed without asking, or remembered after the '
              '6-digit code. Look at them, or remove one. Asks for administrator approval.'),
          trailing: const Icon(Icons.chevron_right),
          onTap: _serviceTrustedDevices,
        ),
        SwitchListTile(
          key: const Key('service-tailscale-only'),
          contentPadding: EdgeInsets.zero,
          secondary: const Icon(Icons.vpn_lock_outlined),
          title: const Text('Only over Tailscale (recommended)'),
          subtitle: Text(_service.tailscaleOnly
              ? 'On — devices on your own network or the internet are refused.'
              : 'Off — any network that can reach this PC may try to sign in.'),
          value: _service.tailscaleOnly,
          onChanged: (on) => _runService(() => HostService.setTailscaleOnly(on),
              'Not changed (the admin prompt was declined).'),
        ),
        SwitchListTile(
          key: const Key('service-graphics'),
          contentPadding: EdgeInsets.zero,
          secondary: const Icon(Icons.memory_outlined),
          title: const Text('Use graphics for screen capture'),
          subtitle: Text(_service.graphics
              ? 'On — the screen is grabbed with the graphics chip; falls back to '
                  'the usual way by itself if it can\'t be used.'
              : 'Off — the usual way. Turn on for a smoother picture.'),
          value: _service.graphics,
          onChanged: (on) => _runService(() => HostService.setGraphics(on),
              'Not changed (the admin prompt was declined).'),
        ),
        SwitchListTile(
          key: const Key('service-smooth'),
          contentPadding: EdgeInsets.zero,
          secondary: const Icon(Icons.speed_outlined),
          title: const Text('Smoother capture'),
          subtitle: Text(!_service.graphics
              ? 'Needs "Use graphics for screen capture" on.'
              : _service.smooth
                  ? 'On — only the changed parts of the screen are checked. '
                      'Turn off if the picture looks wrong.'
                  : 'Off — the whole screen is compared each time. Turn on for a smoother picture.'),
          value: _service.graphics && _service.smooth,
          onChanged: _service.graphics
              ? (on) => _runService(() => HostService.setSmooth(on),
                  'Not changed (the admin prompt was declined).')
              : null,
        ),
        _videoEncoderTile(),
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            key: const Key('service-remove'),
            onPressed: _removeService,
            icon: const Icon(Icons.delete_outline),
            label: const Text('Turn off sign-in screen access'),
          ),
        ),
        Text(
          'Keep this computer plugged in and not sleeping.',
          style: Theme.of(context).textTheme.bodySmall,
        ),
      ]);
    }

    return Card(
      color: scheme.secondaryContainer,
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: children),
      ),
    );
  }

  /// What belongs to sharing started by hand.
  List<Widget> _byHand(ShareController s, ColorScheme scheme) => [
        Text('To connect, enter these in Cipher Desk on the other device',
            style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 4),
        const Text('New connection → method "Share screen".'),
        const SizedBox(height: 8),
        Card(
          child: Column(
            children: [
              ListTile(
                leading: const Icon(Icons.lan_outlined),
                title: const Text('Computer address'),
                subtitle: Text(_addresses.isEmpty
                    ? 'Not connected to a network'
                    : _addresses.join('\n')),
                isThreeLine: _addresses.length > 1,
              ),
              ListTile(
                leading: const Icon(Icons.numbers),
                title: const Text('Port'),
                subtitle: Text('${s.port}'),
              ),
              ListTile(
                leading: const Icon(Icons.person_outline),
                title: const Text('Username'),
                subtitle: Text(s.username),
                trailing: IconButton(
                  tooltip: 'Copy username',
                  icon: const Icon(Icons.copy),
                  onPressed: () => _copy('Username', s.username),
                ),
              ),
              ListTile(
                key: const Key('share-password'),
                leading: const Icon(Icons.password),
                title: const Text('Password'),
                // Masked while someone is viewing: they can see this window.
                subtitle: Text(!s.hasPassword
                    ? 'No password yet'
                    : (s.status == ShareStatus.viewing
                        ? '•••• •••• •••• •••• (hidden while someone is viewing)'
                        : (_shownPassword ?? '•••• •••• •••• ••••'))),
                trailing: Wrap(
                  children: [
                    IconButton(
                      key: const Key('share-password-show'),
                      tooltip: _shownPassword == null ? 'Show password' : 'Hide password',
                      icon: Icon(_shownPassword == null ? Icons.visibility : Icons.visibility_off),
                      onPressed: !s.hasPassword || s.status == ShareStatus.viewing
                          ? null
                          : () => setState(() =>
                              _shownPassword = _shownPassword == null ? s.revealPassword() : null),
                    ),
                    IconButton(
                      key: const Key('share-set-password'),
                      tooltip: 'Set your own password',
                      icon: const Icon(Icons.edit_outlined),
                      onPressed: _setOwnInSessionPassword,
                    ),
                    IconButton(
                      key: const Key('share-new-password'),
                      tooltip: 'Make a random password',
                      icon: const Icon(Icons.refresh),
                      onPressed: _confirmNewPassword,
                    ),
                  ],
                ),
              ),
              ListTile(
                leading: const Icon(Icons.verified_user_outlined),
                title: const Text('Identity code (certificate fingerprint)'),
                subtitle: Text(
                  s.fingerprint ?? 'Not available',
                  style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
                ),
                trailing: s.fingerprint == null
                    ? null
                    : IconButton(
                        tooltip: 'Copy identity code',
                        icon: const Icon(Icons.copy),
                        onPressed: () => _copy('Identity code', s.fingerprint!),
                      ),
              ),
              const Padding(
                padding: EdgeInsets.fromLTRB(16, 0, 16, 12),
                child: Text(
                  'The first time, the other device shows an identity code. '
                  'Connect only if it matches the one above.',
                ),
              ),
            ],
          ),
        ),
        const SizedBox(height: 16),
        Text('Settings', style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 8),
        TextField(
          key: const Key('share-username'),
          controller: _user,
          decoration: const InputDecoration(
            labelText: 'Username for viewers',
            helperText: 'Any name. It is not your Windows account.',
            border: OutlineInputBorder(),
          ),
        ),
        const SizedBox(height: 12),
        TextField(
          key: const Key('share-port'),
          controller: _port,
          keyboardType: TextInputType.number,
          decoration: const InputDecoration(
            labelText: 'Port',
            helperText: 'Usually 3395.',
            border: OutlineInputBorder(),
          ),
        ),
        const SizedBox(height: 8),
        Align(
          alignment: Alignment.centerRight,
          child: FilledButton.tonal(onPressed: _saveSettings, child: const Text('Save')),
        ),
        SwitchListTile(
          key: const Key('share-auto-start'),
          title: const Text('Start sharing when Cipher Desk opens'),
          value: s.startWhenAppOpens,
          onChanged: (v) => s.update(startWhenAppOpens: v),
        ),
        SwitchListTile(
          key: const Key('share-sign-in'),
          title: const Text('Open Cipher Desk when I sign in to Windows'),
          subtitle: const Text('Together with the switch above, sharing is ready after a restart.'),
          value: s.openAtSignIn,
          onChanged: (v) async {
            if (!await s.setOpenAtSignIn(v) && mounted) {
              _snack('Windows did not allow this change.');
            }
          },
        ),
        SwitchListTile(
          key: const Key('share-ask-before'),
          title: const Text('Ask me before each connection'),
          subtitle: const Text(
              'Someone with the password still has to be allowed from this PC. '
              'Leave off if you connect while away from home.'),
          value: s.askBeforeConnecting,
          onChanged: (v) => s.update(askBeforeConnecting: v),
        ),
        if (s.askBeforeConnecting)
          ListTile(
            key: const Key('share-trusted'),
            leading: const Icon(Icons.devices_outlined),
            title: const Text('Trusted devices'),
            subtitle: const Text('Devices always allowed without asking. Look at them, or remove one.'),
            trailing: const Icon(Icons.chevron_right),
            onTap: _ownTrustedDevices,
          ),
        SwitchListTile(
          key: const Key('share-sound'),
          title: const Text('Let the other device hear this PC'),
          subtitle: const Text(
              'Plays what this PC plays (never a microphone) on the device in control, once its '
              'user turned on the sound in the settings there. This PC\'s own speakers stay on. '
              'Always-on sharing has its own switch above.'),
          value: s.allowSound,
          onChanged: (v) => s.update(allowSound: v),
        ),
        const SizedBox(height: 8),
        if (Platform.isWindows)
          Align(
            alignment: Alignment.centerLeft,
            child: TextButton.icon(
              key: const Key('share-copy-log'),
              onPressed: () async {
                final log = await widget.share.diagnosticLog();
                if (!mounted) return;
                if (log.isEmpty) {
                  _snack('No diagnostic log yet — start sharing first.');
                  return;
                }
                await Clipboard.setData(ClipboardData(text: log));
                _snack('Diagnostic log copied to clipboard.');
              },
              icon: const Icon(Icons.bug_report_outlined),
              label: const Text('Copy diagnostic log'),
            ),
          ),
        const SizedBox(height: 8),
        Card(
          color: scheme.secondaryContainer,
          child: const Padding(
            padding: EdgeInsets.all(12),
            child: Text(
              'Good to know\n'
              '• Keep this computer signed in and unlocked. Windows hides the lock '
              'screen, password prompts and admin windows from sharing apps.\n'
              '• The viewer can see and use the Cipher Desk window too. The '
              'password stays hidden while someone is viewing.\n'
              '• Use it on your own network or through Tailscale. Do not open the '
              'port on your router.',
            ),
          ),
        ),
      ];

  @override
  Widget build(BuildContext context) {
    final s = widget.share;
    final scheme = Theme.of(context).colorScheme;
    return ListenableBuilder(
      listenable: s,
      builder: (context, _) {
        final alwaysOn = _service.installed && !widget.share.portable && !s.isOn;
        return ListView(
          padding: const EdgeInsets.all(16),
          children: [
            Text('Share this screen', style: Theme.of(context).textTheme.headlineSmall),
            const SizedBox(height: 4),
            const Text(
              'Lets your phone or another computer see and control this screen. '
              'The screen stays on and usable here, so people at this computer see everything.',
            ),
            const SizedBox(height: 16),
            // Always-on sharing has its own password: the ones for sharing by hand
            // would only be mixed up with it.
            if (alwaysOn) ...[
              _signInScreenCard(scheme),
              const SizedBox(height: 16),
              Card(
                child: ExpansionTile(
                  key: const Key('share-by-hand'),
                  leading: const Icon(Icons.pan_tool_alt_outlined),
                  title: const Text('Sharing started by hand'),
                  subtitle: const Text('Not in use while always-on sharing is on. It has a password of its own.'),
                  childrenPadding: const EdgeInsets.all(16),
                  expandedCrossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    _StatusCard(share: s),
                    const SizedBox(height: 16),
                    ..._byHand(s, scheme),
                  ],
                ),
              ),
            ] else ...[
              _StatusCard(share: s),
              const SizedBox(height: 16),
              if (s.status == ShareStatus.viewing) ...[
                Align(
                  alignment: Alignment.centerLeft,
                  child: OutlinedButton.icon(
                    key: const Key('share-send-file'),
                    onPressed: _sendFiles,
                    icon: const Icon(Icons.upload_file_outlined),
                    label: const Text('Send a file to the viewer'),
                  ),
                ),
                const Padding(
                  padding: EdgeInsets.only(top: 4, bottom: 16),
                  child: Text(
                    'Files the viewer sends you arrive in the Received folder '
                    'inside Cipher Desk’s data folder.',
                  ),
                ),
              ],
              if (HostService.supported) ...[
                _signInScreenCard(scheme),
                const SizedBox(height: 16),
              ],
              ..._byHand(s, scheme),
            ],
          ],
        );
      },
    );
  }
}

class _StatusCard extends StatelessWidget {
  const _StatusCard({required this.share});

  final ShareController share;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final (icon, title, color) = switch (share.status) {
      ShareStatus.off => (Icons.desktop_access_disabled, 'Sharing is off', scheme.surfaceContainerHighest),
      ShareStatus.starting => (Icons.hourglass_top, 'Starting…', scheme.surfaceContainerHighest),
      ShareStatus.waiting => (Icons.desktop_windows, 'Sharing is on: waiting for a viewer', scheme.primaryContainer),
      ShareStatus.approvalPending => (Icons.pan_tool_outlined, 'Someone wants to connect to this PC', scheme.tertiaryContainer),
      ShareStatus.viewing => (Icons.visibility, 'Someone is viewing and controlling this screen', scheme.tertiaryContainer),
      ShareStatus.lockedOut => (Icons.lock_clock, 'Sharing is on, but paused after wrong passwords', scheme.errorContainer),
      ShareStatus.failed => (Icons.error_outline, 'Sharing stopped', scheme.errorContainer),
    };
    return Card(
      color: color,
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(icon),
                const SizedBox(width: 12),
                Expanded(
                  child: Text(title,
                      key: const Key('share-status'),
                      style: Theme.of(context).textTheme.titleMedium),
                ),
              ],
            ),
            if (share.message != null) ...[
              const SizedBox(height: 8),
              Text(share.message!),
            ],
            const SizedBox(height: 12),
            if (share.status == ShareStatus.approvalPending) ...[
              Text('Device asking: ${share.askingAddress ?? 'unknown'}',
                  key: const Key('share-asking')),
              const SizedBox(height: 4),
              const Text('Allow this connection? If you do nothing, it is '
                  'refused in a few seconds.'),
              if (share.askingAddress != null &&
                  ShareController.canAlwaysAllow(share.askingAddress!))
                CheckboxListTile(
                  key: const Key('share-always-allow'),
                  contentPadding: EdgeInsets.zero,
                  controlAffinity: ListTileControlAffinity.leading,
                  title: const Text('Always allow this device'),
                  value: share.alwaysAllow,
                  onChanged: (v) => share.setAlwaysAllow(v ?? false),
                ),
              const SizedBox(height: 12),
              Row(
                children: [
                  Expanded(
                    child: FilledButton.icon(
                      key: const Key('share-approve'),
                      onPressed: () => share.approve(true),
                      icon: const Icon(Icons.check),
                      label: const Text('Allow'),
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: FilledButton.icon(
                      key: const Key('share-reject'),
                      style: FilledButton.styleFrom(
                          backgroundColor: scheme.error, foregroundColor: scheme.onError),
                      onPressed: () => share.approve(false),
                      icon: const Icon(Icons.block),
                      label: const Text('Refuse'),
                    ),
                  ),
                ],
              ),
            ] else
              share.isOn
                  ? FilledButton.icon(
                      key: const Key('share-stop'),
                      style: FilledButton.styleFrom(backgroundColor: scheme.error, foregroundColor: scheme.onError),
                      onPressed: share.stop,
                      icon: const Icon(Icons.stop),
                      label: const Text('Stop sharing'),
                    )
                  : FilledButton.icon(
                      key: const Key('share-start'),
                      onPressed: share.hasPassword ? share.start : null,
                      icon: const Icon(Icons.play_arrow),
                      label: const Text('Start sharing'),
                    ),
          ],
        ),
      ),
    );
  }
}

/// Shown at the top of every page while someone is viewing this screen.
class SharingBanner extends StatelessWidget {
  const SharingBanner({super.key, required this.share});

  final ShareController share;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: share,
      builder: (context, _) {
        if (share.status != ShareStatus.viewing) return const SizedBox.shrink();
        final scheme = Theme.of(context).colorScheme;
        return Material(
          color: scheme.tertiaryContainer,
          child: SafeArea(
            bottom: false,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
              child: Row(
                children: [
                  const Icon(Icons.visibility),
                  const SizedBox(width: 12),
                  const Expanded(child: Text('Your screen is being shared')),
                  TextButton(
                    key: const Key('share-banner-stop'),
                    onPressed: share.stop,
                    child: const Text('Stop'),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

/// Asks for a sharing password. Its own widget, not a local function
/// closure, so the TextEditingController is disposed by Flutter once this
/// widget actually leaves the tree for good — not the instant the dialog's
/// own Future resolves, which can still be mid-exit-animation and rebuilding
/// the field (that earlier shape raised "A TextEditingController was used
/// after being disposed").
class _CustomPasswordDialog extends StatefulWidget {
  const _CustomPasswordDialog();

  @override
  State<_CustomPasswordDialog> createState() => _CustomPasswordDialogState();
}

class _CustomPasswordDialogState extends State<_CustomPasswordDialog> {
  /// The same number as `MIN_SHARING_PASSWORD` in `rust/core/src/policy.rs`.
  /// Passwords set before this rule keep working.
  static const _fewest = 10;

  final _controller = TextEditingController();
  var _obscure = true;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final pw = _controller.text;
    final weak = pw.trim().runes.length < _fewest;
    return AlertDialog(
      title: const Text('Set your own password'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          TextField(
            key: const Key('custom-password-field'),
            controller: _controller,
            autofocus: true,
            obscureText: _obscure,
            autocorrect: false,
            enableSuggestions: false,
            enableIMEPersonalizedLearning: false,
            keyboardType: TextInputType.visiblePassword,
            onChanged: (_) => setState(() {}),
            decoration: InputDecoration(
              labelText: 'New sharing password',
              border: const OutlineInputBorder(),
              suffixIcon: IconButton(
                icon: Icon(_obscure ? Icons.visibility : Icons.visibility_off),
                onPressed: () => setState(() => _obscure = !_obscure),
              ),
            ),
          ),
          const SizedBox(height: 8),
          Text(
            pw.isEmpty
                ? 'Anyone connecting will type this. It needs at least $_fewest characters.'
                : weak
                    ? '⚠ Too short: it needs at least $_fewest characters.'
                    : '✓ Looks reasonable.',
            style: TextStyle(
              color: weak && pw.isNotEmpty ? Theme.of(context).colorScheme.error : null,
            ),
          ),
        ],
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(
          key: const Key('custom-password-save'),
          onPressed: weak ? null : () => Navigator.pop(context, pw),
          child: const Text('Save'),
        ),
      ],
    );
  }
}

/// Step 1: add the key to Google Authenticator. Step 2: type the code it shows.
class _TwoStepSetupDialog extends StatefulWidget {
  const _TwoStepSetupDialog({required this.setupKey, required this.account, required this.qr});

  final String setupKey;
  final String account;

  /// QR code rows ('1' dark, '0' light); empty to show only the key.
  final List<String> qr;

  @override
  State<_TwoStepSetupDialog> createState() => _TwoStepSetupDialogState();
}

class _TwoStepSetupDialogState extends State<_TwoStepSetupDialog> {
  final _code = TextEditingController();

  bool get _valid => RegExp(r'^\d{6}$').hasMatch(_code.text.trim());

  @override
  void dispose() {
    _code.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    const mono = TextStyle(fontFamily: 'monospace', fontSize: 18, letterSpacing: 1);
    return AlertDialog(
      title: const Text('Set up Google Authenticator'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (widget.qr.isNotEmpty) ...[
              const Text('1. In Google Authenticator tap +, then "Scan a QR code", '
                  'and scan this:'),
              const SizedBox(height: 12),
              Center(child: _QrImage(rows: widget.qr, size: 220)),
              const SizedBox(height: 12),
              const Text('Or tap "Enter a setup key" and type:'),
            ] else ...[
              const Text('1. In Google Authenticator tap +, then "Enter a setup key".'),
              const SizedBox(height: 8),
              Text('2. Account name: Cipher Desk ${widget.account}'),
              const SizedBox(height: 8),
              const Text('3. Key (time based):'),
            ],
            const SizedBox(height: 4),
            Row(
              children: [
                Expanded(child: SelectableText(widget.setupKey, style: mono)),
                IconButton(
                  tooltip: 'Copy key',
                  icon: const Icon(Icons.copy),
                  onPressed: () => Clipboard.setData(ClipboardData(text: widget.setupKey.replaceAll(' ', ''))),
                ),
              ],
            ),
            const SizedBox(height: 12),
            Text('${widget.qr.isNotEmpty ? '2' : '4'}. Type the 6-digit code the app now shows:'),
            TextField(
              key: const Key('field-two-step-code'),
              controller: _code,
              keyboardType: TextInputType.number,
              maxLength: 6,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly],
              onChanged: (_) => setState(() {}),
              onSubmitted: (_) {
                if (_valid) Navigator.pop(context, _code.text.trim());
              },
            ),
            Text(
              'Keep this key private. Anyone with it and the password can sign in.',
              style: Theme.of(context).textTheme.bodySmall,
            ),
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(
          onPressed: _valid ? () => Navigator.pop(context, _code.text.trim()) : null,
          child: const Text('Turn on'),
        ),
      ],
    );
  }
}

/// Draws a QR code from rows of '1' (dark) and '0' (light), black on white
/// with the quiet border scanners need, whatever the app theme.
class _QrImage extends StatelessWidget {
  const _QrImage({required this.rows, required this.size});

  final List<String> rows;
  final double size;

  @override
  Widget build(BuildContext context) {
    return Container(
      key: const Key('two-step-qr'),
      width: size,
      height: size,
      color: Colors.white,
      child: CustomPaint(painter: _QrPainter(rows)),
    );
  }
}

class _QrPainter extends CustomPainter {
  _QrPainter(this.rows);

  final List<String> rows;

  @override
  void paint(Canvas canvas, Size size) {
    const quiet = 4; // modules of white border
    final n = rows.length + 2 * quiet;
    final cell = size.width / n;
    final dark = Paint()..color = Colors.black;
    for (var y = 0; y < rows.length; y++) {
      final row = rows[y];
      for (var x = 0; x < row.length; x++) {
        if (row.codeUnitAt(x) == 0x31) {
          canvas.drawRect(
            Rect.fromLTWH((x + quiet) * cell, (y + quiet) * cell, cell + 0.5, cell + 0.5),
            dark,
          );
        }
      }
    }
  }

  @override
  bool shouldRepaint(_QrPainter old) => old.rows != rows;
}
