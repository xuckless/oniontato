import 'dart:async';

import 'package:flutter/material.dart';
import 'package:redux/redux.dart';

import '../../app/state.dart';
import '../theme.dart';
import 'nav.dart';
import 'routes.dart';

typedef ScreenBuilder = Widget Function(AppRoute route);
typedef ShellBuilder = Widget Function(AppRoute? detail);

/// Builds the Navigator from `state.nav`. The store is the source of truth:
/// the platform's back button and the browser URL become actions.
class AppRouterDelegate extends RouterDelegate<String> with ChangeNotifier, PopNavigatorRouterDelegateMixin<String> {
  AppRouterDelegate({required this.store, required this.screen, required this.shell}) {
    _sub = store.onChange.map((s) => s.nav).distinct().listen((_) => notifyListeners());
  }

  final Store<AppState> store;
  final ScreenBuilder screen;
  final ShellBuilder shell;
  late final StreamSubscription<NavState> _sub;

  @override
  final GlobalKey<NavigatorState> navigatorKey = GlobalKey<NavigatorState>();

  @override
  String get currentConfiguration => store.state.nav.top.path;

  @override
  Future<void> setNewRoutePath(String configuration) async =>
      store.dispatch(NavLocationRequested(configuration));

  @override
  Widget build(BuildContext context) {
    final stack = store.state.nav.stack;
    final wide = MediaQuery.sizeOf(context).width >= kTwoPaneBreakpoint;
    final pages = <Page<void>>[];
    if (stack.last.isOnboarding) {
      for (final r in stack) {
        pages.add(MaterialPage(key: ValueKey(r), name: r.path, child: screen(r)));
      }
    } else if (wide) {
      // Two panes: details render inside the home shell.
      final detail = stack.last.isDetail ? stack.last : null;
      pages.add(MaterialPage(key: const ValueKey('shell'), name: stack.last.path, child: shell(detail)));
    } else {
      for (final r in stack) {
        pages.add(MaterialPage(key: ValueKey(r), name: r.path, child: r == AppRoute.home ? shell(null) : screen(r)));
      }
    }
    return Navigator(
      key: navigatorKey,
      pages: pages,
      onDidRemovePage: (page) {
        // Only a user-initiated pop removes the current top page.
        if (page.name == store.state.nav.top.path && store.state.nav.stack.length > 1) {
          store.dispatch(const NavPop());
        }
      },
    );
  }

  @override
  Future<bool> popRoute() async {
    if (store.state.nav.stack.length > 1) {
      store.dispatch(const NavPop());
      return true;
    }
    return false;
  }

  @override
  void dispose() {
    _sub.cancel();
    super.dispose();
  }
}

class AppRouteParser extends RouteInformationParser<String> {
  const AppRouteParser();

  @override
  Future<String> parseRouteInformation(RouteInformation routeInformation) async =>
      routeInformation.uri.path.isEmpty ? "/" : routeInformation.uri.path;

  @override
  RouteInformation restoreRouteInformation(String configuration) => RouteInformation(uri: Uri(path: configuration));
}
