import 'package:flutter/material.dart';
import 'package:flutter_redux/flutter_redux.dart';

import '../../../app/state.dart';
import '../../../core/ui/widgets.dart';
import '../onboarding.dart';

class RegisterScreen extends StatefulWidget {
  const RegisterScreen({super.key});

  @override
  State<RegisterScreen> createState() => _RegisterScreenState();
}

class _RegisterScreenState extends State<RegisterScreen> {
  final _form = GlobalKey<FormState>();
  final _invite = TextEditingController();
  final _username = TextEditingController();
  final _name = TextEditingController();

  @override
  void dispose() {
    _invite.dispose();
    _username.dispose();
    _name.dispose();
    super.dispose();
  }

  void _submit() {
    if (!_form.currentState!.validate()) return;
    context.dispatch(RegisterSubmitted(inviteCode: _invite.text, username: _username.text, displayName: _name.text));
  }

  @override
  Widget build(BuildContext context) => Scaffold(
        appBar: AppBar(title: const Text('Create account')),
        body: StoreConnector<AppState, OnboardingState>(
          converter: (s) => s.state.onboarding,
          distinct: true,
          builder: (context, s) => Form(
            key: _form,
            child: FormColumn(children: [
              TextFormField(
                controller: _invite,
                autofocus: true,
                decoration: InputDecoration(
                  labelText: 'Invite code or link',
                  errorText: s.registerErrorField == RegisterField.invite ? s.registerError : null,
                ),
                validator: (v) => (v ?? '').trim().isEmpty ? 'Paste the invite you were sent' : null,
              ),
              const SizedBox(height: 16),
              TextFormField(
                controller: _username,
                decoration: InputDecoration(
                  labelText: 'Username',
                  prefixText: '@',
                  helperText: 'Permanent: it can’t be changed later.',
                  errorText: s.registerErrorField == RegisterField.username ? s.registerError : null,
                ),
                validator: (v) => validateUsername(v ?? ''),
              ),
              const SizedBox(height: 16),
              TextFormField(
                controller: _name,
                decoration: const InputDecoration(labelText: 'Display name'),
                validator: (v) => validateDisplayName(v ?? ''),
                onFieldSubmitted: (_) => _submit(),
              ),
              if (s.registerErrorField == RegisterField.other) ErrorText(s.registerError),
              const SizedBox(height: 24),
              FilledButton(
                onPressed: s.registering ? null : _submit,
                child: s.registering
                    ? const SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2))
                    : const Text('Create account'),
              ),
            ]),
          ),
        ),
      );
}
