import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:typed_data';

import 'package:web/web.dart' as web;

import 'key_holder.dart';

KeyHolder createKeyHolder(String profile) => _WebCryptoKeyHolder(profile);

/// Keeps a non-extractable AES-GCM-256 [web.CryptoKey] in IndexedDB. It wraps
/// (encrypts) the 64 bytes dbKey‖storageKey, stored next to it. Copying the
/// browser profile's files does not reveal the keys, because the wrapping key
/// cannot be exported. It does not protect against malicious JS running in
/// this origin (see AGENTS.md).
class _WebCryptoKeyHolder implements KeyHolder {
  _WebCryptoKeyHolder(this.profile);
  final String profile;

  static const _dbName = 'oniontato-keys';
  static const _store = 'keys';

  String get _wrapId => 'wrap:$profile';
  String get _blobId => 'blob:$profile';

  @override
  Future<DeviceKeys> load() async {
    final db = await _open();
    try {
      final wrapKey = await _get(db, _wrapId) as web.CryptoKey?;
      final blob = await _get(db, _blobId) as JSUint8Array?;
      if (wrapKey != null && blob != null) {
        final plain = await _decrypt(wrapKey, blob.toDart);
        return DeviceKeys(
          Uint8List.fromList(plain.sublist(0, 32)),
          Uint8List.fromList(plain.sublist(32, 64)),
        );
      }
      // First run (or a partial previous run): make fresh keys.
      final keys = DeviceKeys(randomKey(), randomKey());
      final newWrap = await _generateKey();
      final sealed = await _encrypt(newWrap, Uint8List.fromList([...keys.dbKey, ...keys.storageKey]));
      await _put(db, _wrapId, newWrap);
      await _put(db, _blobId, sealed.toJS);
      _requestPersistence();
      return keys;
    } finally {
      db.close();
    }
  }

  @override
  Future<void> wipe() async {
    final db = await _open();
    try {
      await _delete(db, _wrapId);
      await _delete(db, _blobId);
    } finally {
      db.close();
    }
  }

  // Safari evicts site storage unused for ~7 days unless it is persisted.
  void _requestPersistence() {
    web.window.navigator.storage.persist().toDart.ignore();
  }

  static Future<web.CryptoKey> _generateKey() async {
    final alg = {'name': 'AES-GCM', 'length': 256}.jsify()! as JSObject;
    final usages = <JSString>['encrypt'.toJS, 'decrypt'.toJS].toJS;
    final key = await web.window.crypto.subtle.generateKey(alg, false, usages).toDart;
    return key! as web.CryptoKey;
  }

  static Future<Uint8List> _encrypt(web.CryptoKey key, Uint8List plain) async {
    final iv = Uint8List(12);
    web.window.crypto.getRandomValues(iv.toJS);
    final params = _gcm(iv);
    final ct = await web.window.crypto.subtle.encrypt(params, key, plain.toJS).toDart;
    return Uint8List.fromList([...iv, ...(ct! as JSArrayBuffer).toDart.asUint8List()]);
  }

  static Future<Uint8List> _decrypt(web.CryptoKey key, Uint8List sealed) async {
    final params = _gcm(sealed.sublist(0, 12));
    final pt = await web.window.crypto.subtle.decrypt(params, key, sealed.sublist(12).toJS).toDart;
    return (pt! as JSArrayBuffer).toDart.asUint8List();
  }

  static JSObject _gcm(Uint8List iv) {
    final o = JSObject();
    o.setProperty('name'.toJS, 'AES-GCM'.toJS);
    o.setProperty('iv'.toJS, iv.toJS);
    return o;
  }

  static Future<web.IDBDatabase> _open() {
    final req = web.window.indexedDB.open(_dbName, 1);
    req.onupgradeneeded = ((web.Event _) {
      final db = req.result! as web.IDBDatabase;
      if (!db.objectStoreNames.contains(_store)) db.createObjectStore(_store);
    }).toJS;
    return _await(req).then((r) => r! as web.IDBDatabase);
  }

  static web.IDBObjectStore _tx(web.IDBDatabase db, String mode) =>
      db.transaction(_store.toJS, mode).objectStore(_store);

  static Future<JSAny?> _get(web.IDBDatabase db, String id) =>
      _await(_tx(db, 'readonly').get(id.toJS));

  static Future<void> _put(web.IDBDatabase db, String id, JSAny value) =>
      _await(_tx(db, 'readwrite').put(value, id.toJS));

  static Future<void> _delete(web.IDBDatabase db, String id) =>
      _await(_tx(db, 'readwrite').delete(id.toJS));

  static Future<JSAny?> _await(web.IDBRequest req) {
    final c = Completer<JSAny?>();
    req.onsuccess = ((web.Event _) => c.complete(req.result)).toJS;
    req.onerror = ((web.Event _) => c.completeError(StateError('IndexedDB: ${req.error?.name}'))).toJS;
    return c.future;
  }
}
