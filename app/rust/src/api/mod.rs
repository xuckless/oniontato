pub mod core_api;

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

// Our own FRB handler (codegen picks up FLUTTER_RUST_BRIDGE_HANDLER from this
// module instead of emitting the default one). Native: identical to the
// default. Web: the default WorkerPool finds its script URL with `eval()`,
// which the server's CSP forbids (no 'unsafe-eval'); we pass the URL instead.

#[cfg(not(target_family = "wasm"))]
flutter_rust_bridge::for_generated::lazy_static! {
    pub static ref FLUTTER_RUST_BRIDGE_HANDLER: flutter_rust_bridge::DefaultHandler<
        flutter_rust_bridge::for_generated::SimpleThreadPool,
    > = flutter_rust_bridge::DefaultHandler::new_simple(Default::default());
}

#[cfg(target_family = "wasm")]
thread_local! {
    static THREAD_POOL: flutter_rust_bridge::for_generated::SimpleThreadPool = web::pool();
}

#[cfg(target_family = "wasm")]
flutter_rust_bridge::for_generated::lazy_static! {
    pub static ref FLUTTER_RUST_BRIDGE_HANDLER: flutter_rust_bridge::DefaultHandler<
        &'static std::thread::LocalKey<flutter_rust_bridge::for_generated::SimpleThreadPool>,
    > = flutter_rust_bridge::DefaultHandler::new_simple(&THREAD_POOL);
}

#[cfg(target_family = "wasm")]
mod web {
    use flutter_rust_bridge::for_generated::js_sys::{global, Reflect};
    use flutter_rust_bridge::for_generated::wasm_bindgen::JsValue;
    use flutter_rust_bridge::for_generated::SimpleThreadPool;

    /// URL of the wasm-bindgen JS glue that the web app loads
    /// (`pkg/oniontato_core.js`, served from the app's own origin).
    fn script_src() -> Option<String> {
        let location = Reflect::get(&global(), &JsValue::from_str("location")).ok()?;
        let origin = Reflect::get(&location, &JsValue::from_str("origin")).ok()?.as_string()?;
        Some(format!("{origin}/pkg/oniontato_core.js"))
    }

    pub(super) fn pool() -> SimpleThreadPool {
        SimpleThreadPool::new(None, script_src(), None, None).expect("create web worker pool")
    }
}
