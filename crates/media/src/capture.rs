//! Camera and screen: one thread each, feeding a video source until its [`Capture`] is dropped.

use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use libwebrtc::desktop_capturer::{
    CaptureError, CaptureSource, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
};
use libwebrtc::native::yuv_helper;
use libwebrtc::video_frame::{I420Buffer, VideoBuffer, VideoFrame, VideoRotation};
use libwebrtc::video_source::native::NativeVideoSource;
use nokhwa::pixel_format::RgbAFormat;
use nokhwa::utils::{CameraIndex, CameraInfo, RequestedFormat, RequestedFormatType};

use crate::engine::Shared;
use crate::ladder::Rung;
use crate::{Access, Ask, DeviceKind, Error, MediaEvent, Source};

/// Linux has one kind of source, picked in the portal's own dialog.
#[cfg(target_os = "linux")]
const SCREEN: DesktopCaptureSourceType = DesktopCaptureSourceType::Generic;
#[cfg(not(target_os = "linux"))]
const SCREEN: DesktopCaptureSourceType = DesktopCaptureSourceType::Screen;

#[derive(Clone, Copy)]
pub(crate) enum Device {
    Camera,
    Screen,
}

/// Runs one device until the flag is set or it ends by itself. `None` as the name: the default one.
pub(crate) type Run = fn(Device, Option<String>, Sink, &Arc<AtomicBool>) -> Result<(), Error>;

/// The real camera and screen.
pub(crate) fn real(
    device: Device,
    name: Option<String>,
    sink: Sink,
    stop: &Arc<AtomicBool>,
) -> Result<(), Error> {
    match device {
        Device::Camera => camera(name, sink, stop),
        Device::Screen => screen(name, sink, stop),
    }
}

/// Makes each name stand for one device: a second "HD Webcam" becomes "HD Webcam (2)".
pub(crate) fn numbered(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut shown = Vec::new();
    for name in names {
        let before = seen.iter().filter(|other| **other == name).count();
        shown.push(match before {
            0 => name.clone(),
            _ => format!("{name} ({})", before + 1),
        });
        seen.push(name);
    }
    shown
}

/// Which of `names` is meant; None: not there (any more), so the default.
pub(crate) fn position(names: &[String], wanted: Option<&String>) -> Option<usize> {
    names.iter().position(|name| Some(name) == wanted)
}

fn cameras() -> Vec<CameraInfo> {
    nokhwa::native_api_backend()
        .and_then(|api| nokhwa::query(api).ok())
        .unwrap_or_default()
}

fn camera_names(cameras: &[CameraInfo]) -> Vec<String> {
    numbered(cameras.iter().map(CameraInfo::human_name))
}

fn screen_names(sources: &[CaptureSource]) -> Vec<String> {
    numbered(sources.iter().map(|source| match source.title() {
        title if title.is_empty() => "Screen".into(),
        title => title,
    }))
}

/// The names of the cameras, then of the screens.
pub(crate) fn names() -> (Vec<String>, Vec<String>) {
    let screens = DesktopCapturer::new(DesktopCapturerOptions::new(SCREEN))
        .map(|capturer| screen_names(&capturer.get_source_list()));
    (camera_names(&cameras()), screens.unwrap_or_default())
}

/// Waits a while for a thread that was told to end: one still inside libwebrtc when the process exits takes the process
/// down with it (seen on Windows). Not for ever: it may sit in the system's question about a camera.
pub(crate) fn wait_for(thread: Option<JoinHandle<()>>) {
    let until = Instant::now() + Duration::from_secs(2);
    while thread.as_ref().is_some_and(|thread| !thread.is_finished()) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A running capture. Dropping it stops the thread, without waiting: the call goes on meanwhile.
pub(crate) struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// Stops it and waits for the thread, once the call is over.
    pub(crate) fn end(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        wait_for(self.thread.take());
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Takes a device's pictures and passes on what the org's caps allow.
pub(crate) struct Sink {
    video: NativeVideoSource,
    own: Source,
    /// The org's: our own picture is shown, and saved, no taller than this.
    max_height: u32,
    /// What is sent, which changes with how many are in the call.
    shape: Shape,
    due: Mutex<Instant>,
    shared: Arc<Shared>,
}

/// libyuv's "to I420": packed source and stride, then each plane and its stride, then the size.
pub(crate) type ToI420 = fn(&[u8], u32, &mut [u8], u32, &mut [u8], u32, &mut [u8], u32, i32, i32);

impl Sink {
    /// Whether the frame rate has room for another picture now.
    pub(crate) fn wants(&self) -> bool {
        let now = Instant::now();
        let mut due = self.due.lock().unwrap_or_else(PoisonError::into_inner);
        let wants = now >= *due;
        if wants {
            *due = (*due + current(&self.shape).period()).max(now);
        }
        wants
    }

    pub(crate) fn put(&self, pixels: &[u8], stride: u32, width: u32, height: u32, convert: ToI420) {
        let mut picture = I420Buffer::new(width, height);
        let (sy, su, sv) = picture.strides();
        let (y, u, v) = picture.data_mut();
        convert(
            pixels,
            stride,
            y,
            sy,
            u,
            su,
            v,
            sv,
            width as i32,
            height as i32,
        );
        fit(&mut picture, self.max_height);
        self.shared.publish(&self.own, &picture);
        fit(&mut picture, current(&self.shape).height);
        self.video
            .capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, picture));
    }
}

/// Makes a picture no taller than `height`, keeping its form.
fn fit(picture: &mut I420Buffer, height: u32) {
    let (width, tall) = (picture.width(), picture.height());
    if tall > height {
        let scaled = (u64::from(width) * u64::from(height) / u64::from(tall)) as i32 & !1;
        *picture = picture.scale(scaled, height as i32);
    }
}

/// What a track sends now, shared with the thread that captures for it.
pub(crate) type Shape = Arc<Mutex<Rung>>;

fn current(shape: &Shape) -> Rung {
    *shape.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn start(
    run: Run,
    device: Device,
    name: Option<String>,
    video: NativeVideoSource,
    (max_height, shape): (u32, Shape),
    shared: Arc<Shared>,
    ask: Ask,
) -> Capture {
    let stop = Arc::new(AtomicBool::new(false));
    let own = match device {
        Device::Camera => Source::OwnCamera,
        Device::Screen => Source::OwnScreen,
    };
    let sink = Sink {
        video,
        own: own.clone(),
        max_height,
        shape,
        due: Mutex::new(Instant::now()),
        shared: shared.clone(),
    };
    let stopped = stop.clone();
    let thread = std::thread::spawn(move || {
        let camera = |access| {
            shared.emit(MediaEvent::Device {
                kind: DeviceKind::Camera,
                access,
            })
        };
        // The system asks about a screen by itself, when it is captured.
        let ended = match device {
            Device::Screen => run(device, name, sink, &stopped),
            Device::Camera => {
                camera(Access::Asking);
                if ask(DeviceKind::Camera) {
                    camera(Access::Open);
                    // Switched off again while the person was answering.
                    match stopped.load(Ordering::Relaxed) {
                        true => Ok(()),
                        false => run(device, name, sink, &stopped),
                    }
                } else {
                    Err(Error::NotAllowed("camera"))
                }
            }
        };
        match ended {
            Ok(()) => {}
            Err(Error::NotAllowed("camera")) => camera(Access::Refused),
            Err(Error::NotFound("camera")) => camera(Access::Missing),
            Err(error) => shared.emit(MediaEvent::Problem {
                message: error.to_string(),
            }),
        }
        // Nobody asked it to stop.
        if !stopped.load(Ordering::Relaxed) {
            shared.emit(MediaEvent::Stopped { source: own });
        }
    });
    Capture {
        stop,
        thread: Some(thread),
    }
}

fn camera(name: Option<String>, sink: Sink, stop: &AtomicBool) -> Result<(), Error> {
    let failed = |e: nokhwa::NokhwaError| Error::Failed(format!("camera: {e}"));
    let format = RequestedFormat::new::<RgbAFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
    let cameras = cameras();
    if cameras.is_empty() {
        return Err(Error::NotFound("camera"));
    }
    let index = position(&camera_names(&cameras), name.as_ref())
        .map_or(CameraIndex::Index(0), |at| cameras[at].index().clone());
    let mut camera = nokhwa::Camera::new(index, format).map_err(failed)?;
    camera.open_stream().map_err(failed)?;
    while !stop.load(Ordering::Relaxed) {
        // Every frame is read, so that the ones we keep are fresh.
        let frame = camera.frame().map_err(failed)?;
        if !sink.wants() {
            continue;
        }
        let picture = frame.decode_image::<RgbAFormat>().map_err(failed)?;
        let (width, height) = (picture.width(), picture.height());
        // libyuv's "ABGR" is R, G, B, A in memory.
        sink.put(
            picture.as_raw(),
            width * 4,
            width,
            height,
            yuv_helper::abgr_to_i420,
        );
    }
    Ok(())
}

fn screen(name: Option<String>, sink: Sink, stop: &Arc<AtomicBool>) -> Result<(), Error> {
    let mut options = DesktopCapturerOptions::new(SCREEN);
    options.set_include_cursor(true);
    let mut capturer = DesktopCapturer::new(options).ok_or(Error::NotAllowed("screen"))?;
    // Empty where the system has its own picker.
    let mut sources = capturer.get_source_list();
    let at = position(&screen_names(&sources), name.as_ref()).unwrap_or(0);
    let source = (at < sources.len()).then(|| sources.swap_remove(at));
    let ended = Arc::new(AtomicBool::new(false));
    let (over, shape) = (ended.clone(), sink.shape.clone());
    capturer.start_capture(source, move |result| match result {
        // libyuv's "ARGB" is B, G, R, A in memory, as desktops capture.
        Ok(frame) if sink.wants() => sink.put(
            frame.data(),
            frame.stride(),
            frame.width() as u32,
            frame.height() as u32,
            yuv_helper::argb_to_i420,
        ),
        Ok(_) | Err(CaptureError::Temporary) => {}
        Err(CaptureError::Permanent) => over.store(true, Ordering::Relaxed),
    });
    while !stop.load(Ordering::Relaxed) {
        if ended.load(Ordering::Relaxed) {
            return Err(Error::Failed("screen sharing stopped".into()));
        }
        capturer.capture_frame();
        std::thread::sleep(current(&shape).period());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stands_for_one_device() {
        let names = numbered(["Cam", "Mic", "Cam", "Cam"].map(String::from));
        assert_eq!(names, ["Cam", "Mic", "Cam (2)", "Cam (3)"]);
        for (wanted, at) in [
            (Some("Cam"), Some(0)),
            (Some("Cam (3)"), Some(3)),
            (Some("unplugged"), None),
            (None, None),
        ] {
            let wanted = wanted.map(String::from);
            assert_eq!(position(&names, wanted.as_ref()), at, "{wanted:?}");
        }
    }
}
