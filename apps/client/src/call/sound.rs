//! What a call sounds like. The tones are made here, so there are no sound files.

use std::{f32::consts::TAU, sync::Arc, time::Duration};

use oniontato_client_core::state::CallPhase;
use parallax::{gpui::Task, prelude::*};
use parallax_audio_playback::ShortSound;

const RATE: u32 = 22_050;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    /// No call yet.
    Silent,
    /// In a call, with nothing to hear.
    Quiet,
    Ring,
    Ringback,
    Connected,
    Ended,
}

impl Cue {
    /// The cue once the call is in `phase` (`None`: there is no call).
    pub fn after(self, phase: Option<&CallPhase>) -> Self {
        match (self, phase) {
            (_, Some(CallPhase::RingingIn)) => Self::Ring,
            (_, Some(CallPhase::RingingOut)) => Self::Ringback,
            (_, Some(CallPhase::Connecting)) => Self::Quiet,
            (_, Some(CallPhase::Active { .. })) => Self::Connected,
            (_, Some(CallPhase::Failed(_))) => Self::Ended,
            (Self::Silent, None) => Self::Silent,
            (_, None) => Self::Ended,
        }
    }

    /// Plays it, again and again for those that repeat, until the task is dropped.
    pub fn play(self, cx: &mut App) -> Option<Task<()>> {
        // Notes as (hertz, milliseconds), 0 hertz resting; then how often to start over.
        let (notes, every): (&[(f32, u32)], Option<u64>) = match self {
            Self::Silent | Self::Quiet => return None,
            Self::Ring => (
                &[
                    (660., 200),
                    (880., 200),
                    (0., 100),
                    (660., 200),
                    (880., 200),
                ],
                Some(3000),
            ),
            Self::Ringback => (&[(440., 1000)], Some(4000)),
            Self::Connected => (&[(523., 90), (784., 140)], None),
            Self::Ended => (&[(523., 120), (349., 180)], None),
        };
        Some(cx.spawn(async move |cx| {
            // A mono 16-bit WAV of the notes.
            let samples: Vec<u8> = notes
                .iter()
                .flat_map(|&(hertz, ms)| {
                    let count = RATE * ms / 1000;
                    (0..count).flat_map(move |at| {
                        // A short fade at both ends, or each note clicks.
                        let fade = (at.min(count - at) as f32 / (RATE / 100) as f32).min(1.);
                        let value = (TAU * hertz * at as f32 / RATE as f32).sin() * fade * 0.25;
                        ((value * f32::from(i16::MAX)) as i16).to_le_bytes()
                    })
                })
                .collect();
            let length = samples.len() as u32;
            let mut file = Vec::with_capacity(samples.len() + 44);
            file.extend(b"RIFF");
            file.extend((36 + length).to_le_bytes());
            file.extend(b"WAVEfmt ");
            // Format chunk size, PCM, one channel, rate, bytes a second, bytes a sample, bits.
            file.extend(16u32.to_le_bytes());
            file.extend(1u16.to_le_bytes());
            file.extend(1u16.to_le_bytes());
            file.extend(RATE.to_le_bytes());
            file.extend((RATE * 2).to_le_bytes());
            file.extend(2u16.to_le_bytes());
            file.extend(16u16.to_le_bytes());
            file.extend(b"data");
            file.extend(length.to_le_bytes());
            file.extend(samples);
            let bytes: Arc<[u8]> = file.into();
            let sound = match cx.update(|cx| ShortSound::load(bytes, cx)).await {
                Ok(sound) => sound,
                Err(error) => return log::warn!("no call sound: {error}"),
            };
            loop {
                if let Err(error) = sound.play() {
                    log::warn!("no call sound: {error}");
                }
                let Some(every) = every else {
                    // Kept until it has played out.
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    break;
                };
                cx.background_executor()
                    .timer(Duration::from_millis(every))
                    .await;
            }
        }))
    }
}
