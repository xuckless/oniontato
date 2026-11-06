import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';

import '../../../app/app.dart' show screenFor;
import '../../../app/state.dart';
import '../../../core/models.dart';
import '../../../core/navigation/nav.dart';
import '../../../core/navigation/routes.dart';
import '../../../core/ui/widgets.dart';

/// Material 3 list-detail: chat list on the left; on wide windows secondary
/// screens open on the right ([detail]); on narrow ones they are pushed.
class HomeShell extends StatelessWidget {
  const HomeShell({super.key, this.detail});
  final AppRoute? detail;

  @override
  Widget build(BuildContext context) {
    final wide = MediaQuery.sizeOf(context).width >= 840;
    final list = _ListPane(selected: detail);
    return Scaffold(
      body: SafeArea(
        child: Column(children: [
          const ConnectionBanner(),
          Expanded(
            child: wide
                ? Row(children: [
                    SizedBox(width: 360, child: list),
                    const VerticalDivider(width: 1),
                    Expanded(child: detail == null ? const _EmptyDetail() : screenFor(detail!)),
                  ])
                : list,
          ),
        ]),
      ),
    );
  }
}

class _ListPane extends StatelessWidget {
  const _ListPane({required this.selected});
  final AppRoute? selected;

  @override
  Widget build(BuildContext context) => StoreConnector<AppState, (ProfileInfo?, String?)>(
        converter: (s) => (s.state.profile.me, s.state.session.account?.username),
        distinct: true,
        builder: (context, vm) {
          final (me, username) = vm;
          Widget item(IconData icon, String label, AppRoute r) => ListTile(
                leading: Icon(icon),
                title: Text(label),
                selected: selected == r,
                onTap: () => context.dispatch(NavPush(r)),
              );
          return Column(children: [
            ListTile(
              leading: ProfileAvatar(profile: me),
              title: Text(me?.displayName ?? username ?? ''),
              subtitle: Text('@${username ?? ''}'),
              onTap: () => context.dispatch(const NavPush(AppRoute.profile)),
            ),
            const Divider(height: 1),
            item(Icons.person_search, 'Find people', AppRoute.search),
            item(Icons.mail_outline, 'Invites', AppRoute.invites),
            item(Icons.devices, 'Devices', AppRoute.devices),
            item(Icons.settings_outlined, 'Settings', AppRoute.settings),
            const Divider(height: 1),
            Expanded(
              child: Center(
                child: Text('No chats yet.', style: Theme.of(context).textTheme.bodyLarge),
              ),
            ),
          ]);
        },
      );
}

class _EmptyDetail extends StatelessWidget {
  const _EmptyDetail();

  @override
  Widget build(BuildContext context) => Center(
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          Icon(Icons.lock_outline, size: 48, color: Theme.of(context).colorScheme.outline),
          const SizedBox(height: 8),
          const Text('Messages are end-to-end encrypted.'),
        ]),
      );
}
