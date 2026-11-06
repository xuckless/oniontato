import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';

import '../../../app/state.dart';
import '../../../core/ui/widgets.dart';
import '../../session/session.dart';

class SettingsScreen extends StatelessWidget {
  const SettingsScreen({super.key});

  Future<void> _signOut(BuildContext context) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Sign out?'),
        content: const Text(
          'This deletes this device’s keys and local data. To use it again you will need to link it '
          'from another signed-in device. If this is your only device you will lose your account.',
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Sign out')),
        ],
      ),
    );
    if (ok == true && context.mounted) context.dispatch(const SignOutRequested());
  }

  @override
  Widget build(BuildContext context) => Scaffold(
        appBar: AppBar(title: const Text('Settings')),
        body: StoreConnector<AppState, SessionState>(
          converter: (s) => s.state.session,
          distinct: true,
          builder: (context, s) => ListView(children: [
            ListTile(leading: const Icon(Icons.dns), title: const Text('Server'), subtitle: Text(s.origin ?? '—')),
            ListTile(
              leading: const Icon(Icons.fingerprint),
              title: const Text('This device'),
              subtitle: Text(shortId(s.deviceId ?? '')),
            ),
            ListTile(
              leading: const Icon(Icons.key),
              title: const Text('Account key'),
              subtitle: Text(shortId(s.account?.accountKey ?? '')),
            ),
            ListTile(
              leading: const Icon(Icons.inventory_2_outlined),
              title: const Text('Prekeys ready'),
              subtitle: Text('${s.keyPackages ?? '—'} MLS KeyPackages on the server'),
            ),
            const ListTile(leading: Icon(Icons.dark_mode_outlined), title: Text('Theme'), subtitle: Text('Follows your system')),
            if (kIsWeb)
              const ListTile(
                leading: Icon(Icons.info_outline),
                title: Text('Web device'),
                subtitle: Text('Keys are stored in this browser. Clearing site data removes this device.'),
              ),
            const Divider(),
            ListTile(
              leading: Icon(Icons.logout, color: Theme.of(context).colorScheme.error),
              title: Text('Sign out and delete local data', style: TextStyle(color: Theme.of(context).colorScheme.error)),
              onTap: () => _signOut(context),
            ),
          ]),
        ),
      );
}
