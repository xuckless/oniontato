import '../core/navigation/nav.dart';
import '../core/navigation/routes.dart';
import '../features/devices/devices.dart';
import '../features/invites/invites.dart';
import '../features/link/link.dart';
import '../features/onboarding/onboarding.dart';
import '../features/profile/profile.dart';
import '../features/search/search.dart';
import '../features/session/session.dart';
import 'state.dart';

/// The root reducer. Pure: no I/O, no clocks, no randomness.
AppState appReducer(AppState s, dynamic action) {
  final a = action as Object;
  final session = sessionReducer(s.session, a);
  final next = s.copyWith(
    session: session,
    onboarding: onboardingReducer(s.onboarding, a),
    link: linkReducer(s.link, a),
    devices: devicesReducer(s.devices, a),
    profile: profileReducer(s.profile, a),
    invites: invitesReducer(s.invites, a),
    search: searchReducer(s.search, a),
  );
  return next.copyWith(nav: _navigate(next.nav, a, signedIn: session.status == SessionStatus.signedIn));
}

/// Navigation that follows from domain events, then explicit nav actions.
NavState _navigate(NavState nav, Object a, {required bool signedIn}) => switch (a) {
      ServerConfirmed() when nav.top == AppRoute.serverSetup => nav.copyWith(stack: const [AppRoute.welcome]),
      AuthSucceeded() when nav.top.isOnboarding => nav.copyWith(stack: const [AppRoute.home]),
      SignedOut() => nav.copyWith(stack: const [AppRoute.serverSetup]),
      LinkCancelled() when nav.top == AppRoute.linkWait => navReducer(nav, const NavPop(), signedIn: signedIn),
      _ => navReducer(nav, a, signedIn: signedIn),
    };
