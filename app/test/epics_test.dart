import 'dart:async';
import 'dart:typed_data';

import 'package:drift/native.dart';
import 'package:fixnum/fixnum.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oniontato/app/services.dart';
import 'package:oniontato/app/state.dart';
import 'package:oniontato/app/store.dart';
import 'package:oniontato/core/crypto/crypto_service.dart';
import 'package:oniontato/core/db/database.dart';
import 'package:oniontato/core/keys/key_holder.dart';
import 'package:oniontato/core/navigation/routes.dart';
import 'package:oniontato/core/net/connection.dart';
import 'package:oniontato/gen/oniontato/v1/account.pb.dart';
import 'package:oniontato/gen/oniontato/v1/common.pb.dart';
import 'package:oniontato/gen/oniontato/v1/device.pb.dart';
import 'package:oniontato/gen/oniontato/v1/frame.pb.dart';
import 'package:oniontato/gen/oniontato/v1/keys.pb.dart';
import 'package:oniontato/features/link/link.dart';
import 'package:oniontato/features/onboarding/onboarding.dart';
import 'package:oniontato/features/search/search.dart';
import 'package:oniontato/features/session/session.dart';
import 'package:oniontato/features/session/session_epics.dart';
import 'package:redux/redux.dart';

import 'support/fake_channel.dart';
import 'support/fake_crypto.dart';

const origin = 'https://chat.test';

class FakeKeys implements KeyHolder {
  int wiped = 0;
  @override
  Future<DeviceKeys> load() async => DeviceKeys(Uint8List(32), Uint8List(32));
  @override
  Future<void> wipe() async => wiped++;
}

/// A tiny scripted server: answers what step 1 needs.
void server(FakeChannel ch, ClientFrame f) {
  Session session(List<int> deviceId) => Session(
        token: 't',
        deviceId: deviceId,
        account: Account(userId: Uint8List(16), username: 'ali', accountKey: Uint8List(32)..[0] = 1),
      );
  if (f.hasRegister()) {
    if (f.register.inviteCode != 'GOOD') return ch.error(f, ErrorCode.ERROR_CODE_INVITE_INVALID, 'Invite not valid');
    ch.reply(f, ServerFrame(session: session(f.register.device.deviceId)));
  } else if (f.hasAuthenticate()) {
    ch.reply(f, ServerFrame(session: session(f.authenticate.deviceId)));
  } else if (f.hasKeyPackageCount()) {
    ch.reply(f, ServerFrame(keyPackageCount: KeyPackageCountResponse(count: 0)));
  } else if (f.hasUploadKeyPackages()) {
    ch.reply(f, ServerFrame(keyPackageCount: KeyPackageCountResponse(count: f.uploadKeyPackages.keyPackages.length)));
  } else if (f.hasGetProfile()) {
    ch.reply(f, ServerFrame(profile: Profile(username: 'ali', displayName: 'Ali')));
  } else if (f.hasLinkOpen()) {
    ch.reply(f, ServerFrame(linkOpen: LinkOpenResponse(expiresAt: Int64(1))));
  } else if (f.hasLinkOffer()) {
    ch.reply(f, ServerFrame(linkOffer: LinkOfferResponse(device: Device(name: 'Web browser'))));
  } else if (f.hasListDevices()) {
    ch.reply(f, ServerFrame(devices: ListDevicesResponse()));
  } else if (f.hasSearchUsername()) {
    final u = f.searchUsername.username;
    ch.reply(
      f,
      ServerFrame(
        search: u == 'nobody'
            ? SearchUsernameResponse()
            : SearchUsernameResponse(
                user: UserCard(
                  profile: Profile(username: u, displayName: 'Mom', accountKey: Uint8List(32)..[0] = 2),
                  devices: [
                    DeviceCert(deviceId: Uint8List(32), cert: Uint8List(64)..[0] = 1),
                    DeviceCert(deviceId: Uint8List(32), cert: Uint8List(64)), // bad cert
                  ],
                ),
              ),
      ),
    );
  }
}

class Harness {
  Harness({Identity? identity, String? startOrigin = origin}) {
    if (identity != null) crypto.preset(identity);
    final conn = ConnectionService(channelFactory: (_) {
      final c = FakeChannel(onFrame: server);
      channels.add(c);
      scheduleMicrotask(() => c.challenge(channels.length));
      return c;
    });
    services = Services(
      connection: conn,
      keys: keys,
      db: AppDatabase(NativeDatabase.memory()),
      crypto: crypto,
      opener: (_) async => (AppDatabase(NativeDatabase.memory()), crypto2),
      profile: 'test',
      destroyDb: (_) async {},
    );
    store = createStore(
      services,
      AppState.initial(origin: startOrigin, hasAccount: identity != null),
    );
  }

  final crypto = FakeCrypto();
  final crypto2 = FakeCrypto();
  final keys = FakeKeys();
  final channels = <FakeChannel>[];
  late final Services services;
  late final Store<AppState> store;

  FakeChannel get ch => channels.last;

  Future<void> settle() async {
    for (var i = 0; i < 20; i++) {
      await pumpEventQueue();
    }
  }

  Future<void> dispose() async {
    await services.connection.dispose();
    await services.db.close();
  }
}

void main() {
  test('server setup → register → signed in, key packages uploaded', () async {
    final h = Harness(startOrigin: null);
    h.store.dispatch(const AppStarted());
    h.store.dispatch(const ServerSubmitted('chat.test'));
    await h.settle();
    expect(h.store.state.session.origin, origin);
    expect(h.store.state.nav.top, AppRoute.welcome);
    expect(await h.services.db.setting('server_origin'), origin);

    h.store.dispatch(const RegisterSubmitted(inviteCode: 'https://chat.test/?invite=GOOD', username: 'Ali', displayName: ' Ali '));
    await h.settle();
    final reg = h.ch.sent.firstWhere((f) => f.hasRegister()).register;
    expect(reg.username, 'ali');
    expect(reg.inviteCode, 'GOOD');
    expect(reg.displayName, 'Ali');
    expect(h.crypto.signed.single.$1, origin, reason: 'signature bound to the server origin');
    expect(h.store.state.session.status, SessionStatus.signedIn);
    expect(h.store.state.nav.stack, [AppRoute.home]);
    expect(h.store.state.session.keyPackages, kKeyPackageBatch);
    expect(h.store.state.profile.me?.displayName, 'Ali');
    await h.dispose();
  });

  test('a bad invite shows on the invite field and a fresh socket is opened', () async {
    final h = Harness();
    h.store.dispatch(const AppStarted());
    await h.settle();
    h.store.dispatch(const RegisterSubmitted(inviteCode: 'BAD', username: 'ali', displayName: 'Ali'));
    await h.settle();
    expect(h.store.state.onboarding.registerErrorField, RegisterField.invite);
    expect(h.store.state.onboarding.registerError, 'Invite not valid');
    expect(h.channels.length, 2, reason: 'nonce spent: reconnect');
    await h.dispose();
  });

  test('an existing device signs in on every new socket', () async {
    final h = Harness(identity: Identity(userId: bytes(16, 1), username: 'ali', accountKey: bytes(32, 1), deviceId: bytes(32, 2)));
    h.store.dispatch(const AppStarted());
    await h.settle();
    expect(h.store.state.session.status, SessionStatus.signedIn);
    expect(h.ch.sent.first.authenticate.deviceId, bytes(32, 2));
    await h.ch.hangUp();
    await h.settle();
    expect(h.store.state.session.status, SessionStatus.authenticating);
    await h.dispose();
  });

  test('new device: link code, then the pushed bundle signs it in', () async {
    final h = Harness();
    h.store.dispatch(const AppStarted());
    await h.settle();
    h.store.dispatch(const LinkThisDeviceRequested());
    await h.settle();
    expect(h.store.state.link.code, 'oniontato-link:abc');
    expect(h.ch.sent.any((f) => f.hasLinkOpen()), isTrue);

    h.ch.push(ServerFrame(linkOffered: LinkOffered(linkId: bytes(16, 4), bundle: SealedBox(enc: [1], ciphertext: [2]))));
    await h.settle();
    expect(h.store.state.session.status, SessionStatus.signedIn);
    expect(h.store.state.nav.stack, [AppRoute.home]);
    expect(h.store.state.link.code, isNull);
    await h.dispose();
  });

  test('existing device: approve a link code; wrong-server codes are refused', () async {
    final h = Harness(identity: Identity(userId: bytes(16, 1), username: 'ali', accountKey: bytes(32, 1), deviceId: bytes(32, 2)));
    h.store.dispatch(const AppStarted());
    await h.settle();
    h.store.dispatch(const LinkCodeEntered('garbage'));
    await h.settle();
    expect(h.store.state.link.approveError, 'Not a link code');

    h.store.dispatch(const LinkCodeEntered('oniontato-link:abc'));
    await h.settle();
    expect(h.store.state.link.peek?.serverMismatch, isFalse);
    h.store.dispatch(const LinkApproveConfirmed());
    await h.settle();
    expect(h.store.state.link.approvedDeviceName, 'Web browser');
    final offer = h.ch.sent.firstWhere((f) => f.hasLinkOffer()).linkOffer;
    expect(offer.device.cert, bytes(64, 7));
    await h.dispose();
  });

  test('search verifies device certs and computes a safety number', () async {
    final h = Harness(identity: Identity(userId: bytes(16, 1), username: 'ali', accountKey: bytes(32, 1), deviceId: bytes(32, 2)));
    h.store.dispatch(const AppStarted());
    await h.settle();
    h.store.dispatch(const SearchSubmitted('Mom'));
    await h.settle();
    final r = h.store.state.search.result!;
    expect(r.deviceCount, 2);
    expect(r.invalidDevices, 1);
    expect(h.store.state.search.safetyNumber, '12345 67890');
    h.store.dispatch(const SearchSubmitted('nobody'));
    await h.settle();
    expect(h.store.state.search.notFound, isTrue);
    await h.dispose();
  });

  test('revocation push wipes local data and returns to setup with a reason', () async {
    final h = Harness(identity: Identity(userId: bytes(16, 1), username: 'ali', accountKey: bytes(32, 1), deviceId: bytes(32, 2)));
    h.store.dispatch(const AppStarted());
    await h.settle();
    h.ch.push(ServerFrame(deviceRevoked: DeviceRevoked(deviceId: bytes(32, 2))));
    await h.settle();
    expect(h.keys.wiped, 1);
    expect(h.services.crypto, same(h.crypto2), reason: 'fresh local state');
    expect(h.store.state.nav.stack, [AppRoute.serverSetup]);
    expect(h.store.state.session.signedOutReason, contains('removed'));
    expect(h.store.state.session.account, isNull);
    await h.dispose();
  });
}
