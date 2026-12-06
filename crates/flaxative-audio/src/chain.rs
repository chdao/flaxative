//! The microphone chain: [processor](CaptureProcessor) → noise suppression → gate → input
//! volume → soft clip → level meter (Voice spec §6; the order of the original's
//! `VoiceInputGraph`, behind the processing `getUserMedia` applies to the microphone track).

use crate::denoise::{DenoiseProcessor, DenoiseStatus, Denoiser};
use crate::frame::{FRAME_LEN, Frame, to_f32, to_i16};
use crate::gain;
use crate::gate::{Gate, GateConfig, GateLevel};
use crate::level;
use crate::softclip::soft_clip;

/// Settings of a [`CaptureChain`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChainConfig {
    /// Noise suppression backend.
    pub denoise: Denoiser,
    /// The voice-activity gate, or `None` for none (push-to-talk, studio mode). Ignored for
    /// stereo capture, which the original never gates.
    pub gate: Option<GateConfig>,
    /// Microphone volume, 0–200 %, applied after the gate so the gate judges the signal as
    /// captured.
    pub input_volume_percent: f32,
    /// Whether the microphone is captured in stereo (frames have two channels).
    pub stereo: bool,
}

impl Default for ChainConfig {
    /// The original's defaults: RNNoise, automatic gate, 100 %, mono.
    fn default() -> Self {
        Self {
            denoise: Denoiser::default(),
            gate: Some(GateConfig::default()),
            input_volume_percent: 100.0,
            stereo: false,
        }
    }
}

/// A stage that runs on each captured frame before the rest of the chain: WebRTC's audio
/// processing (automatic gain control), which this crate does not have (Voice spec §12 Q3) and
/// the application injects. It is where the original's browser applies it: `getUserMedia`
/// processes the microphone track before the original's own graph sees it, so the noise
/// suppressor, the gate and the meter all work on the levelled signal.
///
/// `samples` is one frame in its captured shape, interleaved with `channels` channels; the
/// processor changes it in place and leaves a frame it cannot process as it is. Runs on the
/// engine's worker thread, never in a device callback.
pub trait CaptureProcessor: Send + std::fmt::Debug {
    /// Process one frame in place.
    fn process(&mut self, samples: &mut [i16], channels: u8);
}

/// What the chain measured for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChainOutput {
    /// RMS level of the processed frame (0.0–1.0), for the input meter and the local
    /// speaking indicator.
    pub rms: f32,
    /// Whether the gate let the frame through; always `true` without a gate.
    pub gate_open: bool,
    /// What the gate compared in this frame, and with which threshold; `None` without a
    /// gate (push-to-talk, studio mode, stereo).
    pub gate: Option<GateLevel>,
}

/// Processes microphone frames in place, one 10 ms [`Frame`] at a time.
///
/// Resampling to 48 kHz happens before the chain ([`Resampler`](crate::Resampler)); gain
/// control is the injected [`CaptureProcessor`], and echo cancellation is not part of this
/// crate (Voice spec §12 Q3).
#[derive(Debug)]
pub struct CaptureChain {
    config: ChainConfig,
    processor: Option<Box<dyn CaptureProcessor>>,
    denoise: DenoiseProcessor,
    gate: Option<Gate>,
    gain: f32,
    scratch: Vec<f32>,
}

fn channels_of(config: &ChainConfig) -> u8 {
    if config.stereo { 2 } else { 1 }
}

fn gate_of(config: &ChainConfig) -> Option<GateConfig> {
    if config.stereo { None } else { config.gate }
}

impl CaptureChain {
    /// A chain with the given settings.
    pub fn new(config: ChainConfig) -> Self {
        Self {
            config,
            processor: None,
            denoise: DenoiseProcessor::new(config.denoise, channels_of(&config)),
            gate: gate_of(&config).map(Gate::new),
            gain: gain::percent(config.input_volume_percent),
            scratch: Vec::with_capacity(FRAME_LEN * 2),
        }
    }

    /// The current settings.
    pub fn config(&self) -> ChainConfig {
        self.config
    }

    /// Change the settings between frames. Only the stages whose settings changed are
    /// rebuilt: moving the volume or the sensitivity slider keeps the gate's measured noise
    /// floor and the noise suppressor's state.
    pub fn set_config(&mut self, config: ChainConfig) {
        if config.denoise != self.config.denoise || config.stereo != self.config.stereo {
            self.denoise = DenoiseProcessor::new(config.denoise, channels_of(&config));
        }
        match (&mut self.gate, gate_of(&config)) {
            (Some(gate), Some(gate_config)) => gate.set_config(gate_config),
            (gate, gate_config) => *gate = gate_config.map(Gate::new),
        }
        self.gain = gain::percent(config.input_volume_percent);
        self.config = config;
    }

    /// What the noise suppression does ([`DenoiseStatus`]), once after each change: the first
    /// time after the chain is made or its backend changes, then when DeepFilterNet has
    /// loaded, could not, or stopped. `None` while nothing changed.
    pub fn take_denoise_status(&mut self) -> Option<DenoiseStatus> {
        self.denoise.take_status()
    }

    /// Frames DeepFilterNet did not process in time (they went out unprocessed, in order),
    /// since it started ([`DenoiseProcessor::late_frames`]).
    pub fn denoise_late_frames(&self) -> u64 {
        self.denoise.late_frames()
    }

    /// Put `processor` in front of the chain (or with `None` take it away), from the next
    /// frame on. Settings changes keep it.
    pub fn set_processor(&mut self, processor: Option<Box<dyn CaptureProcessor>>) {
        self.processor = processor;
    }

    /// Process one microphone frame in place. Does not allocate for well-formed frames.
    ///
    /// A frame whose shape does not match the settings (wrong channel count, not 10 ms) is
    /// still scaled, clipped and metered, but skips the stages that need the exact shape.
    pub fn process(&mut self, frame: &mut Frame) -> ChainOutput {
        if let Some(processor) = &mut self.processor {
            processor.process(&mut frame.samples, frame.channels);
        }
        self.scratch.clear();
        self.scratch
            .extend(frame.samples.iter().copied().map(to_f32));

        if frame.channels == channels_of(&self.config) {
            self.denoise.process(&mut self.scratch);
        }
        let (gate_open, gate) = match &mut self.gate {
            Some(gate) if frame.channels == 1 => {
                let status = gate.process(&mut self.scratch);
                let level = GateLevel {
                    level_rms: status.level_rms,
                    threshold_rms: status.threshold_rms,
                };
                (status.open, Some(level))
            }
            _ => (true, None),
        };
        if self.gain != 1.0 {
            for sample in &mut self.scratch {
                *sample *= self.gain;
            }
        }
        soft_clip(&mut self.scratch);

        for (out, &sample) in frame.samples.iter_mut().zip(&self.scratch) {
            *out = to_i16(sample);
        }
        ChainOutput {
            rms: level::rms(&frame.samples),
            gate_open,
            gate,
        }
    }
}
