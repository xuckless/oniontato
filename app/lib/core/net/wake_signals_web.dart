import 'dart:async';
import 'dart:js_interop';

import 'package:web/web.dart' as web;

Stream<Object> onlineEvents() {
  late final StreamController<Object> c;
  final handler = ((web.Event _) => c.add('online')).toJS;
  final visible = ((web.Event _) {
    if (web.document.visibilityState == 'visible') c.add('visible');
  }).toJS;
  c = StreamController<Object>(
    onListen: () {
      web.window.addEventListener('online', handler);
      web.document.addEventListener('visibilitychange', visible);
    },
    onCancel: () {
      web.window.removeEventListener('online', handler);
      web.document.removeEventListener('visibilitychange', visible);
    },
  );
  return c.stream;
}
