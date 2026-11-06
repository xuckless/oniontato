import 'dart:async';

import 'package:flutter/widgets.dart';

import 'wake_signals_io.dart' if (dart.library.js_interop) 'wake_signals_web.dart' as platform;

/// Emits when reconnecting right away is worthwhile: the app returned to the
/// foreground (laptop woke up, window refocused) or, on web, the browser
/// reports the network is back online.
Stream<Object> wakeSignals() {
  late final StreamController<Object> c;
  AppLifecycleListener? listener;
  StreamSubscription<Object>? platformSub;
  c = StreamController<Object>.broadcast(
    onListen: () {
      listener = AppLifecycleListener(onResume: () => c.add('resumed'), onShow: () => c.add('shown'));
      platformSub = platform.onlineEvents().listen(c.add);
    },
    onCancel: () {
      listener?.dispose();
      platformSub?.cancel();
    },
  );
  return c.stream;
}
