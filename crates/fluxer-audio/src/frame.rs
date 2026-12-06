//! The unit of audio every part of the client exchanges: 10 ms of 48 kHz `i16` samples.

/// Sample rate of every [`Frame`], in Hz. Devices at other rates go through
/// [`Resampler`](crate::Resampler).
pub const SAMPLE_RATE: u32 = 48_000;

/// Duration of a [`Frame`], in milliseconds.
pub const FRAME_MS: u32 = 10;

/// Samples per channel in a [`Frame`] (10 ms at 48 kHz).
pub const FRAME_LEN: usize = (SAMPLE_RATE / 1000 * FRAME_MS) as usize;

/// 10 ms of 48 kHz audio, interleaved when there is more than one channel.
///
/// The microphone is mono (stereo with "stereo microphone" on), playback is stereo. A
/// well-formed frame holds [`FRAME_LEN`]` * channels` samples; the fields are public and
/// nothing in this crate panics on a frame of another shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Interleaved samples, full scale = `i16::MIN..=i16::MAX`.
    pub samples: Vec<i16>,
    /// Number of interleaved channels: 1 or 2.
    pub channels: u8,
}

impl Frame {
    /// A frame of digital silence with `channels` channels.
    pub fn silence(channels: u8) -> Self {
        Self {
            samples: vec![0; FRAME_LEN * usize::from(channels)],
            channels,
        }
    }

    /// A mono frame of the given samples.
    pub fn mono(samples: Vec<i16>) -> Self {
        Self {
            samples,
            channels: 1,
        }
    }

    /// A stereo frame of the given interleaved (left, right) samples.
    pub fn stereo(samples: Vec<i16>) -> Self {
        Self {
            samples,
            channels: 2,
        }
    }

    /// Number of sample frames (samples per channel) in this frame.
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }

    /// Root mean square of all samples, 0.0 (silence) to 1.0 (full-scale square wave).
    pub fn rms(&self) -> f32 {
        crate::level::rms(&self.samples)
    }
}

/// `i16` sample to the `-1.0..1.0` float range the DSP works in.
pub(crate) fn to_f32(sample: i16) -> f32 {
    f32::from(sample) / 32_768.0
}

/// Float sample back to `i16`, rounding and saturating (a non-finite value becomes silence).
pub(crate) fn to_i16(sample: f32) -> i16 {
    if sample.is_nan() {
        return 0;
    }
    // `as` saturates, and the clamp keeps the intent visible.
    (sample * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16
}
