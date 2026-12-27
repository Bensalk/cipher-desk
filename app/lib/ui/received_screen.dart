import 'dart:io';

import 'package:flutter/material.dart';

import '../platform/file_clipboard.dart';
import '../platform/received_files.dart';
import '../state/received_list.dart';

/// The files that came from remote computers, newest first.
class ReceivedScreen extends StatelessWidget {
  const ReceivedScreen({super.key, required this.list, this.onCopied});

  final ReceivedList list;

  /// Windows: a file was put on the clipboard again (the clipboard's change
  /// number), so an open session doesn't take it for a new copy to send.
  final void Function(int sequence)? onCopied;

  void _say(BuildContext context, String text) => ScaffoldMessenger.of(context)
    ..clearSnackBars()
    ..showSnackBar(SnackBar(content: Text(text)));

  Future<void> _run(BuildContext context, Future<bool> Function() run) async {
    if (await run() || !context.mounted) return;
    _say(context, 'That did not work. The file may have been moved or deleted, '
        'or no app on this device can open it.');
  }

  Future<void> _copyAgain(BuildContext context, ReceivedItem item) async {
    final sequence = await FileClipboard.writeFiles([item.place]);
    if (sequence != null) onCopied?.call(sequence);
    if (!context.mounted) return;
    _say(
      context,
      sequence != null
          ? 'Press Ctrl+V in any folder to place "${item.name}" there.'
          : 'That did not work. Try again.',
    );
  }

  Future<void> _clear(BuildContext context) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Clear this list?'),
        content: const Text('Only the list is cleared. No file is deleted.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Cancel')),
          FilledButton(
            key: const Key('received-clear-confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Clear'),
          ),
        ],
      ),
    );
    if (ok == true) list.clear();
  }

  String _when(BuildContext context, DateTime t) {
    final l = MaterialLocalizations.of(context);
    final time = l.formatTimeOfDay(
      TimeOfDay.fromDateTime(t),
      alwaysUse24HourFormat: MediaQuery.alwaysUse24HourFormatOf(context),
    );
    return '${l.formatShortDate(t)}, $time';
  }

  Widget _tile(BuildContext context, ReceivedItem item) {
    final about = '${_when(context, item.when)}, from ${item.from}';
    if (ReceivedFiles.supported) {
      final file = SavedFile(uri: item.place, name: item.name, type: item.type);
      return ListTile(
        leading: const Icon(Icons.insert_drive_file_outlined),
        title: Text(item.name),
        subtitle: Text(about),
        onTap: () => _run(context, () => ReceivedFiles.open(file)),
        trailing: IconButton(
          tooltip: 'Share',
          icon: const Icon(Icons.share_outlined),
          onPressed: () => _run(context, () => ReceivedFiles.share([file])),
        ),
      );
    }
    final here = FileSystemEntity.typeSync(item.place, followLinks: false) != FileSystemEntityType.notFound;
    return ListTile(
      enabled: here,
      leading: const Icon(Icons.insert_drive_file_outlined),
      title: Text(item.name),
      subtitle: Text(here
          ? FileClipboard.supported
              ? about
              : '$about\n${item.place}'
          : '$about\nOnly where you pasted it: a newer copy has replaced it here.'),
      trailing: here && FileClipboard.supported
          ? TextButton.icon(
              onPressed: () => _copyAgain(context, item),
              icon: const Icon(Icons.copy_outlined),
              label: const Text('Copy'),
            )
          : null,
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
        listenable: list,
        builder: (context, _) {
          final items = list.items;
          return Scaffold(
            appBar: AppBar(
              title: const Text('Received files'),
              actions: [
                if (items.isNotEmpty)
                  IconButton(
                    key: const Key('received-clear'),
                    tooltip: 'Clear this list',
                    icon: const Icon(Icons.clear_all),
                    onPressed: () => _clear(context),
                  ),
              ],
            ),
            body: SafeArea(
              child: items.isEmpty
                  ? const Center(
                      child: Padding(
                        padding: EdgeInsets.all(24),
                        child: Text(
                          'No files yet. Files you copy on a remote computer are listed here.',
                          textAlign: TextAlign.center,
                        ),
                      ),
                    )
                  : Column(
                      children: [
                        if (ReceivedFiles.supported)
                          const Padding(
                            padding: EdgeInsets.fromLTRB(16, 12, 16, 4),
                            child: Text('The files are in Download/Cipher Desk. Tap one to open it.'),
                          ),
                        Expanded(
                          child: ListView.builder(
                            itemCount: items.length,
                            itemBuilder: (context, i) => _tile(context, items[i]),
                          ),
                        ),
                      ],
                    ),
            ),
          );
        },
      );
}
