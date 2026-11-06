import 'package:freezed_annotation/freezed_annotation.dart';

import '../session/session.dart';

part 'onboarding.freezed.dart';

enum RegisterField { invite, username, displayName, other }

@freezed
abstract class OnboardingState with _$OnboardingState {
  const factory OnboardingState({
    @Default(false) bool checkingServer,
    String? serverError,
    @Default(false) bool registering,
    String? registerError,
    RegisterField? registerErrorField,
  }) = _OnboardingState;
}

class ServerSubmitted {
  const ServerSubmitted(this.input);
  final String input;
}

class ServerCheckFailed {
  const ServerCheckFailed(this.message);
  final String message;
}

class RegisterSubmitted {
  const RegisterSubmitted({required this.inviteCode, required this.username, required this.displayName});
  final String inviteCode;
  final String username;
  final String displayName;
}

class RegisterFailed {
  const RegisterFailed(this.message, this.field);
  final String message;
  final RegisterField field;
}

/// Lowercase [a-z0-9_.]{3,32}, the server's rule. Returns an error or null.
String? validateUsername(String raw) {
  final u = raw.trim().toLowerCase();
  if (u.length < 3 || u.length > 32) return 'Use 3 to 32 characters';
  if (!RegExp(r'^[a-z0-9_.]+$').hasMatch(u)) return 'Only letters, digits, _ and .';
  return null;
}

String? validateDisplayName(String raw) {
  final n = raw.trim();
  if (n.isEmpty) return 'Enter a name';
  if (n.length > 64) return 'At most 64 characters';
  return null;
}

/// Accepts a bare code or an invite link (…?invite=CODE or …/invite/CODE).
String parseInviteCode(String raw) {
  final s = raw.trim();
  final uri = Uri.tryParse(s);
  if (uri != null && uri.hasScheme) {
    final q = uri.queryParameters['invite'];
    if (q != null && q.isNotEmpty) return q;
    if (uri.pathSegments.length >= 2 && uri.pathSegments[uri.pathSegments.length - 2] == 'invite') {
      return uri.pathSegments.last;
    }
  }
  return s;
}

OnboardingState onboardingReducer(OnboardingState s, Object a) => switch (a) {
      ServerSubmitted() => s.copyWith(checkingServer: true, serverError: null),
      ServerCheckFailed(:final message) => s.copyWith(checkingServer: false, serverError: message),
      ServerConfirmed() => s.copyWith(checkingServer: false, serverError: null),
      RegisterSubmitted() => s.copyWith(registering: true, registerError: null, registerErrorField: null),
      RegisterFailed(:final message, :final field) =>
        s.copyWith(registering: false, registerError: message, registerErrorField: field),
      AuthSucceeded() => const OnboardingState(),
      SignedOut() => const OnboardingState(),
      _ => s,
    };
