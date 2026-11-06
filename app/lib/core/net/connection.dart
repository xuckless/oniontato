import 'dart:async';
import 'dart:math';
import 'dart:typed_data';

import 'package:fixnum/fixnum.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

import '../../gen/oniontato/v1/common.pb.dart';
import '../../gen/oniontato/v1/frame.pb.dart';
import '../logging.dart';

enum ConnStatus { disconnected, connecting, connected }

sealed class ConnEvent {
  const ConnEvent();
}

class ConnStatusChanged extends ConnEvent {
  const ConnStatusChanged(this.status, {this.retryAt});
  final ConnStatus status;

  /// When disconnected: when the next attempt is scheduled (null = not retrying).
  final DateTime? retryAt;
}

/// A frame the server sent without a request (request_id 0): challenge,
/// link_offered, device_revoked.
class ConnPush extends ConnEvent {
  const ConnPush(this.frame);
  final ServerFrame frame;
}

/// A request failed: the server answered with `error`, or the socket went away.
class ApiException implements Exception {
  const ApiException(this.code, this.message);
  const ApiException.offline() : code = ErrorCode.ERROR_CODE_UNSPECIFIED, message = 'Not connected to the server';
  final ErrorCode code;
  final String message;
  bool get isOffline => code == ErrorCode.ERROR_CODE_UNSPECIFIED;

  @override
  String toString() => 'ApiException(${code.name}: $message)';
}

typedef ChannelFactory = WebSocketChannel Function(Uri uri);

/// Timings, overridable in tests.
class ConnTimings {
  const ConnTimings({
    this.connectTimeout = const Duration(seconds: 10),
    this.heartbeatEvery = const Duration(seconds: 20),
    this.heartbeatTimeout = const Duration(seconds: 10),
    this.backoffBase = const Duration(seconds: 1),
    this.backoffMax = const Duration(seconds: 30),
  });
  final Duration connectTimeout;
  final Duration heartbeatEvery;
  final Duration heartbeatTimeout;
  final Duration backoffBase;
  final Duration backoffMax;
}

/// One self-healing WebSocket to the server carrying protobuf frames. Owned by
/// the epics; never stored in Redux state.
///
/// - Reconnects with exponential backoff + jitter (1s, 2s, 4s … 30s) while
///   [connect]ed; [retryNow] skips the wait (app resumed, network back, user tap).
/// - Detects dead sockets (sleep/wake, NAT timeouts, half-open TCP): a socket
///   that doesn't open within [ConnTimings.connectTimeout], or doesn't answer a
///   heartbeat Ping within [ConnTimings.heartbeatTimeout], is dropped and redialled.
/// - [request] waits (up to its timeout) for a live, signed-in socket instead
///   of failing while a reconnect is in progress. In-flight requests are NOT
///   resent after a drop (they may not be idempotent); they fail as offline.
class ConnectionService {
  ConnectionService({ChannelFactory? channelFactory, Random? random, this.timings = const ConnTimings()})
      : _factory = channelFactory ?? WebSocketChannel.connect,
        _random = random ?? Random();

  final ChannelFactory _factory;
  final Random _random;
  final ConnTimings timings;
  final _events = StreamController<ConnEvent>.broadcast();
  final _ready = StreamController<void>.broadcast(); // fires when send gates may have opened
  final _pending = <Int64, Completer<ServerFrame>>{};

  WebSocketChannel? _channel;
  StreamSubscription<dynamic>? _sub;
  Timer? _retry;
  Timer? _connectTimer;
  Timer? _heartbeat;
  Timer? _heartbeatDeadline;
  DateTime? _retryAt;
  String? _origin;
  int _attempt = 0;
  int _generation = 0; // bumps per socket; stale callbacks compare against it
  Int64 _nextId = Int64.ONE;
  ConnStatus _status = ConnStatus.disconnected;
  bool _authenticated = false;
  Uint8List? _challenge;

  Stream<ConnEvent> get events => _events.stream;
  ConnStatus get status => _status;
  bool get authenticated => _authenticated;
  DateTime? get retryAt => _retryAt;

  /// The nonce of the current socket's Challenge. Single use: [takeChallenge]
  /// clears it, so a signature is never made twice over one nonce.
  Uint8List? takeChallenge() {
    final c = _challenge;
    _challenge = null;
    return c;
  }

  /// The auth epic calls this once the server accepted us on this socket;
  /// requests that need a session are held until then.
  void markAuthenticated() {
    if (_status != ConnStatus.connected) return;
    _authenticated = true;
    _ready.add(null);
  }

  static Uri wsUri(String origin) {
    final o = Uri.parse(origin);
    return o.replace(scheme: o.scheme == 'https' ? 'wss' : 'ws', path: '/v1/ws');
  }

  /// Connects to [origin] (scheme://host[:port]) and stays connected until
  /// [disconnect]. Calling it again with another origin switches servers.
  void connect(String origin) {
    if (_origin == origin && (_status != ConnStatus.disconnected || _retry != null)) return;
    _teardown();
    _origin = origin;
    _attempt = 0;
    _open();
  }

  void disconnect() {
    _origin = null;
    _teardown();
  }

  /// Drops the current socket and dials again at once (fresh challenge).
  void reconnect() {
    final origin = _origin;
    if (origin == null) return;
    _teardown();
    _origin = origin;
    _open();
  }

  /// Skip the backoff wait: the network is probably back. If connected, check
  /// the socket is really alive with an immediate heartbeat.
  void retryNow() {
    if (_origin == null) return;
    if (_status == ConnStatus.connected) {
      _sendHeartbeat();
    } else if (_status == ConnStatus.disconnected) {
      _attempt = 0;
      _retry?.cancel();
      _retry = null;
      _open();
    }
  }

  /// Sends [frame] and returns the matching reply. Waits for a connected (and,
  /// if [requiresAuth], signed-in) socket for up to [timeout] in total.
  Future<ServerFrame> request(
    ClientFrame frame, {
    bool requiresAuth = true,
    Duration timeout = const Duration(seconds: 15),
  }) async {
    final deadline = DateTime.now().add(timeout);
    bool open() => _channel != null && _status == ConnStatus.connected && (!requiresAuth || _authenticated);
    while (!open()) {
      if (_origin == null) throw const ApiException.offline();
      final left = deadline.difference(DateTime.now());
      if (left <= Duration.zero) throw const ApiException.offline();
      try {
        await _ready.stream.first.timeout(left);
      } on TimeoutException {
        throw const ApiException.offline();
      }
    }
    final id = _nextId;
    _nextId += 1;
    frame.requestId = id;
    final c = Completer<ServerFrame>();
    _pending[id] = c;
    _channel!.sink.add(frame.writeToBuffer());
    final left = deadline.difference(DateTime.now());
    final reply = await c.future.timeout(left.isNegative ? Duration.zero : left, onTimeout: () {
      _pending.remove(id);
      throw const ApiException.offline();
    });
    if (reply.hasError()) throw ApiException(reply.error.code, reply.error.message);
    return reply;
  }

  void _open() {
    final origin = _origin;
    if (origin == null) return;
    _retry = null;
    _retryAt = null;
    final gen = ++_generation;
    _setStatus(ConnStatus.connecting);
    try {
      final ch = _factory(wsUri(origin));
      _channel = ch;
      _sub = ch.stream.listen(
        (d) => gen == _generation ? _onData(d) : null,
        onDone: () => gen == _generation ? _onClosed() : null,
        onError: (Object _) => gen == _generation ? _onClosed() : null,
        cancelOnError: true,
      );
      _connectTimer = Timer(timings.connectTimeout, () {
        if (gen == _generation && _status == ConnStatus.connecting) {
          Log.warn('ws.connect_timeout');
          _onClosed();
        }
      });
      ch.ready.then((_) {
        if (gen != _generation) return;
        _connectTimer?.cancel();
        _setStatus(ConnStatus.connected);
        _scheduleHeartbeat();
        _ready.add(null);
      }, onError: (Object _) {
        if (gen == _generation) _onClosed();
      });
    } catch (e) {
      Log.warn('ws.open_failed', {'error': e.runtimeType});
      _onClosed();
    }
  }

  void _onData(dynamic data) {
    // Any frame proves the socket is alive.
    _heartbeatDeadline?.cancel();
    _heartbeatDeadline = null;
    if (data is! List<int>) return; // binary frames only
    final ServerFrame frame;
    try {
      frame = ServerFrame.fromBuffer(data is Uint8List ? data : Uint8List.fromList(data));
    } catch (_) {
      Log.warn('ws.bad_frame');
      return;
    }
    if (frame.requestId == Int64.ZERO) {
      if (frame.hasChallenge()) {
        _attempt = 0; // reached a healthy server: reset the backoff
        _challenge = Uint8List.fromList(frame.challenge.nonce);
      }
      _events.add(ConnPush(frame));
      return;
    }
    _pending.remove(frame.requestId)?.complete(frame);
  }

  void _scheduleHeartbeat() {
    _heartbeat?.cancel();
    _heartbeat = Timer.periodic(timings.heartbeatEvery, (_) => _sendHeartbeat());
  }

  void _sendHeartbeat() {
    final ch = _channel;
    if (ch == null || _status != ConnStatus.connected || _heartbeatDeadline != null) return;
    final gen = _generation;
    final id = _nextId;
    _nextId += 1;
    // Fire-and-forget Ping; the reply (or any other frame) clears the deadline.
    ch.sink.add((ClientFrame(ping: Ping())..requestId = id).writeToBuffer());
    _pending[id] = Completer<ServerFrame>()..future.ignore();
    _heartbeatDeadline = Timer(timings.heartbeatTimeout, () {
      _pending.remove(id);
      if (gen == _generation) {
        Log.warn('ws.heartbeat_timeout');
        _onClosed();
      }
    });
  }

  void _onClosed() {
    final hadSocket = _channel != null;
    _clearSocket();
    if (!hadSocket && _status == ConnStatus.disconnected) return;
    if (_origin == null) {
      _setStatus(ConnStatus.disconnected);
      return;
    }
    final base = timings.backoffBase.inMilliseconds * (1 << min(_attempt, 10));
    final capped = min(base, timings.backoffMax.inMilliseconds);
    _attempt++;
    final delay = Duration(milliseconds: (capped * (0.5 + _random.nextDouble() / 2)).round());
    _retry?.cancel();
    _retry = Timer(delay, _open);
    _retryAt = DateTime.now().add(delay);
    _setStatus(ConnStatus.disconnected, force: true);
  }

  void _clearSocket() {
    _generation++;
    _challenge = null;
    _authenticated = false;
    _connectTimer?.cancel();
    _heartbeat?.cancel();
    _heartbeatDeadline?.cancel();
    _connectTimer = _heartbeat = _heartbeatDeadline = null;
    _sub?.cancel();
    _sub = null;
    _channel?.sink.close();
    _channel = null;
    for (final c in _pending.values) {
      if (!c.isCompleted) c.completeError(const ApiException.offline());
    }
    _pending.clear();
  }

  void _teardown() {
    _retry?.cancel();
    _retry = null;
    _retryAt = null;
    _clearSocket();
    _setStatus(ConnStatus.disconnected);
  }

  void _setStatus(ConnStatus s, {bool force = false}) {
    if (_status == s && !force) return;
    _status = s;
    if (!_events.isClosed) _events.add(ConnStatusChanged(s, retryAt: _retryAt));
  }

  Future<void> dispose() async {
    disconnect();
    await _events.close();
    await _ready.close();
  }
}
