import 'package:freezed_annotation/freezed_annotation.dart';

import 'routes.dart';

part 'nav.freezed.dart';

@freezed
abstract class NavState with _$NavState {
  const factory NavState({required List<AppRoute> stack}) = _NavState;
  const NavState._();

  AppRoute get top => stack.last;
}

// Actions ---------------------------------------------------------------

sealed class NavAction {
  const NavAction();
}

class NavPush extends NavAction {
  const NavPush(this.route);
  final AppRoute route;
}

class NavPop extends NavAction {
  const NavPop();
}

/// Replace the whole stack (e.g. after sign-in).
class NavReset extends NavAction {
  const NavReset(this.stack);
  final List<AppRoute> stack;
}

/// The platform asked for a location (browser URL / back-forward).
class NavLocationRequested extends NavAction {
  const NavLocationRequested(this.path);
  final String path;
}

// Reducer ---------------------------------------------------------------

/// [signedIn] gates which locations a URL may open.
NavState navReducer(NavState s, Object action, {required bool signedIn}) => switch (action) {
      NavPush(:final route) when s.top == route => s,
      // A detail screen replaces another detail screen (one detail pane).
      NavPush(:final route) when route.isDetail && s.top.isDetail =>
        s.copyWith(stack: [...s.stack.sublist(0, s.stack.length - 1), route]),
      NavPush(:final route) => s.copyWith(stack: [...s.stack, route]),
      NavPop() when s.stack.length > 1 => s.copyWith(stack: s.stack.sublist(0, s.stack.length - 1)),
      NavReset(:final stack) when stack.isNotEmpty => s.copyWith(stack: List.unmodifiable(stack)),
      NavLocationRequested(:final path) => _fromLocation(s, path, signedIn),
      _ => s,
    };

NavState _fromLocation(NavState s, String path, bool signedIn) {
  final r = AppRoute.fromPath(path);
  if (r == null || r.isOnboarding == signedIn) return s;
  if (r == AppRoute.home) return s.copyWith(stack: const [AppRoute.home]);
  if (signedIn) return s.copyWith(stack: [AppRoute.home, r]);
  return s;
}
