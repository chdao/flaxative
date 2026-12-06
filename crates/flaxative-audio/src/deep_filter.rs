//! DeepFilterNet3 noise suppression (#868): the original's `deep_filter` backend, run with
//! the vendored `libDF` (`third_party/deep_filter`) on tract, a pure-Rust ONNX runtime. The
//! model is compiled into the binary, so a package has everything it needs as long as the
//! executable is in it (`cargo xtask package` checks that it is).
//!
//! The settings are the original's (`DeepFilter.ts` and `deepFilterProcessor.worklet.js` in
//! the fork): an attenuation limit of 30 dB, the deep-filter threshold of its patched build
//! raised from 20 to 30 dB, a 60 Hz high-pass in front, the input amplified ten times and the
//! output scaled back by the same factor.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use df::ndarray::{ArrayView2, ArrayViewMut2};
use df::tract::{DfParams, DfTract, RuntimeParams};

use crate::frame::{FRAME_LEN, SAMPLE_RATE};

/// `DEEP_FILTER_ATTEN_LIM_DB`: how far DeepFilterNet may lower the noise.
const ATTEN_LIM_DB: f32 = 30.0;
/// `max_db_df_thresh` of the original's build (upstream's 20, raised to 30 there).
const MAX_DB_DF_THRESH: f32 = 30.0;
/// Upstream's other two thresholds (`RuntimeParams::default_with_ch`).
const MIN_DB_THRESH: f32 = -10.0;
const MAX_DB_ERB_THRESH: f32 = 30.0;
/// `DEEP_FILTER_INPUT_GAIN` and `DEEP_FILTER_OUTPUT_GAIN`.
const INPUT_GAIN: f32 = 10.0;
const OUTPUT_GAIN: f32 = 0.1;
/// `DEEP_FILTER_HIGH_PASS_HZ`.
const HIGH_PASS_HZ: f32 = 60.0;
/// Times each of the three networks (encoder, gain decoder, deep-filter decoder) runs before
/// the instance is used (#910). tract prepares a network's working memory for the thread and
/// the model state that run it on the first run and keeps it from the second, so the first
/// frames of a cold instance are far slower than the rest; three runs leave all of it ready.
///
/// The original runs `WARM_UP_FRAMES` (8) frames of silence instead, but libDF skips the
/// networks for silence (`DfTract::process` returns before them below an energy of 1e-7),
/// so that warms nothing, here as there: the first frame of sound then paid for all of it.
const WARM_UP_RUNS: u32 = 3;
/// At most this many frames of the warm-up signal, should a stage not run on it.
const MAX_WARM_UP_FRAMES: usize = 200;
/// `MAX_NON_FINITE_FRAMES`: frames in a row of NaN or infinite output before giving up.
const MAX_NON_FINITE_FRAMES: u32 = 3;

/// Why DeepFilterNet cannot run, in words the settings page can show after "DeepFilterNet
/// could not start: ".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeepFilterError {
    /// The model archive could not be unpacked.
    #[error("its model could not be read ({0})")]
    Model(String),
    /// The model is not made for the chain's 48 kHz, 10 ms frames.
    #[error(
        "its model works on {sample_rate} Hz audio in steps of {hop} samples, and the microphone runs at 48000 Hz in steps of 480"
    )]
    Format {
        /// The model's sample rate.
        sample_rate: usize,
        /// The model's step in samples.
        hop: usize,
    },
    /// tract could not build the network from the model.
    #[error("its neural network could not be set up ({0})")]
    Network(String),
    /// Loading panicked.
    #[error("it crashed while loading ({0})")]
    Crashed(String),
    /// The thread that loads it could not be started.
    #[error("the thread that loads it could not be started ({0})")]
    Thread(String),
    /// A frame failed while it was running.
    #[error("it stopped working while running ({0})")]
    Runtime(String),
    /// It cannot keep up: cleaning a 10 ms frame takes this many milliseconds on average.
    #[error("this computer takes {ms} ms to clean each 10 ms of sound, too slow to keep up")]
    TooSlow {
        /// The average time a frame took.
        ms: u32,
    },
    /// It did not answer for this many milliseconds (a frame stuck on its thread).
    #[error("it did not answer for {ms} ms")]
    Stalled {
        /// How long it was waited for.
        ms: u32,
    },
    /// It produced NaN or infinite samples several frames in a row.
    #[error("it produced broken audio")]
    BrokenOutput,
}

/// A second-order high-pass (`createHighPass` of the original's worklet).
#[derive(Debug, Clone, Copy)]
struct HighPass {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl HighPass {
    fn new(cutoff_hz: f32, rate: f32) -> Self {
        let omega = 2.0 * std::f32::consts::PI * cutoff_hz / rate;
        let alpha = omega.sin() / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let cos = omega.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 + cos) / 2.0 / a0,
            b1: -(1.0 + cos) / a0,
            b2: (1.0 + cos) / 2.0 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    fn process(&mut self, sample: f32) -> f32 {
        let filtered = self.b0 * sample + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = sample;
        self.y2 = self.y1;
        self.y1 = filtered;
        filtered
    }
}

/// A running DeepFilterNet3 instance for `channels` interleaved channels of 48 kHz, 10 ms
/// frames.
pub struct DeepFilter {
    model: DfTract,
    channels: usize,
    high_pass: Vec<HighPass>,
    /// Planar scratch, `channels` × [`FRAME_LEN`].
    input: Vec<f32>,
    output: Vec<f32>,
    non_finite: u32,
    took: Duration,
    warm_up: WarmUp,
}

/// How often the warm-up of a [`DeepFilter`] ran each of its networks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WarmUp {
    /// Frames of the warm-up signal.
    pub frames: u32,
    /// Runs of the encoder (every frame with sound).
    pub encoder: u32,
    /// Runs of the first stage, the gain decoder.
    pub gains: u32,
    /// Runs of the second stage, the deep-filter decoder.
    pub deep_filter: u32,
}

impl WarmUp {
    fn done(&self) -> bool {
        self.encoder.min(self.gains).min(self.deep_filter) >= WARM_UP_RUNS
    }
}

impl DeepFilter {
    /// Loads the model compiled into the binary. Takes a few hundred milliseconds: not for
    /// a device callback or the engine's frame loop ([`DenoiseProcessor`] loads and runs it
    /// on a thread of its own). The instance stays on the thread that made it (tract's
    /// model state is not `Send`).
    ///
    /// [`DenoiseProcessor`]: crate::denoise::DenoiseProcessor
    ///
    /// # Errors
    ///
    /// Why it cannot run; see [`DeepFilterError`].
    pub fn new(channels: u8) -> Result<Self, DeepFilterError> {
        Self::with_model(df::tract::DEFAULT_MODEL, channels)
    }

    /// The model compiled into the binary: DeepFilterNet3's ONNX archive (`.tar.gz`).
    pub fn model() -> &'static [u8] {
        df::tract::DEFAULT_MODEL
    }

    /// Loads DeepFilterNet from the model archive `model` (a `.tar.gz` of DeepFilterNet's
    /// ONNX export).
    ///
    /// # Errors
    ///
    /// Why it cannot run; see [`DeepFilterError`].
    pub fn with_model(model: &'static [u8], channels: u8) -> Result<Self, DeepFilterError> {
        let started = Instant::now();
        let mut filter = Self::cold(model, channels)?;
        filter.warm_up()?;
        filter.took = started.elapsed();
        Ok(filter)
    }

    /// Loaded, not warmed up.
    fn cold(model: &'static [u8], channels: u8) -> Result<Self, DeepFilterError> {
        let channels = usize::from(channels.max(1));
        let loaded = catch_unwind(AssertUnwindSafe(|| load(model, channels)))
            .map_err(|panic| DeepFilterError::Crashed(panic_message(panic.as_ref())))??;
        Ok(Self {
            model: loaded,
            channels,
            high_pass: vec![HighPass::new(HIGH_PASS_HZ, SAMPLE_RATE as f32); channels],
            input: vec![0.0; channels * FRAME_LEN],
            output: vec![0.0; channels * FRAME_LEN],
            non_finite: 0,
            took: Duration::ZERO,
            warm_up: WarmUp::default(),
        })
    }

    /// Runs frames of a noisy tone through [`Self::process`], the path every real frame
    /// takes, until each network has run [`WARM_UP_RUNS`] times, then puts the stream back
    /// as it was, so the call starts from a clean state with everything tract prepares on
    /// a first run ready. On the thread that will process the call's frames: part of what
    /// tract prepares is kept per thread.
    fn warm_up(&mut self) -> Result<(), DeepFilterError> {
        let fresh = self.model.stream();
        let mut frame = vec![0.0; self.channels * FRAME_LEN];
        let mut seed = 0x0df3_u64;
        let mut warm_up = WarmUp::default();
        for index in 0..MAX_WARM_UP_FRAMES {
            if warm_up.done() {
                break;
            }
            for (n, sample) in frame.iter_mut().enumerate() {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let noise = ((seed >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0) * 0.02;
                let t = (index * FRAME_LEN + n / self.channels) as f32 / SAMPLE_RATE as f32;
                *sample = noise + 0.05 * (std::f32::consts::TAU * 300.0 * t).sin();
            }
            let lsnr = self.process_frame(&mut frame)?;
            let (gains, _, deep_filter) = self.model.apply_stages(lsnr);
            warm_up.frames += 1;
            warm_up.encoder += 1;
            warm_up.gains += u32::from(gains);
            warm_up.deep_filter += u32::from(deep_filter);
        }
        self.model.set_stream(fresh);
        self.high_pass = vec![HighPass::new(HIGH_PASS_HZ, SAMPLE_RATE as f32); self.channels];
        self.non_finite = 0;
        self.warm_up = warm_up;
        Ok(())
    }

    /// How long [`Self::new`] took, warm-up included.
    pub fn load_time(&self) -> Duration {
        self.took
    }

    /// What the warm-up ran.
    pub fn warm_up_runs(&self) -> WarmUp {
        self.warm_up
    }

    /// How many 10 ms frames the output lags behind the input: the model's lookahead plus
    /// the overlap of its short-time Fourier transform (30 ms for DeepFilterNet3).
    pub fn delay_frames(&self) -> usize {
        let model = &self.model;
        model.lookahead + (model.fft_size - model.hop_size).div_ceil(model.hop_size)
    }

    /// Channels this instance was made for.
    pub fn channels(&self) -> u8 {
        self.channels as u8
    }

    /// Denoises one 10 ms frame of interleaved float samples (`-1.0..1.0`) in place. A
    /// buffer of another size is left as it is.
    ///
    /// # Errors
    ///
    /// [`DeepFilterError::Runtime`] when the network fails, [`DeepFilterError::BrokenOutput`]
    /// after [`MAX_NON_FINITE_FRAMES`] frames of NaN or infinite output in a row. The frame
    /// is left as it was (or silenced, for broken output); the caller should stop using
    /// this instance.
    pub fn process(&mut self, samples: &mut [f32]) -> Result<(), DeepFilterError> {
        if samples.len() != FRAME_LEN * self.channels {
            return Ok(());
        }
        self.process_frame(samples).map(|_lsnr| ())
    }

    /// [`Self::process`] on a buffer of the right size; the frame's local SNR.
    fn process_frame(&mut self, samples: &mut [f32]) -> Result<f32, DeepFilterError> {
        let channels = self.channels;
        for (channel, high_pass) in self.high_pass.iter_mut().enumerate() {
            let lane = samples.iter().skip(channel).step_by(channels);
            let planar = &mut self.input[channel * FRAME_LEN..(channel + 1) * FRAME_LEN];
            for (slot, &sample) in planar.iter_mut().zip(lane) {
                let sample = if sample.is_finite() { sample } else { 0.0 };
                *slot = high_pass.process(sample) * INPUT_GAIN;
            }
        }
        let lsnr = self.run()?;
        let finite = self.output.iter().all(|sample| sample.is_finite());
        if finite {
            self.non_finite = 0;
        } else {
            self.non_finite += 1;
        }
        for channel in 0..channels {
            let planar = &self.output[channel * FRAME_LEN..(channel + 1) * FRAME_LEN];
            let lane = samples.iter_mut().skip(channel).step_by(channels);
            for (sample, &denoised) in lane.zip(planar) {
                *sample = if finite { denoised * OUTPUT_GAIN } else { 0.0 };
            }
        }
        if self.non_finite >= MAX_NON_FINITE_FRAMES {
            return Err(DeepFilterError::BrokenOutput);
        }
        Ok(lsnr)
    }

    /// Runs the network on `input` into `output`; the frame's local SNR.
    fn run(&mut self) -> Result<f32, DeepFilterError> {
        let shape = (self.channels, FRAME_LEN);
        let noisy = ArrayView2::from_shape(shape, &self.input)
            .map_err(|error| DeepFilterError::Runtime(error.to_string()))?;
        let enhanced = ArrayViewMut2::from_shape(shape, &mut self.output)
            .map_err(|error| DeepFilterError::Runtime(error.to_string()))?;
        let model = &mut self.model;
        match catch_unwind(AssertUnwindSafe(|| model.process(noisy, enhanced))) {
            Ok(Ok(lsnr)) => Ok(lsnr),
            Ok(Err(error)) => Err(DeepFilterError::Runtime(format!("{error:#}"))),
            Err(panic) => Err(DeepFilterError::Runtime(panic_message(panic.as_ref()))),
        }
    }
}

impl std::fmt::Debug for DeepFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeepFilter")
            .field("channels", &self.channels)
            .field("took", &self.took)
            .finish_non_exhaustive()
    }
}

fn load(model: &'static [u8], channels: usize) -> Result<DfTract, DeepFilterError> {
    let params = DfParams::from_bytes(model)
        .map_err(|error| DeepFilterError::Model(format!("{error:#}")))?;
    let runtime = RuntimeParams::default_with_ch(channels)
        .with_atten_lim(ATTEN_LIM_DB)
        .with_thresholds(MIN_DB_THRESH, MAX_DB_ERB_THRESH, MAX_DB_DF_THRESH);
    let model = DfTract::new(params, &runtime)
        .map_err(|error| DeepFilterError::Network(format!("{error:#}")))?;
    if model.sr != SAMPLE_RATE as usize || model.hop_size != FRAME_LEN {
        return Err(DeepFilterError::Format {
            sample_rate: model.sr,
            hop: model.hop_size,
        });
    }
    Ok(model)
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "no message".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: &mut u64, len: usize) -> Vec<f32> {
        (0..len)
            .map(|_| {
                *seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                ((*seed >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0) * 0.03
            })
            .collect()
    }

    /// #910: the original's warm-up, silent frames, runs none of the networks: libDF returns
    /// before them for silence. So it left the whole first run to the first frame of sound.
    #[test]
    fn silence_runs_no_network() {
        let mut filter = DeepFilter::cold(DeepFilter::model(), 1).expect("loads");
        for _ in 0..8 {
            let mut frame = vec![0.0; FRAME_LEN];
            // -15 is the value libDF returns when it skips the networks.
            assert_eq!(filter.process_frame(&mut frame).expect("runs"), -15.0);
        }
    }

    /// #910: the warm-up leaves nothing behind: a warmed-up instance cleans a call exactly
    /// as a cold one does.
    #[test]
    fn the_warm_up_leaves_no_trace_in_the_stream() {
        let mut cold = DeepFilter::cold(DeepFilter::model(), 1).expect("loads");
        let mut warm = DeepFilter::new(1).expect("loads");
        assert!(warm.warm_up_runs().frames > 0);
        let mut seed = 42;
        for index in 0..60 {
            let input = noise(&mut seed, FRAME_LEN);
            let (mut a, mut b) = (input.clone(), input);
            cold.process(&mut a).expect("runs");
            warm.process(&mut b).expect("runs");
            let worst = a
                .iter()
                .zip(&b)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            assert!(worst < 1e-5, "frame {index} differs by {worst}");
        }
    }
}
