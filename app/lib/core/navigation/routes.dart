/// Every screen. Navigation state is a stack of these, kept in the store.
enum AppRoute {
  serverSetup('/setup'),
  welcome('/welcome'),
  register('/register'),
  linkWait('/link'),
  home('/'),
  devices('/devices'),
  linkApprove('/devices/link'),
  profile('/profile'),
  invites('/invites'),
  search('/search'),
  settings('/settings');

  const AppRoute(this.path);
  final String path;

  /// Screens shown before sign-in.
  bool get isOnboarding => this == serverSetup || this == welcome || this == register || this == linkWait;

  /// Screens that open in the detail pane on wide windows.
  bool get isDetail => !isOnboarding && this != home;

  static AppRoute? fromPath(String path) {
    for (final r in values) {
      if (r.path == path) return r;
    }
    return null;
  }
}
