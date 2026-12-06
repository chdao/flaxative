//! The live meter of a recording: the modal's amplitude.
//!
//! The original reads a Web Audio analyser's time-domain data; here the window is the newest
//! `i16` samples.

/// How often the modal samples its amplitude, in ms (`ANALYSER_SAMPLE_INTERVAL_MS`,
/// `voice/components/VoiceMessageComposerModal.tsx:95`).
pub const ANALYSER_SAMPLE_INTERVAL_MS: u64 = 60;

/// The window of the modal's amplitude (`analyser.fftSize = 1024`, :287).
pub const MODAL_WINDOW: usize = 1024;

/// At most this many live bars in the modal (`MAX_LIVE_BARS`, :94).
pub const MAX_LIVE_BARS: usize = 600;

/// The modal's live amplitude (`VoiceMessageComposerModal.tsx:232-249`): the RMS of the
/// window, × 2.5, capped at 1. An empty window is 0.
pub fn modal_amplitude(window: &[i16]) -> f32 {
    if window.is_empty() {
        return 0.0;
    }
    let sum: f64 = window
        .iter()
        .map(|&s| {
            let x = f64::from(s) / 32_768.0;
            x * x
        })
        .sum();
    let rms = (sum / window.len() as f64).sqrt();
    ((rms * 2.5) as f32).min(1.0)
}
