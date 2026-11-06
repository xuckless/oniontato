import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';
import 'package:redux/redux.dart';

import '../core/navigation/router.dart';
import '../core/navigation/routes.dart';
import '../core/theme.dart';
import '../features/devices/ui/devices_screen.dart';
import '../features/invites/ui/invites_screen.dart';
import '../features/link/ui/link_approve_screen.dart';
import '../features/link/ui/link_wait_screen.dart';
import '../features/onboarding/ui/register_screen.dart';
import '../features/onboarding/ui/server_setup_screen.dart';
import '../features/onboarding/ui/welcome_screen.dart';
import '../features/profile/ui/profile_screen.dart';
import '../features/search/ui/search_screen.dart';
import '../features/shell/ui/home_shell.dart';
import '../features/shell/ui/settings_screen.dart';
import 'state.dart';

Widget screenFor(AppRoute r) => switch (r) {
      AppRoute.serverSetup => const ServerSetupScreen(),
      AppRoute.welcome => const WelcomeScreen(),
      AppRoute.register => const RegisterScreen(),
      AppRoute.linkWait => const LinkWaitScreen(),
      AppRoute.home => const HomeShell(),
      AppRoute.devices => const DevicesScreen(),
      AppRoute.linkApprove => const LinkApproveScreen(),
      AppRoute.profile => const ProfileScreen(),
      AppRoute.invites => const InvitesScreen(),
      AppRoute.search => const SearchScreen(),
      AppRoute.settings => const SettingsScreen(),
    };

class OniontatoApp extends StatefulWidget {
  const OniontatoApp({super.key, required this.store});
  final Store<AppState> store;

  @override
  State<OniontatoApp> createState() => _OniontatoAppState();
}

class _OniontatoAppState extends State<OniontatoApp> {
  late final _delegate = AppRouterDelegate(
    store: widget.store,
    screen: screenFor,
    shell: (detail) => HomeShell(detail: detail),
  );

  @override
  void dispose() {
    _delegate.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => StoreProvider<AppState>(
        store: widget.store,
        child: MaterialApp.router(
          title: 'Oniontato',
          debugShowCheckedModeBanner: false,
          theme: buildTheme(Brightness.light),
          darkTheme: buildTheme(Brightness.dark),
          themeMode: ThemeMode.system,
          routerDelegate: _delegate,
          routeInformationParser: const AppRouteParser(),
        ),
      );
}
