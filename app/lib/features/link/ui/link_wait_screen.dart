import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../../../app/state.dart';
import '../../../core/ui/widgets.dart';
import '../link.dart';

/// New device: show the link code and wait for an existing device to approve.
class LinkWaitScreen extends StatelessWidget {
  const LinkWaitScreen({super.key});

  @override
  Widget build(BuildContext context) => PopScope(
        onPopInvokedWithResult: (didPop, _) {
          if (didPop) context.dispatch(const LinkCancelled());
        },
        child: Scaffold(
          appBar: AppBar(title: const Text('Link this device')),
          body: StoreConnector<AppState, LinkState>(
            converter: (s) => s.state.link,
            distinct: true,
            builder: (context, s) {
              final text = Theme.of(context).textTheme;
              final code = s.code;
              return FormColumn(children: [
                Text(
                  'On a device that is already signed in, open Devices and choose “Link a device”, '
                  'then scan this code or paste the text below.',
                  style: text.bodyLarge,
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: 24),
                if (s.finishing)
                  const Center(child: Column(children: [CircularProgressIndicator(), SizedBox(height: 12), Text('Signing in…')]))
                else if (code == null && s.error == null)
                  const Center(child: CircularProgressIndicator())
                else if (code != null) ...[
                  Center(
                    child: Container(
                      color: Colors.white,
                      padding: const EdgeInsets.all(12),
                      child: QrImageView(data: code, size: 240, backgroundColor: Colors.white),
                    ),
                  ),
                  const SizedBox(height: 16),
                  SelectableText(code, style: text.bodySmall, textAlign: TextAlign.center, maxLines: 3),
                  const SizedBox(height: 8),
                  OutlinedButton.icon(
                    icon: const Icon(Icons.copy),
                    label: const Text('Copy code'),
                    onPressed: () => copyToClipboard(context, code, label: 'Link code copied'),
                  ),
                  if (s.expiresAt != null) ...[
                    const SizedBox(height: 8),
                    Text('Expires ${formatDate(s.expiresAt)}', style: text.bodySmall, textAlign: TextAlign.center),
                  ],
                ],
                ErrorText(s.error),
                if (s.error != null)
                  FilledButton(
                    onPressed: () => context.dispatch(const LinkThisDeviceRequested()),
                    child: const Text('Try again'),
                  ),
              ]);
            },
          ),
        ),
      );
}
