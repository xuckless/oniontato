import 'dart:io';

import 'package:drift/drift.dart';
import 'package:drift/native.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

import 'database.dart';

Future<File> _file(String profile) async {
  final dir = await getApplicationSupportDirectory();
  return File(p.join(dir.path, 'profiles', profile, 'app.db'));
}

Future<QueryExecutor> openExecutor(String profile, Uint8List dbKey) async {
  final file = await _file(profile);
  await file.parent.create(recursive: true);
  final key = hexKey(dbKey);
  return NativeDatabase.createInBackground(
    file,
    isolateSetup: null,
    setup: (db) {
      // SQLite3MultipleCiphers (selected via the sqlite3 hook in pubspec.yaml).
      final cipher = db.select('PRAGMA cipher').firstOrNull;
      if (cipher == null) {
        throw StateError('SQLite build has no encryption support; check hooks.user_defines');
      }
      db.execute("PRAGMA hexkey = '$key'");
      // Fails here, not later, if the key is wrong.
      db.select('SELECT count(*) FROM sqlite_master');
      db.execute('PRAGMA journal_mode = WAL');
      db.execute('PRAGMA foreign_keys = ON');
    },
  );
}

Future<void> destroy(String profile) async {
  final file = await _file(profile);
  for (final f in [file, File('${file.path}-wal'), File('${file.path}-shm')]) {
    if (await f.exists()) await f.delete();
  }
}
