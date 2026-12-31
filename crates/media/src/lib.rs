//! Call media on desktops: what Parallax doesn't have there. The interface shows [`VideoFrame`]s with Parallax's
//! `LiveImage`. Phones will hand in frames of their own through [`CameraFrames`].
//!
//! No Parallax, no Oniontato types, no networking of its own: signals go out and come in as values.

mod capture;
mod engine;

use std::sync::Arc;

pub use engine::engine;

/// BGRA, premultiplied, rows top down: what `LiveImageFrame::bgra8` takes.
#[derive(Clone, Debug)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub bytes: Arc<[u8]>,
}

/// Which picture: ours, or a peer's by its device id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    OwnCamera,
    OwnScreen,
    PeerCamera(Vec<u8>),
    PeerScreen(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signal {
    Offer(String),
    Answer(String),
    Candidate {
        candidate: String,
        sdp_mid: String,
        sdp_m_line_index: i32,
    },
}

#[derive(Clone, Debug)]
pub enum MediaEvent {
    /// Send it to that device, sealed.
    Signal {
        peer: Vec<u8>,
        signal: Signal,
    },
    Connected {
        peer: Vec<u8>,
    },
    Disconnected {
        peer: Vec<u8>,
    },
    /// 0 to 1.
    Level {
        peer: Option<Vec<u8>>,
        level: f32,
    },
    Problem {
        message: String,
    },
}

#[derive(Clone, Debug, Default)]
pub struct IceServer {
    pub urls: Vec<String>,
    pub username: String,
    pub credential: String,
}

#[derive(Clone, Debug, Default)]
pub struct MediaConfig {
    pub ice_servers: Vec<IceServer>,
    /// Never connect directly: other people don't see this device's address.
    pub relay_only: bool,
    pub max_height: u32,
    pub max_fps: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no permission for the {0}")]
    NotAllowed(&'static str),
    #[error("no {0} found")]
    NotFound(&'static str),
    #[error("{0} is not available here")]
    NotAvailable(&'static str),
    #[error("{0}")]
    Failed(String),
}

/// A camera on a target where someone else owns it (Parallax's phone camera).
pub trait CameraFrames: Send {
    fn start(&mut self, on_frame: Box<dyn Fn(VideoFrame) + Send + Sync>) -> Result<(), Error>;
    fn stop(&mut self);
}

/// One call. Mesh: a peer connection for each other device. Methods may be called from any thread and don't block.
pub trait CallMedia: Send + Sync {
    /// Where [`MediaEvent`]s go, on a thread of the media engine. Set it before the first peer.
    fn events(&self, on_event: Box<dyn Fn(MediaEvent) + Send + Sync>);
    /// `offer`: this side makes the offer (the smaller device id does).
    fn add_peer(&self, peer: &[u8], offer: bool) -> Result<(), Error>;
    fn remove_peer(&self, peer: &[u8]);
    fn signal(&self, peer: &[u8], signal: Signal) -> Result<(), Error>;
    fn set_microphone(&self, on: bool) -> Result<(), Error>;
    fn set_camera(&self, on: bool) -> Result<(), Error>;
    fn set_screen(&self, on: bool) -> Result<(), Error>;
    /// The newest frame goes to `show`, on a thread of the media engine. Dropping the guard ends it.
    fn watch(&self, source: Source, show: Box<dyn Fn(VideoFrame) + Send + Sync>) -> Watch;
    fn hang_up(&self);
}

/// Ends a [`CallMedia::watch`] when dropped.
pub struct Watch(pub Option<Box<dyn FnOnce() + Send>>);

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(end) = self.0.take() {
            end();
        }
    }
}
