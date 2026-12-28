import 'package:flutter/material.dart';

import '../state/trusted_device.dart';

/// The devices this PC trusts, each with Remove.
class TrustedDevicesDialog extends StatefulWidget {
  const TrustedDevicesDialog({super.key, required this.devices, required this.remove});

  final List<TrustedDevice> devices;

  /// Removes the device with this id (`all`: every device) and returns the
  /// ones left; null when that did not work (the caller says why).
  final Future<List<TrustedDevice>?> Function(String id) remove;

  @override
  State<TrustedDevicesDialog> createState() => _TrustedDevicesDialogState();
}

class _TrustedDevicesDialogState extends State<TrustedDevicesDialog> {
  late List<TrustedDevice> _devices = widget.devices;
  bool _busy = false;

  Future<void> _remove(String id) async {
    setState(() => _busy = true);
    final left = await widget.remove(id);
    if (!mounted) return;
    setState(() {
      _busy = false;
      if (left != null) _devices = left;
    });
  }

  String _about(BuildContext context, TrustedDevice d) {
    final added = d.added;
    return [
      if (d.name != null && d.address != null) d.address!,
      d.byCode ? 'Remembered after the 6-digit code, for 30 days' : 'Always allowed without asking',
      if (added != null) 'Added ${MaterialLocalizations.of(context).formatShortDate(added)}',
    ].join('\n');
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Trusted devices'),
      content: SizedBox(
        width: 460,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(_devices.isEmpty
                  ? 'No device is trusted. Each one is asked for, or needs a code.'
                  : 'A removed device is disconnected if it is connected now. Next time it '
                      'has to be allowed again, or needs a new code.'),
              for (final d in _devices)
                ListTile(
                  key: Key('trusted-${d.id}'),
                  contentPadding: EdgeInsets.zero,
                  leading: Icon(d.byCode ? Icons.pin_outlined : Icons.front_hand_outlined),
                  title: Text(d.name ?? d.address ?? 'Unknown device'),
                  subtitle: Text(_about(context, d)),
                  trailing: TextButton(
                    onPressed: _busy ? null : () => _remove(d.id),
                    child: const Text('Remove'),
                  ),
                ),
              if (_busy) const LinearProgressIndicator(),
            ],
          ),
        ),
      ),
      actions: [
        if (_devices.length > 1)
          TextButton(
            key: const Key('trusted-remove-all'),
            onPressed: _busy ? null : () => _remove('all'),
            child: const Text('Remove all'),
          ),
        FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Done')),
      ],
    );
  }
}
