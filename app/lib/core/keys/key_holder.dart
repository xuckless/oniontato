import 'dart:math';
import 'dart:typed_data';

import 'key_holder_io.dart' if (dart.library.js_interop) 'key_holder_web.dart' as impl;

/// The two 32-byte keys that protect data at rest on this device:
/// [dbKey] encrypts the app database (SQLite3MultipleCiphers) and
/// [storageKey] encrypts the Rust core's records.
class DeviceKeys {
  DeviceKeys(this.dbKey, this.storageKey);
  final Uint8List dbKey;
  final Uint8List storageKey;
}

/// Desktop: the OS keychain (Keychain / Credential Manager / libsecret).
/// Web: a non-extractable WebCrypto AES-GCM key in IndexedDB wraps them.
abstract class KeyHolder {
  factory KeyHolder(String profile) => impl.createKeyHolder(profile);

  /// Loads the keys, creating them on first run.
  Future<DeviceKeys> load();

  /// Forgets the keys (sign-out). Data encrypted with them becomes unreadable.
  Future<void> wipe();
}

Uint8List randomKey() {
  final r = Random.secure();
  return Uint8List.fromList(List.generate(32, (_) => r.nextInt(256)));
}
