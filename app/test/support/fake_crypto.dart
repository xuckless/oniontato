import 'dart:typed_data';

import 'package:oniontato/core/crypto/crypto_service.dart';
import 'package:oniontato/gen/oniontato/v1/common.pbenum.dart';

Uint8List bytes(int n, int fill) => Uint8List(n)..fillRange(0, n, fill);

/// Deterministic stand-in for the Rust core.
class FakeCrypto implements CryptoService {
  Identity? _identity;
  NewAccountKeys? created;
  final signed = <(String, Uint8List)>[];
  bool linkStarted = false;

  @override
  Identity? get identity => _identity;
  @override
  bool get hasAccount => _identity != null;

  void preset(Identity id) => _identity = id;

  @override
  Future<NewAccountKeys> createAccount() async =>
      created = NewAccountKeys(accountKey: bytes(32, 1), deviceId: bytes(32, 2), deviceCert: bytes(64, 3));

  @override
  Future<Identity> setAccountInfo({required Uint8List userId, required String username}) async =>
      _identity = Identity(userId: userId, username: username, accountKey: created!.accountKey, deviceId: created!.deviceId);

  @override
  Future<Uint8List> signChallenge({required String origin, required Uint8List nonce}) async {
    signed.add((origin, nonce));
    return bytes(64, 9);
  }

  @override
  Future<LinkStartInfo> linkStart({required String origin, required String deviceName, required Platform platform}) async {
    linkStarted = true;
    return LinkStartInfo(linkId: bytes(16, 4), hpkeKey: bytes(32, 5), deviceId: bytes(32, 6), code: 'oniontato-link:abc');
  }

  @override
  Future<LinkPeek> linkParse(String code) async {
    if (!code.startsWith('oniontato-link:')) throw const CryptoException('Not a link code');
    return LinkPeek(server: 'https://chat.test', deviceName: 'Web browser', platform: Platform.PLATFORM_WEB, deviceId: bytes(32, 6));
  }

  @override
  Future<LinkApproval> linkApprove(String code) async => LinkApproval(
        linkId: bytes(16, 4),
        deviceId: bytes(32, 6),
        deviceCert: bytes(64, 7),
        sealedEnc: bytes(32, 8),
        sealedCiphertext: bytes(80, 8),
      );

  @override
  Future<Identity> linkFinish({required Uint8List linkId, required Uint8List enc, required Uint8List ciphertext}) async =>
      _identity = Identity(userId: bytes(16, 1), username: 'ali', accountKey: bytes(32, 1), deviceId: bytes(32, 6));

  @override
  Future<void> linkCancel() async {}

  @override
  Future<List<Uint8List>> generateKeyPackages(int count) async => List.generate(count, (i) => bytes(10, i));

  @override
  Future<String> safetyNumber(Uint8List theirAccountKey) async => '12345 67890';

  @override
  bool verifyDeviceCert({required Uint8List accountKey, required Uint8List deviceId, required Uint8List cert}) =>
      cert.isNotEmpty && cert.first != 0;
}
