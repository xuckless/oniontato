//! Camera and screen: one thread each, feeding a video source until its [`Capture`] is dropped.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use libwebrtc::desktop_capturer::{
    CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
};
use libwebrtc::native::yuv_helper;
use libwebrtc::video_frame::{I420Buffer, VideoFrame, VideoRotation};
use libwebrtc::video_source::native::NativeVideoSource;
use nokhwa::pixel_format::RgbAFormat;
use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType};

use crate::engine::Shared;
use crate::{Error, MediaEvent, Source};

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

/// A running capture. Dropping it stops the thread.
pub(crate) struct Capture(Arc<AtomicBool>);

impl Drop for Capture {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

struct Sink {
    video: NativeVideoSource,
    own: Source,
    max_height: u32,
    shared: Arc<Shared>,
}

/// libyuv's "to I420": packed source and stride, then each plane and its stride, then the size.
type ToI420 = fn(&[u8], u32, &mut [u8], u32, &mut [u8], u32, &mut [u8], u32, i32, i32);

impl Sink {
    fn put(&self, pixels: &[u8], stride: u32, width: u32, height: u32, convert: ToI420) {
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
        if height > self.max_height {
            let scaled =
                (u64::from(width) * u64::from(self.max_height) / u64::from(height)) as i32 & !1;
            picture = picture.scale(scaled, self.max_height as i32);
        }
        self.shared.publish(&self.own, &picture);
        self.video
            .capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, picture));
    }
}

pub(crate) fn start(
    device: Device,
    video: NativeVideoSource,
    max_height: u32,
    max_fps: u32,
    shared: Arc<Shared>,
) -> Capture {
    let stop = Arc::new(AtomicBool::new(false));
    let own = match device {
        Device::Camera => Source::OwnCamera,
        Device::Screen => Source::OwnScreen,
    };
    let sink = Sink {
        video,
        own,
        max_height,
        shared: shared.clone(),
    };
    let period = Duration::from_secs(1) / max_fps;
    let stopped = stop.clone();
    std::thread::spawn(move || {
        let run = match device {
            Device::Camera => camera(sink, period, &stopped),
            Device::Screen => screen(sink, period, &stopped),
        };
        if let Err(error) = run {
            shared.emit(MediaEvent::Problem {
                message: error.to_string(),
            });
        }
    });
    Capture(stop)
}

fn camera(sink: Sink, period: Duration, stop: &AtomicBool) -> Result<(), Error> {
    // macOS asks the person the first time; elsewhere this is already true.
    if !nokhwa::nokhwa_check() {
        let (answer, asked) = std::sync::mpsc::channel();
        nokhwa::nokhwa_initialize(move |allowed| {
            let _ = answer.send(allowed);
        });
        if !asked.recv().unwrap_or(false) {
            return Err(Error::NotAllowed("camera"));
        }
    }
    let failed = |e: nokhwa::NokhwaError| Error::Failed(format!("camera: {e}"));
    let format = RequestedFormat::new::<RgbAFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
    let mut camera = nokhwa::Camera::new(CameraIndex::Index(0), format).map_err(failed)?;
    camera.open_stream().map_err(failed)?;
    let mut due = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        // Every frame is read, so that the ones we keep are fresh.
        let frame = camera.frame().map_err(failed)?;
        if Instant::now() < due {
            continue;
        }
        due = (due + period).max(Instant::now());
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

fn screen(sink: Sink, period: Duration, stop: &Arc<AtomicBool>) -> Result<(), Error> {
    let mut options = DesktopCapturerOptions::new(SCREEN);
    options.set_include_cursor(true);
    let mut capturer = DesktopCapturer::new(options).ok_or(Error::NotAllowed("screen"))?;
    // Empty where the system has its own picker.
    let source = capturer.get_source_list().into_iter().next();
    let ended = stop.clone();
    capturer.start_capture(source, move |result| match result {
        // libyuv's "ARGB" is B, G, R, A in memory, as desktops capture.
        Ok(frame) => sink.put(
            frame.data(),
            frame.stride(),
            frame.width() as u32,
            frame.height() as u32,
            yuv_helper::argb_to_i420,
        ),
        Err(CaptureError::Temporary) => {}
        Err(CaptureError::Permanent) => {
            ended.store(true, Ordering::Relaxed);
            sink.shared.emit(MediaEvent::Problem {
                message: "screen sharing stopped".into(),
            });
        }
    });
    while !stop.load(Ordering::Relaxed) {
        capturer.capture_frame();
        std::thread::sleep(period);
    }
    Ok(())
}
