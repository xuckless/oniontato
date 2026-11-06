import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';
import 'package:mobile_scanner/mobile_scanner.dart';

import '../../../app/state.dart';
import '../../../core/platform.dart';
import '../../../core/ui/widgets.dart';
import '../link.dart';

/// Camera scanning where mobile_scanner supports it (macOS, web); elsewhere
/// the paste code is the way.
bool get _canScan => kIsWeb || defaultTargetPlatform == TargetPlatform.macOS;

/// Existing device: read a new device's code and approve it.
class LinkApproveScreen extends StatefulWidget {
  const LinkApproveScreen({super.key});

  @override
  State<LinkApproveScreen> createState() => _LinkApproveScreenState();
}

class _LinkApproveScreenState extends State<LinkApproveScreen> {
  final _code = TextEditingController();
  bool _scanning = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => context.dispatch(const LinkApproveReset()));
  }

  @override
  void dispose() {
    _code.dispose();
    super.dispose();
  }

  void _submit(String code) {
    setState(() => _scanning = false);
    context.dispatch(LinkCodeEntered(code));
  }

  @override
  Widget build(BuildContext context) => Scaffold(
        appBar: AppBar(title: const Text('Link a device')),
        body: StoreConnector<AppState, LinkState>(
          converter: (s) => s.state.link,
          distinct: true,
          builder: (context, s) {
            final text = Theme.of(context).textTheme;
            if (s.approvedDeviceName != null) {
              return FormColumn(children: [
                const Icon(Icons.check_circle_outline, size: 56),
                const SizedBox(height: 16),
                Text('“${s.approvedDeviceName}” is now linked.', style: text.titleMedium, textAlign: TextAlign.center),
                const SizedBox(height: 24),
                FilledButton(onPressed: () => context.dispatch(const LinkApproveReset()), child: const Text('Link another')),
              ]);
            }
            final peek = s.peek;
            if (peek != null) {
              return FormColumn(children: [
                Text('Link this device?', style: text.titleLarge),
                const SizedBox(height: 16),
                ListTile(
                  leading: const Icon(Icons.devices),
                  title: Text(peek.deviceName),
                  subtitle: Text(platformLabel(peek.platform)),
                ),
                const SizedBox(height: 8),
                Text(
                  'It will get full access to your account, including future messages. '
                  'Only approve a device you are holding or sitting at.',
                  style: text.bodyMedium,
                ),
                if (peek.serverMismatch) ErrorText('This code is for ${peek.server}, not your server.'),
                ErrorText(s.approveError),
                const SizedBox(height: 24),
                FilledButton(
                  onPressed: s.approving || peek.serverMismatch ? null : () => context.dispatch(const LinkApproveConfirmed()),
                  child: s.approving
                      ? const SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2))
                      : const Text('Link device'),
                ),
                TextButton(onPressed: () => context.dispatch(const LinkApproveReset()), child: const Text('Cancel')),
              ]);
            }
            return FormColumn(children: [
              Text('On the new device choose “Link this device”, then scan or paste its code.', style: text.bodyLarge),
              const SizedBox(height: 16),
              if (_canScan) ...[
                if (_scanning)
                  SizedBox(
                    height: 280,
                    child: ClipRRect(
                      borderRadius: BorderRadius.circular(12),
                      child: MobileScanner(
                        onDetect: (capture) {
                          final v = capture.barcodes.firstOrNull?.rawValue;
                          if (v != null && v.startsWith('oniontato-link:')) _submit(v);
                        },
                      ),
                    ),
                  )
                else
                  OutlinedButton.icon(
                    icon: const Icon(Icons.qr_code_scanner),
                    label: const Text('Scan with camera'),
                    onPressed: () => setState(() => _scanning = true),
                  ),
                const SizedBox(height: 16),
              ],
              TextField(
                controller: _code,
                minLines: 2,
                maxLines: 4,
                decoration: const InputDecoration(labelText: 'Link code', hintText: 'oniontato-link:…'),
              ),
              ErrorText(s.approveError),
              const SizedBox(height: 16),
              FilledButton(onPressed: () => _submit(_code.text), child: const Text('Continue')),
            ]);
          },
        ),
      );
}
