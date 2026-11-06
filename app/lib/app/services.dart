// Private fields are reassigned by wipeLocalData, so no initializing formals.
// ignore_for_file: prefer_initializing_formals
import '../core/crypto/crypto_service.dart';
import '../core/db/database.dart';
import '../core/keys/key_holder.dart';
import '../core/net/connection.dart';

/// Opens the local, device-bound pieces: keys → encrypted DB → Rust core.
typedef LocalOpener = Future<(AppDatabase, CryptoService)> Function(KeyHolder keys);

/// The side-effect owners. Only epics touch these; widgets and reducers never do.
class Services {
  Services({
    required this.connection,
    required this.keys,
    required AppDatabase db,
    required CryptoService crypto,
    required this.opener,
    required this.profile,
    Stream<Object>? wake,
    Future<void> Function(String profile)? destroyDb,
    DateTime Function()? clock,
  })  : wake = wake ?? const Stream.empty(),
        _destroyDb = destroyDb ?? AppDatabase.destroy,
        _db = db,
        _crypto = crypto,
        now = clock ?? DateTime.now;

  final ConnectionService connection;
  final KeyHolder keys;
  final LocalOpener opener;
  final String profile;
  final DateTime Function() now;

  /// "Now is a good moment to reconnect": app resumed, network back online.
  final Stream<Object> wake;
  final Future<void> Function(String profile) _destroyDb;

  AppDatabase _db;
  CryptoService _crypto;
  AppDatabase get db => _db;
  CryptoService get crypto => _crypto;

  /// Sign-out / revocation: forget keys, delete local data, start fresh.
  Future<void> wipeLocalData() async {
    connection.disconnect();
    await _db.close();
    await _destroyDb(profile);
    await keys.wipe();
    final (db, crypto) = await opener(keys);
    _db = db;
    _crypto = crypto;
  }
}
