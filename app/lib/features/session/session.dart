import 'package:freezed_annotation/freezed_annotation.dart';

import '../../core/models.dart';
import '../../core/net/connection.dart';

part 'session.freezed.dart';

enum SessionStatus { signedOut, authenticating, signedIn }

@freezed
abstract class SessionState with _$SessionState {
  const factory SessionState({
    /// The server's origin once chosen, e.g. https://chat.example.com.
    String? origin,
    @Default(ConnStatus.disconnected) ConnStatus connection,
    /// While disconnected: when the next reconnect attempt happens.
    DateTime? retryAt,
    @Default(SessionStatus.signedOut) SessionStatus status,
    AccountInfo? account,
    String? deviceId,
    String? error,
    /// Shown once on the setup screen after this device was revoked.
    String? signedOutReason,
    int? keyPackages,
  }) = _SessionState;
}

// Actions ---------------------------------------------------------------

/// The server answered; it is saved and we stay connected to it.
class ServerConfirmed {
  const ServerConfirmed(this.origin);
  final String origin;
}

class ConnectionChanged {
  const ConnectionChanged(this.status, {this.retryAt});
  final ConnStatus status;
  final DateTime? retryAt;
}

/// The user tapped "Retry now".
class ConnectionRetryRequested {
  const ConnectionRetryRequested();
}

/// A fresh challenge arrived on a new socket (the nonce stays in the service).
class ChallengeReceived {
  const ChallengeReceived();
}

class AuthStarted {
  const AuthStarted();
}

class AuthSucceeded {
  const AuthSucceeded({required this.account, required this.deviceId});
  final AccountInfo account;
  final String deviceId;
}

class AuthFailed {
  const AuthFailed(this.message);
  final String message;
}

class SignOutRequested {
  const SignOutRequested();
}

class SignedOut {
  const SignedOut({this.reason});
  final String? reason;
}

/// The server told us this device was revoked.
class DeviceWasRevoked {
  const DeviceWasRevoked();
}

class KeyPackagesCounted {
  const KeyPackagesCounted(this.count);
  final int count;
}

// Reducer ---------------------------------------------------------------

SessionState sessionReducer(SessionState s, Object a) => switch (a) {
      ServerConfirmed(:final origin) => s.copyWith(origin: origin, signedOutReason: null),
      ConnectionChanged(:final status, :final retryAt) => s.copyWith(
          connection: status,
          retryAt: retryAt,
          // A dropped socket loses the authenticated session; the next
          // challenge signs in again.
          status: status == ConnStatus.connected || s.status == SessionStatus.signedOut
              ? s.status
              : SessionStatus.authenticating,
        ),
      AuthStarted() => s.copyWith(status: SessionStatus.authenticating, error: null),
      AuthSucceeded(:final account, :final deviceId) =>
        s.copyWith(status: SessionStatus.signedIn, account: account, deviceId: deviceId, error: null),
      AuthFailed(:final message) => s.copyWith(error: message),
      KeyPackagesCounted(:final count) => s.copyWith(keyPackages: count),
      SignedOut(:final reason) => SessionState(origin: s.origin, signedOutReason: reason),
      _ => s,
    };
