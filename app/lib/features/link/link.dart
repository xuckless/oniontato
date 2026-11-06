import 'package:freezed_annotation/freezed_annotation.dart';

import '../../gen/oniontato/v1/common.pbenum.dart';
import '../session/session.dart';

part 'link.freezed.dart';

@freezed
abstract class LinkPeekInfo with _$LinkPeekInfo {
  const factory LinkPeekInfo({
    required String deviceName,
    required Platform platform,
    required String server,
    /// The code names another server than ours: refuse.
    required bool serverMismatch,
  }) = _LinkPeekInfo;
}

@freezed
abstract class LinkState with _$LinkState {
  const factory LinkState({
    // New device side (this device waits to be linked).
    @Default(false) bool starting,
    String? code,
    DateTime? expiresAt,
    @Default(false) bool finishing,
    String? error,
    // Existing device side (this device approves another).
    String? pendingCode,
    LinkPeekInfo? peek,
    @Default(false) bool approving,
    String? approvedDeviceName,
    String? approveError,
  }) = _LinkState;
}

// New device
class LinkThisDeviceRequested {
  const LinkThisDeviceRequested();
}

class LinkCodeReady {
  const LinkCodeReady(this.code, this.expiresAt);
  final String code;
  final DateTime expiresAt;
}

class LinkFailed {
  const LinkFailed(this.message);
  final String message;
}

class LinkFinishing {
  const LinkFinishing();
}

class LinkCancelled {
  const LinkCancelled();
}

// Existing device
class LinkCodeEntered {
  const LinkCodeEntered(this.code);
  final String code;
}

class LinkPeeked {
  const LinkPeeked(this.code, this.peek);
  final String code;
  final LinkPeekInfo peek;
}

class LinkApproveConfirmed {
  const LinkApproveConfirmed();
}

class LinkApproved {
  const LinkApproved(this.deviceName);
  final String deviceName;
}

class LinkApproveFailed {
  const LinkApproveFailed(this.message);
  final String message;
}

class LinkApproveReset {
  const LinkApproveReset();
}

LinkState linkReducer(LinkState s, Object a) => switch (a) {
      LinkThisDeviceRequested() => s.copyWith(starting: true, code: null, expiresAt: null, error: null),
      LinkCodeReady(:final code, :final expiresAt) => s.copyWith(starting: false, code: code, expiresAt: expiresAt),
      LinkFailed(:final message) => s.copyWith(starting: false, finishing: false, code: null, error: message),
      LinkFinishing() => s.copyWith(finishing: true),
      LinkCancelled() => const LinkState(),
      LinkCodeEntered() => s.copyWith(peek: null, pendingCode: null, approveError: null, approvedDeviceName: null),
      LinkPeeked(:final code, :final peek) => s.copyWith(pendingCode: code, peek: peek),
      LinkApproveConfirmed() => s.copyWith(approving: true, approveError: null),
      LinkApproved(:final deviceName) =>
        s.copyWith(approving: false, approvedDeviceName: deviceName, peek: null, pendingCode: null),
      LinkApproveFailed(:final message) => s.copyWith(approving: false, approveError: message),
      LinkApproveReset() => s.copyWith(peek: null, pendingCode: null, approveError: null, approvedDeviceName: null),
      AuthSucceeded() => s.copyWith(starting: false, code: null, expiresAt: null, finishing: false, error: null),
      SignedOut() => const LinkState(),
      _ => s,
    };
