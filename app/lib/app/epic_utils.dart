import 'dart:async';
import 'dart:typed_data';

import '../core/crypto/crypto_service.dart';
import '../core/logging.dart';
import '../core/net/connection.dart';
import '../gen/oniontato/v1/common.pbenum.dart';

/// Turns any failure into a message that is safe and useful to show.
String friendlyError(Object e) {
  if (e is ApiException) {
    return switch (e.code) {
      ErrorCode.ERROR_CODE_UNSPECIFIED => 'Can’t reach the server. Check your connection.',
      ErrorCode.ERROR_CODE_RATE_LIMITED => 'Too many attempts. Wait a minute and try again.',
      ErrorCode.ERROR_CODE_INTERNAL => 'The server had a problem. Try again.',
      _ => e.message.isNotEmpty ? e.message : e.code.name,
    };
  }
  if (e is CryptoException) return e.message;
  if (e is TimeoutException) return 'The server took too long to answer.';
  Log.error('unexpected', e);
  return 'Something went wrong.';
}

/// The current socket's challenge nonce, or the next one after a reconnect.
Future<Uint8List> freshChallenge(ConnectionService conn, {Duration timeout = const Duration(seconds: 10)}) async {
  final now = conn.takeChallenge();
  if (now != null) return now;
  final next = conn.events.firstWhere((e) => e is ConnPush && e.frame.hasChallenge()).timeout(timeout);
  conn.reconnect();
  await next;
  final c = conn.takeChallenge();
  if (c == null) throw const ApiException.offline();
  return c;
}
