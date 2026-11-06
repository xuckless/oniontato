import 'dart:async';
import 'dart:typed_data';

import '../../gen/oniontato/v1/common.pbenum.dart';
import '../../src/rust/api/core_api.dart' as rs;
import '../db/database.dart';
import 'crypto_service.dart';

/// [CryptoService] backed by the Rust core (OpenMLS + Ed25519 + HPKE).
///
/// Every state-changing call runs through one queue, and its encrypted
/// mutations are written to the database before the call returns, so state
/// and storage never drift apart.
class RustCryptoService implements CryptoService {
  RustCryptoService._(this._core, this._db);

  final rs.Core _core;
  final AppDatabase _db;
  Future<void> _tail = Future.value();

  static Future<RustCryptoService> open(AppDatabase db, Uint8List storageKey) async {
    final rows = await db.allRecords();
    final core = await _wrap(() => rs.Core.open(
          storageKey: storageKey,
          records: [for (final r in rows) rs.Record(key: r.key, value: r.value)],
        ));
    return RustCryptoService._(core, db);
  }

  /// Runs [op] after every earlier mutating call and persists its mutations.
  Future<T> _mutate<T>(Future<(T, List<rs.RecordMutation>)> Function() op) {
    final result = _tail.then((_) async {
      final (value, mutations) = await _wrap(op);
      if (mutations.isNotEmpty) {
        await _db.applyMutations([for (final m in mutations) (m.key, m.value)]);
      }
      return value;
    });
    _tail = result.then((_) {}, onError: (_) {});
    return result;
  }

  @override
  Identity? get identity {
    final id = _core.identity();
    if (id == null || id.username.isEmpty) return null;
    return Identity(userId: id.userId, username: id.username, accountKey: id.accountKey, deviceId: id.deviceId);
  }

  @override
  bool get hasAccount => identity != null;

  @override
  Future<NewAccountKeys> createAccount() => _mutate(() async {
        final a = await _core.createAccount();
        return (NewAccountKeys(accountKey: a.accountKey, deviceId: a.deviceId, deviceCert: a.deviceCert), a.mutations);
      });

  @override
  Future<Identity> setAccountInfo({required Uint8List userId, required String username}) => _mutate(() async {
        final m = await _core.setAccountInfo(userId: userId, username: username);
        return (identity!, m);
      });

  @override
  Future<Uint8List> signChallenge({required String origin, required Uint8List nonce}) =>
      _wrap(() async => _core.signChallenge(origin: origin, nonce: nonce));

  @override
  Future<LinkStartInfo> linkStart({required String origin, required String deviceName, required Platform platform}) =>
      _mutate(() async {
        final s = await _core.linkStart(serverOrigin: origin, deviceName: deviceName, platform: platform.value);
        return (LinkStartInfo(linkId: s.linkId, hpkeKey: s.hpkeKey, deviceId: s.deviceId, code: s.payloadCode), s.mutations);
      });

  @override
  Future<LinkPeek> linkParse(String code) => _wrap(() async {
        final p = _core.linkParse(code: code);
        return LinkPeek(
          server: p.server,
          deviceName: p.deviceName,
          platform: Platform.valueOf(p.platform) ?? Platform.PLATFORM_UNSPECIFIED,
          deviceId: p.deviceId,
        );
      });

  @override
  Future<LinkApproval> linkApprove(String code) => _wrap(() async {
        final a = await _core.linkApprove(code: code);
        return LinkApproval(
          linkId: a.linkId,
          deviceId: a.deviceId,
          deviceCert: a.deviceCert,
          sealedEnc: a.sealedEnc,
          sealedCiphertext: a.sealedCiphertext,
        );
      });

  @override
  Future<Identity> linkFinish({required Uint8List linkId, required Uint8List enc, required Uint8List ciphertext}) =>
      _mutate(() async {
        final f = await _core.linkFinish(linkId: linkId, enc: enc, ciphertext: ciphertext);
        final id = f.identity;
        return (
          Identity(userId: id.userId, username: id.username, accountKey: id.accountKey, deviceId: id.deviceId),
          f.mutations,
        );
      });

  @override
  Future<void> linkCancel() => _mutate(() async => (null, await _core.linkCancel()));

  @override
  Future<List<Uint8List>> generateKeyPackages(int count) => _mutate(() async {
        final k = await _core.generateKeyPackages(n: count.clamp(1, 500));
        return (k.keyPackages, k.mutations);
      });

  @override
  Future<String> safetyNumber(Uint8List theirAccountKey) =>
      _wrap(() => _core.safetyNumber(theirAccountKey: theirAccountKey));

  @override
  bool verifyDeviceCert({required Uint8List accountKey, required Uint8List deviceId, required Uint8List cert}) =>
      rs.verifyDeviceCert(accountKey: accountKey, deviceId: deviceId, cert: cert);
}

/// Maps the core's errors to [CryptoException] with a message safe to show.
Future<T> _wrap<T>(Future<T> Function() op) async {
  try {
    return await op();
  } on rs.CoreError catch (e) {
    throw CryptoException(switch (e) {
      rs.CoreError_InvalidInput(:final field0) => field0,
      rs.CoreError_State(:final field0) => field0,
      rs.CoreError_Storage() => 'Local data could not be read. You may need to sign out and link this device again.',
      rs.CoreError_Crypto() => 'Verification failed.',
    });
  }
}
