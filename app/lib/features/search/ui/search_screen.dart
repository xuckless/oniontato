import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';

import '../../../app/state.dart';
import '../../../core/ui/widgets.dart';
import '../search.dart';

class SearchScreen extends StatefulWidget {
  const SearchScreen({super.key});

  @override
  State<SearchScreen> createState() => _SearchScreenState();
}

class _SearchScreenState extends State<SearchScreen> {
  final _q = TextEditingController();

  @override
  void dispose() {
    _q.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
        appBar: AppBar(title: const Text('Find people')),
        body: StoreConnector<AppState, SearchState>(
          converter: (s) => s.state.search,
          distinct: true,
          builder: (context, s) {
            final text = Theme.of(context).textTheme;
            final r = s.result;
            return FormColumn(children: [
              TextField(
                controller: _q,
                autofocus: true,
                decoration: InputDecoration(
                  labelText: 'Exact username',
                  prefixText: '@',
                  suffixIcon: IconButton(icon: const Icon(Icons.search), onPressed: () => context.dispatch(SearchSubmitted(_q.text))),
                ),
                onSubmitted: (v) => context.dispatch(SearchSubmitted(v)),
              ),
              const SizedBox(height: 16),
              if (s.loading) const Center(child: CircularProgressIndicator()),
              ErrorText(s.error),
              if (s.notFound) Text('No one is called @${s.query.trim().toLowerCase()}.', textAlign: TextAlign.center),
              if (r != null)
                Card(
                  child: Padding(
                    padding: const EdgeInsets.all(16),
                    child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                      ListTile(
                        contentPadding: EdgeInsets.zero,
                        leading: ProfileAvatar(profile: r.profile, radius: 24),
                        title: Text(r.profile.displayName),
                        subtitle: Text('@${r.profile.username} · ${r.deviceCount} device${r.deviceCount == 1 ? '' : 's'}'),
                      ),
                      if (r.invalidDevices > 0)
                        ErrorText('${r.invalidDevices} device(s) are not signed by this account’s key. Don’t trust them.'),
                      if (s.safetyNumber != null) ...[
                        const SizedBox(height: 8),
                        Text('Safety number', style: text.labelLarge),
                        SelectableText(s.safetyNumber!, style: text.bodyMedium?.copyWith(fontFamily: 'monospace')),
                        Text('Compare it in person (QR verification comes with chats).', style: text.bodySmall),
                      ],
                      const SizedBox(height: 8),
                      const FilledButton(onPressed: null, child: Text('Message (coming next)')),
                    ]),
                  ),
                ),
            ]);
          },
        ),
      );
}
