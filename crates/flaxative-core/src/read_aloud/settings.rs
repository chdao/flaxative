//! The speed rules of read aloud (spec §5.3): the synced `tts_rate` (field 50), clamped to
//! 0.1–2.0 and snapped to the settings' presets, as the original's slider does.

/// The presets of "Speech playback speed" (`x0.1 x0.5 x1.0 x1.5 x2.0`).
pub const TTS_RATES: [f64; 5] = [0.1, 0.5, 1.0, 1.5, 2.0];

/// The rate as used: not a number → 1.0; clamped to 0.1–2.0 (`Accessibility.ts:1435`); then
/// the nearest preset (`getNearestTtsRate`, `AccessibilityTab.tsx:96-106`: the float distance,
/// the first, lower preset winning a tie, so 0.3 reads as 0.1 and 1.25 as 1.0).
#[must_use]
pub fn snap_rate(rate: f64) -> f64 {
    if !rate.is_finite() {
        return 1.0;
    }
    let rate = rate.clamp(0.1, 2.0);
    let mut nearest = TTS_RATES[0];
    let mut distance = f64::INFINITY;
    for preset in TTS_RATES {
        if (preset - rate).abs() < distance {
            nearest = preset;
            distance = (preset - rate).abs();
        }
    }
    nearest
}
