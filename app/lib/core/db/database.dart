
import 'package:drift/drift.dart';

import 'open_io.dart' if (dart.library.js_interop) 'open_web.dart' as opener;

part 'database.g.dart';

/// Encrypted records owned by the Rust core. Values are already encrypted by
/// Rust (XChaCha20-Poly1305 with the storage key); the whole database is also
/// encrypted with the db key.
class CryptoRecords extends Table {
  TextColumn get key => text()();
  BlobColumn get value => blob()();

  @override
  Set<Column> get primaryKey => {key};
}

/// Small app settings (server origin, …).
class Settings extends Table {
  TextColumn get key => text()();
  TextColumn get value => text()();

  @override
  Set<Column> get primaryKey => {key};
}

@DriftDatabase(tables: [CryptoRecords, Settings])
class AppDatabase extends _$AppDatabase {
  AppDatabase(super.e);

  /// Opens (and creates) this profile's database, encrypted with [dbKey].
  static Future<AppDatabase> open(String profile, Uint8List dbKey) async =>
      AppDatabase(await opener.openExecutor(profile, dbKey));

  /// Deletes the database file / browser storage for [profile].
  static Future<void> destroy(String profile) => opener.destroy(profile);

  @override
  int get schemaVersion => 1;

  Future<List<CryptoRecord>> allRecords() => select(cryptoRecords).get();

  /// Applies the Rust core's mutations atomically. A null value deletes.
  Future<void> applyMutations(Iterable<(String, Uint8List?)> mutations) =>
      transaction(() async {
        for (final (key, value) in mutations) {
          if (value == null) {
            await (delete(cryptoRecords)..where((r) => r.key.equals(key))).go();
          } else {
            await into(cryptoRecords).insertOnConflictUpdate(
              CryptoRecordsCompanion.insert(key: key, value: value),
            );
          }
        }
      });

  Future<String?> setting(String key) async =>
      (await (select(settings)..where((s) => s.key.equals(key))).getSingleOrNull())?.value;

  Future<void> setSetting(String key, String value) =>
      into(settings).insertOnConflictUpdate(SettingsCompanion.insert(key: key, value: value));
}

String hexKey(Uint8List key) => key.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
