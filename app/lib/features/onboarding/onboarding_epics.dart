import 'dart:async';
import 'dart:typed_data';

import 'package:redux_epics/redux_epics.dart';
import 'package:rxdart/rxdart.dart';

import '../../app/epic_utils.dart';
import '../../app/services.dart';
import '../../app/state.dart';
import '../../core/models.dart';
import '../../core/net/connection.dart';
import '../../core/platform.dart';
import '../../gen/oniontato/v1/account.pb.dart';
import '../../gen/oniontato/v1/common.pbenum.dart';
import '../../gen/oniontato/v1/frame.pb.dart';
import '../session/session.dart';
import 'onboarding.dart';

const kServerOriginSetting = 'server_origin';

List<Epic<AppState>> onboardingEpics(Services s) => [
      // Check the server answers with a Challenge, then remember it.
      (actions, store) => actions.whereType<ServerSubmitted>().switchMap((a) async* {
            final origin = normalizeOrigin(a.input);
            if (origin == null) {
              yield const ServerCheckFailed('Enter an address like chat.example.com');
              return;
            }
            final challenge = s.connection.events
                .firstWhere((e) => e is ConnPush && e.frame.hasChallenge())
                .timeout(const Duration(seconds: 8));
            s.connection.connect(origin);
            try {
              await challenge;
              await s.db.setSetting(kServerOriginSetting, origin);
              yield ServerConfirmed(origin);
            } on TimeoutException {
              s.connection.disconnect();
              yield ServerCheckFailed('No Oniontato server answered at $origin');
            } catch (e) {
              s.connection.disconnect();
              yield ServerCheckFailed(friendlyError(e));
            }
          }),

      // Create the account: new keys, sign the challenge, redeem the invite.
      (actions, store) => actions.whereType<RegisterSubmitted>().exhaustMap((a) async* {
            final origin = store.state.session.origin;
            if (origin == null) return;
            try {
              final nonce = await freshChallenge(s.connection);
              final keys = await s.crypto.createAccount();
              final username = a.username.trim().toLowerCase();
              final sig = await s.crypto.signChallenge(origin: origin, nonce: nonce);
              final reply = await s.connection.request(ClientFrame(
                register: RegisterRequest(
                  inviteCode: parseInviteCode(a.inviteCode),
                  username: username,
                  accountKey: keys.accountKey,
                  device: DeviceCert(deviceId: keys.deviceId, cert: keys.deviceCert),
                  signature: sig,
                  deviceName: defaultDeviceName(),
                  platform: currentPlatform(),
                  displayName: a.displayName.trim(),
                ),
              ), requiresAuth: false);
              final session = reply.session;
              await s.crypto.setAccountInfo(userId: Uint8List.fromList(session.account.userId), username: session.account.username);
              yield AuthSucceeded(account: AccountInfo.fromPb(session.account), deviceId: toHex(session.deviceId));
            } catch (e) {
              // The nonce is spent either way; get a fresh socket for a retry.
              s.connection.reconnect();
              yield RegisterFailed(friendlyError(e), _fieldFor(e));
            }
          }),
    ];

RegisterField _fieldFor(Object e) {
  if (e is! ApiException) return RegisterField.other;
  return switch (e.code) {
    ErrorCode.ERROR_CODE_INVITE_INVALID => RegisterField.invite,
    ErrorCode.ERROR_CODE_USERNAME_TAKEN || ErrorCode.ERROR_CODE_USERNAME_INVALID => RegisterField.username,
    _ => RegisterField.other,
  };
}

