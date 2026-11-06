import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';

import '../../../app/state.dart';
import '../../../core/models.dart';
import '../../../core/navigation/nav.dart';
import '../../../core/navigation/routes.dart';
import '../../../core/platform.dart';
import '../../../core/ui/widgets.dart';
import '../../../gen/oniontato/v1/common.pbenum.dart';
import '../devices.dart';

class DevicesScreen extends StatefulWidget {
  const DevicesScreen({super.key});

  @override
  State<DevicesScreen> createState() => _DevicesScreenState();
}

class _DevicesScreenState extends State<DevicesScreen> {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => context.dispatch(const DevicesRequested()));
  }

  Future<void> _rename(DeviceInfo d) async {
    final c = TextEditingController(text: d.name);
    final name = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Rename device'),
        content: TextField(controller: c, autofocus: true, maxLength: 64),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(ctx, c.text), child: const Text('Save')),
        ],
      ),
    );
    c.dispose();
    if (name != null && name.trim().isNotEmpty && mounted) context.dispatch(DeviceRenameRequested(d.id, name));
  }

  Future<void> _revoke(DeviceInfo d) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Remove “${d.name}”?'),
        content: const Text('It will be signed out and its local data deleted the next time it connects.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Remove')),
        ],
      ),
    );
    if (ok == true && mounted) context.dispatch(DeviceRevokeRequested(d.id));
  }

  @override
  Widget build(BuildContext context) => Scaffold(
        appBar: AppBar(title: const Text('Devices')),
        floatingActionButton: FloatingActionButton.extended(
          icon: const Icon(Icons.add_link),
          label: const Text('Link a device'),
          onPressed: () => context.dispatch(const NavPush(AppRoute.linkApprove)),
        ),
        body: StoreConnector<AppState, DevicesState>(
          converter: (s) => s.state.devices,
          distinct: true,
          builder: (context, s) => Column(children: [
            if (s.loading) const LinearProgressIndicator(),
            ErrorText(s.error),
            Expanded(
              child: ListView(children: [
                for (final d in s.items)
                  ListTile(
                    leading: Icon(_icon(d.platform)),
                    title: Text(d.current ? '${d.name} (this device)' : d.name),
                    subtitle: Text('${platformLabel(d.platform)} · ${shortId(d.id)} · last seen ${formatDate(d.lastSeenAt)}'),
                    trailing: PopupMenuButton<String>(
                      onSelected: (v) => v == 'rename' ? _rename(d) : _revoke(d),
                      itemBuilder: (_) => [
                        const PopupMenuItem(value: 'rename', child: Text('Rename')),
                        if (!d.current) const PopupMenuItem(value: 'revoke', child: Text('Remove')),
                      ],
                    ),
                  ),
              ]),
            ),
          ]),
        ),
      );
}

IconData _icon(Platform p) => switch (p) {
      Platform.PLATFORM_WEB => Icons.public,
      Platform.PLATFORM_ANDROID || Platform.PLATFORM_IOS => Icons.smartphone,
      _ => Icons.computer,
    };
