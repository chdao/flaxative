//! Voice messages (sub-project 15): the pure parts of recording one.
//!
//! - [`waveform`]: the attachment's `waveform` bytes, as the original's `buildWaveformBytes`
//!   (`voice/utils/VoiceMessageRecordingUtils.ts:22-58`), and [`duration_seconds`].
//! - [`meter`]: the modal's live amplitude.
//! - [`spool`]: the raw 48 kHz mono `i16` file a recording is written to while it runs.
//!
//! The runtime (`apps/flaxative`) feeds them from the engine's recording tap
//! ([`AudioEngine::start_recording`](crate::AudioEngine::start_recording)).

pub mod meter;
pub mod spool;
pub mod waveform;

pub use waveform::{MAX_POINTS, WaveformBuilder, waveform};

use crate::Frame;

/// The rate of everything a voice message records: the engine's.
pub const SAMPLE_RATE: u32 = crate::SAMPLE_RATE;

/// A frame as mono samples: stereo is averaged (`(l + r) / 2`, the original modal's
/// `downmixToMono`); mono is returned as it is. A frame with more channels averages all of
/// them; a frame with 0 channels is empty.
pub fn to_mono(frame: &Frame) -> Vec<i16> {
    match frame.channels {
        0 => Vec::new(),
        1 => frame.samples.clone(),
        channels => {
            let channels = usize::from(channels);
            frame
                .samples
                .chunks_exact(channels)
                .map(|chunk| {
                    let sum: i32 = chunk.iter().map(|&s| i32::from(s)).sum();
                    // The average of i16 values is an i16.
                    (sum / channels as i32) as i16
                })
                .collect()
        }
    }
}

/// The attachment's `duration`: whole seconds, rounded, at least 1
/// (`Math.max(1, Math.round(sliceDurationSeconds))`, `VoiceMessageRecordingUtils.ts:97`).
/// A rate of 0 gives 1.
pub fn duration_seconds(samples: u64, sample_rate: u32) -> u32 {
    if sample_rate == 0 {
        return 1;
    }
    let seconds = samples as f64 / f64::from(sample_rate);
    let rounded = seconds.round();
    if rounded >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        (rounded as u32).max(1)
    }
}
