//! The voice-activity gate: silences the microphone between words while the track stays
//! published. A port of the original's sample-level worklet
//! (`fluxer_app/src/features/voice/utils/voiceGateProcessor.worklet.js`).

use crate::frame::SAMPLE_RATE;
use crate::level::{SLIDER_DEFAULT, clamp_slider, interpolate_threshold};

const LOCAL_MIN_RMS: f32 = 0.0003;
const LOCAL_DEFAULT_RMS: f32 = 0.008;
const LOCAL_MAX_RMS: f32 = 0.04;
/// Lowest threshold the automatic mode may settle on (`LOCAL_AUTO_MIN_RMS`).
const AUTO_MIN_RMS: f32 = 0.000_003;

/// Level analysis runs on 2.5 ms blocks (the worklet's 128-sample render quantum is 2.67 ms).
const BLOCK: usize = 120;
/// The level compared against the release threshold is averaged over this many blocks.
const ENERGY_BLOCKS: usize = 4;
/// The noise floor is the 10th percentile of the block levels of the last 2 s...
const FLOOR_PERCENTILE: f32 = 0.1;
const FLOOR_WINDOW_BLOCKS: usize = 2 * SAMPLE_RATE as usize / BLOCK;
/// ...times 1.5.
const FLOOR_BIAS: f32 = 1.5;
/// The automatic threshold is three times the floor.
const AUTO_THRESHOLD_OVER_FLOOR: f32 = 3.0;
/// An automatic gate stays open for its first 300 ms while the floor is being measured.
const SEED_SAMPLES: u64 = 3 * SAMPLE_RATE as u64 / 10;
/// The gate releases once the level is below 70 % of the threshold (hysteresis).
const RELEASE_RATIO: f32 = 0.7;
/// Levels are tracked in half-decibel bins from -120 dBFS to 0 dBFS.
const HISTOGRAM_BINS: usize = 240;

/// Threshold of the manual gate for the sensitivity slider at `slider` (0–100): RMS 0.0003
/// at 0, 0.008 at 50 (logarithmic in between), 0.04 at 100 (linear from 50)
/// (`getLocalSpeakingThresholdRms`).
pub fn threshold_rms_for_slider(slider: f32) -> f32 {
    let value = clamp_slider(slider);
    if value <= SLIDER_DEFAULT {
        LOCAL_MIN_RMS * (LOCAL_DEFAULT_RMS / LOCAL_MIN_RMS).powf(value / SLIDER_DEFAULT)
    } else {
        interpolate_threshold(value, LOCAL_MIN_RMS, LOCAL_DEFAULT_RMS, LOCAL_MAX_RMS)
    }
}

/// How the gate decides what is speech.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GateMode {
    /// Follow the room: the threshold is three times the measured noise floor ("automatic
    /// sensitivity", the default).
    Auto,
    /// A fixed threshold, usually [`threshold_rms_for_slider`] of the user's slider.
    Manual {
        /// RMS level at or above which the gate opens.
        threshold_rms: f32,
    },
}

/// Settings of a [`Gate`]. The defaults are the original's constants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateConfig {
    /// Automatic or fixed threshold.
    pub mode: GateMode,
    /// Time to fade from closed to fully open (5 ms).
    pub attack_ms: u32,
    /// Time constant of the fade-out once the gate closes (20 ms).
    pub release_ms: u32,
    /// How long the level must stay low before the gate closes (180 ms).
    pub hold_ms: u32,
    /// Delay applied to the audio so the gate is open before a word's first sample comes
    /// out (10 ms).
    pub lookahead_ms: u32,
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            mode: GateMode::Auto,
            attack_ms: 5,
            release_ms: 20,
            hold_ms: 180,
            lookahead_ms: 10,
        }
    }
}

/// What the gate measured in the most recent block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateStatus {
    /// Whether the gate is letting audio through.
    pub open: bool,
    /// Input level averaged over the last 10 ms: what the release compares with 70 % of the
    /// threshold.
    pub rms: f32,
    /// The highest 2.5 ms block level of the last [`Gate::process`] call: what the opening
    /// compares with [`threshold_rms`](Self::threshold_rms). The gate opened during the call
    /// if and only if this reached the threshold (or it was open already, or seeding).
    pub level_rms: f32,
    /// Estimated noise floor (10th percentile of the last 2 s, times 1.5).
    pub floor_rms: f32,
    /// Level at which the gate opens right now.
    pub threshold_rms: f32,
}

/// What the gate compared over a stretch of audio, for a meter that marks the threshold
/// (the mic test's): both on the same scale, so the level reaching the threshold is the
/// gate opening.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateLevel {
    /// The highest 2.5 ms block RMS of the gate's input (0.0–1.0): the microphone after the
    /// gain control and the noise suppression, before the gate and the input volume.
    pub level_rms: f32,
    /// The RMS level at which the gate opens, as it stands at the end of the stretch: the
    /// manual threshold, or the automatic mode's (three times the noise floor). It closes
    /// again once the 10 ms level has stayed below 70 % of it for the hold time.
    pub threshold_rms: f32,
}

fn samples_for_ms(ms: u32) -> usize {
    (u64::from(ms) * u64::from(SAMPLE_RATE) / 1000) as usize
}

/// A mono, 48 kHz voice-activity gate.
///
/// Opens (5 ms fade) when a 2.5 ms block reaches the threshold, closes (20 ms fade) once
/// the level has stayed below 70 % of it for the hold time. The audio is delayed by the
/// lookahead so that the start of a word is not clipped.
#[derive(Debug, Clone)]
pub struct Gate {
    config: GateConfig,
    /// Lookahead delay line (empty when `lookahead_ms` is 0).
    delay: Vec<f32>,
    delay_index: usize,
    /// Mean energy of the last `ENERGY_BLOCKS` blocks.
    energy: [f64; ENERGY_BLOCKS],
    energy_index: usize,
    energy_count: usize,
    energy_sum: f64,
    /// Histogram of the level bins in `floor_bins`.
    histogram: [u16; HISTOGRAM_BINS],
    /// Ring of the level bin of each block in the floor window.
    floor_bins: Vec<u8>,
    floor_index: usize,
    floor_count: usize,
    /// Samples since the level last was above the release threshold.
    silence_samples: usize,
    /// Samples processed so far.
    position: u64,
    seed_until: u64,
    gain: f32,
    attack_step: f32,
    release_factor: f32,
    speaking: bool,
    status: GateStatus,
}

impl Gate {
    /// A gate with the given settings. A manual gate starts closed; an automatic one starts
    /// open and stays open for 300 ms while it measures the room.
    pub fn new(config: GateConfig) -> Self {
        let auto = config.mode == GateMode::Auto;
        let mut gate = Self {
            config,
            delay: vec![0.0; samples_for_ms(config.lookahead_ms)],
            delay_index: 0,
            energy: [0.0; ENERGY_BLOCKS],
            energy_index: 0,
            energy_count: 0,
            energy_sum: 0.0,
            histogram: [0; HISTOGRAM_BINS],
            floor_bins: vec![0; FLOOR_WINDOW_BLOCKS],
            floor_index: 0,
            floor_count: 0,
            silence_samples: 0,
            position: 0,
            seed_until: SEED_SAMPLES,
            gain: if auto { 1.0 } else { 0.0 },
            attack_step: 1.0,
            release_factor: 0.0,
            speaking: false,
            status: GateStatus {
                open: auto,
                rms: 0.0,
                level_rms: 0.0,
                floor_rms: 0.0,
                threshold_rms: 0.0,
            },
        };
        gate.update_coefficients();
        gate
    }

    /// The current settings.
    pub fn config(&self) -> GateConfig {
        self.config
    }

    /// Change the settings without forgetting the measured noise floor or closing an open
    /// gate (the user moving the sensitivity slider mid-sentence).
    ///
    /// A gate that is only open because the automatic mode is still seeding closes at once
    /// when it turns manual, as a new manual gate starts closed: it used to fade out over
    /// its release instead, so the first 100 ms or so of the first microphone test (or call)
    /// with a manual threshold let through sound below the threshold.
    pub fn set_config(&mut self, config: GateConfig) {
        if config.lookahead_ms != self.config.lookahead_ms {
            self.delay = vec![0.0; samples_for_ms(config.lookahead_ms)];
            self.delay_index = 0;
        }
        if self.config.mode == GateMode::Auto && config.mode != GateMode::Auto && !self.speaking {
            self.gain = 0.0;
            self.seed_until = self.position;
            self.status.open = false;
        }
        self.config = config;
        self.update_coefficients();
    }

    /// Forget the measured noise floor and start over, as after a device change. An
    /// automatic gate reopens for its 300 ms seeding period.
    pub fn reset(&mut self) {
        self.energy = [0.0; ENERGY_BLOCKS];
        self.energy_index = 0;
        self.energy_count = 0;
        self.energy_sum = 0.0;
        self.histogram = [0; HISTOGRAM_BINS];
        self.floor_index = 0;
        self.floor_count = 0;
        self.seed_until = self.position + SEED_SAMPLES;
        if self.config.mode == GateMode::Auto {
            self.speaking = false;
            self.silence_samples = 0;
            self.gain = 1.0;
        }
    }

    /// The most recent measurements, as returned by the last [`process`](Self::process).
    pub fn status(&self) -> GateStatus {
        self.status
    }

    /// Gate mono float samples (`-1.0..1.0`) in place and report the state after the last
    /// one. Any length works; analysis runs on 2.5 ms blocks. Does not allocate.
    pub fn process(&mut self, samples: &mut [f32]) -> GateStatus {
        let mut level_rms = 0.0f32;
        for block in samples.chunks_mut(BLOCK) {
            level_rms = level_rms.max(self.process_block(block));
        }
        self.status.level_rms = level_rms;
        self.status
    }

    fn update_coefficients(&mut self) {
        let attack = samples_for_ms(self.config.attack_ms);
        self.attack_step = if attack == 0 {
            1.0
        } else {
            1.0 / attack as f32
        };
        let release = samples_for_ms(self.config.release_ms);
        self.release_factor = if release == 0 {
            0.0
        } else {
            (-1.0 / release as f32).exp()
        };
    }

    /// Record the level of one block and return the noise floor of the window.
    fn track_floor(&mut self, rms: f32) -> f32 {
        let db = 20.0 * rms.max(1e-6).log10();
        let bin = (((db + 120.0) * 2.0).floor().max(0.0) as usize).min(HISTOGRAM_BINS - 1);
        if self.floor_count == self.floor_bins.len() {
            let oldest = usize::from(self.floor_bins[self.floor_index]);
            self.histogram[oldest] = self.histogram[oldest].saturating_sub(1);
        } else {
            self.floor_count += 1;
        }
        self.floor_bins[self.floor_index] = bin as u8;
        self.floor_index = (self.floor_index + 1) % self.floor_bins.len();
        self.histogram[bin] = self.histogram[bin].saturating_add(1);

        let target = (self.floor_count as f32 * FLOOR_PERCENTILE).ceil() as usize;
        let mut count = 0;
        let mut floor_bin = 0;
        while floor_bin < HISTOGRAM_BINS - 1 {
            count += usize::from(self.histogram[floor_bin]);
            if count >= target {
                break;
            }
            floor_bin += 1;
        }
        let floor = 10f32.powf((floor_bin as f32 / 2.0 - 120.0) / 20.0) * FLOOR_BIAS;
        floor.clamp(AUTO_MIN_RMS / 3.0, LOCAL_MAX_RMS)
    }

    /// Gate one block and return its level (what the opening compares).
    fn process_block(&mut self, block: &mut [f32]) -> f32 {
        let len = block.len();
        let energy = block
            .iter()
            .filter(|s| s.is_finite())
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / len.max(1) as f64;
        self.energy_sum += energy - self.energy[self.energy_index];
        self.energy[self.energy_index] = energy;
        self.energy_index = (self.energy_index + 1) % ENERGY_BLOCKS;
        self.energy_count = (self.energy_count + 1).min(ENERGY_BLOCKS);
        let rms = (self.energy_sum / self.energy_count as f64).max(0.0).sqrt() as f32;
        let floor_rms = self.track_floor(rms);

        let auto = self.config.mode == GateMode::Auto;
        let threshold_rms = match self.config.mode {
            GateMode::Auto => {
                (floor_rms * AUTO_THRESHOLD_OVER_FLOOR).clamp(AUTO_MIN_RMS, LOCAL_MAX_RMS)
            }
            GateMode::Manual { threshold_rms } => threshold_rms,
        };
        let seeding = auto && self.position < self.seed_until;
        let level_rms = energy.sqrt() as f32;
        if seeding {
            self.speaking = false;
            self.silence_samples = 0;
        } else if level_rms >= threshold_rms {
            self.speaking = true;
            self.silence_samples = 0;
        } else if rms < threshold_rms * RELEASE_RATIO {
            self.silence_samples = self.silence_samples.saturating_add(len);
            if self.silence_samples >= samples_for_ms(self.config.hold_ms) {
                self.speaking = false;
            }
        } else {
            self.silence_samples = 0;
        }

        let open = self.speaking || seeding;
        for sample in block.iter_mut() {
            self.gain = if open {
                (self.gain + self.attack_step).min(1.0)
            } else {
                self.gain * self.release_factor
            };
            let input = if sample.is_finite() { *sample } else { 0.0 };
            if self.delay.is_empty() {
                *sample = input * self.gain;
            } else {
                *sample = self.delay[self.delay_index] * self.gain;
                self.delay[self.delay_index] = input;
                self.delay_index = (self.delay_index + 1) % self.delay.len();
            }
        }
        self.position += len as u64;
        self.status = GateStatus {
            open,
            rms,
            level_rms,
            floor_rms,
            threshold_rms,
        };
        level_rms
    }
}
