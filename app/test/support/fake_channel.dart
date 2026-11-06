import 'dart:async';
import 'dart:typed_data';

import 'package:fixnum/fixnum.dart';
import 'package:oniontato/gen/oniontato/v1/account.pb.dart';
import 'package:oniontato/gen/oniontato/v1/common.pb.dart';
import 'package:oniontato/gen/oniontato/v1/frame.pb.dart';
import 'package:stream_channel/stream_channel.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

/// An in-memory WebSocket. The test plays the server: it reads [sent] frames
/// and answers with [reply] / [push].
class FakeChannel with StreamChannelMixin<dynamic> implements WebSocketChannel {
  FakeChannel({this.onFrame, this.answerPings = true, this.neverOpens = false});

  final void Function(FakeChannel ch, ClientFrame frame)? onFrame;

  /// false: a dead server that accepts frames but never answers (half-open TCP).
  final bool answerPings;

  /// true: the TCP/TLS handshake hangs forever.
  final bool neverOpens;
  final _in = StreamController<dynamic>();
  late final _out = StreamController<dynamic>()
    ..stream.listen((data) {
      final f = ClientFrame.fromBuffer(data as List<int>);
      sent.add(f);
      if (f.hasPing()) {
        if (answerPings) reply(f, ServerFrame(pong: Pong()));
        return;
      }
      onFrame?.call(this, f);
    });
  final sent = <ClientFrame>[];
  bool closed = false;

  @override
  Stream<dynamic> get stream => _in.stream;

  @override
  WebSocketSink get sink => _Sink(this);

  @override
  Future<void> get ready => neverOpens ? Completer<void>().future : Future.value();

  @override
  String? get protocol => null;
  @override
  int? get closeCode => null;
  @override
  String? get closeReason => null;

  void push(ServerFrame f) => _in.add(f.writeToBuffer());

  void reply(ClientFrame req, ServerFrame f) {
    f.requestId = req.requestId;
    push(f);
  }

  void challenge([int fill = 7]) => push(ServerFrame(challenge: Challenge(nonce: Uint8List(32)..fillRange(0, 32, fill))));

  void error(ClientFrame req, ErrorCode code, [String msg = '']) =>
      reply(req, ServerFrame(error: Error(code: code, message: msg)));

  /// The server hangs up.
  Future<void> hangUp() => _in.close();
}

class _Sink implements WebSocketSink {
  _Sink(this.ch);
  final FakeChannel ch;
  @override
  void add(dynamic data) => ch._out.add(data);
  @override
  void addError(Object error, [StackTrace? stackTrace]) {}
  @override
  Future<void> addStream(Stream<dynamic> stream) => stream.forEach(add);
  @override
  Future<void> close([int? closeCode, String? closeReason]) async {
    ch.closed = true;
  }

  @override
  Future<void> get done => Future.value();
}

Int64 id(int n) => Int64(n);
