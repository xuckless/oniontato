import 'package:freezed_annotation/freezed_annotation.dart';

import '../core/navigation/nav.dart';
import '../core/navigation/routes.dart';
import '../features/devices/devices.dart';
import '../features/invites/invites.dart';
import '../features/link/link.dart';
import '../features/onboarding/onboarding.dart';
import '../features/profile/profile.dart';
import '../features/search/search.dart';
import '../features/session/session.dart';

part 'state.freezed.dart';

@freezed
abstract class AppState with _$AppState {
  const factory AppState({
    required NavState nav,
    required SessionState session,
    @Default(OnboardingState()) OnboardingState onboarding,
    @Default(LinkState()) LinkState link,
    @Default(DevicesState()) DevicesState devices,
    @Default(ProfileState()) ProfileState profile,
    @Default(InvitesState()) InvitesState invites,
    @Default(SearchState()) SearchState search,
    /// The server origin to prefill on the setup screen (the page origin on web).
    String? suggestedOrigin,
  }) = _AppState;

  /// The state the app starts in, from what boot found on disk.
  factory AppState.initial({String? origin, required bool hasAccount, String? suggestedOrigin}) => AppState(
        nav: NavState(
          stack: [
            if (hasAccount && origin != null)
              AppRoute.home
            else if (origin != null)
              AppRoute.welcome
            else
              AppRoute.serverSetup,
          ],
        ),
        session: SessionState(
          origin: origin,
          status: hasAccount && origin != null ? SessionStatus.authenticating : SessionStatus.signedOut,
        ),
        suggestedOrigin: suggestedOrigin,
      );
}
