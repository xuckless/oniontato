//! Call media on desktops: what Parallax doesn't have there. The interface shows [`VideoFrame`]s with Parallax's
//! `LiveImage`. Phones will hand in frames of their own through [`CameraFrames`].
//!
//! No Parallax, no Oniontato types, no networking of its own: signals go out and come in as values.

mod access;
mod capture;
mod engine;
mod ladder;
mod save;
#[cfg(any(test, feature = "synthetic"))]
mod synthetic;
#[cfg(test)]
mod tests;

use std::sync::Arc;

pub use engine::engine;
#[cfg(any(test, feature = "synthetic"))]
pub use engine::{synthetic, synthetic_with};
pub use save::{Saved, save};

/// How long frames under the key before still open, for those on their way when the key changes.
pub const LAST_KEY_OPENS: std::time::Duration = std::time::Duration::from_secs(5);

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
    /// Asks the side that offers for a new offer: the path between the two was lost.
    Restart,
    /// Which of the receiver's pictures the sender shows now: what nobody looks at is not sent. Made and taken by the
    /// engine, from who [`CallMedia::watch`]es. Never shown to anyone.
    Watching {
        camera: bool,
        screen: bool,
    },
}

/// The cameras, microphones, speakers and screens of this computer, by names that are each used once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    pub cameras: Vec<String>,
    pub microphones: Vec<String>,
    pub speakers: Vec<String>,
    /// Empty where the system asks which screen to share, as on Wayland.
    pub screens: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Camera,
    Microphone,
    Speaker,
    Screen,
}

/// Where a device of a call stands. A call connects whatever this says; the device joins when it opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// The system is asking the person.
    Asking,
    /// Allowed, and being switched on: nothing is heard yet.
    Opening,
    Open,
    Refused,
    /// There is none.
    Missing,
}

/// Asks the person for a device and blocks until they answer. False: refused.
pub type Ask = Arc<dyn Fn(DeviceKind) -> bool + Send + Sync>;

/// What to use, by the names in [`Devices`]. None, or one that isn't there any more: the system's default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    pub camera: Option<String>,
    pub microphone: Option<String>,
    pub speaker: Option<String>,
    pub screen: Option<String>,
}

impl Chosen {
    pub fn of(&mut self, kind: DeviceKind) -> &mut Option<String> {
        match kind {
            DeviceKind::Camera => &mut self.camera,
            DeviceKind::Microphone => &mut self.microphone,
            DeviceKind::Speaker => &mut self.speaker,
            DeviceKind::Screen => &mut self.screen,
        }
    }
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
    /// The path was lost. The engine looks for another; [`MediaEvent::Connected`] or [`MediaEvent::Lost`] follows.
    Disconnected {
        peer: Vec<u8>,
    },
    /// No way to the peer was found. The engine has let go of it.
    Lost {
        peer: Vec<u8>,
    },
    /// The microphone, the speaker or the camera moved on to another [`Access`].
    Device {
        kind: DeviceKind,
        access: Access,
    },
    /// Our camera or screen stopped by itself: no permission, unplugged, or ended in the system's own dialog.
    Stopped {
        source: Source,
    },
    /// 0 to 1.
    Level {
        peer: Option<Vec<u8>>,
        level: f32,
    },
    Problem {
        message: String,
    },
    /// For this crate's tests: all that has ever arrived from `peer` in one place (microphone, camera, screen), from
    /// the first packet on.
    #[cfg(test)]
    Received {
        peer: Vec<u8>,
        place: usize,
        packets: u64,
        energy: f64,
        frames: u64,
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
    pub chosen: Chosen,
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
    /// Where [`MediaEvent`]s go, on a thread of the media engine. Set it before the first peer: the speaker and the
    /// microphone are opened from then on.
    fn events(&self, on_event: Box<dyn Fn(MediaEvent) + Send + Sync>);
    /// `offer`: this side makes the offer (the smaller device id does).
    fn add_peer(&self, peer: &[u8], offer: bool) -> Result<(), Error>;
    fn remove_peer(&self, peer: &[u8]);
    fn signal(&self, peer: &[u8], signal: Signal) -> Result<(), Error>;
    /// The key that `sender`'s frames are under from `epoch` on; None: ours. Sound and pictures are encrypted frame by
    /// frame, and without its sender's key a frame is neither sent nor played. The last key still opens for
    /// [`LAST_KEY_OPENS`]. Saying an epoch again does nothing.
    fn set_key(&self, sender: Option<&[u8]>, epoch: u64, key: &[u8; 32]) -> Result<(), Error>;
    /// On: a microphone that was refused or missing is asked for again.
    fn set_microphone(&self, on: bool) -> Result<(), Error>;
    fn set_camera(&self, on: bool) -> Result<(), Error>;
    fn set_screen(&self, on: bool) -> Result<(), Error>;
    /// Asks the system, which can take a moment.
    fn devices(&self) -> Devices;
    /// Switches at once if the device is in use. None: the system's default.
    fn choose(&self, kind: DeviceKind, name: Option<String>) -> Result<(), Error>;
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
