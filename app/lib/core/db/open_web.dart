import 'package:drift/drift.dart';
import 'package:drift/wasm.dart';
import 'package:sqlite3/wasm.dart';

import 'database.dart';

String _name(String profile) => 'oniontato-$profile';

/// Opens the database in this JS context with sqlite3mc.wasm (encrypted) on
/// an IndexedDB-backed file system. Encryption needs SQLite3MultipleCiphers'
/// wrapper VFS (`multipleciphers-<vfs>`) around the IndexedDB one. A custom
/// drift worker would be needed to pass the key into a worker, so we stay on
/// the main thread for now.
Future<QueryExecutor> openExecutor(String profile, Uint8List dbKey) async {
  final sqlite = await WasmSqlite3.loadFromUrl(Uri.parse('sqlite3mc.wasm'));
  final fs = await IndexedDbFileSystem.open(dbName: _name(profile), vfsName: 'oniontato');
  sqlite.registerVirtualFileSystem(fs, makeDefault: true);
  final db = sqlite.open('/app.db', vfs: 'multipleciphers-${fs.name}');
  try {
    db.execute("PRAGMA hexkey = '${hexKey(dbKey)}'");
    db.select('SELECT count(*) FROM sqlite_master'); // fails here if the key is wrong
  } catch (_) {
    db.close();
    rethrow;
  }
  return WasmDatabase.opened(db);
}

Future<void> destroy(String profile) => IndexedDbFileSystem.deleteDatabase(_name(profile));
