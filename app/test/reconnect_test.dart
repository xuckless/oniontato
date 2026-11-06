import 'dart:async';
import 'dart:math';

import 'package:flutter_test/flutter_test.dart';
import 'package:rxdart/rxdart.dart';
import 'package:oniontato/core/net/connection.dart';
import 'package:oniontato/gen/oniontato/v1/account.pb.dart';
import 'package:oniontato/gen/oniontato/v1/common.pb.dart';
import 'package:oniontato/gen/oniontato/v1/device.pb.dart';
import 'package:oniontato/gen/oniontato/v1/frame.pb.dart';

import 'support/fake_channel.dart';

const fast = ConnTimings(
  connectTimeout: Duration(milliseconds: 100),
  heartbeatEvery: Duration(milliseconds: 60),
  heartbeatTimeout: Duration(milliseconds: 60),
  backoffBase: Duration(milliseconds: 20),
  backoffMax: Duration(milliseconds: 80),
);

Future<void> waitFor(bool Function() cond, {Duration max = const Duration(seconds: 3)}) async {
  final end = DateTime.now().add(max);
  while (!cond()) {
    if (DateTime.now().isAfter(end)) fail('condition not met in $max');
    await Future<void>.delayed(const Duration(milliseconds: 5));
  }
}

void main() {
  test('redials with backoff after the server hangs up, and resets backoff on a challenge', () async {
    final chans = <FakeChannel>[];
    final conn = ConnectionService(
      timings: fast,
      random: Random(1),
      channelFactory: (_) {
        final c = FakeChannel();
        chans.add(c);
        scheduleMicrotask(c.challenge);
        return c;
      },
    );
    final statuses = <ConnStatusChanged>[];
    conn.events.whereType<ConnStatusChanged>().listen(statuses.add);
    conn.connect('http://x');
    await waitFor(() => conn.status == ConnStatus.connected);
    await chans.last.hangUp();
    await waitFor(() => chans.length == 2 && conn.status == ConnStatus.connected);
    expect(statuses.any((s) => s.status == ConnStatus.disconnected && s.retryAt != null), isTrue);
    await chans.last.hangUp();
    await waitFor(() => chans.length == 3 && conn.status == ConnStatus.connected);
    await conn.dispose();
  });

  test('a socket that stops answering heartbeats is dropped and redialled', () async {
    final chans = <FakeChannel>[];
    final conn = ConnectionService(
      timings: fast,
      channelFactory: (_) {
        // The first server goes silent (half-open); the next one is healthy.
        final c = FakeChannel(answerPings: chans.isNotEmpty);
        chans.add(c);
        return c;
      },
    );
    conn.connect('http://x');
    await waitFor(() => chans.length >= 2 && conn.status == ConnStatus.connected);
    expect(chans.first.closed, isTrue);
    // The healthy one survives several heartbeats.
    await Future<void>.delayed(const Duration(milliseconds: 300));
    expect(chans.length, 2);
    expect(chans.last.sent.where((f) => f.hasPing()).length, greaterThan(1));
    await conn.dispose();
  });

  test('a handshake that hangs times out and is retried', () async {
    var n = 0;
    final conn = ConnectionService(
      timings: fast,
      channelFactory: (_) => FakeChannel(neverOpens: n++ == 0),
    );
    conn.connect('http://x');
    await waitFor(() => n >= 2 && conn.status == ConnStatus.connected);
    await conn.dispose();
  });

  test('requests wait for the socket to come back and for sign-in', () async {
    final chans = <FakeChannel>[];
    final conn = ConnectionService(
      timings: fast,
      channelFactory: (_) {
        final c = FakeChannel(onFrame: (ch, f) {
          if (f.hasListDevices()) ch.reply(f, ServerFrame(devices: ListDevicesResponse()));
          if (f.hasAuthenticate()) ch.reply(f, ServerFrame(session: Session()));
        });
        chans.add(c);
        return c;
      },
    );
    conn.connect('http://x');
    await waitFor(() => conn.status == ConnStatus.connected);
    await chans.last.hangUp(); // drop: a reconnect is now pending

    final listing = conn.request(ClientFrame(listDevices: ListDevicesRequest()), timeout: const Duration(seconds: 2));
    // Unauthenticated requests go through as soon as the socket is up.
    final auth = await conn.request(ClientFrame(authenticate: Authenticate()), requiresAuth: false);
    expect(auth.hasSession(), isTrue);
    expect(chans.last.sent.any((f) => f.hasListDevices()), isFalse, reason: 'held until signed in');
    conn.markAuthenticated();
    expect((await listing).hasDevices(), isTrue);
    await conn.dispose();
  });

  test('a request gives up after its timeout while offline', () async {
    final conn = ConnectionService(timings: fast, channelFactory: (_) => FakeChannel(neverOpens: true));
    conn.connect('http://x');
    await expectLater(
      conn.request(ClientFrame(ping: Ping()), requiresAuth: false, timeout: const Duration(milliseconds: 150)),
      throwsA(isA<ApiException>().having((e) => e.isOffline, 'offline', isTrue)),
    );
    await conn.dispose();
  });

  test('retryNow skips the backoff wait', () async {
    final chans = <FakeChannel>[];
    final conn = ConnectionService(
      timings: const ConnTimings(backoffBase: Duration(seconds: 20), backoffMax: Duration(seconds: 20)),
      channelFactory: (_) {
        final c = FakeChannel();
        chans.add(c);
        return c;
      },
    );
    conn.connect('http://x');
    await waitFor(() => conn.status == ConnStatus.connected);
    await chans.last.hangUp();
    await waitFor(() => conn.status == ConnStatus.disconnected);
    expect(conn.retryAt, isNotNull);
    conn.retryNow();
    await waitFor(() => chans.length == 2 && conn.status == ConnStatus.connected);
    await conn.dispose();
  });

  test('disconnect stops all retries; the session gate closes on drop', () async {
    final chans = <FakeChannel>[];
    final conn = ConnectionService(timings: fast, channelFactory: (_) {
      final c = FakeChannel();
      chans.add(c);
      return c;
    });
    conn.connect('http://x');
    await waitFor(() => conn.status == ConnStatus.connected);
    conn.markAuthenticated();
    expect(conn.authenticated, isTrue);
    await chans.last.hangUp();
    await waitFor(() => conn.status == ConnStatus.disconnected);
    expect(conn.authenticated, isFalse);
    conn.disconnect();
    await Future<void>.delayed(const Duration(milliseconds: 200));
    expect(chans.length, 1);
    await conn.dispose();
  });
}

