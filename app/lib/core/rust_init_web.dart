import 'dart:js_interop';
import 'dart:js_interop_unsafe';

// The web flavour of ExternalLibrary (the analyzer resolves the public export to the io one).
// ignore: implementation_imports
import 'package:flutter_rust_bridge/src/platform_types/_web.dart' show ExternalLibrary;
import 'package:web/web.dart' as web;

import '../src/rust/frb_generated.dart';

const _root = 'pkg/oniontato_core';

/// Loads the Rust core's wasm without `eval`/`new Function` (forbidden by our
/// CSP), then hands the ready module to flutter_rust_bridge.
Future<void> initRust() async {
  await _loadScript('$_root.js');
  await _loadScript('frb_global.js');
  final init = web.window.getProperty<JSFunction>('wasm_bindgen'.toJS);
  final opts = JSObject()..setProperty('module_or_path'.toJS, '${_root}_bg.wasm'.toJS);
  await (init.callAsFunction(null, opts)! as JSPromise).toDart;
  await RustLib.init(
    // Correct on web; the analyzer checks this file against the io types.
    // ignore: argument_type_not_assignable
    externalLibrary: const ExternalLibrary(debugInfo: 'moduleRoot=$_root', wasmBindgenName: 'wasm_bindgen'),
  );
}

Future<void> _loadScript(String src) async {
  final script = web.HTMLScriptElement()..src = src;
  web.document.head!.append(script);
  await script.onLoad.first;
}
