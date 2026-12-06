//! The local level detector behind the speaking indicators (Voice spec §5.2 "Speaking";
//! the original's `VoiceSpeakingThreshold.ts` and `VoiceSpeakingDetection.ts`).
//!
//! The audio engine reports levels about 20 times a second
//! ([`AudioEvent::RemoteLevels`](crate::voice::AudioEvent::RemoteLevels),
//! [`AudioEvent::LocalLevel`](crate::voice::AudioEvent::LocalLevel)). The store has no clock,
//! so the detector counts reports: each one stands for [`LEVEL_REPORT_INTERVAL`].

use std::time::Duration;

/// The time between two level reports of the audio engine (the original samples its
/// analysers every 50 ms).
pub const LEVEL_REPORT_INTERVAL: Duration = Duration::from_millis(50);
/// How long a level has to stay at or above the threshold before it counts as speech.
pub const SPEAKING_ATTACK: Duration = Duration::from_millis(30);
/// How long a level has to stay below the threshold before the speech counts as over.
pub const SPEAKING_RELEASE: Duration = Duration::from_millis(220);
/// The sensitivity slider's default position (`vadThreshold`, 0–100).
pub const DEFAULT_VAD_THRESHOLD: u8 = 50;

const THRESHOLD_MIN_RMS: f32 = 0.002;
const THRESHOLD_DEFAULT_RMS: f32 = 0.006;
const THRESHOLD_MAX_RMS: f32 = 0.035;

/// The RMS level at or above which a signal counts as speech, for a position of the
/// sensitivity slider (the original's `getRemoteSpeakingThresholdRms`): 0.002 at 0, 0.006
/// at 50 and 0.035 at 100, linear in between.
#[must_use]
pub fn speaking_threshold_rms(slider: u8) -> f32 {
    let slider = f32::from(slider.min(100));
    let middle = f32::from(DEFAULT_VAD_THRESHOLD);
    if slider <= middle {
        THRESHOLD_MIN_RMS + (THRESHOLD_DEFAULT_RMS - THRESHOLD_MIN_RMS) * (slider / middle)
    } else {
        THRESHOLD_DEFAULT_RMS
            + (THRESHOLD_MAX_RMS - THRESHOLD_DEFAULT_RMS) * ((slider - middle) / (100.0 - middle))
    }
}

/// Decides from a stream of level reports whether someone is speaking, with the original's
/// hysteresis (`advanceSpeakingHysteresis`): speech starts once the level has been at or
/// above the threshold for [`SPEAKING_ATTACK`] and ends once it has been below it for
/// [`SPEAKING_RELEASE`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LevelDetector {
    speaking: bool,
    /// Consecutive reports at or above the threshold.
    above: u8,
    /// Consecutive reports below it.
    below: u8,
}

impl LevelDetector {
    /// Takes one level report in. A level that is not a number counts as silence.
    pub fn advance(&mut self, rms: f32, threshold_rms: f32) {
        if rms >= threshold_rms {
            self.above = self.above.saturating_add(1);
            self.below = 0;
            self.speaking = self.speaking || elapsed(self.above) >= SPEAKING_ATTACK;
        } else {
            self.below = self.below.saturating_add(1);
            self.above = 0;
            self.speaking = self.speaking && elapsed(self.below) < SPEAKING_RELEASE;
        }
    }

    /// Whether the level counts as speech right now.
    #[must_use]
    pub fn speaking(self) -> bool {
        self.speaking
    }
}

/// The time covered by `reports` consecutive reports: the first one starts the count.
fn elapsed(reports: u8) -> Duration {
    LEVEL_REPORT_INTERVAL * u32::from(reports.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_follows_the_slider() {
        assert!((speaking_threshold_rms(0) - 0.002).abs() < 1e-7);
        assert!((speaking_threshold_rms(25) - 0.004).abs() < 1e-7);
        assert!((speaking_threshold_rms(50) - 0.006).abs() < 1e-7);
        assert!((speaking_threshold_rms(75) - 0.0205).abs() < 1e-7);
        assert!((speaking_threshold_rms(100) - 0.035).abs() < 1e-7);
        assert!((speaking_threshold_rms(255) - 0.035).abs() < 1e-7);
    }

    #[test]
    fn attack_and_release_count_reports() {
        let threshold = speaking_threshold_rms(DEFAULT_VAD_THRESHOLD);
        let mut detector = LevelDetector::default();
        // Exactly at the threshold counts.
        detector.advance(threshold, threshold);
        assert!(!detector.speaking());
        detector.advance(threshold, threshold);
        assert!(detector.speaking());
        // 0, 50, 100, 150 and 200 ms below: still speaking; 250 ms: over.
        for _ in 0..5 {
            detector.advance(0.0, threshold);
            assert!(detector.speaking());
        }
        detector.advance(0.0, threshold);
        assert!(!detector.speaking());
        // A dip shorter than the release does not interrupt.
        detector.advance(1.0, threshold);
        detector.advance(1.0, threshold);
        detector.advance(0.0, threshold);
        detector.advance(1.0, threshold);
        assert!(detector.speaking());
        // Not a number is silence, and a long silence does not overflow.
        for _ in 0..1000 {
            detector.advance(f32::NAN, threshold);
        }
        assert!(!detector.speaking());
    }
}
