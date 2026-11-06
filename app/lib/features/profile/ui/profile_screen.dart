import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';

import '../../../app/state.dart';
import '../../../core/ui/widgets.dart';
import '../../onboarding/onboarding.dart';
import '../profile.dart';

class ProfileScreen extends StatefulWidget {
  const ProfileScreen({super.key});

  @override
  State<ProfileScreen> createState() => _ProfileScreenState();
}

class _ProfileScreenState extends State<ProfileScreen> {
  late final _name = TextEditingController(text: context.store.state.profile.me?.displayName ?? '');

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _pickAvatar() async {
    final res = await FilePicker.pickFiles(type: FileType.custom, allowedExtensions: ['png', 'jpg', 'jpeg', 'webp']);
    final file = res.firstOrNull;
    if (file == null) return;
    final Uint8List bytes = await file.readAsBytes();
    if (!mounted) return;
    final ext = (file.extension ?? '').toLowerCase();
    final mime = switch (ext) { 'png' => 'image/png', 'webp' => 'image/webp', _ => 'image/jpeg' };
    context.dispatch(ProfileUpdateRequested(avatar: bytes, avatarMime: mime));
  }

  @override
  Widget build(BuildContext context) => Scaffold(
        appBar: AppBar(title: const Text('Profile')),
        body: StoreConnector<AppState, ProfileState>(
          converter: (s) => s.state.profile,
          distinct: true,
          builder: (context, s) {
            final me = s.me;
            return FormColumn(children: [
              Center(child: ProfileAvatar(profile: me, radius: 48)),
              const SizedBox(height: 8),
              Row(mainAxisAlignment: MainAxisAlignment.center, children: [
                TextButton.icon(onPressed: s.saving ? null : _pickAvatar, icon: const Icon(Icons.image), label: const Text('Change picture')),
                if (me?.avatar != null)
                  TextButton(
                    onPressed: s.saving ? null : () => context.dispatch(ProfileUpdateRequested(avatar: Uint8List(0))),
                    child: const Text('Remove'),
                  ),
              ]),
              const SizedBox(height: 8),
              Text('@${me?.username ?? ''}', textAlign: TextAlign.center, style: Theme.of(context).textTheme.titleMedium),
              const SizedBox(height: 24),
              TextField(controller: _name, maxLength: 64, decoration: const InputDecoration(labelText: 'Display name')),
              Text(
                'Your name, picture and username are visible to the server and to anyone who searches your exact username.',
                style: Theme.of(context).textTheme.bodySmall,
              ),
              ErrorText(s.error),
              const SizedBox(height: 16),
              FilledButton(
                onPressed: s.saving
                    ? null
                    : () {
                        final err = validateDisplayName(_name.text);
                        if (err != null) {
                          ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(err)));
                          return;
                        }
                        context.dispatch(ProfileUpdateRequested(displayName: _name.text));
                      },
                child: const Text('Save'),
              ),
            ]);
          },
        ),
      );
}
