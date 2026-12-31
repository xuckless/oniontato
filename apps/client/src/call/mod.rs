//! Calls: the media engine for the core, the call window as `AppState.call` changes, its sounds, and the banner.

mod banner;
mod sound;
#[cfg(test)]
pub mod tests;
mod window;

use std::{
    pin::pin,
    sync::{Arc, Mutex, PoisonError, Weak},
};

use futures::StreamExt;
use oniontato_client_core::{
    Id,
    state::{Call, CallPhase},
};
use oniontato_media::CallMedia;
use parallax::{
    gpui::{Task, WindowHandle},
    prelude::*,
};

use crate::store;

pub use banner::CallBanner;
use sound::Cue;

/// The core's engine for the call in progress, to watch its video. The core owns it.
type Engine = Arc<Mutex<Option<Weak<dyn CallMedia>>>>;

/// Opens and closes the call window as `AppState.call` changes; owns the media engine.
pub fn init(cx: &mut App) {
    let engine = Engine::default();
    let made = engine.clone();
    let Some(client) = store::client_of(cx) else {
        return;
    };
    client.media(Arc::new(move |config, events| {
        let media: Arc<dyn CallMedia> = Arc::from(oniontato_media::engine(config)?);
        media.events(Box::new(move |event| events(event)));
        *made.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::downgrade(&media));
        Ok(media)
    }));
    let changes = client.changes();
    cx.spawn(async move |cx| {
        let mut changes = pin!(changes);
        // The window is there for one call, by its id.
        let mut shown: Option<(Id, WindowHandle<Root>)> = None;
        let mut cue = Cue::Silent;
        let mut playing: Option<Task<()>> = None;
        loop {
            let call: Option<Call> =
                cx.update(|cx| store::client_of(cx).and_then(|c| c.state().call.clone()));

            let next = cue.after(call.as_ref().map(|call| &call.phase));
            if next != cue {
                cue = next;
                // Dropping the old task ends its repeats.
                playing = cx.update(|cx| cue.play(cx));
            }

            // Ringing is the banner's; everything after it has a window.
            let wanted = call
                .filter(|call| call.phase != CallPhase::RingingIn)
                .map(|call| call.id);
            if shown.as_ref().map(|(id, _)| *id) != wanted {
                if let Some((_, handle)) = shown.take() {
                    // An error means the window is already gone.
                    cx.update(|cx| {
                        handle
                            .update(cx, |_, window, _| window.remove_window())
                            .ok()
                    });
                }
                if let Some(id) = wanted {
                    let engine = engine.clone();
                    match cx.update(|cx| window::open(engine, cx)).await {
                        Ok(handle) => shown = Some((id, handle)),
                        Err(error) => log::error!("cannot open the call window: {error}"),
                    }
                }
            }

            if changes.next().await.is_none() {
                break;
            }
        }
        drop(playing);
    })
    .detach();
}
