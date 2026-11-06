import 'dart:typed_data';

import 'package:freezed_annotation/freezed_annotation.dart';

import '../../core/models.dart';
import '../session/session.dart';

part 'profile.freezed.dart';

const kMaxAvatarBytes = 512 * 1024;

@freezed
abstract class ProfileState with _$ProfileState {
  const factory ProfileState({
    ProfileInfo? me,
    @Default(false) bool saving,
    String? error,
  }) = _ProfileState;
}

class ProfileRequested {
  const ProfileRequested();
}

class ProfileLoaded {
  const ProfileLoaded(this.profile);
  final ProfileInfo profile;
}

/// Null fields are unchanged; an empty [avatar] clears it.
class ProfileUpdateRequested {
  const ProfileUpdateRequested({this.displayName, this.avatar, this.avatarMime = ''});
  final String? displayName;
  final Uint8List? avatar;
  final String avatarMime;
}

class ProfileFailed {
  const ProfileFailed(this.message);
  final String message;
}

ProfileState profileReducer(ProfileState s, Object a) => switch (a) {
      ProfileUpdateRequested() => s.copyWith(saving: true, error: null),
      ProfileLoaded(:final profile) => s.copyWith(me: profile, saving: false),
      ProfileFailed(:final message) => s.copyWith(saving: false, error: message),
      SignedOut() => const ProfileState(),
      _ => s,
    };
