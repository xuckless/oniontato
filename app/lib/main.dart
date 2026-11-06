import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import 'app/app.dart';
import 'app/services.dart';
import 'app/state.dart';
import 'app/store.dart';
import 'core/crypto/crypto_service.dart';
import 'core/crypto/rust_crypto_service.dart';
import 'core/db/database.dart';
import 'core/keys/key_holder.dart';
import 'core/logging.dart';
import 'core/net/connection.dart';
import 'core/net/wake_signals.dart';
import 'core/platform.dart';
import 'features/onboarding/onboarding_epics.dart' show kServerOriginSetting;
import 'features/session/session_epics.dart';
import 'core/rust_init.dart';

/// keys (OS keychain / WebCrypto) → encrypted DB → Rust core.
Future<(AppDatabase, CryptoService)> openLocal(KeyHolder keys) async {
  final k = await keys.load();
  final db = await AppDatabase.open(kProfile, k.dbKey);
  final crypto = await RustCryptoService.open(db, k.storageKey);
  return (db, crypto);
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  try {
    await initRust();
    final keys = KeyHolder(kProfile);
    final (db, crypto) = await openLocal(keys);
    final origin = await db.setting(kServerOriginSetting);
    final services = Services(
      connection: ConnectionService(),
      keys: keys,
      db: db,
      crypto: crypto,
      opener: openLocal,
      profile: kProfile,
      wake: wakeSignals(),
    );
    final store = createStore(
      services,
      AppState.initial(
        origin: origin,
        hasAccount: crypto.hasAccount,
        // On web the app is served by its own server (same origin).
        suggestedOrigin: kIsWeb ? Uri.base.origin : null,
      ),
    );
    runApp(OniontatoApp(store: store));
    store.dispatch(const AppStarted());
  } catch (e, st) {
    Log.error('boot.failed', e, st);
    // Boot errors carry no secrets (keys are not loaded yet or failed to load).
    debugPrint(Log.redact('boot error: $e'));
    runApp(_BootError(e));
  }
}

class _BootError extends StatelessWidget {
  const _BootError(this.error);
  final Object error;

  @override
  Widget build(BuildContext context) => MaterialApp(
        home: Scaffold(
          body: Center(
            child: Padding(
              padding: const EdgeInsets.all(24),
              child: SelectableText('Oniontato could not start.\n\n${Log.redact(error.toString())}', textAlign: TextAlign.center),
            ),
          ),
        ),
      );
}
