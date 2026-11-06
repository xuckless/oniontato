import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';

import '../../../app/state.dart';
import '../../../core/ui/widgets.dart';
import '../onboarding.dart';

class ServerSetupScreen extends StatefulWidget {
  const ServerSetupScreen({super.key});

  @override
  State<ServerSetupScreen> createState() => _ServerSetupScreenState();
}

class _ServerSetupScreenState extends State<ServerSetupScreen> {
  late final _controller = TextEditingController(
    text: context.store.state.session.origin ?? context.store.state.suggestedOrigin ?? '',
  );

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _submit() => context.dispatch(ServerSubmitted(_controller.text));

  @override
  Widget build(BuildContext context) => Scaffold(
        body: StoreConnector<AppState, (OnboardingState, String?)>(
          converter: (s) => (s.state.onboarding, s.state.session.signedOutReason),
          distinct: true,
          builder: (context, vm) {
            final (s, reason) = vm;
            final text = Theme.of(context).textTheme;
            return FormColumn(children: [
              Icon(Icons.lock_outline, size: 56, color: Theme.of(context).colorScheme.primary),
              const SizedBox(height: 16),
              Text('Oniontato', style: text.headlineMedium, textAlign: TextAlign.center),
              const SizedBox(height: 8),
              Text('End-to-end encrypted chat and calls.', style: text.bodyLarge, textAlign: TextAlign.center),
              if (reason != null) ...[
                const SizedBox(height: 16),
                Card(child: Padding(padding: const EdgeInsets.all(12), child: Text(reason))),
              ],
              const SizedBox(height: 32),
              TextField(
                controller: _controller,
                autofocus: true,
                keyboardType: TextInputType.url,
                decoration: const InputDecoration(labelText: 'Server address', hintText: 'chat.example.com'),
                onSubmitted: (_) => _submit(),
              ),
              ErrorText(s.serverError),
              const SizedBox(height: 16),
              FilledButton(
                onPressed: s.checkingServer ? null : _submit,
                child: s.checkingServer
                    ? const SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2))
                    : const Text('Continue'),
              ),
            ]);
          },
        ),
      );
}
