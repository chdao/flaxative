//! How a screen share is captured and encoded (spec §3.3, §6.3 "Encode parameters"), and
//! the stream settings menu (§10), from the [`VideoSettings`], the
//! [`QualityEntitlement`] and what this build encodes. Ported from the original's
//! `ScreenShareOptions.ts` and `StreamSettingsMenuContentStateMachine.ts`, for a screen or
//! window share (the original's `display` and `app` contexts) and for a capture device (its
//! `device` context, [`ShareContext::Device`], Capture card spec §4.1 and §4.4).
//!
//! - Presets are pixel budgets: a larger source is scaled into the budget, aspect kept, even
//!   sides; a smaller one keeps its size and takes the bitrate of the rung its pixels reach.
//! - Frame rate: stored 15–120, effective 60, 30 or 15.
//! - Modes: "Screen share" 1080p30, "Gaming" 1440p60; without the entitlement both 720p30,
//!   and the custom mode only 480p or 720p at up to 30 FPS.
//! - Bitrate: `max(floor of the table, 0.02 × pixels × fps)`, both scaled by
//!   `ceiling / 9 Mbit/s` when the ceiling is higher, cut at the ceiling; the user's own
//!   bitrate replaces it, with the entitlement only.
//! - Degradation: the source rung, a text or detail hint, or under 500 kbit/s keep the
//!   resolution; otherwise the frame rate. Hints: "Screen share" text, "Gaming" motion (which
//!   applies to device shares only), custom the setting.
//! - `L1T3` (or `L1T1` for "single layer") for AV1 and VP9, nothing for the others; with
//!   the "SVC mode" automatic, `L1T1` when the codec is encoded in hardware (#1163: the
//!   hardware AV1 encoder, NVENC, takes one layer only).
//! - H.264 without a hardware encoder is held to 720p30.
//! - A device share: "Screen share" counts as "Gaming" and "Source" as 1440p (720p without
//!   the entitlement); it is `motion` (published from a source that is not a screencast)
//!   unless the custom hint is "Text" or "Detail", and always `Balanced`; once the device
//!   reported the rate it delivers ([`CaptureEvent::DeviceMode`]), a lower rate is the
//!   stream's, and its bitrate is computed for it.
//!
//! [`CaptureEvent::DeviceMode`]: crate::voice::CaptureEvent::DeviceMode
//!
//! One difference: the capture reports the size of the frames it delivers, already scaled
//! into the [`capture_target`] box, not the size of the source. A frame that fills the box
//! on one side is taken to come from a source at least as large as the target and keeps the
//! preset's bitrate rung; only a frame smaller than the box on both sides is "a smaller
//! source".

use std::fmt;

use flaxative_i18n::{msg, t};

use crate::app::App;
use crate::machine::MachineVoice;
use crate::voice::Voice;
use crate::voice::port::{
    CaptureTarget, CodecCap, Degradation, EncodeParams, EncoderBackend, SourceChoice, VideoCodec,
};
use crate::voice::settings::{
    ScreenShareContentHint, ScreenShareEncoderMode, ScreenShareScalabilityMode,
    ScreenshareResolution, StreamingMode, VideoSettings, VoiceSettingChange,
};
use crate::voice::stream::entitlement::{DEFAULT_BITRATE_CEILING, QualityEntitlement, entitlement};

/// The frame rates a share runs at.
pub const FRAME_RATES: [u32; 3] = [15, 30, 60];
/// The most frames per second without the entitlement.
pub const FREE_MAX_FRAME_RATE: u32 = 30;
/// Under this many bits per second a share keeps its resolution and drops frames.
pub const MIN_MAINTAIN_FRAMERATE_BITRATE: u32 = 500_000;

/// Bits per pixel and frame of the bitrate formula.
const BITS_PER_PIXEL_PER_FRAME: f64 = 0.02;

/// The bitrate rungs, smallest first (`BITRATE_RUNGS`).
const RUNGS: [ScreenshareResolution; 6] = [
    ScreenshareResolution::Low240p,
    ScreenshareResolution::Low480p,
    ScreenshareResolution::Medium,
    ScreenshareResolution::High,
    ScreenshareResolution::Ultra,
    ScreenshareResolution::Source,
];

/// The resolutions the menu offers, smallest first (`OFFERED_SCREEN_SHARE_RESOLUTIONS`).
const OFFERED: [ScreenshareResolution; 5] = [
    ScreenshareResolution::Low480p,
    ScreenshareResolution::Medium,
    ScreenshareResolution::High,
    ScreenshareResolution::Ultra,
    ScreenshareResolution::Source,
];

/// What this build can encode and decode, as `flaxative-voice` reported it once
/// ([`VoiceEvent::CodecCapabilities`](crate::voice::VoiceEvent::CodecCapabilities)).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalCodecs {
    pub encode: Vec<CodecCap>,
    pub decode: Vec<VideoCodec>,
}

impl LocalCodecs {
    /// H.264 is encoded in software only (the original's `isH264SoftwareClamped`: no
    /// hardware H.264 profile).
    #[must_use]
    pub fn h264_software_only(&self) -> bool {
        !self
            .encode
            .iter()
            .any(|cap| cap.codec == VideoCodec::H264 && cap.hardware)
    }
}

/// The width and height of a preset's pixel budget (`DIMENSIONS`).
#[must_use]
pub const fn preset_size(resolution: ScreenshareResolution) -> (u32, u32) {
    match resolution {
        ScreenshareResolution::Low240p => (426, 240),
        ScreenshareResolution::Low480p => (854, 480),
        ScreenshareResolution::Medium => (1280, 720),
        ScreenshareResolution::High => (1920, 1080),
        ScreenshareResolution::Ultra => (2560, 1440),
        ScreenshareResolution::Source => (3840, 2160),
    }
}

fn preset_pixels(resolution: ScreenshareResolution) -> u64 {
    let (width, height) = preset_size(resolution);
    u64::from(width) * u64::from(height)
}

fn rung_index(resolution: ScreenshareResolution) -> usize {
    RUNGS
        .iter()
        .position(|rung| *rung == resolution)
        .unwrap_or_default()
}

/// The largest rung whose budget `pixels` reach (`resolveBitrateRungForPixels`).
fn rung_for_pixels(pixels: u64) -> ScreenshareResolution {
    RUNGS
        .iter()
        .copied()
        .take_while(|rung| preset_pixels(*rung) <= pixels)
        .last()
        .unwrap_or(ScreenshareResolution::Low240p)
}

/// The size a share is sent at, and the rung its bitrate is taken from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fit {
    pub width: u32,
    pub height: u32,
    pub rung: ScreenshareResolution,
}

/// `floorToEven`: at least 2.
const fn even(side: u32) -> u32 {
    let side = side & !1;
    if side < 2 { 2 } else { side }
}

/// The size of a share of `source` under the preset `resolution`
/// (`resolveEffectiveScreenShareDimensions`): the preset without a source; the source,
/// evened, when its pixels are within the budget, at the rung they reach; otherwise the
/// source scaled into the budget, aspect kept, even sides, at the preset's rung.
#[must_use]
pub fn fit_to_preset(resolution: ScreenshareResolution, source: Option<(u32, u32)>) -> Fit {
    let (preset_width, preset_height) = preset_size(resolution);
    let Some((width, height)) = source.filter(|(width, height)| *width > 0 && *height > 0) else {
        return Fit {
            width: preset_width,
            height: preset_height,
            rung: resolution,
        };
    };
    let budget = preset_pixels(resolution);
    let pixels = u64::from(width) * u64::from(height);
    if pixels <= budget {
        return Fit {
            width: even(width),
            height: even(height),
            rung: rung_for_pixels(pixels),
        };
    }
    // side × √(budget / pixels), in integers: ⌊√(side² × budget / pixels)⌋.
    let scaled = |side: u32| {
        let side = u128::from(side);
        let root = (side * side * u128::from(budget) / u128::from(pixels)).isqrt();
        even(u32::try_from(root).unwrap_or(u32::MAX))
    };
    Fit {
        width: scaled(width),
        height: scaled(height),
        rung: resolution,
    }
}

/// The frame rate a stored one runs at (`resolveScreenShareFrameRate`): 60 from 60 on, 30
/// from 30 on, otherwise 15.
#[must_use]
pub const fn effective_frame_rate(stored: u8) -> u32 {
    match stored {
        60.. => 60,
        30.. => 30,
        _ => 15,
    }
}

/// Whether the free tier allows this resolution.
fn is_free_resolution(resolution: ScreenshareResolution) -> bool {
    matches!(
        resolution,
        ScreenshareResolution::Low480p | ScreenshareResolution::Medium
    )
}

/// Whether the menu marks this resolution as above the free tier.
fn is_premium_resolution(resolution: ScreenshareResolution) -> bool {
    matches!(
        resolution,
        ScreenshareResolution::High | ScreenshareResolution::Ultra | ScreenshareResolution::Source
    )
}

/// The resolution and frame rate the settings ask for (`resolveEffectiveScreenShareQuality`
/// of a screen): the mode's preset, or the custom values; without the entitlement, at most
/// 720p30 and only 480p or 720p.
#[must_use]
pub fn effective_quality(video: &VideoSettings, entitled: bool) -> (ScreenshareResolution, u32) {
    effective_quality_in(video, entitled, ShareContext::Display)
}

/// What a share captures, for its quality and encoding (the original's
/// `ScreenShareContext`; its `display` and `app` are one here).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShareContext {
    /// A screen or a window.
    #[default]
    Display,
    /// A video capture device (Capture card spec §4.1).
    Device,
}

impl ShareContext {
    /// The context of a share of `source`.
    #[must_use]
    pub const fn of(source: &SourceChoice) -> Self {
        match source {
            SourceChoice::Device(_) => Self::Device,
            SourceChoice::Source(_) | SourceChoice::SystemPicker => Self::Display,
        }
    }
}

/// What a share is encoded and heard as, for its lifetime (Game activity spec §10): the
/// stream settings, or the game a quick share streams. It never changes the stored settings
/// and ends with the share.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum ShareProfile {
    /// The stream settings, as stored.
    #[default]
    Settings,
    /// "Stream <game>": the stream audio is the game's processes (then its executable's
    /// name), and with `gaming` ("Stream with: Gaming preset") the picture is encoded as
    /// `StreamingMode::Gaming` with the motion hint. Its `Debug` prints counts only.
    Game {
        /// The game's processes.
        pids: Vec<u32>,
        /// The executable's name, for a game added by hand.
        exe: Option<String>,
        /// The gaming preset applies.
        gaming: bool,
    },
}

impl fmt::Debug for ShareProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Settings => f.write_str("Settings"),
            Self::Game { pids, exe, gaming } => f
                .debug_struct("Game")
                .field("pids", &pids.len())
                .field("exe", &exe.is_some())
                .field("gaming", gaming)
                .finish(),
        }
    }
}

impl ShareProfile {
    /// The gaming preset applies to a screen or window share.
    const fn gaming(&self) -> bool {
        matches!(self, Self::Game { gaming: true, .. })
    }
}

/// The profile of the own share: the game's from a quick share on (while its sources are
/// listed, in the picker it opened, starting and live), else the settings'.
#[must_use]
pub fn share_profile(app: &App) -> &ShareProfile {
    app.voice.share_profile()
}

/// [`effective_quality`] in a share context: for a device, "Screen share" is "Gaming" and
/// "Source" is "1440p" (720p without the entitlement), as the original's
/// `normaliseStreamingModeForContext` and `normaliseResolutionForContext`.
#[must_use]
pub fn effective_quality_in(
    video: &VideoSettings,
    entitled: bool,
    context: ShareContext,
) -> (ScreenshareResolution, u32) {
    let (mode, resolution) = normalised_for(
        video.streaming_mode,
        video.screenshare_resolution,
        entitled,
        context,
    );
    quality_for(mode, resolution, video.frame_rate, entitled)
}

/// The mode and stored resolution as a device share reads them.
fn normalised_for(
    mode: StreamingMode,
    resolution: ScreenshareResolution,
    entitled: bool,
    context: ShareContext,
) -> (StreamingMode, ScreenshareResolution) {
    if context != ShareContext::Device {
        return (mode, resolution);
    }
    let mode = if mode == StreamingMode::Screenshare {
        StreamingMode::Gaming
    } else {
        mode
    };
    let resolution = if resolution == ScreenshareResolution::Source {
        if entitled {
            ScreenshareResolution::Ultra
        } else {
            ScreenshareResolution::Medium
        }
    } else {
        resolution
    };
    (mode, resolution)
}

/// Whether a device share's picture is motion: "Gaming" (which "Screen share" is for a
/// device), or the custom hint "Motion" or "Auto"; not with "Text" or "Detail" (Capture
/// card spec §4.4).
const fn device_motion(mode: StreamingMode, setting: ScreenShareContentHint) -> bool {
    match mode {
        StreamingMode::Gaming | StreamingMode::Screenshare => true,
        StreamingMode::Custom => matches!(
            setting,
            ScreenShareContentHint::Motion | ScreenShareContentHint::Auto
        ),
    }
}

fn quality_for(
    mode: StreamingMode,
    stored_resolution: ScreenshareResolution,
    stored_frame_rate: u8,
    entitled: bool,
) -> (ScreenshareResolution, u32) {
    // `normaliseResolutionForContext`.
    let resolution = if !entitled && !is_free_resolution(stored_resolution) {
        ScreenshareResolution::Medium
    } else {
        stored_resolution
    };
    // `resolveStreamingModeSettings`.
    let (resolution, frame_rate) = match (mode, entitled) {
        (StreamingMode::Custom, _) => (resolution, effective_frame_rate(stored_frame_rate)),
        (StreamingMode::Gaming, true) => (ScreenshareResolution::Ultra, 60),
        (StreamingMode::Screenshare, true) => (ScreenshareResolution::High, 30),
        (_, false) => (ScreenshareResolution::Medium, 30),
    };
    if entitled {
        return (resolution, frame_rate);
    }
    let resolution = if is_free_resolution(resolution) {
        resolution
    } else {
        ScreenshareResolution::Medium
    };
    (resolution, frame_rate.min(FREE_MAX_FRAME_RATE))
}

/// `clampToSoftwareH264Budget`: at most 720p30.
fn clamp_to_software_h264(
    (resolution, frame_rate): (ScreenshareResolution, u32),
) -> (ScreenshareResolution, u32) {
    let resolution = if rung_index(resolution) > rung_index(ScreenshareResolution::Medium) {
        ScreenshareResolution::Medium
    } else {
        resolution
    };
    (resolution, frame_rate.min(30))
}

/// What a share may spend (`ScreenShareBitrateBudget`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BitrateBudget {
    /// Bits per second the instance allows.
    pub ceiling: u32,
    /// The user's own bitrate, when entitled to one.
    pub chosen: Option<u32>,
}

/// The floor of the bitrate table, kbit/s (`BITRATE_KBPS`; 90 and 120 FPS equal 60).
const fn floor_kbps(rung: ScreenshareResolution, frame_rate: u32) -> u32 {
    let column = if frame_rate >= 60 {
        2
    } else if frame_rate >= 30 {
        1
    } else {
        0
    };
    let row: [u32; 3] = match rung {
        ScreenshareResolution::Low240p => [300, 500, 700],
        ScreenshareResolution::Low480p => [1200, 2000, 3000],
        ScreenshareResolution::Medium => [2000, 3000, 4500],
        ScreenshareResolution::High => [3000, 4500, 6000],
        ScreenshareResolution::Ultra => [4000, 5500, 6000],
        ScreenshareResolution::Source => [4500, 6000, 6000],
    };
    row[column]
}

/// The bitrate of a share of `pixels` at `rung` and `frame_rate`
/// (`computeScreenShareBitrateBps`): the chosen one under the ceiling, or
/// `max(table floor, 0.02 × pixels × fps)`, both scaled by `ceiling / 9 Mbit/s` when that
/// is above 1, rounded and cut at the ceiling.
#[must_use]
pub fn screen_share_bitrate(
    pixels: u64,
    rung: ScreenshareResolution,
    frame_rate: u32,
    budget: BitrateBudget,
) -> u32 {
    if let Some(chosen) = budget.chosen {
        return chosen.min(budget.ceiling);
    }
    let ceiling = f64::from(budget.ceiling);
    let scale = (ceiling / f64::from(DEFAULT_BITRATE_CEILING)).max(1.0);
    let floor = f64::from(floor_kbps(rung, frame_rate)) * 1000.0 * scale;
    #[expect(
        clippy::cast_precision_loss,
        reason = "pixel counts of a screen are far below 2^52"
    )]
    let computed = BITS_PER_PIXEL_PER_FRAME * pixels as f64 * f64::from(frame_rate) * scale;
    let bitrate = floor.max(computed).round().min(ceiling);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "between 0 and the ceiling, a u32"
    )]
    let bitrate = bitrate as u32;
    bitrate
}

/// The content hint the encoder gets for a screen or window
/// (`resolveScreenShareContentHint`): "Screen share" text, the custom mode's setting; motion
/// ("Gaming", or the setting) applies to device shares only, and "auto" is none.
const fn content_hint(
    mode: StreamingMode,
    setting: ScreenShareContentHint,
) -> Option<ScreenShareContentHint> {
    match (mode, setting) {
        (StreamingMode::Screenshare, _) => Some(ScreenShareContentHint::Text),
        (
            StreamingMode::Custom,
            hint @ (ScreenShareContentHint::Text | ScreenShareContentHint::Detail),
        ) => Some(hint),
        _ => None,
    }
}

/// `resolveScreenShareDegradationPreference` for a screen or window.
fn degradation(
    rung: ScreenshareResolution,
    hint: Option<ScreenShareContentHint>,
    max_bitrate: u32,
) -> Degradation {
    if rung == ScreenshareResolution::Source
        || hint.is_some()
        || max_bitrate < MIN_MAINTAIN_FRAMERATE_BITRATE
    {
        Degradation::MaintainResolution
    } else {
        Degradation::MaintainFramerate
    }
}

/// `resolveScreenShareLayering`: `L1T1` or `L1T3` for AV1 and VP9 only. "Automatic" is
/// `L1T1` when a hardware encoder encodes the codec (`hardware`): this build's hardware AV1
/// encoder (NVENC) refuses any other mode, and WebRTC then encodes in software (#1163).
/// An explicit "Temporal layers" stays `L1T3`, in software.
fn scalability_mode(
    codec: VideoCodec,
    setting: ScreenShareScalabilityMode,
    hardware: bool,
) -> Option<String> {
    match codec {
        VideoCodec::Av1 | VideoCodec::Vp9 => Some(
            match setting {
                ScreenShareScalabilityMode::SingleLayer => "L1T1",
                ScreenShareScalabilityMode::Temporal => "L1T3",
                ScreenShareScalabilityMode::Auto if hardware => "L1T1",
                ScreenShareScalabilityMode::Auto => "L1T3",
            }
            .to_owned(),
        ),
        VideoCodec::H265 | VideoCodec::H264 | VideoCodec::Vp8 => None,
    }
}

const fn backend(mode: ScreenShareEncoderMode) -> EncoderBackend {
    match mode {
        ScreenShareEncoderMode::Auto => EncoderBackend::Auto,
        ScreenShareEncoderMode::Hardware => EncoderBackend::PreferHardware,
        ScreenShareEncoderMode::Software => EncoderBackend::PreferSoftware,
    }
}

/// Everything the encoding of a share depends on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ParamsContext<'a> {
    pub(crate) video: &'a VideoSettings,
    pub(crate) quality: QualityEntitlement,
    pub(crate) codecs: Option<&'a LocalCodecs>,
    /// The machine's GPUs, for the picked "Encoding GPU" (#857).
    pub(crate) gpus: &'a [crate::voice::gpu::EncoderGpu],
    /// What the share captures.
    pub(crate) share: ShareContext,
    /// The frame rate a capture device reported it delivers, for a device share.
    pub(crate) delivered_fps: Option<u32>,
    /// The share's profile asks for the gaming preset (a quick share, Game activity spec
    /// §10), whatever the stored mode.
    pub(crate) gaming: bool,
}

impl ParamsContext<'_> {
    /// Whether a share in `codec` is held to 720p30 because the codec probe found no
    /// hardware H.264 encoder (`isH264SoftwareClamped`).
    pub(crate) fn software_h264_clamped(&self, codec: VideoCodec) -> bool {
        codec == VideoCodec::H264 && self.codecs.is_some_and(LocalCodecs::h264_software_only)
    }

    /// The resolution and frame rate the settings ask for, before any clamp.
    pub(crate) fn configured(&self) -> (ScreenshareResolution, u32) {
        if self.game_preset() {
            return quality_for(
                StreamingMode::Gaming,
                self.video.screenshare_resolution,
                self.video.frame_rate,
                self.quality.higher_quality,
            );
        }
        effective_quality_in(self.video, self.quality.higher_quality, self.share)
    }

    /// The quick share's gaming preset is in force: a screen or window share only.
    const fn game_preset(&self) -> bool {
        self.gaming && matches!(self.share, ShareContext::Display)
    }

    /// The resolution and frame rate of a share in `codec`.
    fn quality(&self, codec: VideoCodec) -> (ScreenshareResolution, u32) {
        let quality = self.configured();
        if self.software_h264_clamped(codec) {
            clamp_to_software_h264(quality)
        } else {
            quality
        }
    }

    /// What the capture is asked for.
    pub(crate) fn capture_target(&self, codec: VideoCodec) -> CaptureTarget {
        let (resolution, fps) = self.quality(codec);
        let (max_width, max_height) = preset_size(resolution);
        CaptureTarget {
            max_width,
            max_height,
            fps,
        }
    }

    /// How frames of `width` × `height` from the capture are encoded in `codec`.
    pub(crate) fn encode_params(&self, width: u32, height: u32, codec: VideoCodec) -> EncodeParams {
        let (resolution, fps) = self.quality(codec);
        // A device slower than the setting sets the rate, and the bitrate follows it.
        let fps = match (self.share, self.delivered_fps) {
            (ShareContext::Device, Some(delivered)) if delivered > 0 => fps.min(delivered),
            _ => fps,
        };
        let (box_width, box_height) = preset_size(resolution);
        let mut fit = fit_to_preset(resolution, Some((width, height)));
        // Frames the capture scaled into the target box fill it on one side (to within the
        // evening of their sides): their source is not smaller than the target.
        let fills_box = width > 0
            && height > 0
            && (width.saturating_add(2) >= box_width || height.saturating_add(2) >= box_height);
        if fills_box && rung_index(fit.rung) < rung_index(resolution) {
            fit.rung = resolution;
        }
        let ceiling = self.quality.bitrate_ceiling;
        let chosen = self
            .video
            .screen_share_bitrate
            .filter(|_| self.quality.higher_quality)
            .map(|chosen| chosen.min(ceiling));
        let pixels = u64::from(fit.width) * u64::from(fit.height);
        let max_bitrate =
            screen_share_bitrate(pixels, fit.rung, fps, BitrateBudget { ceiling, chosen });
        let (degradation, motion) = match self.share {
            // The quick share's gaming preset: "Gaming" (no hint) with the motion hint.
            ShareContext::Display if self.game_preset() => {
                (degradation(fit.rung, None, max_bitrate), true)
            }
            ShareContext::Display => {
                let hint = content_hint(self.video.streaming_mode, self.video.content_hint);
                (degradation(fit.rung, hint, max_bitrate), false)
            }
            // The original's `balanced` for a device, whatever the hint.
            ShareContext::Device => (
                Degradation::Balanced,
                device_motion(self.video.streaming_mode, self.video.content_hint),
            ),
        };
        EncodeParams {
            width: fit.width,
            height: fit.height,
            fps,
            max_bitrate,
            degradation,
            motion,
            scalability_mode: scalability_mode(
                codec,
                self.video.scalability_mode,
                self.video.encoder_mode != ScreenShareEncoderMode::Software
                    && self.codecs.is_some_and(|codecs| {
                        crate::voice::stream::codec::hardware_encodes(
                            &codecs.encode,
                            self.video,
                            codec,
                        )
                    }),
            ),
            backend: backend(self.video.encoder_mode),
            // A picked GPU that is not there, or "Prefer software", is "Automatic".
            encoder_gpu: (self.video.encoder_mode != ScreenShareEncoderMode::Software)
                .then(|| {
                    crate::voice::gpu::picked_gpu(self.gpus, self.video.encoder_gpu.as_deref())
                        .map(|gpu| gpu.id.clone())
                })
                .flatten(),
        }
    }
}

impl Voice {
    /// The encoding context with `quality`.
    pub(crate) fn params_context<'a>(
        &'a self,
        machine: &'a MachineVoice,
        quality: QualityEntitlement,
    ) -> ParamsContext<'a> {
        ParamsContext {
            video: &machine.settings.video,
            quality,
            codecs: self.streams.codecs.as_ref(),
            gpus: &self.streams.encoder_gpus,
            share: ShareContext::Display,
            delivered_fps: None,
            gaming: self.share_profile().gaming(),
        }
    }

    /// The encoding context of a share of `source`: a device's, with the rate it reported.
    pub(crate) fn share_params_context<'a>(
        &'a self,
        machine: &'a MachineVoice,
        quality: QualityEntitlement,
        source: Option<&SourceChoice>,
    ) -> ParamsContext<'a> {
        let share = source.map_or(ShareContext::Display, ShareContext::of);
        ParamsContext {
            share,
            delivered_fps: (share == ShareContext::Device)
                .then(|| self.streams.device.mode.map(|mode| mode.fps))
                .flatten(),
            ..self.params_context(machine, quality)
        }
    }
}

/// The encoding context of the share that runs or starts, a screen's when there is none.
fn context(app: &App) -> ParamsContext<'_> {
    let machine = &app.machine.voice;
    app.voice
        .share_params_context(machine, entitlement(app), app.voice.share_source())
}

/// What the running (or starting) share captures; a screen's context when there is none.
#[must_use]
pub fn share_context(app: &App) -> ShareContext {
    app.voice
        .share_source()
        .map_or(ShareContext::Display, ShareContext::of)
}

/// How a share is encoded when the capture delivers `source_w` × `source_h` frames and the
/// codec is `codec` (spec §3.3).
#[must_use]
pub fn encode_params(app: &App, source_w: u32, source_h: u32, codec: VideoCodec) -> EncodeParams {
    context(app).encode_params(source_w, source_h, codec)
}

/// The size and rate the capture of a share is asked for: the box of the effective preset,
/// at its frame rate. For the codec of the running share, or the one a share would start
/// with.
#[must_use]
pub fn capture_target(app: &App) -> CaptureTarget {
    let machine = &app.machine.voice;
    context(app).capture_target(app.voice.share_codec(machine))
}

/// What picking a quality option does (the original's `StreamSettingsQualityWrite`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QualityPick {
    /// Nothing: already the effective value, or not allowed.
    None,
    /// The option needs premium: open the "requires" notice.
    Premium,
    /// Apply these changes, in order (they switch to the custom mode).
    Write(Vec<VoiceSettingChange>),
}

/// A streaming mode of the menu, with the original's two lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeOption {
    pub mode: StreamingMode,
    pub label: &'static str,
    pub description: &'static str,
    pub selected: bool,
}

/// A resolution or frame rate of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QualityOption<T> {
    pub value: T,
    /// "720p", "Source", "60 FPS".
    pub label: String,
    /// Above the free tier.
    pub premium: bool,
    /// Show the premium badge: above the free tier on an instance with premium.
    pub badge: bool,
    /// The effective value.
    pub selected: bool,
    pub pick: QualityPick,
}

/// The stream settings menu's quality part (spec §10, `StreamSettingsMenuContent`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamSettingsModel {
    /// The stored mode.
    pub mode: StreamingMode,
    pub modes: Vec<ModeOption>,
    /// Offered when the custom mode is on.
    pub resolutions: Vec<QualityOption<ScreenshareResolution>>,
    pub frame_rates: Vec<QualityOption<u32>>,
    /// What the share runs at with these settings.
    pub resolution: ScreenshareResolution,
    pub frame_rate: u32,
    pub entitlement: QualityEntitlement,
    /// The custom values ask for more than the free tier allows (`tierLimited`).
    pub tier_limited: bool,
}

/// The menu's label of a resolution.
#[must_use]
pub fn resolution_label(resolution: ScreenshareResolution) -> &'static str {
    match resolution {
        ScreenshareResolution::Low240p | ScreenshareResolution::Low480p => "480p",
        ScreenshareResolution::Medium => "720p",
        ScreenshareResolution::High => "1080p",
        ScreenshareResolution::Ultra => "1440p",
        ScreenshareResolution::Source => t(msg!("Source")),
    }
}

/// The stream settings menu for the current settings and entitlement.
#[must_use]
pub fn stream_settings_model(app: &App) -> StreamSettingsModel {
    settings_model(&app.machine.voice.settings.video, entitlement(app))
}

fn settings_model(video: &VideoSettings, quality: QualityEntitlement) -> StreamSettingsModel {
    let entitled = quality.higher_quality;
    let mode = video.streaming_mode;
    let (resolution, frame_rate) = effective_quality(video, entitled);
    let modes = [
        (
            StreamingMode::Gaming,
            t(msg!("Gaming")),
            if entitled {
                t(msg!("Smooth 60 FPS at up to 1440p"))
            } else {
                t(msg!("Smooth 30 FPS at up to 720p"))
            },
        ),
        (
            StreamingMode::Screenshare,
            t(msg!("Screen share")),
            if entitled {
                t(msg!("Sharp text at up to 4K, up to 15 FPS"))
            } else {
                t(msg!("Sharp text at 720p, up to 30 FPS"))
            },
        ),
        (
            StreamingMode::Custom,
            t(msg!("Custom")),
            t(msg!("Dial in your own numbers")),
        ),
    ]
    .into_iter()
    .map(|(value, label, description)| ModeOption {
        mode: value,
        label,
        description,
        selected: value == mode,
    })
    .collect();

    // `selectStreamSettingsQualityMenuState`.
    let offers_premium = entitled || quality.premium_exists;
    let selected_resolution = if resolution == ScreenshareResolution::Low240p {
        ScreenshareResolution::Low480p
    } else {
        resolution
    };
    let pick_for = |premium: bool, pick: Pick| {
        if premium && !entitled {
            if quality.premium_exists {
                QualityPick::Premium
            } else {
                QualityPick::None
            }
        } else {
            quality_pick(video, entitled, pick)
        }
    };
    let resolutions = OFFERED
        .into_iter()
        .filter(|value| {
            *value == selected_resolution
                || is_free_resolution(*value)
                || (offers_premium && is_premium_resolution(*value))
        })
        .map(|value| {
            let premium = is_premium_resolution(value);
            QualityOption {
                value,
                label: resolution_label(value).to_owned(),
                premium,
                badge: quality.premium_exists && premium,
                selected: value == selected_resolution,
                pick: pick_for(premium, Pick::Resolution(value)),
            }
        })
        .collect();
    let frame_rates = FRAME_RATES
        .into_iter()
        .filter(|value| *value == frame_rate || *value <= FREE_MAX_FRAME_RATE || offers_premium)
        .map(|value| {
            let premium = value > FREE_MAX_FRAME_RATE;
            QualityOption {
                value,
                label: format!("{value} FPS"),
                premium,
                badge: quality.premium_exists && premium,
                selected: value == frame_rate,
                pick: pick_for(premium, Pick::FrameRate(value)),
            }
        })
        .collect();
    let tier_limited = !entitled
        && mode == StreamingMode::Custom
        && (is_premium_resolution(video.screenshare_resolution)
            || effective_frame_rate(video.frame_rate) > FREE_MAX_FRAME_RATE);
    StreamSettingsModel {
        mode,
        modes,
        resolutions,
        frame_rates,
        resolution,
        frame_rate,
        entitlement: quality,
        tier_limited,
    }
}

/// A quality option picked in the menu.
#[derive(Clone, Copy)]
enum Pick {
    Resolution(ScreenshareResolution),
    FrameRate(u32),
}

/// `resolveScreenShareQualityPick`: switch to the custom mode with the picked value, and
/// keep the other value where the mode had it; nothing when the value is not allowed or is
/// already the effective one.
fn quality_pick(video: &VideoSettings, entitled: bool, pick: Pick) -> QualityPick {
    let effective = effective_quality(video, entitled);
    let stored = quality_for(
        StreamingMode::Custom,
        video.screenshare_resolution,
        video.frame_rate,
        entitled,
    );
    let mut changes = vec![VoiceSettingChange::StreamingMode(StreamingMode::Custom)];
    match pick {
        Pick::Resolution(resolution) => {
            let allowed = entitled || is_free_resolution(resolution);
            if !allowed || resolution == effective.0 {
                return QualityPick::None;
            }
            changes.push(VoiceSettingChange::ScreenshareResolution(resolution));
            if stored.1 != effective.1 {
                changes.push(VoiceSettingChange::VideoFrameRate(frame_rate_u8(
                    effective.1,
                )));
            }
        }
        Pick::FrameRate(frame_rate) => {
            if (!entitled && frame_rate > FREE_MAX_FRAME_RATE) || frame_rate == effective.1 {
                return QualityPick::None;
            }
            if stored.0 != effective.0 {
                changes.push(VoiceSettingChange::ScreenshareResolution(effective.0));
            }
            changes.push(VoiceSettingChange::VideoFrameRate(frame_rate_u8(
                frame_rate,
            )));
        }
    }
    QualityPick::Write(changes)
}

fn frame_rate_u8(frame_rate: u32) -> u8 {
    u8::try_from(frame_rate).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rungs_follow_pixels() {
        assert_eq!(rung_for_pixels(0), ScreenshareResolution::Low240p);
        assert_eq!(rung_for_pixels(409_920), ScreenshareResolution::Low480p);
        assert_eq!(rung_for_pixels(921_599), ScreenshareResolution::Low480p);
        assert_eq!(rung_for_pixels(u64::MAX), ScreenshareResolution::Source);
    }

    #[test]
    fn content_hints_for_a_screen() {
        use ScreenShareContentHint as H;
        assert_eq!(content_hint(StreamingMode::Gaming, H::Text), None);
        assert_eq!(
            content_hint(StreamingMode::Screenshare, H::Motion),
            Some(H::Text)
        );
        assert_eq!(
            content_hint(StreamingMode::Custom, H::Detail),
            Some(H::Detail)
        );
        assert_eq!(content_hint(StreamingMode::Custom, H::Motion), None);
        assert_eq!(content_hint(StreamingMode::Custom, H::Auto), None);
    }
}
