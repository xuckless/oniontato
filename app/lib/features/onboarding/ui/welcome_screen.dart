import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';

import '../../../app/state.dart';
import '../../../core/navigation/nav.dart';
import '../../../core/navigation/routes.dart';
import '../../../core/ui/widgets.dart';
import '../../link/link.dart';

class WelcomeScreen extends StatelessWidget {
  const WelcomeScreen({super.key});

  @override
  Widget build(BuildContext context) {
    final text = Theme.of(context).textTheme;
    return Scaffold(
      body: StoreConnector<AppState, String?>(
        converter: (s) => s.state.session.origin,
        distinct: true,
        builder: (context, origin) => FormColumn(children: [
          Text('Welcome', style: text.headlineMedium, textAlign: TextAlign.center),
          const SizedBox(height: 8),
          Text(origin ?? '', style: text.bodyMedium, textAlign: TextAlign.center),
          const SizedBox(height: 32),
          // Web is a linked device: accounts are created on desktop (AGENTS.md).
          if (!kIsWeb) ...[
            FilledButton.icon(
              icon: const Icon(Icons.person_add_alt),
              label: const Text('Create an account with an invite'),
              onPressed: () => context.dispatch(const NavPush(AppRoute.register)),
            ),
            const SizedBox(height: 12),
          ],
          OutlinedButton.icon(
            icon: const Icon(Icons.qr_code_2),
            label: const Text('Link this device to my account'),
            onPressed: () {
              context.dispatch(const NavPush(AppRoute.linkWait));
              context.dispatch(const LinkThisDeviceRequested());
            },
          ),
          const SizedBox(height: 24),
          TextButton(
            onPressed: () => context.dispatch(const NavReset([AppRoute.serverSetup])),
            child: const Text('Use a different server'),
          ),
        ]),
      ),
    );
  }
}
