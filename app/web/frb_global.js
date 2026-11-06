// Publishes the wasm-bindgen glue's global `wasm_bindgen` (a script-scope `let`
// in pkg/oniontato_core.js) on window. flutter_rust_bridge does this with
// `new Function(...)`, which the server's CSP forbids; see lib/core/rust_init_web.dart.
window.wasm_bindgen = wasm_bindgen;
