//! What an H.264 encoder transform is told, and when (#888).
//!
//! Sources (Microsoft's documentation, read 2026-11-20):
//!
//! - H.264 Video Encoder, <https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder>:
//!   codec properties before `SetOutputType`; the output type before the input type;
//!   `MF_MT_AVG_BITRATE` greater than zero; "In Windows 8, you can set the average bit rate
//!   during encoding" (`CODECAPI_AVEncCommonMeanBitRate`, which overrides `MF_MT_AVG_BITRATE`).
//! - `AVEncCommonMeanBitRate`: bits per second, `VT_UI4`
//!   (<https://learn.microsoft.com/en-us/windows/win32/codecapi/avenccommonmeanbitrate-property>).
//! - `AVEncCommonRateControlMode`: `VT_UI4`, CBR = 0
//!   (<https://learn.microsoft.com/en-us/windows/win32/api/codecapi/ne-codecapi-eavenccommonratecontrolmode>).
//! - `CODECAPI_AVLowLatencyMode`: `VT_BOOL`, "one input sample shall produce one output
//!   sample" (<https://learn.microsoft.com/en-us/windows/win32/medfound/codecapi-avlowlatencymode>).
//! - `CODECAPI_AVEncVideoForceKeyFrame`: `VT_UI4`, applies to the next frame given to
//!   `ProcessInput` (<https://learn.microsoft.com/en-us/windows/win32/medfound/codecapi-avencvideoforcekeyframe>).
//! - `AVEncCommonBufferSize`: bytes, `VT_UI4`
//!   (<https://learn.microsoft.com/en-us/windows/win32/codecapi/avenccommonbuffersize-property>).
//! - Encoders take no new input type mid-stream ("Encoders should only accept an input type
//!   that matches the currently configured output type",
//!   <https://learn.microsoft.com/en-us/windows/win32/medfound/handling-stream-changes>), so the
//!   frame rate is configured once; a different frame rate is answered by scaling the bitrate,
//!   as Chromium's MediaFoundation encoder does (`AdjustBitrateToFrameRate`, crbug 1295815).
//!
//! The rest is chosen for real-time screen share: CBR (WebRTC's bandwidth estimate needs an
//! encoder that produces what it is allotted, no more), no B-frames, one temporal layer said
//! explicitly (Intel's drivers want it said, per Chromium), the "display remoting" scenario,
//! a long GOP because keyframes come on request. No QP bounds: a maximum QP makes a CBR
//! encoder overshoot its rate on hard content, which is worse for a congested link than a
//! softer picture; the self-test measures the picture instead.

/// The encoder's own keyframe interval, seconds of frames: keyframes come when WebRTC asks
/// (a viewer's PLI or FIR), this only bounds how long a lost request leaves a viewer blind.
pub const GOP_SECONDS: u32 = 60;

/// The rate control buffer (`AVEncCommonBufferSize`), in milliseconds of the target bitrate:
/// how far one frame may exceed its share of the rate. Half a second, a low-delay buffer.
pub const BUFFER_MS: u32 = 500;

/// The bitrate is never scaled by more than this for a frame rate below the configured one.
pub const MAX_FPS_SCALE: u32 = 8;

/// `eAVEncCommonRateControlMode_CBR`.
pub const RATE_CONTROL_CBR: u32 = 0;
/// `eAVScenarioInfo_DisplayRemoting`.
pub const SCENARIO_DISPLAY_REMOTING: u32 = 1;

/// An `ICodecAPI` property this crate sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Property {
    RateControlMode,
    MeanBitRate,
    MaxBitRate,
    BufferSize,
    LowLatency,
    GopSize,
    BFrames,
    TemporalLayers,
    Scenario,
    ForceKeyFrame,
}

impl Property {
    /// The name in the log and the diagnostic.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Property::RateControlMode => "rate control mode",
            Property::MeanBitRate => "mean bitrate",
            Property::MaxBitRate => "max bitrate",
            Property::BufferSize => "buffer size",
            Property::LowLatency => "low latency",
            Property::GopSize => "GOP size",
            Property::BFrames => "B-frames",
            Property::TemporalLayers => "temporal layers",
            Property::Scenario => "scenario",
            Property::ForceKeyFrame => "force keyframe",
        }
    }
}

/// A property value: `VT_UI4` or `VT_BOOL`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    U32(u32),
    Bool(bool),
}

/// One property to set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setting {
    pub property: Property,
    pub value: Value,
    /// The transform is unusable when it refuses this one (rate control and bitrate: without
    /// them the stream is not what WebRTC asked for). Others are logged and reported.
    pub required: bool,
}

const fn setting(property: Property, value: Value, required: bool) -> Setting {
    Setting {
        property,
        value,
        required,
    }
}

/// The rate control buffer for `bitrate_bps`, bytes.
#[must_use]
pub fn buffer_bytes(bitrate_bps: u32) -> u32 {
    let bytes = u64::from(bitrate_bps) * u64::from(BUFFER_MS) / 8 / 1000;
    u32::try_from(bytes).unwrap_or(u32::MAX).max(1)
}

/// The keyframe interval for `fps`, frames.
#[must_use]
pub fn gop_frames(fps: u32) -> u32 {
    fps.max(1).saturating_mul(GOP_SECONDS)
}

/// The properties set once, before the output type: in this order.
#[must_use]
pub fn initial_settings(fps: u32, bitrate_bps: u32) -> Vec<Setting> {
    vec![
        setting(
            Property::RateControlMode,
            Value::U32(RATE_CONTROL_CBR),
            true,
        ),
        setting(Property::MeanBitRate, Value::U32(bitrate_bps), true),
        setting(Property::MaxBitRate, Value::U32(bitrate_bps), false),
        setting(
            Property::BufferSize,
            Value::U32(buffer_bytes(bitrate_bps)),
            false,
        ),
        setting(Property::LowLatency, Value::Bool(true), false),
        setting(Property::GopSize, Value::U32(gop_frames(fps)), false),
        setting(Property::BFrames, Value::U32(0), false),
        setting(Property::TemporalLayers, Value::U32(1), false),
        setting(
            Property::Scenario,
            Value::U32(SCENARIO_DISPLAY_REMOTING),
            false,
        ),
    ]
}

/// The bitrate to give a transform configured at `configured_fps` so that frames arriving at
/// `actual_fps` produce `target_bps`: the transform budgets `bitrate / configured_fps` per
/// frame whatever the timestamps say (its frame rate is fixed, see the module), so fewer
/// frames than configured would undershoot the target in proportion — a blocky picture at a
/// fraction of the rate (#888). Scaled by at most [`MAX_FPS_SCALE`]; never below the target
/// (a faster input than configured is held to the configured rate upstream).
#[must_use]
pub fn encoder_bitrate(target_bps: u32, configured_fps: u32, actual_fps: f64) -> u32 {
    let configured = f64::from(configured_fps.max(1));
    let actual = if actual_fps.is_finite() && actual_fps > 0.0 {
        actual_fps.min(configured)
    } else {
        configured
    };
    let scale = (configured / actual).min(f64::from(MAX_FPS_SCALE));
    let scaled = (f64::from(target_bps) * scale).round();
    if scaled >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        scaled as u32
    }
}

/// The properties set when WebRTC's rate changes (and on nothing else): the scaled bitrate,
/// its ceiling and buffer.
#[must_use]
pub fn rate_settings(target_bps: u32, configured_fps: u32, actual_fps: f64) -> Vec<Setting> {
    let bitrate = encoder_bitrate(target_bps, configured_fps, actual_fps).max(1);
    vec![
        setting(Property::MeanBitRate, Value::U32(bitrate), true),
        setting(Property::MaxBitRate, Value::U32(bitrate), false),
        setting(
            Property::BufferSize,
            Value::U32(buffer_bytes(bitrate)),
            false,
        ),
    ]
}

/// The input's frame rate, measured from frame timestamps over about a second: what
/// [`encoder_bitrate`] scales for. A screen capture delivers frames when the screen changes,
/// so a share configured at 60 fps often runs at less.
#[derive(Clone, Debug, Default)]
pub struct FrameRateMeter {
    /// Timestamps (µs) of the frames of the last second, oldest first.
    times: std::collections::VecDeque<i64>,
}

impl FrameRateMeter {
    /// The window the rate is measured over, µs.
    pub const WINDOW_US: i64 = 1_000_000;

    /// Counts a frame at `timestamp_us`.
    pub fn frame(&mut self, timestamp_us: i64) {
        if self.times.back().is_some_and(|last| timestamp_us < *last) {
            // Time went back (a new capture): start over.
            self.times.clear();
        }
        self.times.push_back(timestamp_us);
        while let (Some(first), Some(last)) = (self.times.front(), self.times.back())
            && last - first > Self::WINDOW_US
        {
            self.times.pop_front();
        }
    }

    /// Frames per second over the window; `None` until half a window of frames is seen.
    #[must_use]
    pub fn fps(&self) -> Option<f64> {
        let (first, last) = (*self.times.front()?, *self.times.back()?);
        let span = last - first;
        if span < Self::WINDOW_US / 2 || self.times.len() < 2 {
            return None;
        }
        Some((self.times.len() - 1) as f64 * 1_000_000.0 / span as f64)
    }
}

/// Whether a new encoder bitrate differs enough from the one in force to be sent (a tenth):
/// rate changes are not free for every driver, and the measured frame rate jitters.
#[must_use]
pub fn worth_changing(current: u32, new: u32) -> bool {
    let (current, new) = (u64::from(current), u64::from(new));
    current.abs_diff(new) * 10 > current
}

/// The property that makes the next input an IDR.
#[must_use]
pub const fn keyframe_setting() -> Setting {
    setting(Property::ForceKeyFrame, Value::U32(1), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bitrate_is_scaled_for_a_lower_frame_rate() {
        // 6 Mbit/s at 60 fps configured, frames at 60: as asked.
        assert_eq!(encoder_bitrate(6_000_000, 60, 60.0), 6_000_000);
        // Frames at 30: the transform budgets per configured frame, so twice the rate.
        assert_eq!(encoder_bitrate(6_000_000, 60, 30.0), 12_000_000);
        assert_eq!(encoder_bitrate(6_000_000, 60, 45.0), 8_000_000);
        // Faster than configured: held at the configured rate, never below the target.
        assert_eq!(encoder_bitrate(6_000_000, 60, 120.0), 6_000_000);
        // A still screen (1 fps): bounded.
        assert_eq!(encoder_bitrate(6_000_000, 60, 1.0), 48_000_000);
        // Nonsense rates are the configured one.
        for fps in [0.0, -3.0, f64::NAN, f64::INFINITY] {
            assert_eq!(encoder_bitrate(2_500_000, 30, fps), 2_500_000, "{fps}");
        }
        assert_eq!(encoder_bitrate(u32::MAX, 60, 1.0), u32::MAX, "saturates");
    }

    #[test]
    fn the_initial_settings_are_cbr_low_latency_without_b_frames() {
        let settings = initial_settings(60, 6_000_000);
        let value = |property| {
            settings
                .iter()
                .find(|setting| setting.property == property)
                .map(|setting| setting.value)
        };
        assert_eq!(value(Property::RateControlMode), Some(Value::U32(0)));
        assert_eq!(value(Property::MeanBitRate), Some(Value::U32(6_000_000)));
        assert_eq!(value(Property::MaxBitRate), Some(Value::U32(6_000_000)));
        // Half a second of 6 Mbit/s, in bytes.
        assert_eq!(value(Property::BufferSize), Some(Value::U32(375_000)));
        assert_eq!(value(Property::LowLatency), Some(Value::Bool(true)));
        assert_eq!(value(Property::GopSize), Some(Value::U32(3600)));
        assert_eq!(value(Property::BFrames), Some(Value::U32(0)));
        assert_eq!(value(Property::TemporalLayers), Some(Value::U32(1)));
        // Rate control first (Microsoft: before the output type; some drivers read the mode
        // when the bitrate is set).
        assert_eq!(settings[0].property, Property::RateControlMode);
        let required: Vec<Property> = settings
            .iter()
            .filter(|setting| setting.required)
            .map(|setting| setting.property)
            .collect();
        assert_eq!(required, [Property::RateControlMode, Property::MeanBitRate]);
    }

    #[test]
    fn rate_changes_set_the_scaled_bitrate_and_its_buffer() {
        let settings = rate_settings(3_000_000, 60, 30.0);
        assert_eq!(
            settings
                .iter()
                .map(|setting| (setting.property, setting.value))
                .collect::<Vec<_>>(),
            [
                (Property::MeanBitRate, Value::U32(6_000_000)),
                (Property::MaxBitRate, Value::U32(6_000_000)),
                (Property::BufferSize, Value::U32(375_000)),
            ]
        );
        // A paused layer (0) is never sent to a transform as 0.
        assert_eq!(rate_settings(0, 60, 60.0)[0].value, Value::U32(1));
        assert_eq!(keyframe_setting().value, Value::U32(1));
        assert_eq!(buffer_bytes(0), 1);
        assert_eq!(gop_frames(0), 60);
    }

    #[test]
    fn the_meter_measures_the_input_rate() {
        let mut meter = FrameRateMeter::default();
        assert_eq!(meter.fps(), None);
        // 60 fps for 2 s.
        for n in 0..120 {
            meter.frame(n * 1_000_000 / 60);
        }
        let fps = meter.fps().unwrap();
        assert!((fps - 60.0).abs() < 1.0, "{fps}");
        // Then 20 fps for 2 s: the window forgets the 60.
        let start = 2_000_000;
        for n in 0..40 {
            meter.frame(start + n * 50_000);
        }
        let fps = meter.fps().unwrap();
        assert!((fps - 20.0).abs() < 1.0, "{fps}");
        // Time going back starts over.
        meter.frame(0);
        assert_eq!(meter.fps(), None);
    }

    #[test]
    fn only_changes_of_a_tenth_are_sent() {
        assert!(!worth_changing(6_000_000, 6_500_000));
        assert!(worth_changing(6_000_000, 6_700_000));
        assert!(worth_changing(6_000_000, 5_000_000));
        assert!(worth_changing(0, 1));
    }
}
