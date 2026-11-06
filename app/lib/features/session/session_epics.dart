import 'package:redux_epics/redux_epics.dart';
import 'package:rxdart/rxdart.dart';

import '../../app/epic_utils.dart';
import '../../app/services.dart';
import '../../app/state.dart';
import '../../core/logging.dart';
import '../../core/models.dart';
import '../../core/net/connection.dart';
import '../../gen/oniontato/v1/account.pb.dart';
import '../../gen/oniontato/v1/frame.pb.dart';
import '../../gen/oniontato/v1/keys.pb.dart';
import '../link/link_epics.dart' show LinkOfferPush;
import '../link/link.dart';
import '../profile/profile.dart';
import 'session.dart';

/// Dispatched once by main() after the store exists.
class AppStarted {
  const AppStarted();
}

const kKeyPackageLow = 20;
const kKeyPackageBatch = 50;

List<Epic<AppState>> sessionEpics(Services s) => [
      // Socket events → actions.
      (actions, store) => s.connection.events.map<Object>((e) => switch (e) {
            ConnStatusChanged(:final status, :final retryAt) => ConnectionChanged(status, retryAt: retryAt),
            ConnPush(:final frame) when frame.hasChallenge() => const ChallengeReceived(),
            ConnPush(:final frame) when frame.hasLinkOffered() => LinkOfferPush(frame.linkOffered),
            ConnPush(:final frame) when frame.hasDeviceRevoked() => const DeviceWasRevoked(),
            ConnPush() => const _Ignored(),
          }).where((a) => a is! _Ignored),

      // Connect at start (if a server is known) and whenever one is confirmed.
      (actions, store) => actions
          .where((a) => a is AppStarted || a is ServerConfirmed)
          .doOnData((_) {
            final origin = store.state.session.origin;
            if (origin != null) s.connection.connect(origin);
          })
          .where((_) => false),

      // Every new socket: sign in if this device has an account; if it was
      // waiting to be linked, the old link died with the old socket.
      (actions, store) => actions.whereType<ChallengeReceived>().exhaustMap((_) async* {
            if (store.state.link.code != null && !store.state.link.finishing) {
              yield const LinkThisDeviceRequested();
              return;
            }
            final identity = s.crypto.identity;
            final origin = store.state.session.origin;
            if (identity == null || origin == null) return;
            yield const AuthStarted();
            try {
              final nonce = s.connection.takeChallenge();
              if (nonce == null) return;
              final sig = await s.crypto.signChallenge(origin: origin, nonce: nonce);
              final reply = await s.connection.request(ClientFrame(
                authenticate: Authenticate(deviceId: identity.deviceId, signature: sig),
              ), requiresAuth: false);
              yield AuthSucceeded(
                account: AccountInfo.fromPb(reply.session.account),
                deviceId: toHex(reply.session.deviceId),
              );
            } catch (e) {
              Log.warn('auth.failed', {'error': e.runtimeType});
              yield AuthFailed(friendlyError(e));
            }
          }),

      // Open the gate for requests that need a session on this socket.
      (actions, store) => actions.whereType<AuthSucceeded>().doOnData((_) => s.connection.markAuthenticated()).where((_) => false),

      // Skip the backoff when the user asks, the app comes back to the
      // foreground, or the OS/browser says the network is back.
      (actions, store) => Rx.merge<Object>([actions.whereType<ConnectionRetryRequested>(), s.wake])
          .doOnData((_) => s.connection.retryNow())
          .where((_) => false),

      // After sign-in: load our profile and keep the KeyPackage pool filled.
      (actions, store) => actions.whereType<AuthSucceeded>().map((_) => const ProfileRequested()),
      (actions, store) => actions.whereType<AuthSucceeded>().exhaustMap((_) async* {
            try {
              var reply = await s.connection.request(ClientFrame(keyPackageCount: KeyPackageCountRequest()));
              var count = reply.keyPackageCount.count;
              if (count < kKeyPackageLow) {
                final kps = await s.crypto.generateKeyPackages(kKeyPackageBatch - count);
                reply = await s.connection.request(ClientFrame(
                  uploadKeyPackages: UploadKeyPackagesRequest(keyPackages: kps),
                ));
                count = reply.keyPackageCount.count;
              }
              yield KeyPackagesCounted(count);
            } catch (e) {
              Log.warn('keypackages.failed', {'error': e.runtimeType});
            }
          }),

      // Sign-out (explicit, or the server revoked this device): wipe everything local.
      (actions, store) => actions
          .where((a) => a is SignOutRequested || a is DeviceWasRevoked)
          .exhaustMap((a) async* {
            try {
              await s.wipeLocalData();
            } catch (e) {
              Log.error('wipe.failed', e);
            }
            yield SignedOut(
              reason: a is DeviceWasRevoked ? 'This device was removed from your account.' : null,
            );
          }),
    ];

class _Ignored {
  const _Ignored();
}

