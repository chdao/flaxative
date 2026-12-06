//! The system voice (read aloud spec §7.5): eSpeak NG's own voice for the speech locale on
//! Linux (and on Windows when WinRT has no voice for it), WinRT's `SpeechSynthesizer` on
//! Windows. Both give 16-bit PCM, which the speech runtime resamples and plays through
//! `flaxative-audio` like the natural voice.

pub mod espeak_voice;
pub mod wav;
#[cfg(windows)]
pub mod winrt;

pub use espeak_voice::{espeak_speak, espeak_voice_for, espeak_wpm};
pub use wav::{WavError, decode_wav};

/// Interleaved 16-bit samples.
#[derive(Clone, PartialEq, Eq)]
pub struct Pcm {
    pub rate: u32,
    pub channels: u16,
    pub samples: Vec<i16>,
}

impl std::fmt::Debug for Pcm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Pcm({} Hz, {} ch, {} samples)",
            self.rate,
            self.channels,
            self.samples.len()
        )
    }
}

impl Pcm {
    /// How long it plays, in seconds.
    #[must_use]
    pub fn seconds(&self) -> f64 {
        let frames = self.samples.len() / usize::from(self.channels.max(1));
        frames as f64 / f64::from(self.rate.max(1))
    }
}
