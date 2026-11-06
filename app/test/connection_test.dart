import 'dart:math';

import 'package:flutter_test/flutter_test.dart';
import 'package:oniontato/core/net/connection.dart';
import 'package:oniontato/gen/oniontato/v1/common.pb.dart';
import 'package:oniontato/gen/oniontato/v1/device.pb.dart';
import 'package:oniontato/gen/oniontato/v1/frame.pb.dart';

import 'support/fake_channel.dart';

void main() {
  test('ws URI from origin', () {
    expect(ConnectionService.wsUri('https://a.b').toString(), 'wss://a.b/v1/ws');
    expect(ConnectionService.wsUri('http://localhost:3000').toString(), 'ws://localhost:3000/v1/ws');
  });

  test('requests are matched to replies by id; errors become ApiException', () async {
    late FakeChannel ch;
    final conn = ConnectionService(channelFactory: (_) => ch = FakeChannel(onFrame: (ch, f) {
      if (f.hasListDevices()) ch.error(f, ErrorCode.ERROR_CODE_UNAUTHENTICATED, 'sign in first');
    }));
    conn.connect('http://localhost:3000');
    await pumpEventQueue();
    expect(conn.status, ConnStatus.connected);

    final pong = await conn.request(ClientFrame(ping: Ping()), requiresAuth: false);
    expect(pong.hasPong(), isTrue);
    expect(ch.sent.single.requestId.toInt(), 1);

    await expectLater(
      conn.request(ClientFrame(listDevices: ListDevicesRequest()), requiresAuth: false),
      throwsA(isA<ApiException>().having((e) => e.code, 'code', ErrorCode.ERROR_CODE_UNAUTHENTICATED)),
    );
    await conn.dispose();
  });

  test('challenge is pushed, single use, and pending requests fail when the socket drops', () async {
    late FakeChannel ch;
    final conn = ConnectionService(channelFactory: (_) => ch = FakeChannel(), random: Random(1));
    final events = <ConnEvent>[];
    final sub = conn.events.listen(events.add);
    conn.connect('http://localhost:3000');
    await pumpEventQueue();
    ch.challenge(5);
    await pumpEventQueue();
    expect(events.whereType<ConnPush>().single.frame.hasChallenge(), isTrue);
    expect(conn.takeChallenge()!.first, 5);
    expect(conn.takeChallenge(), isNull);

    final pending = conn.request(ClientFrame(listDevices: ListDevicesRequest()), requiresAuth: false);
    await ch.hangUp();
    await expectLater(pending, throwsA(isA<ApiException>().having((e) => e.isOffline, 'offline', isTrue)));
    expect(conn.status, ConnStatus.disconnected);
    await sub.cancel();
    await conn.dispose();
  });

  test('requests while offline fail fast', () async {
    final conn = ConnectionService(channelFactory: (_) => FakeChannel());
    await expectLater(conn.request(ClientFrame(ping: Ping()), requiresAuth: false), throwsA(isA<ApiException>()));
    await conn.dispose();
  });
}
