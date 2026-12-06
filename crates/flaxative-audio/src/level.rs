//! Level measurement and the speaking detector behind the speaking indicators
//! (`engine/VoiceSpeakingThreshold.ts` and `engine/VoiceSpeakingDetection.ts` in the original).

use crate::frame::{FRAME_MS, Frame, to_f32};

const REMOTE_MIN_RMS: f32 = 0.002;
const REMOTE_DEFAULT_RMS: f32 = 0.006;
const REMOTE_MAX_RMS: f32 = 0.035;

/// Position of the sensitivity slider when the user has not moved it.
pub(crate) const SLIDER_DEFAULT: f32 = 50.0;

/// Clamp a sensitivity slider to 0–100; a non-finite value is the default, 50.
pub(crate) fn clamp_slider(slider: f32) -> f32 {
    if slider.is_finite() {
        slider.clamp(0.0, 100.0)
    } else {
        SLIDER_DEFAULT
    }
}

/// Piecewise-linear slider mapping: `min` at 0, `default` at 50, `max` at 100.
pub(crate) fn interpolate_threshold(slider: f32, min: f32, default: f32, max: f32) -> f32 {
    let value = clamp_slider(slider);
    if value <= SLIDER_DEFAULT {
        min + (default - min) * (value / SLIDER_DEFAULT)
    } else {
        default + (max - default) * ((value - SLIDER_DEFAULT) / (100.0 - SLIDER_DEFAULT))
    }
}

/// RMS level above which a participant counts as speaking, for the sensitivity slider at
/// `slider` (0–100): 0.002 at 0, 0.006 at 50, 0.035 at 100, linear in between
/// (`getRemoteSpeakingThresholdRms`). The local meter uses the same threshold on the
/// processed microphone signal.
pub fn remote_threshold_rms_for_slider(slider: f32) -> f32 {
    interpolate_threshold(slider, REMOTE_MIN_RMS, REMOTE_DEFAULT_RMS, REMOTE_MAX_RMS)
}

/// Root mean square of `i16` samples, on the 0.0–1.0 scale. Empty input is 0.0.
pub fn rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let energy: f64 = samples.iter().map(|&s| f64::from(to_f32(s)).powi(2)).sum();
    (energy / samples.len() as f64).sqrt() as f32
}

/// Settings of a [`LevelDetector`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectorConfig {
    /// RMS level at or above which audio counts as speech.
    pub threshold_rms: f32,
    /// How long the level must stay above the threshold before speaking turns on.
    pub attack_ms: u32,
    /// How long the level must stay below the threshold before speaking turns off.
    pub release_ms: u32,
}

impl DetectorConfig {
    /// The original's detector (30 ms attack, 220 ms release) with the threshold of the
    /// sensitivity slider at `slider` (0–100).
    pub fn for_slider(slider: f32) -> Self {
        Self {
            threshold_rms: remote_threshold_rms_for_slider(slider),
            attack_ms: 30,
            release_ms: 220,
        }
    }
}

impl Default for DetectorConfig {
    /// The detector at the default slider position (threshold 0.006).
    fn default() -> Self {
        Self::for_slider(SLIDER_DEFAULT)
    }
}

/// Turns a stream of levels into a steady "is speaking" flag: on after 30 ms above the
/// threshold, off after 220 ms below it (`advanceSpeakingHysteresis`).
#[derive(Debug, Clone)]
pub struct LevelDetector {
    config: DetectorConfig,
    speaking: bool,
    /// How long the level has been continuously above the threshold, in ms.
    above_ms: f32,
    /// How long the level has been continuously below the threshold, in ms.
    below_ms: f32,
}

impl LevelDetector {
    /// A detector that starts silent.
    pub fn new(config: DetectorConfig) -> Self {
        Self {
            config,
            speaking: false,
            above_ms: 0.0,
            below_ms: 0.0,
        }
    }

    /// Replace the settings (for example when the sensitivity slider moves); the speaking
    /// state carries over.
    pub fn set_config(&mut self, config: DetectorConfig) {
        self.config = config;
    }

    /// Feed the RMS level of the next `dt_ms` milliseconds of audio and return whether the
    /// source is speaking at the end of them.
    pub fn update(&mut self, rms: f32, dt_ms: f32) -> bool {
        let dt_ms = if dt_ms.is_finite() {
            dt_ms.max(0.0)
        } else {
            0.0
        };
        // A NaN level compares false and counts as silence.
        if rms >= self.config.threshold_rms {
            self.below_ms = 0.0;
            self.above_ms += dt_ms;
            self.speaking = self.speaking || self.above_ms >= self.config.attack_ms as f32;
        } else {
            self.above_ms = 0.0;
            self.below_ms += dt_ms;
            self.speaking = self.speaking && self.below_ms < self.config.release_ms as f32;
        }
        self.speaking
    }

    /// Feed one 10 ms frame and return whether the source is speaking.
    pub fn process(&mut self, frame: &Frame) -> bool {
        self.update(frame.rms(), FRAME_MS as f32)
    }

    /// Whether the source was speaking at the last update.
    pub fn is_speaking(&self) -> bool {
        self.speaking
    }

    /// Forget all history: silent, as after [`LevelDetector::new`].
    pub fn reset(&mut self) {
        self.speaking = false;
        self.above_ms = 0.0;
        self.below_ms = 0.0;
    }
}
