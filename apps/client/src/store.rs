//! The one [`Client`], as a GPUI global: views read snapshots, send actions and observe changes.

use std::{pin::pin, sync::Arc};

use futures::StreamExt;
use oniontato_client_core::{Action, AppState, Client};
use parallax::gpui::{App, Context, Global, Subscription, Window};

/// Where actions go.
enum Core {
    Client(Client),
    /// The app is quitting.
    Stopped,
    /// Tests have no core: they set the state themselves and read back what was asked.
    #[cfg(test)]
    Recorded(std::cell::RefCell<Vec<Action>>),
}

struct Store {
    core: Core,
    state: Arc<AppState>,
}

impl Global for Store {}

pub fn init(client: Client, cx: &mut App) {
    let changes = client.changes();
    cx.set_global(Store {
        state: client.state(),
        core: Core::Client(client),
    });
    cx.spawn(async move |cx| {
        let mut changes = pin!(changes);
        while changes.next().await.is_some() {
            cx.update(|cx| {
                let state = client_of(cx).map(Client::state);
                if let Some(state) = state {
                    cx.global_mut::<Store>().state = state;
                }
            });
        }
    })
    .detach();
}

/// Sets what the views see, as the core would.
#[cfg(test)]
pub fn show(state: AppState, cx: &mut App) {
    let state = Arc::new(state);
    if cx.has_global::<Store>() {
        cx.global_mut::<Store>().state = state;
    } else {
        cx.set_global(Store {
            core: Core::Recorded(Default::default()),
            state,
        });
    }
}

/// The actions sent since the last call.
#[cfg(test)]
pub fn taken(cx: &App) -> Vec<Action> {
    match &cx.global::<Store>().core {
        Core::Recorded(sent) => sent.take(),
        Core::Client(_) | Core::Stopped => Vec::new(),
    }
}

pub fn state(cx: &App) -> Arc<AppState> {
    cx.global::<Store>().state.clone()
}

/// Runs `on_change` after every change of state, for what belongs to the app and to no window.
pub fn observe_app(cx: &mut App, on_change: impl Fn(&mut App) + 'static) {
    cx.observe_global::<Store>(on_change).detach();
}

/// Ends the engine, which signs out what must not outlive the app. Nothing is sent after this.
pub fn stop(cx: &mut App) {
    if cx.has_global::<Store>() {
        drop(std::mem::replace(
            &mut cx.global_mut::<Store>().core,
            Core::Stopped,
        ));
    }
}

/// For what isn't an action: the call engine hooks in here.
pub fn client_of(cx: &App) -> Option<&Client> {
    match &cx.global::<Store>().core {
        Core::Client(client) => Some(client),
        Core::Stopped => None,
        #[cfg(test)]
        Core::Recorded(_) => None,
    }
}

pub fn send(action: Action, cx: &mut App) {
    match &cx.global::<Store>().core {
        Core::Client(client) => client.send(action),
        Core::Stopped => {}
        #[cfg(test)]
        Core::Recorded(sent) => sent.borrow_mut().push(action),
    }
}

/// Calls `on_change` after every new [`AppState`], for as long as the subscription lives.
pub fn observe<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    on_change: impl FnMut(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Subscription {
    cx.observe_global_in::<Store>(window, on_change)
}
