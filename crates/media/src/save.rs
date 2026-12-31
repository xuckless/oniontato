//! Pictures taken during a call: a still, and a short clip without sound.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, RgbaImage, imageops};

use crate::{CallMedia, Error, Source, VideoFrame};

/// The clip is a GIF, which everything can show; more pictures or larger ones would only make it slow and big.
const CLIP_EVERY: Duration = Duration::from_millis(100);
const CLIP_HEIGHT: u32 = 360;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub still: PathBuf,
    pub clip: PathBuf,
}

fn rgba(frame: &VideoFrame) -> Option<RgbaImage> {
    let mut pixels = Vec::with_capacity((frame.width * frame.height * 4) as usize);
    for row in frame.bytes.chunks(frame.stride).take(frame.height as usize) {
        for pixel in row.get(..frame.width as usize * 4)?.chunks(4) {
            pixels.extend([pixel[2], pixel[1], pixel[0], 255]);
        }
    }
    RgbaImage::from_raw(frame.width, frame.height, pixels)
}

/// Watches `source` for `length` and writes `<name>.png` and `<name>.gif` into `folder`. Blocks until they are written.
pub fn save(
    media: &dyn CallMedia,
    source: Source,
    length: Duration,
    folder: &Path,
    name: &str,
) -> Result<Saved, Error> {
    let failed =
        |error: &dyn std::fmt::Display| Error::Failed(format!("saving a picture: {error}"));
    // One frame may wait; the engine never does.
    let (sender, frames) = sync_channel(1);
    let watch = media.watch(
        source,
        Box::new(move |frame| {
            let _ = sender.try_send(frame);
        }),
    );
    let until = Instant::now() + length;
    let mut still: Option<RgbaImage> = None;
    let mut clip: Vec<(Instant, RgbaImage)> = Vec::new();
    while let Ok(frame) = frames.recv_timeout(until.saturating_duration_since(Instant::now())) {
        let now = Instant::now();
        // A frame that is already there is handed out even when no time is left.
        if now >= until && still.is_some() {
            break;
        }
        if clip
            .last()
            .is_some_and(|(last, _)| now - *last < CLIP_EVERY)
        {
            continue;
        }
        let picture = rgba(&frame).ok_or_else(|| failed(&"an unreadable frame"))?;
        let height = picture.height().min(CLIP_HEIGHT);
        let width = (picture.width() * height / picture.height()).max(1);
        clip.push((now, imageops::thumbnail(&picture, width, height)));
        still.get_or_insert(picture);
    }
    drop(watch);
    let ended = Instant::now();
    let still = still.ok_or(Error::NotFound("picture to save"))?;

    std::fs::create_dir_all(folder).map_err(|e| failed(&e))?;
    let saved = Saved {
        still: folder.join(format!("{name}.png")),
        clip: folder.join(format!("{name}.gif")),
    };
    still.save(&saved.still).map_err(|e| failed(&e))?;
    let file = BufWriter::new(File::create(&saved.clip).map_err(|e| failed(&e))?);
    let mut encoder = GifEncoder::new_with_speed(file, 10);
    encoder
        .set_repeat(Repeat::Infinite)
        .map_err(|e| failed(&e))?;
    // Each picture stays until the next one came.
    let next: Vec<Instant> = clip
        .iter()
        .skip(1)
        .map(|(at, _)| *at)
        .chain([ended])
        .collect();
    // The size of a GIF is that of its first picture; a peer may change theirs in between.
    let size = clip.first().map(|(_, first)| first.dimensions());
    for ((at, picture), next) in clip.into_iter().zip(next) {
        if Some(picture.dimensions()) == size {
            let delay = Delay::from_saturating_duration(next - at);
            encoder
                .encode_frame(Frame::from_parts(picture, 0, 0, delay))
                .map_err(|e| failed(&e))?;
        }
    }
    Ok(saved)
}
