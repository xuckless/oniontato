import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_secure_storage/flutter_secure_storage.dart';

import 'key_holder.dart';

KeyHolder createKeyHolder(String profile) => _KeychainKeyHolder(profile);

class _KeychainKeyHolder implements KeyHolder {
  _KeychainKeyHolder(this.profile);
  final String profile;

  static const _storage = FlutterSecureStorage(
    mOptions: MacOsOptions(accessibility: KeychainAccessibility.first_unlock_this_device),
  );

  String get _dbName => 'oniontato.$profile.db_key';
  String get _storageName => 'oniontato.$profile.storage_key';

  @override
  Future<DeviceKeys> load() async =>
      DeviceKeys(await _getOrCreate(_dbName), await _getOrCreate(_storageName));

  Future<Uint8List> _getOrCreate(String name) async {
    final existing = await _storage.read(key: name);
    if (existing != null) return base64Decode(existing);
    final key = randomKey();
    await _storage.write(key: name, value: base64Encode(key));
    return key;
  }

  @override
  Future<void> wipe() async {
    await _storage.delete(key: _dbName);
    await _storage.delete(key: _storageName);
  }
}
