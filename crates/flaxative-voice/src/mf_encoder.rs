//! H.264 from a GPU's MediaFoundation encoder transform for the screen share's pre-encoded
//! path (Screen share 19, #229; rebuilt for #888). Windows only, feature `mf-encoder`.
//!
//! The transform itself is `flaxative_mf::Encoder` (its own thread, COM and MediaFoundation owned
//! there, asynchronous events, a D3D11 device where the transform takes one, bounded waits).
//! This adapter makes it a `UnitEncoder`: frames to NV12, outputs to Annex B access units with
//! their parameter sets on keyframes, and the rate: WebRTC's target bitrate scaled for the
//! frame rate actually delivered (the lower of WebRTC's and the one measured from the frames'
//! timestamps), since the transform's own frame rate is fixed when it opens
//! (`flaxative_mf::rate::encoder_bitrate`).

use std::sync::Arc;
use std::time::Duration;

use flaxative_mf::rate::FrameRateMeter;
use flaxative_mf::{Encoder, EncoderSpec, Output, Settings};
use flaxative_video::VideoFrame;

pub use crate::rtc::pre_encoded::{EncodedUnit, EncoderConfig};
use crate::rtc::pre_encoded::{
    EncoderStep, UnitEncoder, nal_types, nv12_from, to_annex_b, with_parameter_sets,
};

/// The H.264 IDR slice NAL unit type.
const NAL_IDR: u8 = 5;

/// How long one frame waits for what the transform gives back: about a frame interval, so the
/// share's thread keeps up at the share's frame rate (a unit that comes later goes out with
/// the next frame).
fn output_wait(fps: u32) -> Duration {
    Duration::from_micros(1_000_000 / u64::from(fps.max(1)))
        .clamp(Duration::from_millis(4), Duration::from_millis(34))
}

/// How long the end of a self-test waits for the last units.
const DRAIN_WAIT: Duration = Duration::from_millis(300);

/// One transform, opened for one frame size.
pub(crate) struct MfUnitEncoder {
    encoder: Encoder,
    config: EncoderConfig,
    meter: FrameRateMeter,
    /// WebRTC's target and frame rate.
    target_bps: u32,
    requested_fps: f64,
    /// The frame rate last given to the transform's rate arithmetic.
    applied_fps: f64,
}

impl MfUnitEncoder {
    pub(crate) fn open(spec: &EncoderSpec, config: EncoderConfig) -> Result<Self, String> {
        let settings = Settings {
            width: config.width,
            height: config.height,
            fps: config.fps,
            bitrate_bps: config.bitrate_bps,
        };
        let encoder = Encoder::open(spec, settings).map_err(|error| error.to_string())?;
        Ok(Self {
            encoder,
            config,
            meter: FrameRateMeter::default(),
            target_bps: config.bitrate_bps,
            requested_fps: f64::from(config.fps),
            applied_fps: f64::from(config.fps),
        })
    }

    /// The frame rate the rate arithmetic uses now.
    fn effective_fps(&self) -> f64 {
        let measured = self.meter.fps().unwrap_or(f64::INFINITY);
        self.requested_fps.min(measured)
    }

    fn apply_rates(&mut self) -> Result<(), String> {
        let fps = self.effective_fps();
        self.applied_fps = fps;
        self.encoder
            .set_rates(self.target_bps, fps)
            .map_err(|error| error.to_string())
    }

    fn unit(&self, output: Output) -> Option<EncodedUnit> {
        let data = to_annex_b(output.data);
        if data.is_empty() {
            return None;
        }
        let keyframe = output.clean_point || nal_types(&data).contains(&NAL_IDR);
        let header = to_annex_b(output.header);
        Some(EncodedUnit {
            data: with_parameter_sets(data, keyframe, &header),
            keyframe,
            timestamp_us: output.time_hns / 10,
            width: self.config.width,
            height: self.config.height,
        })
    }
}

impl UnitEncoder for MfUnitEncoder {
    fn encode(&mut self, frame: &VideoFrame, keyframe: bool) -> Result<Vec<EncodedUnit>, String> {
        let nv12 = nv12_from(frame, self.config.width, self.config.height)
            .ok_or_else(|| "the frame cannot be encoded at the encoder's size".to_owned())?;
        self.meter.frame(frame.timestamp_us);
        // The measured rate moved by a tenth: the transform's bitrate follows (the transform
        // ignores changes too small to matter, `flaxative_mf::rate::worth_changing`).
        let fps = self.effective_fps();
        if (fps - self.applied_fps).abs() * 10.0 > self.applied_fps {
            self.apply_rates()?;
        }
        let outputs = self
            .encoder
            .encode(
                nv12,
                frame.timestamp_us.saturating_mul(10),
                keyframe,
                output_wait(self.config.fps),
            )
            .map_err(|error| error.to_string())?;
        Ok(outputs
            .into_iter()
            .filter_map(|output| self.unit(output))
            .collect())
    }

    fn set_rate(&mut self, bitrate_bps: u32, fps: u32) -> Result<(), String> {
        self.target_bps = bitrate_bps;
        self.requested_fps = f64::from(fps.max(1));
        self.apply_rates()
    }

    fn describe(&self) -> String {
        let info = self.encoder.info();
        let mut parts = vec![
            if info.asynchronous {
                "asynchronous"
            } else {
                "synchronous"
            }
            .to_owned(),
            if info.d3d11 {
                "D3D11 input"
            } else {
                "system memory input"
            }
            .to_owned(),
        ];
        if !info.refused.is_empty() {
            parts.push(format!("refused: {}", info.refused.join(", ")));
        }
        parts.join(", ")
    }

    fn drain(&mut self) -> Result<Vec<EncodedUnit>, String> {
        let outputs = self
            .encoder
            .collect(DRAIN_WAIT)
            .map_err(|error| error.to_string())?;
        Ok(outputs
            .into_iter()
            .filter_map(|output| self.unit(output))
            .collect())
    }
}

/// The encoder step of the transform `spec` on the GPU `gpu_id` (`gpu_name` for the label).
pub(crate) fn step(spec: EncoderSpec, gpu_id: &str, gpu_name: &str) -> EncoderStep {
    let label = format!("{} on {gpu_name}", spec.name);
    let key = format!("{gpu_id}/{}", spec.name);
    EncoderStep {
        key,
        label,
        factory: Arc::new(move |config| {
            MfUnitEncoder::open(&spec, config)
                .map(|encoder| Box::new(encoder) as Box<dyn UnitEncoder>)
        }),
    }
}

/// FFmpeg's software H.264 decoder, for the self-test.
pub(crate) fn decoder() -> crate::selftest::Decoder {
    Arc::new(|units: &[&[u8]]| {
        flaxative_media_playback::h264::decode_annex_b(units).map_err(|error| error.to_string())
    })
}
