//! The one [`Client`], as a GPUI global: views read snapshots, send actions and observe changes.

use std::{pin::pin, sync::Arc};

use futures::StreamExt;
use oniontato_client_core::{Action, AppState, Client};
use parallax::gpui::{App, Context, Global, GlobalContext as _, Subscription, Window};

struct Store {
    client: Client,
    state: Arc<AppState>,
}

impl Global for Store {}

pub fn init(client: Client, cx: &mut App) {
    let changes = client.changes();
    cx.set_global(Store {
        state: client.state(),
        client,
    });
    cx.spawn(async move |cx| {
        let mut changes = pin!(changes);
        while changes.next().await.is_some() {
            cx.update(|cx| {
                cx.update_global::<Store, _>(|store, _| store.state = store.client.state())
            });
        }
    })
    .detach();
}

pub fn state(cx: &App) -> Arc<AppState> {
    cx.global::<Store>().state.clone()
}

/// For what isn't an action: the call engine hooks in here.
pub fn client(cx: &App) -> &Client {
    &cx.global::<Store>().client
}

pub fn send(action: Action, cx: &mut App) {
    cx.global::<Store>().client.send(action);
}

/// Calls `on_change` after every new [`AppState`], for as long as the subscription lives.
pub fn observe<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    on_change: impl FnMut(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Subscription {
    cx.observe_global_in::<Store>(window, on_change)
}
