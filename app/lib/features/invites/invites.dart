import 'package:freezed_annotation/freezed_annotation.dart';

import '../../core/models.dart';
import '../session/session.dart';

part 'invites.freezed.dart';

@freezed
abstract class InvitesState with _$InvitesState {
  const factory InvitesState({
    @Default(<InviteInfo>[]) List<InviteInfo> items,
    /// The code of the invite just created; shown once, then forgotten.
    String? lastCode,
    @Default(false) bool loading,
    String? error,
  }) = _InvitesState;
}

class InvitesRequested {
  const InvitesRequested();
}

class InvitesLoaded {
  const InvitesLoaded(this.items);
  final List<InviteInfo> items;
}

class InviteCreateRequested {
  const InviteCreateRequested({this.ttlHours = 168});
  final int ttlHours;
}

class InviteCreated {
  const InviteCreated(this.code);
  final String code;
}

class InviteCodeDismissed {
  const InviteCodeDismissed();
}

class InviteRevokeRequested {
  const InviteRevokeRequested(this.inviteId);
  final String inviteId;
}

class InvitesFailed {
  const InvitesFailed(this.message);
  final String message;
}

InvitesState invitesReducer(InvitesState s, Object a) => switch (a) {
      InvitesRequested() || InviteCreateRequested() || InviteRevokeRequested() =>
        s.copyWith(loading: true, error: null),
      InvitesLoaded(:final items) => s.copyWith(loading: false, items: List.unmodifiable(items)),
      InviteCreated(:final code) => s.copyWith(lastCode: code),
      InviteCodeDismissed() => s.copyWith(lastCode: null),
      InvitesFailed(:final message) => s.copyWith(loading: false, error: message),
      SignedOut() => const InvitesState(),
      _ => s,
    };
