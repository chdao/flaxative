//! How the own camera is captured and encoded (Camera plan, Task 7; spec §8.1, inventory rows
//! 21–22): the three presets, the 1080p entitlement, the codec rule and the layers, with the
//! bitrates Camera 3 read in the SDKs (*spikes §3.2*, §3.4).

use flaxative_core::voice::camera::params::{
    self, AV1_BITRATE_PERCENT, SVC_MODE, VP9_BITRATE_PERCENT,
};
use flaxative_core::voice::camera::{CameraEncode, CameraLayers, CameraTarget};
use flaxative_core::voice::stream::{LocalCodecs, QualityEntitlement};
use flaxative_core::voice::{CameraResolution, CodecCap, CodecPreference, VideoCodec};

fn entitled() -> QualityEntitlement {
    QualityEntitlement {
        higher_quality: true,
        ..QualityEntitlement::default()
    }
}

fn not_entitled() -> QualityEntitlement {
    QualityEntitlement::default()
}

fn target(width: u32, height: u32, fps: u32) -> CameraTarget {
    CameraTarget { width, height, fps }
}

fn codecs(encode: &[(VideoCodec, bool)]) -> LocalCodecs {
    LocalCodecs {
        encode: encode
            .iter()
            .map(|(codec, hardware)| CodecCap {
                codec: *codec,
                hardware: *hardware,
            })
            .collect(),
        decode: vec![VideoCodec::Vp8, VideoCodec::Vp9, VideoCodec::Av1],
    }
}

#[test]
fn presets_are_the_originals() {
    // `VoiceEngineV2AppCameraResolutionPresets.ts:14-18`: low is 360p at 20 fps (labelled
    // "480p"), medium 720p30, high 1080p30.
    let table = [
        (CameraResolution::Low, target(640, 360, 20), 450_000),
        (CameraResolution::Medium, target(1280, 720, 30), 1_700_000),
        (CameraResolution::High, target(1920, 1080, 30), 3_000_000),
    ];
    for (resolution, expected, bitrate) in table {
        let preset = params::preset(resolution, entitled());
        assert_eq!(preset.target, expected, "{resolution:?}");
        assert_eq!(preset.max_bitrate, bitrate, "{resolution:?}");
        assert_eq!(params::target(resolution, entitled()), expected);
    }
}

#[test]
fn high_needs_the_entitlement() {
    // Spec §19 Q8: without `feature_higher_video_quality` the stored `high` behaves as
    // `medium`; the stored value is not changed.
    assert_eq!(
        params::effective_resolution(CameraResolution::High, not_entitled()),
        CameraResolution::Medium
    );
    assert_eq!(
        params::target(CameraResolution::High, not_entitled()),
        target(1280, 720, 30)
    );
    assert_eq!(
        params::effective_resolution(CameraResolution::High, entitled()),
        CameraResolution::High
    );
    for resolution in [CameraResolution::Low, CameraResolution::Medium] {
        assert_eq!(
            params::effective_resolution(resolution, not_entitled()),
            resolution
        );
    }
}

#[test]
fn codec_rule_table() {
    use CodecPreference as P;
    use VideoCodec as C;
    let everything = codecs(&[
        (C::Vp8, false),
        (C::Vp9, false),
        (C::Av1, false),
        (C::H264, true),
    ]);
    let no_vp9 = codecs(&[(C::Vp8, false), (C::H264, false)]);
    let vp8_only = codecs(&[(C::Vp8, false)]);
    // (preference, what the build encodes, Windows, chosen) — `selectOptimalCameraCodec`
    // (`CodecCapabilityDetector.ts:345-365`) for the desktop app.
    let table = [
        (P::Auto, Some(&everything), false, C::Vp9),
        (P::Auto, Some(&everything), true, C::Vp9),
        (P::Vp8, Some(&everything), false, C::Vp8),
        (P::Av1, Some(&everything), false, C::Av1),
        (P::H264, Some(&everything), false, C::H264),
        // A preference the build cannot encode falls back to the automatic rule.
        (P::H265, Some(&everything), false, C::Vp9),
        (P::Auto, Some(&no_vp9), true, C::H264),
        (P::Auto, Some(&no_vp9), false, C::Vp8),
        (P::Auto, Some(&vp8_only), true, C::Vp8),
        (P::H264, Some(&vp8_only), true, C::Vp8),
        // Before the build reported its codecs: libvpx is always there.
        (P::Auto, None, false, C::Vp9),
        (P::Vp8, None, false, C::Vp8),
        (P::H264, None, true, C::Vp9),
    ];
    for (preference, local, windows, expected) in table {
        assert_eq!(
            params::codec_for(preference, local, windows),
            expected,
            "{preference:?} {local:?} windows={windows}"
        );
    }
    // The platform's own rule is one of the two.
    let here = params::codec(P::Auto, Some(&no_vp9));
    assert_eq!(
        here,
        params::codec_for(P::Auto, Some(&no_vp9), cfg!(windows))
    );
}

#[test]
fn layers_per_codec() {
    // *Spikes §3.4*: VP9 and AV1 in one SVC stream `L3T3_KEY`, VP8 and H.264 simulcast.
    assert_eq!(SVC_MODE, "L3T3_KEY");
    assert_eq!(
        params::layers(VideoCodec::Vp9),
        CameraLayers::Svc("L3T3_KEY".to_owned())
    );
    assert_eq!(
        params::layers(VideoCodec::Av1),
        CameraLayers::Svc("L3T3_KEY".to_owned())
    );
    assert_eq!(params::layers(VideoCodec::Vp8), CameraLayers::Simulcast);
    assert_eq!(params::layers(VideoCodec::H264), CameraLayers::Simulcast);
    assert_eq!(params::layers(VideoCodec::H265), CameraLayers::Simulcast);
}

#[test]
fn encode_bitrates_follow_preset_and_codec_factor() {
    // Both SDKs take 85 % of the preset for VP9 and 70 % for AV1 (*spikes §3.2*).
    assert_eq!(VP9_BITRATE_PERCENT, 85);
    assert_eq!(AV1_BITRATE_PERCENT, 70);
    let medium = |codec| params::encode(CameraResolution::Medium, entitled(), codec, 1280, 720, 30);
    assert_eq!(
        medium(VideoCodec::Vp9),
        CameraEncode {
            width: 1280,
            height: 720,
            fps: 30,
            max_bitrate: 1_445_000,
            layers: CameraLayers::Svc("L3T3_KEY".to_owned()),
        }
    );
    assert_eq!(medium(VideoCodec::Av1).max_bitrate, 1_190_000);
    assert_eq!(medium(VideoCodec::Vp8).max_bitrate, 1_700_000);
    assert_eq!(medium(VideoCodec::H264).max_bitrate, 1_700_000);
    assert_eq!(medium(VideoCodec::Vp8).layers, CameraLayers::Simulcast);

    let high = params::encode(
        CameraResolution::High,
        entitled(),
        VideoCodec::Vp9,
        1920,
        1080,
        30,
    );
    assert_eq!(high.max_bitrate, 2_550_000);
    // Without the entitlement `high` is encoded as `medium`.
    let capped = params::encode(
        CameraResolution::High,
        not_entitled(),
        VideoCodec::Vp8,
        1280,
        720,
        30,
    );
    assert_eq!(capped.max_bitrate, 1_700_000);

    let low = params::encode(
        CameraResolution::Low,
        entitled(),
        VideoCodec::Vp8,
        640,
        360,
        30,
    );
    assert_eq!(
        (low.width, low.height, low.fps, low.max_bitrate),
        (640, 360, 20, 450_000),
        "the preset's rate caps a faster capture"
    );
}

#[test]
fn encode_takes_what_the_capture_gave() {
    // The capture scales down to fit and never crops (spec §7.3): a 4:3 camera asked for
    // 720p delivers 960×720; the encoder takes it, even-sized, at the slower rate.
    let encode = params::encode(
        CameraResolution::Medium,
        entitled(),
        VideoCodec::Vp8,
        961,
        721,
        15,
    );
    assert_eq!((encode.width, encode.height, encode.fps), (960, 720, 15));
    // A capture that reports no rate is encoded at the preset's.
    let unknown = params::encode(
        CameraResolution::Medium,
        entitled(),
        VideoCodec::Vp8,
        1280,
        720,
        0,
    );
    assert_eq!(unknown.fps, 30);
    // Nothing smaller than 2×2 is asked of an encoder.
    let tiny = params::encode(
        CameraResolution::Medium,
        entitled(),
        VideoCodec::Vp8,
        1,
        1,
        30,
    );
    assert_eq!((tiny.width, tiny.height), (2, 2));
}
