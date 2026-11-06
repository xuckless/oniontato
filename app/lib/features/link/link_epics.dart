import 'dart:typed_data';

import 'package:redux_epics/redux_epics.dart';
import 'package:rxdart/rxdart.dart';

import '../../app/epic_utils.dart';
import '../../app/services.dart';
import '../../app/state.dart';
import '../../core/logging.dart';
import '../../core/models.dart';
import '../../core/platform.dart';
import '../../gen/oniontato/v1/account.pb.dart';
import '../../gen/oniontato/v1/device.pb.dart';
import '../../gen/oniontato/v1/frame.pb.dart';
import '../devices/devices.dart';
import '../session/session.dart';
import 'link.dart';

/// Internal: the server pushed the sealed bundle to this waiting device.
/// Carries ciphertext only; never reaches state.
class LinkOfferPush {
  const LinkOfferPush(this.offer);
  final LinkOffered offer;
}

List<Epic<AppState>> linkEpics(Services s) => [
      // New device: make a link code and wait on this socket.
      (actions, store) => actions.whereType<LinkThisDeviceRequested>().switchMap((_) async* {
            final origin = store.state.session.origin;
            if (origin == null) return;
            try {
              final start = await s.crypto.linkStart(
                origin: origin,
                deviceName: defaultDeviceName(),
                platform: currentPlatform(),
              );
              final reply = await s.connection.request(ClientFrame(
                linkOpen: LinkOpenRequest(
                  linkId: start.linkId,
                  hpkeKey: start.hpkeKey,
                  deviceId: start.deviceId,
                  deviceName: defaultDeviceName(),
                  platform: currentPlatform(),
                ),
              ), requiresAuth: false);
              yield LinkCodeReady(start.code, DateTime.fromMillisecondsSinceEpoch(reply.linkOpen.expiresAt.toInt()));
            } catch (e) {
              yield LinkFailed(friendlyError(e));
            }
          }),

      // New device: the bundle arrived. Open it, then sign in on this socket.
      (actions, store) => actions.whereType<LinkOfferPush>().exhaustMap((a) async* {
            final origin = store.state.session.origin;
            if (origin == null || store.state.link.code == null) return;
            yield const LinkFinishing();
            try {
              final identity = await s.crypto.linkFinish(
                linkId: Uint8List.fromList(a.offer.linkId),
                enc: Uint8List.fromList(a.offer.bundle.enc),
                ciphertext: Uint8List.fromList(a.offer.bundle.ciphertext),
              );
              final nonce = await freshChallenge(s.connection);
              final sig = await s.crypto.signChallenge(origin: origin, nonce: nonce);
              final reply = await s.connection.request(ClientFrame(
                authenticate: Authenticate(deviceId: identity.deviceId, signature: sig),
              ), requiresAuth: false);
              yield AuthSucceeded(
                account: AccountInfo.fromPb(reply.session.account),
                deviceId: toHex(reply.session.deviceId),
              );
            } catch (e) {
              Log.warn('link.finish_failed', {'error': e.runtimeType});
              yield LinkFailed(friendlyError(e));
            }
          }),

      (actions, store) => actions.whereType<LinkCancelled>().asyncMap((_) async {
            await s.crypto.linkCancel();
            s.connection.reconnect(); // the server drops the link with the socket
          }).where((_) => false),

      // Existing device: read the code and show what is being linked.
      (actions, store) => actions.whereType<LinkCodeEntered>().switchMap((a) async* {
            try {
              final code = a.code.trim();
              final peek = await s.crypto.linkParse(code);
              yield LinkPeeked(
                code,
                LinkPeekInfo(
                  deviceName: peek.deviceName,
                  platform: peek.platform,
                  server: peek.server,
                  serverMismatch: peek.server != store.state.session.origin,
                ),
              );
            } catch (e) {
              yield LinkApproveFailed(friendlyError(e));
            }
          }),

      // Existing device: approve. Certify the new device and seal it the account key.
      (actions, store) => actions.whereType<LinkApproveConfirmed>().exhaustMap((_) async* {
            final link = store.state.link;
            final code = link.pendingCode;
            if (code == null || link.peek == null) return;
            if (link.peek!.serverMismatch) {
              yield const LinkApproveFailed('That code is for a different server.');
              return;
            }
            try {
              final approval = await s.crypto.linkApprove(code);
              final reply = await s.connection.request(ClientFrame(
                linkOffer: LinkOfferRequest(
                  linkId: approval.linkId,
                  device: DeviceCert(deviceId: approval.deviceId, cert: approval.deviceCert),
                  bundle: SealedBox(enc: approval.sealedEnc, ciphertext: approval.sealedCiphertext),
                ),
              ));
              yield LinkApproved(reply.linkOffer.device.name);
              yield const DevicesRequested();
            } catch (e) {
              yield LinkApproveFailed(friendlyError(e));
            }
          }),
    ];
