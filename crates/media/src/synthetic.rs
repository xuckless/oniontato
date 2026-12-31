//! Stand-ins for the camera, the screen and the microphone, so that tests touch no real device.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use libwebrtc::audio_frame::AudioFrame;
use libwebrtc::audio_source::{AudioSourceOptions, native::NativeAudioSource};
use libwebrtc::native::yuv_helper;

use crate::Error;
use crate::capture::{Device, Sink};

const RATE: u32 = 48_000;
/// Larger and faster than any org's caps allow by default.
const SIZE: (u32, u32) = (2560, 1440);
const EVERY: Duration = Duration::from_millis(8);
/// One name for each stand-in.
const NAMES: [&str; 2] = ["Test one", "Test two"];

pub(crate) fn names() -> Vec<String> {
    NAMES.map(String::from).to_vec()
}

/// B, G, R, A. The camera is blue and the screen green; the second device of either is red.
fn colour(device: Device, second: bool) -> [u8; 4] {
    match (device, second) {
        (_, true) => [0, 0, 255, 255],
        (Device::Camera, false) => [255, 0, 0, 255],
        (Device::Screen, false) => [0, 255, 0, 255],
    }
}

pub(crate) fn pictures(
    device: Device,
    name: Option<String>,
    sink: Sink,
    stop: &Arc<AtomicBool>,
) -> Result<(), Error> {
    let (width, height) = SIZE;
    let colour = colour(device, name.as_deref() == Some(NAMES[1]));
    let pixels = colour.repeat((width * height) as usize);
    while !stop.load(Ordering::Relaxed) {
        if sink.wants() {
            sink.put(&pixels, width * 4, width, height, yuv_helper::argb_to_i420);
        }
        std::thread::sleep(EVERY);
    }
    Ok(())
}

/// A steady tone, while `recording` says so, until the runtime ends.
pub(crate) fn tone(recording: Arc<AtomicBool>) -> NativeAudioSource {
    let source = NativeAudioSource::new(AudioSourceOptions::default(), RATE, 1, 0);
    let speaker = source.clone();
    tokio::spawn(async move {
        let mut frame = AudioFrame::new(RATE, 1, RATE / 100);
        let turn = std::f32::consts::TAU * 440.0 / RATE as f32;
        // 440 Hz doesn't fit into one frame of 10 ms, so the phase goes on.
        let mut at = 0u32;
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        loop {
            tick.tick().await;
            if !recording.load(Ordering::Relaxed) {
                continue;
            }
            for sample in frame.data.to_mut() {
                *sample = ((at as f32 * turn).sin() * 16_000.0) as i16;
                at = (at + 1) % RATE;
            }
            if speaker.capture_frame(&frame).await.is_err() {
                return;
            }
        }
    });
    source
}
