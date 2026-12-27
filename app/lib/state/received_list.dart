import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

/// A file that came from a remote computer.
@immutable
class ReceivedItem {
  const ReceivedItem({
    required this.name,
    required this.place,
    required this.when,
    required this.from,
    this.type = '',
  });

  final String name;

  /// Android: its address in Download (`content://media/...`). Elsewhere:
  /// its path in the Received folder, where the next copy replaces it.
  final String place;
  final DateTime when;

  /// The connection's name.
  final String from;

  /// Android: what kind of file it is.
  final String type;

  Map<String, Object> toJson() => {
        'name': name,
        'place': place,
        'when': when.millisecondsSinceEpoch,
        'from': from,
        'type': type,
      };

  static ReceivedItem? fromJson(Object? data) => switch (data) {
        {
          'name': final String name,
          'place': final String place,
          'when': final int time,
          'from': final String from,
          'type': final String type,
        }
            when time.abs() < 8640000000000000 =>
          ReceivedItem(
            name: name,
            place: place,
            when: DateTime.fromMillisecondsSinceEpoch(time),
            from: from,
            type: type,
          ),
        _ => null,
      };
}

/// The files received last, newest first, kept in the app's data folder until
/// the person clears the list. The list holds names, never contents; clearing
/// it deletes no file.
class ReceivedList extends ChangeNotifier {
  ReceivedList(this.path) : _items = _load(path);

  static final Map<String, ReceivedList> _open = {};

  /// The list in the file at [path], the same one for every page.
  static ReceivedList at(String path) => _open[path] ??= ReceivedList(path);

  /// Older ones drop out of the list.
  static const most = 100;

  final String path;
  final List<ReceivedItem> _items;

  List<ReceivedItem> get items => List.unmodifiable(_items);

  static List<ReceivedItem> _load(String path) {
    try {
      final file = File(path);
      if (!file.existsSync() || file.lengthSync() > 1000000) return [];
      final data = jsonDecode(file.readAsStringSync());
      if (data is! List) return [];
      return data.map(ReceivedItem.fromJson).nonNulls.take(most).toList();
    } on Object {
      return [];
    }
  }

  void add(ReceivedItem item) {
    // The same place again: a newer file took it over.
    _items
      ..removeWhere((i) => i.place == item.place)
      ..insert(0, item);
    if (_items.length > most) _items.removeRange(most, _items.length);
    _save();
  }

  void clear() {
    _items.clear();
    _save();
  }

  void _save() {
    try {
      File(path).writeAsStringSync(jsonEncode([for (final i in _items) i.toJson()]), flush: true);
    } on FileSystemException {
      // Then the list lasts until the app is closed.
    }
    notifyListeners();
  }
}
