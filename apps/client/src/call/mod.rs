//! Calls: the media engine for the core, the call window as `AppState.call` changes, its sounds, and the banner.

mod banner;
mod sound;
#[cfg(test)]
pub mod tests;
mod window;

use std::sync::{Arc, Mutex, PoisonError, Weak};

use futures::{StreamExt, channel::mpsc};
use oniontato_client_core::{
    Id,
    state::{Call, CallPhase},
};
use oniontato_media::CallMedia;
#[cfg(not(feature = "synthetic-devices"))]
use oniontato_media::engine as media_engine;
#[cfg(feature = "synthetic-devices")]
use oniontato_media::synthetic as media_engine;
use oniontato_ui_kit::text::clock;
use parallax::{
    gpui::{Task, WindowHandle},
    prelude::*,
};

use crate::store;

#[cfg(all(feature = "synthetic-devices", not(debug_assertions)))]
compile_error!(
    "synthetic-devices stands in for the camera and the microphone: never in a release build"
);

pub use banner::CallBanner;
use sound::Cue;

/// When the call stops ringing or reaches the org's longest call, in words.
fn deadline(call: &Call) -> Option<String> {
    let what = match call.phase {
        CallPhase::RingingIn | CallPhase::RingingOut => "Stops ringing at",
        CallPhase::Connecting | CallPhase::Active { .. } => "Ends at",
        CallPhase::Failed(_) => return None,
    };
    (call.expires_at != 0).then(|| format!("{what} {}", clock(call.expires_at)))
}

/// Where captures of calls are saved: the person's own pictures.
fn captures() -> Option<std::path::PathBuf> {
    dirs::picture_dir()
        .or_else(dirs::home_dir)
        .map(|pictures| pictures.join("Oniontato"))
}

/// The core's engine for the call in progress, to watch its video. The core owns it.
type Engine = Arc<Mutex<Option<Weak<dyn CallMedia>>>>;

/// Gives the core its media engine, and follows the calls there are.
pub fn init(cx: &mut App) {
    let engine = Engine::default();
    let made = engine.clone();
    // Tests have no core: they set the state themselves, and no engine is ever made.
    if let Some(client) = store::client_of(cx) {
        client.media(Arc::new(move |config, events| {
            let media: Arc<dyn CallMedia> = Arc::from(media_engine(config)?);
            media.events(Box::new(move |event| events(event)));
            *made.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::downgrade(&media));
            Ok(media)
        }));
    }
    follow(engine, Cue::play, cx);
}

/// Opens and closes the call window as `AppState.call` changes, and plays each new cue with `play`.
fn follow(
    engine: Engine,
    play: impl Fn(Cue, &mut App) -> Option<Task<()>> + 'static,
    cx: &mut App,
) {
    let (tell, mut changes) = mpsc::unbounded();
    store::observe_app(cx, move |_| {
        // It fails only once nothing follows any more.
        let _ = tell.unbounded_send(());
    });
    cx.spawn(async move |cx| {
        // The window is there for one call, by its id.
        let mut shown: Option<(Id, WindowHandle<Root>)> = None;
        let mut cue = Cue::Silent;
        let mut playing: Option<Task<()>> = None;
        loop {
            let call: Option<Call> = cx.update(|cx| store::state(cx).call.clone());

            let next = cue.after(call.as_ref().map(|call| &call.phase));
            if next != cue {
                cue = next;
                // Dropping the old task ends its repeats.
                playing = cx.update(|cx| play(cue, cx));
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
