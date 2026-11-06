import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';

import '../../../app/state.dart';
import '../../../core/models.dart';
import '../../../core/ui/widgets.dart';
import '../invites.dart';

class InvitesScreen extends StatefulWidget {
  const InvitesScreen({super.key});

  @override
  State<InvitesScreen> createState() => _InvitesScreenState();
}

class _InvitesScreenState extends State<InvitesScreen> {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => context.dispatch(const InvitesRequested()));
  }

  String _status(InviteInfo i) {
    if (i.used) return 'Used by @${i.usedBy}';
    if (i.revoked) return 'Revoked';
    if (i.expiresAt != null && i.expiresAt!.isBefore(DateTime.now())) return 'Expired';
    return 'Open · expires ${formatDate(i.expiresAt)}';
  }

  @override
  Widget build(BuildContext context) => Scaffold(
        appBar: AppBar(title: const Text('Invites')),
        floatingActionButton: FloatingActionButton.extended(
          icon: const Icon(Icons.add),
          label: const Text('New invite'),
          onPressed: () => context.dispatch(const InviteCreateRequested()),
        ),
        body: StoreConnector<AppState, InvitesState>(
          converter: (s) => s.state.invites,
          distinct: true,
          builder: (context, s) => Column(children: [
            if (s.loading) const LinearProgressIndicator(),
            ErrorText(s.error),
            if (s.lastCode != null)
              Card(
                margin: const EdgeInsets.all(16),
                child: Padding(
                  padding: const EdgeInsets.all(16),
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    const Text('Send this invite to one person. It is shown only once.'),
                    const SizedBox(height: 8),
                    SelectableText(s.lastCode!, style: Theme.of(context).textTheme.titleMedium),
                    const SizedBox(height: 8),
                    Row(children: [
                      FilledButton.icon(
                        icon: const Icon(Icons.copy),
                        label: const Text('Copy'),
                        onPressed: () => copyToClipboard(context, s.lastCode!, label: 'Invite copied'),
                      ),
                      const SizedBox(width: 8),
                      TextButton(onPressed: () => context.dispatch(const InviteCodeDismissed()), child: const Text('Done')),
                    ]),
                  ]),
                ),
              ),
            Expanded(
              child: ListView(children: [
                for (final i in s.items)
                  ListTile(
                    leading: Icon(i.used ? Icons.how_to_reg : Icons.mail_outline),
                    title: Text('Created ${formatDate(i.createdAt)}${i.createdBy.isEmpty ? '' : ' by @${i.createdBy}'}'),
                    subtitle: Text(_status(i)),
                    trailing: i.used || i.revoked
                        ? null
                        : IconButton(
                            tooltip: 'Revoke',
                            icon: const Icon(Icons.block),
                            onPressed: () => context.dispatch(InviteRevokeRequested(i.id)),
                          ),
                  ),
              ]),
            ),
          ]),
        ),
      );
}
