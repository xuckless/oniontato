import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_redux/flutter_redux.dart';
import 'package:redux/redux.dart';

import '../../app/state.dart';
import '../../features/session/session.dart';
import '../models.dart';
import '../net/connection.dart';

extension DispatchX on BuildContext {
  void dispatch(Object action) => StoreProvider.of<AppState>(this, listen: false).dispatch(action);
  Store<AppState> get store => StoreProvider.of<AppState>(this, listen: false);
}

/// Narrow, centred column for forms on large windows.
class FormColumn extends StatelessWidget {
  const FormColumn({super.key, required this.children});
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Center(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(24),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 440),
            child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, mainAxisSize: MainAxisSize.min, children: children),
          ),
        ),
      );
}

class ErrorText extends StatelessWidget {
  const ErrorText(this.message, {super.key});
  final String? message;

  @override
  Widget build(BuildContext context) => message == null
      ? const SizedBox.shrink()
      : Padding(
          padding: const EdgeInsets.symmetric(vertical: 8),
          child: Text(message!, style: TextStyle(color: Theme.of(context).colorScheme.error)),
        );
}

class ProfileAvatar extends StatelessWidget {
  const ProfileAvatar({super.key, required this.profile, this.radius = 20});
  final ProfileInfo? profile;
  final double radius;

  @override
  Widget build(BuildContext context) {
    final p = profile;
    final avatar = p?.avatar;
    final name = p == null ? '?' : (p.displayName.isNotEmpty ? p.displayName : p.username);
    return CircleAvatar(
      radius: radius,
      backgroundImage: avatar == null ? null : MemoryImage(avatar),
      child: avatar == null ? Text(name.characters.first.toUpperCase()) : null,
    );
  }
}

/// A thin bar when the socket is down or sign-in failed.
class ConnectionBanner extends StatelessWidget {
  const ConnectionBanner({super.key});

  @override
  Widget build(BuildContext context) => StoreConnector<AppState, SessionState>(
        converter: (s) => s.state.session,
        distinct: true,
        builder: (context, s) {
          final scheme = Theme.of(context).colorScheme;
          final String? text;
          if (s.error != null && s.status != SessionStatus.signedIn) {
            text = 'Sign-in failed: ${s.error}';
          } else if (s.connection != ConnStatus.connected) {
            final at = s.retryAt;
            text = s.connection == ConnStatus.connecting
                ? 'Connecting…'
                : at == null
                    ? 'Offline'
                    : 'Offline. Trying again at ${TimeOfDay.fromDateTime(at).format(context)}…';
          } else {
            text = null;
          }
          if (text == null) return const SizedBox.shrink();
          return Material(
            color: scheme.errorContainer,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
              child: Row(children: [
                Icon(Icons.cloud_off, size: 16, color: scheme.onErrorContainer),
                const SizedBox(width: 8),
                Expanded(child: Text(text, style: TextStyle(color: scheme.onErrorContainer))),
                if (s.connection == ConnStatus.disconnected)
                  TextButton(
                    onPressed: () => context.dispatch(const ConnectionRetryRequested()),
                    child: const Text('Retry now'),
                  ),
              ]),
            ),
          );
        },
      );
}

Future<void> copyToClipboard(BuildContext context, String text, {String label = 'Copied'}) async {
  await Clipboard.setData(ClipboardData(text: text));
  if (context.mounted) {
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(label), duration: const Duration(seconds: 2)));
  }
}

String shortId(String hex) => hex.length <= 12 ? hex : '${hex.substring(0, 6)}…${hex.substring(hex.length - 6)}';

String formatDate(DateTime? d) {
  if (d == null) return '—';
  final l = d.toLocal();
  String two(int n) => n.toString().padLeft(2, '0');
  return '${l.year}-${two(l.month)}-${two(l.day)} ${two(l.hour)}:${two(l.minute)}';
}
