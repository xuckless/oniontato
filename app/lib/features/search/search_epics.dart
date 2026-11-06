import 'dart:typed_data';

import 'package:redux_epics/redux_epics.dart';
import 'package:rxdart/rxdart.dart';

import '../../app/epic_utils.dart';
import '../../app/services.dart';
import '../../app/state.dart';
import '../../core/models.dart';
import '../../gen/oniontato/v1/account.pb.dart';
import '../../gen/oniontato/v1/frame.pb.dart';
import 'search.dart';

List<Epic<AppState>> searchEpics(Services s) => [
      (actions, store) => actions
          .whereType<SearchSubmitted>()
          .where((a) => a.query.trim().isNotEmpty)
          .switchMap((a) async* {
            try {
              final reply = await s.connection.request(ClientFrame(
                searchUsername: SearchUsernameRequest(username: a.query.trim().toLowerCase()),
              ));
              if (!reply.search.hasUser()) {
                yield const SearchSucceeded(null, null);
                return;
              }
              final card = reply.search.user;
              final accountKey = Uint8List.fromList(card.profile.accountKey);
              final invalid = card.devices
                  .where((d) => !s.crypto.verifyDeviceCert(
                        accountKey: accountKey,
                        deviceId: Uint8List.fromList(d.deviceId),
                        cert: Uint8List.fromList(d.cert),
                      ))
                  .length;
              final isMe = toHex(accountKey) == store.state.session.account?.accountKey;
              final safety = isMe ? null : await s.crypto.safetyNumber(accountKey);
              yield SearchSucceeded(
                UserCardInfo(
                  profile: ProfileInfo.fromPb(card.profile),
                  deviceCount: card.devices.length,
                  invalidDevices: invalid,
                ),
                safety,
              );
            } catch (e) {
              yield SearchFailed(friendlyError(e));
            }
          }),
    ];
