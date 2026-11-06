import 'dart:typed_data';

import '../../gen/oniontato/v1/common.pbenum.dart';

class Identity {
  const Identity({required this.userId, required this.username, required this.accountKey, required this.deviceId});
  final Uint8List userId;
  final String username;
  final Uint8List accountKey;
  final Uint8List deviceId;
}

class NewAccountKeys {
  const NewAccountKeys({required this.accountKey, required this.deviceId, required this.deviceCert});
  final Uint8List accountKey;
  final Uint8List deviceId;
  final Uint8List deviceCert;
}

class LinkStartInfo {
  const LinkStartInfo({required this.linkId, required this.hpkeKey, required this.deviceId, required this.code});
  final Uint8List linkId;
  final Uint8List hpkeKey;
  final Uint8List deviceId;

  /// "oniontato-link:…": shown as a QR code and as copyable text.
  final String code;
}

class LinkPeek {
  const LinkPeek({required this.server, required this.deviceName, required this.platform, required this.deviceId});
  final String server;
  final String deviceName;
  final Platform platform;
  final Uint8List deviceId;
}

class LinkApproval {
  const LinkApproval({
    required this.linkId,
    required this.deviceId,
    required this.deviceCert,
    required this.sealedEnc,
    required this.sealedCiphertext,
  });
  final Uint8List linkId;
  final Uint8List deviceId;
  final Uint8List deviceCert;
  final Uint8List sealedEnc;
  final Uint8List sealedCiphertext;
}

/// Thrown for invalid input (e.g. a garbled link code) or failed verification.
class CryptoException implements Exception {
  const CryptoException(this.message);
  final String message;
  @override
  String toString() => 'CryptoException: $message';
}

/// Everything the app needs from the Rust core. Private keys never cross this
/// boundary. Implementations persist the core's encrypted records themselves,
/// so callers can't forget to.
abstract class CryptoService {
  /// Identity once the account is known (after register/link), else null.
  Identity? get identity;
  bool get hasAccount;

  Future<NewAccountKeys> createAccount();
  Future<Identity> setAccountInfo({required Uint8List userId, required String username});
  Future<Uint8List> signChallenge({required String origin, required Uint8List nonce});

  Future<LinkStartInfo> linkStart({required String origin, required String deviceName, required Platform platform});
  Future<LinkPeek> linkParse(String code);
  Future<LinkApproval> linkApprove(String code);
  Future<Identity> linkFinish({required Uint8List linkId, required Uint8List enc, required Uint8List ciphertext});
  Future<void> linkCancel();

  Future<List<Uint8List>> generateKeyPackages(int count);
  Future<String> safetyNumber(Uint8List theirAccountKey);
  bool verifyDeviceCert({required Uint8List accountKey, required Uint8List deviceId, required Uint8List cert});
}
