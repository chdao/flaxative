//! How the own camera is captured and encoded (Camera spec §8.1, inventory rows 21–22): the
//! three presets, the 1080p entitlement, the codec rule and the layers.
//!
//! - Presets (`VoiceEngineV2AppCameraResolutionPresets.ts:14-18`, bitrates LiveKit's
//!   `VideoPresets` as Camera 3 read them, *spikes §3.2*): low 640×360 at 20 fps and
//!   450 kbit/s (labelled "480p" by the original), medium 1280×720 at 30 fps and 1.7 Mbit/s,
//!   high 1920×1080 at 30 fps and 3 Mbit/s. `high` needs `feature_higher_video_quality`
//!   (the screen share's [`QualityEntitlement`]); without it the stored `high` behaves as
//!   `medium` and stays stored.
//! - Codec (`selectOptimalCameraCodec`, `CodecCapabilityDetector.ts:345-365`, the desktop
//!   branch): the stored preference when this build encodes it; else VP9 when it encodes
//!   it; else H.264 on Windows when it encodes it; else VP8. No backup codec (spec §16 D2).
//! - Layers (*spikes §3.4*): VP9 and AV1 in one SVC stream `L3T3_KEY`, the others simulcast
//!   with the SDK's lower layers. The top layer's bitrate is the preset's, 85 % of it for
//!   VP9 and 70 % for AV1, as both LiveKit SDKs compute it.
//! - The encoding takes the frames the capture really delivers (it scales down to fit the
//!   target and never crops, spec §7.3), even-sized, at the slower of the preset's and the
//!   capture's rate.

use crate::voice::camera::ports::{CameraEncode, CameraLayers, CameraTarget};
use crate::voice::port::VideoCodec;
use crate::voice::settings::{CameraResolution, CodecPreference};
use crate::voice::stream::entitlement::QualityEntitlement;
use crate::voice::stream::params::LocalCodecs;

/// The scalability mode of a VP9 or AV1 camera (`LocalParticipant.ts:1068`).
pub const SVC_MODE: &str = "L3T3_KEY";
/// The share of the preset's bitrate a VP9 camera gets (`publishUtils.ts:243-252`).
pub const VP9_BITRATE_PERCENT: u32 = 85;
/// The share of the preset's bitrate an AV1 camera gets.
pub const AV1_BITRATE_PERCENT: u32 = 70;

/// One quality's capture target and top-layer bitrate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CameraPreset {
    pub target: CameraTarget,
    /// Bits per second of the top layer before the codec's factor.
    pub max_bitrate: u32,
}

/// The quality the camera runs at: `high` only with the entitlement (spec §19 Q8).
#[must_use]
pub fn effective_resolution(
    resolution: CameraResolution,
    quality: QualityEntitlement,
) -> CameraResolution {
    match resolution {
        CameraResolution::High if !quality.higher_quality => CameraResolution::Medium,
        other => other,
    }
}

/// The preset of a quality, the entitlement applied.
#[must_use]
pub fn preset(resolution: CameraResolution, quality: QualityEntitlement) -> CameraPreset {
    let (width, height, fps, max_bitrate) = match effective_resolution(resolution, quality) {
        CameraResolution::Low => (640, 360, 20, 450_000),
        CameraResolution::Medium => (1280, 720, 30, 1_700_000),
        CameraResolution::High => (1920, 1080, 30, 3_000_000),
    };
    CameraPreset {
        target: CameraTarget { width, height, fps },
        max_bitrate,
    }
}

/// What the capture is asked for at a quality.
#[must_use]
pub fn target(resolution: CameraResolution, quality: QualityEntitlement) -> CameraTarget {
    preset(resolution, quality).target
}

/// The layers a camera is sent in with `codec`.
#[must_use]
pub fn layers(codec: VideoCodec) -> CameraLayers {
    match codec {
        VideoCodec::Vp9 | VideoCodec::Av1 => CameraLayers::Svc(SVC_MODE.to_owned()),
        VideoCodec::Vp8 | VideoCodec::H264 | VideoCodec::H265 => CameraLayers::Simulcast,
    }
}

/// The top layer's bitrate of a preset in `codec`.
fn bitrate(max_bitrate: u32, codec: VideoCodec) -> u32 {
    let percent = match codec {
        VideoCodec::Vp9 => VP9_BITRATE_PERCENT,
        VideoCodec::Av1 => AV1_BITRATE_PERCENT,
        VideoCodec::Vp8 | VideoCodec::H264 | VideoCodec::H265 => 100,
    };
    let scaled = u64::from(max_bitrate) * u64::from(percent) / 100;
    u32::try_from(scaled).unwrap_or(max_bitrate)
}

/// The encoding of frames of `width`×`height` at `fps` (0: unknown) the capture delivers
/// at a quality, in `codec`.
#[must_use]
pub fn encode(
    resolution: CameraResolution,
    quality: QualityEntitlement,
    codec: VideoCodec,
    width: u32,
    height: u32,
    fps: u32,
) -> CameraEncode {
    let preset = preset(resolution, quality);
    let even = |size: u32| (size & !1).max(2);
    let fps = if fps == 0 {
        preset.target.fps
    } else {
        fps.min(preset.target.fps)
    };
    CameraEncode {
        width: even(width),
        height: even(height),
        fps,
        max_bitrate: bitrate(preset.max_bitrate, codec),
        layers: layers(codec),
    }
}

/// The camera's codec on this OS; see [`codec_for`].
#[must_use]
pub fn codec(preference: CodecPreference, codecs: Option<&LocalCodecs>) -> VideoCodec {
    codec_for(preference, codecs, cfg!(windows))
}

/// The camera's codec: the preference when `codecs` encodes it, else VP9, else H.264 on
/// Windows, else VP8. Before the build reported what it encodes (`None`) only VP8 and VP9
/// count as encodable: libvpx is always in the SDK.
#[must_use]
pub fn codec_for(
    preference: CodecPreference,
    codecs: Option<&LocalCodecs>,
    windows: bool,
) -> VideoCodec {
    let encodes = |codec: VideoCodec| match codecs {
        Some(codecs) => codecs.encode.iter().any(|cap| cap.codec == codec),
        None => matches!(codec, VideoCodec::Vp8 | VideoCodec::Vp9),
    };
    let preferred = match preference {
        CodecPreference::Auto => None,
        CodecPreference::Av1 => Some(VideoCodec::Av1),
        CodecPreference::H265 => Some(VideoCodec::H265),
        CodecPreference::H264 => Some(VideoCodec::H264),
        CodecPreference::Vp9 => Some(VideoCodec::Vp9),
        CodecPreference::Vp8 => Some(VideoCodec::Vp8),
    };
    if let Some(codec) = preferred.filter(|codec| encodes(*codec)) {
        return codec;
    }
    if encodes(VideoCodec::Vp9) {
        VideoCodec::Vp9
    } else if windows && encodes(VideoCodec::H264) {
        VideoCodec::H264
    } else {
        VideoCodec::Vp8
    }
}
