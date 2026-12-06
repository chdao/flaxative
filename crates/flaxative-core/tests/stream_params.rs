//! Stream settings and encode parameters (Screen share plan, Task 11; spec §3.3, §6.3
//! "Encode parameters", §10 "Stream settings menu", §11): the presets, the frame-rate steps,
//! the streaming modes with and without the quality entitlement, the bitrate table and
//! formula under the instance's ceiling, the degradation and scalability rules, the software
//! H.264 clamp, the settings file, and a settings change while live.

use flaxative_core::voice::LocalPublication;
use flaxative_core::voice::stream::{
    BitrateBudget, GoLive, QualityEntitlement, QualityPick, capture_target, effective_frame_rate,
    effective_quality, encode_params, entitlement, fit_to_preset, preset_size,
    screen_share_bitrate, stream_settings_model,
};
use flaxative_core::voice::{
    AudioSourceMatch, CaptureCommand, CaptureEvent, CaptureTarget, CodecCap, Degradation,
    EncoderBackend, EncoderGpu, GpuKind, MAX_ENCODER_GPU_ID_BYTES, ScreenShareAudioSourceMode,
    ScreenShareContentHint, ScreenShareEncoderMode, ScreenShareScalabilityMode,
    ScreenshareResolution, SourceChoice, StoredValue, StreamingMode, TrackSource, VideoCodec,
    VideoSettings, VoiceCommand, VoiceConnection, VoiceEvent, VoiceSettingChange, VoiceSettings,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`: Charlie owns "Forked", so he may stream there.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const MINE: &str = "amber-kestrel";

// ---------------------------------------------------------------------------------------
// Helpers

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn set(app: &mut App, change: VoiceSettingChange) -> Vec<Effect> {
    user(app, UserAction::SetVoiceSetting(change))
}

/// The discovery document of the fixture with `limits` and `features` replaced.
fn well_known(limits: Option<Value>, features: Option<Value>) -> Value {
    let mut document: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    if let Some(limits) = limits {
        document["limits"] = limits;
    }
    if let Some(features) = features {
        document["features"] = features;
    }
    document
}

/// Limits in the snapshot format: one unfiltered rule setting `values`.
fn limits(values: Value) -> Value {
    json!({"traitDefinitions": [], "rules": [{"id": "test", "limits": values}]})
}

/// Limits that give the higher quality, with a ceiling of `ceiling` bits per second.
fn entitled_limits(ceiling: u64) -> Value {
    limits(json!({"feature_higher_video_quality": 1, "max_screen_share_bitrate": ceiling}))
}

/// A logged-in app whose instance discovered `document`.
fn app_with(document: Value) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(document).expect("discovery document"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// The fixture's instance: no limits for these keys, self-hosted without premium.
fn free_app() -> App {
    app_with(well_known(None, None))
}

fn entitled_app(ceiling: u64) -> App {
    app_with(well_known(Some(entitled_limits(ceiling)), None))
}

fn connect(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
            "mute": false, "deaf": false, "self_mute": false, "self_deaf": false,
            "self_video": false, "self_stream": false,
        }),
    );
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
}

/// Shares the screen until the room confirmed the video, the capture delivering
/// `width` × `height`; returns the effects of the capture's start.
fn go_live(app: &mut App, width: u32, height: u32) -> Vec<Effect> {
    user(
        app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    let started = app.apply(CoreEvent::Capture(CaptureEvent::Started { width, height }));
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
        sid: "TR_video".to_owned(),
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(share),
    }));
    assert!(app.voice.streams.outgoing.is_published());
    started
}

fn codec_caps(app: &mut App, encode: Vec<CodecCap>) {
    app.apply(CoreEvent::Voice(VoiceEvent::CodecCapabilities {
        encode,
        decode: vec![VideoCodec::Vp8, VideoCodec::Vp9],
    }));
}

fn video(mode: StreamingMode, resolution: ScreenshareResolution, frame_rate: u8) -> VideoSettings {
    VideoSettings {
        streaming_mode: mode,
        screenshare_resolution: resolution,
        frame_rate,
        ..VideoSettings::default()
    }
}

// ---------------------------------------------------------------------------------------
// Presets, frame rates, modes

#[test]
fn preset_dimensions_keep_aspect_and_even() {
    use ScreenshareResolution as R;
    assert_eq!(preset_size(R::Low240p), (426, 240));
    assert_eq!(preset_size(R::Low480p), (854, 480));
    assert_eq!(preset_size(R::Medium), (1280, 720));
    assert_eq!(preset_size(R::High), (1920, 1080));
    assert_eq!(preset_size(R::Ultra), (2560, 1440));
    assert_eq!(preset_size(R::Source), (3840, 2160));

    // Unknown source: the preset itself.
    let fit = fit_to_preset(R::High, None);
    assert_eq!((fit.width, fit.height, fit.rung), (1920, 1080, R::High));
    // A larger 16:10 source is scaled into the pixel budget, aspect kept, even sides.
    let fit = fit_to_preset(R::High, Some((2560, 1600)));
    assert_eq!((fit.width, fit.height, fit.rung), (1820, 1138, R::High));
    assert!(fit.width * fit.height <= 1920 * 1080);
    // A larger 4K source under 720p.
    let fit = fit_to_preset(R::Medium, Some((3840, 2160)));
    assert_eq!((fit.width, fit.height), (1280, 720));
    // A smaller source keeps its size (evened) and takes the rung its pixels reach.
    let fit = fit_to_preset(R::Ultra, Some((1365, 767)));
    assert_eq!((fit.width, fit.height, fit.rung), (1364, 766, R::Medium));
    let fit = fit_to_preset(R::Source, Some((1920, 1080)));
    assert_eq!((fit.width, fit.height, fit.rung), (1920, 1080, R::High));
    // Degenerate sizes never panic and stay even.
    let fit = fit_to_preset(R::High, Some((0, 0)));
    assert_eq!((fit.width, fit.height), (1920, 1080));
    let fit = fit_to_preset(R::High, Some((1, 1)));
    assert_eq!((fit.width % 2, fit.height % 2), (0, 0));
    let fit = fit_to_preset(R::Source, Some((u32::MAX, u32::MAX)));
    assert!(fit.width <= 3840 && fit.height <= 3840 && fit.width.is_multiple_of(2));
}

#[test]
fn fps_steps_15_30_60() {
    for (stored, effective) in [
        (0, 15),
        (15, 15),
        (29, 15),
        (30, 30),
        (59, 30),
        (60, 60),
        (90, 60),
        (120, 60),
        (255, 60),
    ] {
        assert_eq!(effective_frame_rate(stored), effective, "{stored}");
    }
}

#[test]
fn mode_presets_with_and_without_entitlement() {
    use ScreenshareResolution as R;
    use StreamingMode as M;
    let ultra60 = video(M::Gaming, R::Low480p, 15);
    assert_eq!(effective_quality(&ultra60, true), (R::Ultra, 60));
    assert_eq!(effective_quality(&ultra60, false), (R::Medium, 30));
    let text = video(M::Screenshare, R::Source, 120);
    assert_eq!(effective_quality(&text, true), (R::High, 30));
    assert_eq!(effective_quality(&text, false), (R::Medium, 30));
    // Custom: the stored values, the frame rate in steps.
    let custom = video(M::Custom, R::Source, 90);
    assert_eq!(effective_quality(&custom, true), (R::Source, 60));
    let custom = video(M::Custom, R::Low480p, 20);
    assert_eq!(effective_quality(&custom, true), (R::Low480p, 15));
}

#[test]
fn free_tier_clamps_to_720p30() {
    use ScreenshareResolution as R;
    use StreamingMode as M;
    for resolution in [R::High, R::Ultra, R::Source] {
        let custom = video(M::Custom, resolution, 60);
        assert_eq!(effective_quality(&custom, false), (R::Medium, 30));
    }
    // What the free tier allows stays.
    assert_eq!(
        effective_quality(&video(M::Custom, R::Low480p, 15), false),
        (R::Low480p, 15)
    );
    assert_eq!(
        effective_quality(&video(M::Custom, R::Medium, 30), false),
        (R::Medium, 30)
    );

    // Through the app: the fixture's instance gives no higher quality.
    let mut app = free_app();
    set(&mut app, VoiceSettingChange::StreamingMode(M::Custom));
    set(
        &mut app,
        VoiceSettingChange::ScreenshareResolution(R::Source),
    );
    set(&mut app, VoiceSettingChange::VideoFrameRate(60));
    assert_eq!(
        capture_target(&app),
        CaptureTarget {
            max_width: 1280,
            max_height: 720,
            fps: 30,
        }
    );
    let params = encode_params(&app, 3840, 2160, VideoCodec::Vp8);
    assert_eq!((params.width, params.height, params.fps), (1280, 720, 30));
    assert_eq!(params.max_bitrate, 3_000_000);
}

// ---------------------------------------------------------------------------------------
// Bitrate

fn budget(ceiling: u32) -> BitrateBudget {
    BitrateBudget {
        ceiling,
        chosen: None,
    }
}

#[test]
fn bitrate_table_and_formula_reference_points() {
    use ScreenshareResolution as R;
    let px = |resolution| {
        let (w, h) = preset_size(resolution);
        u64::from(w) * u64::from(h)
    };
    // The floors of the table win at these sizes.
    assert_eq!(
        screen_share_bitrate(px(R::Medium), R::Medium, 30, budget(9_000_000)),
        3_000_000
    );
    for (rung, at30, at60, at15) in [
        (R::Low240p, 500_000, 700_000, 300_000),
        (R::Low480p, 2_000_000, 3_000_000, 1_200_000),
        (R::Medium, 3_000_000, 4_500_000, 2_000_000),
        (R::High, 4_500_000, 6_000_000, 3_000_000),
        (R::Ultra, 5_500_000, 6_000_000, 4_000_000),
    ] {
        assert_eq!(
            screen_share_bitrate(px(rung), rung, 30, budget(9_000_000)),
            at30
        );
        assert_eq!(
            screen_share_bitrate(px(rung), rung, 60, budget(9_000_000)),
            at60
        );
        assert_eq!(
            screen_share_bitrate(px(rung), rung, 15, budget(9_000_000)),
            at15
        );
    }
    // 1080p60: the floor (6 000 000) is above the formula (0.02 × 2 073 600 × 60).
    assert_eq!(
        screen_share_bitrate(px(R::High), R::High, 60, budget(9_000_000)),
        6_000_000
    );
    // 4K at 30: the formula (0.02 × 8 294 400 × 30 = 4 976 640) is under the floor 6 000 000;
    // at 60 it is 9 953 280, above the floor, and the ceiling cuts it.
    assert_eq!(
        screen_share_bitrate(px(R::Source), R::Source, 30, budget(9_000_000)),
        6_000_000
    );
    assert_eq!(
        screen_share_bitrate(px(R::Source), R::Source, 60, budget(9_000_000)),
        9_000_000
    );
    // A ceiling above the reference 9 Mbit/s scales floor and formula with it.
    assert_eq!(
        screen_share_bitrate(px(R::Source), R::Source, 60, budget(18_000_000)),
        18_000_000
    );
    assert_eq!(
        screen_share_bitrate(px(R::Medium), R::Medium, 30, budget(18_000_000)),
        6_000_000
    );
    // A low ceiling clamps the floor.
    assert_eq!(
        screen_share_bitrate(px(R::High), R::High, 30, budget(1_000_000)),
        1_000_000
    );
    // A chosen bitrate replaces the computation, under the ceiling.
    let chosen = |chosen| BitrateBudget {
        ceiling: 9_000_000,
        chosen: Some(chosen),
    };
    assert_eq!(
        screen_share_bitrate(px(R::High), R::High, 30, chosen(2_500_000)),
        2_500_000
    );
    assert_eq!(
        screen_share_bitrate(px(R::High), R::High, 30, chosen(20_000_000)),
        9_000_000
    );
}

#[test]
fn ceiling_comes_from_the_limits_clamped_to_1_50_mbit() {
    let free = entitlement(&free_app());
    assert_eq!(
        free,
        QualityEntitlement {
            higher_quality: false,
            bitrate_ceiling: 9_000_000,
            premium_exists: false,
        }
    );
    assert_eq!(
        entitlement(&entitled_app(20_000_000)).bitrate_ceiling,
        20_000_000
    );
    assert!(entitlement(&entitled_app(20_000_000)).higher_quality);
    assert_eq!(entitlement(&entitled_app(500)).bitrate_ceiling, 1_000_000);
    assert_eq!(
        entitlement(&entitled_app(900_000_000)).bitrate_ceiling,
        50_000_000
    );
    // A negative value is no value: the fallback.
    let app = app_with(well_known(
        Some(limits(json!({"max_screen_share_bitrate": -5}))),
        None,
    ));
    assert_eq!(entitlement(&app).bitrate_ceiling, 9_000_000);
    // No limits at all: the original's fallbacks.
    let app = app_with(well_known(Some(Value::Null), None));
    assert_eq!(entitlement(&app), free);
    // Premium exists unless the instance is self-hosted without it.
    let hosted = app_with(well_known(None, Some(json!({"self_hosted": false}))));
    assert!(entitlement(&hosted).premium_exists);
    let with_premium = app_with(well_known(
        None,
        Some(json!({"self_hosted": true, "premium_enabled": true})),
    ));
    assert!(entitlement(&with_premium).premium_exists);
}

#[test]
fn user_bitrate_needs_entitlement() {
    let mut free = free_app();
    set(
        &mut free,
        VoiceSettingChange::ScreenShareBitrate(Some(2_500_000)),
    );
    assert_eq!(
        free.machine.voice.settings.video.screen_share_bitrate,
        Some(2_500_000)
    );
    let params = encode_params(&free, 1280, 720, VideoCodec::Vp8);
    assert_eq!(params.max_bitrate, 3_000_000, "not entitled: computed");

    let mut entitled = entitled_app(9_000_000);
    set(
        &mut entitled,
        VoiceSettingChange::ScreenShareBitrate(Some(2_500_000)),
    );
    let params = encode_params(&entitled, 1280, 720, VideoCodec::Vp8);
    assert_eq!(params.max_bitrate, 2_500_000);
    set(
        &mut entitled,
        VoiceSettingChange::ScreenShareBitrate(Some(40_000_000)),
    );
    let params = encode_params(&entitled, 1280, 720, VideoCodec::Vp8);
    assert_eq!(params.max_bitrate, 9_000_000, "under the ceiling");
    set(&mut entitled, VoiceSettingChange::ScreenShareBitrate(None));
    let params = encode_params(&entitled, 1920, 1080, VideoCodec::Vp8);
    assert_eq!(params.max_bitrate, 4_500_000);
}

#[test]
fn smaller_source_reduces_bitrate() {
    let mut app = entitled_app(9_000_000);
    // Screen share mode: 1080p30.
    assert_eq!(
        capture_target(&app),
        CaptureTarget {
            max_width: 1920,
            max_height: 1080,
            fps: 30,
        }
    );
    let full = encode_params(&app, 1920, 1080, VideoCodec::Vp8);
    assert_eq!(full.max_bitrate, 4_500_000);
    // A 16:10 source scaled into the 1920×1080 box fills its height: still the 1080p rung.
    let boxed = encode_params(&app, 1728, 1080, VideoCodec::Vp8);
    assert_eq!((boxed.width, boxed.height), (1728, 1080));
    assert_eq!(boxed.max_bitrate, 4_500_000);
    // A small window is sent at its size, at the rate of the rung it reaches.
    let small = encode_params(&app, 1280, 720, VideoCodec::Vp8);
    assert_eq!((small.width, small.height), (1280, 720));
    assert_eq!(small.max_bitrate, 3_000_000);
    let tiny = encode_params(&app, 640, 360, VideoCodec::Vp8);
    assert_eq!(tiny.max_bitrate, 500_000);
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Gaming),
    );
    let tiny = encode_params(&app, 640, 360, VideoCodec::Vp8);
    assert_eq!(tiny.max_bitrate, 700_000, "the 240p rung at 60 FPS");
}

// ---------------------------------------------------------------------------------------
// Degradation, scalability, software H.264

#[test]
fn degradation_rule_order() {
    let mut app = entitled_app(9_000_000);
    // Screen share mode: text hint → keep the resolution.
    assert_eq!(
        encode_params(&app, 1920, 1080, VideoCodec::Vp8).degradation,
        Degradation::MaintainResolution
    );
    // Gaming: the motion hint does not apply to a screen; keep the frame rate.
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Gaming),
    );
    assert_eq!(
        encode_params(&app, 2560, 1440, VideoCodec::Vp8).degradation,
        Degradation::MaintainFramerate
    );
    // Custom: the hint setting decides; the source rung keeps the resolution whatever it is.
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Custom),
    );
    set(
        &mut app,
        VoiceSettingChange::ScreenshareResolution(ScreenshareResolution::High),
    );
    for (hint, expected) in [
        (
            ScreenShareContentHint::Text,
            Degradation::MaintainResolution,
        ),
        (
            ScreenShareContentHint::Detail,
            Degradation::MaintainResolution,
        ),
        (
            ScreenShareContentHint::Motion,
            Degradation::MaintainFramerate,
        ),
        (ScreenShareContentHint::Auto, Degradation::MaintainFramerate),
    ] {
        set(&mut app, VoiceSettingChange::ContentHint(hint));
        assert_eq!(
            encode_params(&app, 1920, 1080, VideoCodec::Vp8).degradation,
            expected,
            "{hint:?}"
        );
    }
    set(
        &mut app,
        VoiceSettingChange::ScreenshareResolution(ScreenshareResolution::Source),
    );
    assert_eq!(
        encode_params(&app, 3840, 2160, VideoCodec::Vp8).degradation,
        Degradation::MaintainResolution
    );
    // Under 500 kbit/s: keep the resolution.
    set(
        &mut app,
        VoiceSettingChange::ScreenshareResolution(ScreenshareResolution::High),
    );
    set(
        &mut app,
        VoiceSettingChange::ScreenShareBitrate(Some(499_999)),
    );
    assert_eq!(
        encode_params(&app, 1920, 1080, VideoCodec::Vp8).degradation,
        Degradation::MaintainResolution
    );
    set(
        &mut app,
        VoiceSettingChange::ScreenShareBitrate(Some(500_000)),
    );
    assert_eq!(
        encode_params(&app, 1920, 1080, VideoCodec::Vp8).degradation,
        Degradation::MaintainFramerate
    );
}

#[test]
fn scalability_only_for_av1_vp9() {
    let mut app = free_app();
    for codec in VideoCodec::ALL {
        let expected =
            matches!(codec, VideoCodec::Av1 | VideoCodec::Vp9).then(|| "L1T3".to_owned());
        assert_eq!(
            encode_params(&app, 1280, 720, codec).scalability_mode,
            expected
        );
    }
    set(
        &mut app,
        VoiceSettingChange::ScalabilityMode(ScreenShareScalabilityMode::SingleLayer),
    );
    assert_eq!(
        encode_params(&app, 1280, 720, VideoCodec::Vp9)
            .scalability_mode
            .as_deref(),
        Some("L1T1")
    );
    assert_eq!(
        encode_params(&app, 1280, 720, VideoCodec::H264).scalability_mode,
        None
    );
    set(
        &mut app,
        VoiceSettingChange::ScalabilityMode(ScreenShareScalabilityMode::Temporal),
    );
    assert_eq!(
        encode_params(&app, 1280, 720, VideoCodec::Av1)
            .scalability_mode
            .as_deref(),
        Some("L1T3")
    );
}

/// #1163: the hardware AV1 encoder (NVENC) takes one layer only. With the SVC mode
/// automatic, an AV1 share encoded in hardware is `L1T1`; in software (no hardware encoder
/// for it, or "Prefer software") `L1T3` as before; an explicit choice is kept.
#[test]
fn automatic_layers_are_one_layer_on_a_hardware_encoder() {
    let mut app = free_app();
    let caps = |av1_hardware| {
        vec![
            CodecCap {
                codec: VideoCodec::Av1,
                hardware: av1_hardware,
            },
            CodecCap {
                codec: VideoCodec::H264,
                hardware: true,
            },
            CodecCap {
                codec: VideoCodec::Vp9,
                hardware: false,
            },
        ]
    };
    let layers = |app: &App, codec| encode_params(app, 1920, 1080, codec).scalability_mode;
    codec_caps(&mut app, caps(true));
    assert_eq!(layers(&app, VideoCodec::Av1).as_deref(), Some("L1T1"));
    assert_eq!(layers(&app, VideoCodec::Vp9).as_deref(), Some("L1T3"));
    assert_eq!(layers(&app, VideoCodec::H264), None);
    set(
        &mut app,
        VoiceSettingChange::EncoderMode(ScreenShareEncoderMode::Software),
    );
    assert_eq!(layers(&app, VideoCodec::Av1).as_deref(), Some("L1T3"));
    set(
        &mut app,
        VoiceSettingChange::EncoderMode(ScreenShareEncoderMode::Hardware),
    );
    assert_eq!(layers(&app, VideoCodec::Av1).as_deref(), Some("L1T1"));
    set(
        &mut app,
        VoiceSettingChange::ScalabilityMode(ScreenShareScalabilityMode::Temporal),
    );
    assert_eq!(
        layers(&app, VideoCodec::Av1).as_deref(),
        Some("L1T3"),
        "an explicit choice is kept (and encoded in software)"
    );
    set(
        &mut app,
        VoiceSettingChange::ScalabilityMode(ScreenShareScalabilityMode::Auto),
    );
    codec_caps(&mut app, caps(false));
    assert_eq!(layers(&app, VideoCodec::Av1).as_deref(), Some("L1T3"));
}

#[test]
fn encoder_backend_follows_encoder_mode() {
    let mut app = free_app();
    for (mode, backend) in [
        (ScreenShareEncoderMode::Auto, EncoderBackend::Auto),
        (
            ScreenShareEncoderMode::Hardware,
            EncoderBackend::PreferHardware,
        ),
        (
            ScreenShareEncoderMode::Software,
            EncoderBackend::PreferSoftware,
        ),
    ] {
        set(&mut app, VoiceSettingChange::EncoderMode(mode));
        assert_eq!(
            encode_params(&app, 1280, 720, VideoCodec::Vp8).backend,
            backend
        );
    }
}

#[test]
fn software_h264_clamped() {
    let mut app = entitled_app(9_000_000);
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Gaming),
    );
    // Before the capabilities are known nothing is clamped (the original's `null` profiles).
    let params = encode_params(&app, 2560, 1440, VideoCodec::H264);
    assert_eq!((params.width, params.height, params.fps), (2560, 1440, 60));

    codec_caps(
        &mut app,
        vec![
            CodecCap {
                codec: VideoCodec::H264,
                hardware: false,
            },
            CodecCap {
                codec: VideoCodec::Vp8,
                hardware: false,
            },
        ],
    );
    let params = encode_params(&app, 2560, 1440, VideoCodec::H264);
    assert_eq!((params.width, params.height, params.fps), (1280, 720, 30));
    assert_eq!(params.max_bitrate, 3_000_000);
    // Only H.264 is clamped.
    let params = encode_params(&app, 2560, 1440, VideoCodec::Vp8);
    assert_eq!((params.width, params.height, params.fps), (2560, 1440, 60));
    // A lower setting is not raised.
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Custom),
    );
    set(
        &mut app,
        VoiceSettingChange::ScreenshareResolution(ScreenshareResolution::Low480p),
    );
    set(&mut app, VoiceSettingChange::VideoFrameRate(15));
    let params = encode_params(&app, 2560, 1440, VideoCodec::H264);
    assert_eq!((params.width, params.height, params.fps), (852, 480, 15));

    // Hardware H.264 is not clamped.
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Gaming),
    );
    codec_caps(
        &mut app,
        vec![CodecCap {
            codec: VideoCodec::H264,
            hardware: true,
        }],
    );
    let params = encode_params(&app, 2560, 1440, VideoCodec::H264);
    assert_eq!((params.width, params.height, params.fps), (2560, 1440, 60));
}

// ---------------------------------------------------------------------------------------
// Settings

#[test]
fn retired_240p_maps_to_480p() {
    let settings = VoiceSettings::from_stored([(
        "screenshare_resolution",
        StoredValue::Text("low_240p".to_owned()),
    )]);
    assert_eq!(
        settings.video.screenshare_resolution,
        ScreenshareResolution::Low480p
    );
    let mut app = free_app();
    set(
        &mut app,
        VoiceSettingChange::ScreenshareResolution(ScreenshareResolution::Low240p),
    );
    assert_eq!(
        app.machine.voice.settings.video.screenshare_resolution,
        ScreenshareResolution::Low480p
    );
}

#[test]
fn old_settings_files_load() {
    // A file written before screen share: the new fields take their defaults.
    let old = VoiceSettings::from_stored([
        ("streaming_mode", StoredValue::Text("gaming".to_owned())),
        ("video_frame_rate", StoredValue::Int(60)),
        ("output_volume", StoredValue::Int(80)),
    ]);
    assert_eq!(old.video.streaming_mode, StreamingMode::Gaming);
    assert_eq!(old.video.frame_rate, 60);
    let defaults = VideoSettings::default();
    assert!(defaults.show_my_own_screen_share);
    assert!(defaults.pause_own_preview_on_unfocus);
    assert!(!defaults.disable_pip_popout);
    assert_eq!(defaults.content_hint, ScreenShareContentHint::Text);
    assert_eq!(defaults.encoder_mode, ScreenShareEncoderMode::Auto);
    assert_eq!(defaults.scalability_mode, ScreenShareScalabilityMode::Auto);
    assert_eq!(
        defaults.audio_source_mode,
        ScreenShareAudioSourceMode::System
    );
    assert!(defaults.audio_include_sources.is_empty());
    assert!(defaults.audio_exclude_sources.is_empty());
    assert_eq!(
        old.video,
        VideoSettings {
            streaming_mode: StreamingMode::Gaming,
            frame_rate: 60,
            ..defaults
        }
    );

    // The new fields round-trip; unreadable values leave the default.
    let mut app = free_app();
    let firefox = AudioSourceMatch::from_props([("application.name", "Firefox")]);
    let odd = AudioSourceMatch::from_props([
        ("node.name", "a=b;c"),
        ("application.process.binary", "mpv"),
    ]);
    for change in [
        VoiceSettingChange::ShowMyOwnScreenShare(false),
        VoiceSettingChange::PauseOwnPreviewOnUnfocus(false),
        VoiceSettingChange::DisablePipPopout(true),
        VoiceSettingChange::ContentHint(ScreenShareContentHint::Detail),
        VoiceSettingChange::EncoderMode(ScreenShareEncoderMode::Software),
        VoiceSettingChange::ScalabilityMode(ScreenShareScalabilityMode::SingleLayer),
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::Specific),
        VoiceSettingChange::AudioIncludeSources(vec![firefox.clone(), odd.clone()]),
        VoiceSettingChange::AudioExcludeSources(vec![firefox.clone()]),
        VoiceSettingChange::ScreenShareBitrate(Some(7_000_000)),
        VoiceSettingChange::HideStreamPreview(true),
    ] {
        set(&mut app, change);
    }
    let settings = app.machine.voice.settings.clone();
    assert_ne!(settings, VoiceSettings::default());
    let stored = settings.stored();
    let loaded = VoiceSettings::from_stored(stored.iter().map(|(n, v)| (*n, v.clone())));
    assert_eq!(loaded, settings);
    assert_eq!(loaded.video.audio_include_sources, vec![firefox, odd]);

    let garbled = VoiceSettings::from_stored([
        (
            "screen_share_content_hint",
            StoredValue::Text("blurry".to_owned()),
        ),
        ("screen_share_encoder_mode", StoredValue::Int(3)),
        ("screen_share_audio_source_mode", StoredValue::Bool(true)),
        (
            "show_my_own_screen_share",
            StoredValue::Text("no".to_owned()),
        ),
        (
            "screen_share_audio_include_sources",
            StoredValue::Text("\u{1e}\u{1f}=\u{1f}garbage".to_owned()),
        ),
    ]);
    assert_eq!(garbled.video, VideoSettings::default());
}

/// #857: "Encoding GPU" is stored by the GPU's id (on this machine, like every voice
/// setting); a picked GPU that is there goes into the encode parameters, one that is gone
/// (or cannot encode) is "Automatic" while the stored choice stays; "Prefer software" needs
/// no GPU.
#[test]
fn encoding_gpu_is_stored_by_id_and_used_only_when_present() {
    let igpu = "1002:13c0@0000:13:00.0";
    let gpus = vec![
        EncoderGpu {
            id: igpu.to_owned(),
            name: "AMD Radeon 610M".to_owned(),
            kind: GpuKind::Integrated,
            display: false,
            encoder: Some("vaapi".to_owned()),
        },
        EncoderGpu {
            id: "10de:2b85@0000:01:00.0".to_owned(),
            name: "NVIDIA GeForce RTX 5090".to_owned(),
            kind: GpuKind::Discrete,
            display: true,
            encoder: Some("nvenc".to_owned()),
        },
        EncoderGpu {
            id: "8086:56a0@0000:03:00.0".to_owned(),
            name: "No encoder".to_owned(),
            kind: GpuKind::Discrete,
            display: false,
            encoder: None,
        },
    ];
    let mut app = free_app();
    assert_eq!(app.machine.voice.settings.video.encoder_gpu, None);
    app.apply(CoreEvent::Voice(VoiceEvent::EncoderGpus(gpus.clone())));
    assert_eq!(app.voice.streams.encoder_gpus, gpus);
    assert_eq!(
        encode_params(&app, 1920, 1080, VideoCodec::H264).encoder_gpu,
        None
    );

    // Present: used.
    set(
        &mut app,
        VoiceSettingChange::EncoderGpu(Some(igpu.to_owned())),
    );
    assert_eq!(
        encode_params(&app, 1920, 1080, VideoCodec::H264)
            .encoder_gpu
            .as_deref(),
        Some(igpu)
    );
    let stored = app.machine.voice.settings.stored();
    assert!(stored.contains(&(
        "screen_share_encoder_gpu",
        StoredValue::Text(igpu.to_owned())
    )));
    let loaded = VoiceSettings::from_stored(stored.iter().map(|(n, v)| (*n, v.clone())));
    assert_eq!(loaded.video.encoder_gpu.as_deref(), Some(igpu));

    // "Prefer software": no GPU.
    set(
        &mut app,
        VoiceSettingChange::EncoderMode(ScreenShareEncoderMode::Software),
    );
    assert_eq!(
        encode_params(&app, 1920, 1080, VideoCodec::H264).encoder_gpu,
        None
    );
    set(
        &mut app,
        VoiceSettingChange::EncoderMode(ScreenShareEncoderMode::Hardware),
    );
    assert_eq!(
        encode_params(&app, 1920, 1080, VideoCodec::H264)
            .encoder_gpu
            .as_deref(),
        Some(igpu)
    );

    // Absent, or without an encoder: "Automatic"; the stored choice is kept for when the GPU
    // is back.
    for gone in ["10de:ffff@0000:09:00.0", "8086:56a0@0000:03:00.0"] {
        set(
            &mut app,
            VoiceSettingChange::EncoderGpu(Some(gone.to_owned())),
        );
        assert_eq!(
            encode_params(&app, 1920, 1080, VideoCodec::H264).encoder_gpu,
            None
        );
        assert_eq!(
            app.machine.voice.settings.video.encoder_gpu.as_deref(),
            Some(gone)
        );
    }

    // Back to "Automatic": nothing stored.
    set(&mut app, VoiceSettingChange::EncoderGpu(None));
    assert!(
        !app.machine
            .voice
            .settings
            .stored()
            .iter()
            .any(|(name, _)| *name == "screen_share_encoder_gpu")
    );
    // An empty or overlong stored id is no choice.
    for value in [String::new(), "x".repeat(MAX_ENCODER_GPU_ID_BYTES + 1)] {
        let loaded =
            VoiceSettings::from_stored([("screen_share_encoder_gpu", StoredValue::Text(value))]);
        assert_eq!(loaded.video.encoder_gpu, None);
    }
}

// ---------------------------------------------------------------------------------------
// Live

#[test]
fn start_uses_the_settings() {
    let mut app = entitled_app(9_000_000);
    connect(&mut app);
    let start = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    assert!(start.iter().any(|effect| matches!(
        effect,
        Effect::Capture(CaptureCommand::Start {
            target: CaptureTarget {
                max_width: 1920,
                max_height: 1080,
                fps: 30,
            },
            ..
        })
    )));
    let started = app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 1920,
        height: 1080,
    }));
    let published = started.iter().find_map(|effect| match effect {
        Effect::Voice(VoiceCommand::PublishScreenShare { codec, params, .. }) => {
            Some((*codec, params.clone()))
        }
        _ => None,
    });
    let (codec, params) = published.expect("published");
    assert_eq!(params, encode_params(&app, 1920, 1080, codec));
    assert_eq!(params.max_bitrate, 4_500_000);
}

#[test]
fn live_setting_change_updates_capture_and_encoder() {
    let mut app = entitled_app(9_000_000);
    connect(&mut app);
    go_live(&mut app, 1920, 1080);

    // Gaming: 1440p60. The capture grows; the encoder keeps the frames it gets until the
    // capture reports the new size.
    let effects = set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Gaming),
    );
    let target = CaptureTarget {
        max_width: 2560,
        max_height: 1440,
        fps: 60,
    };
    let updates: Vec<&Effect> = effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Capture(CaptureCommand::Update { .. })
                    | Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(_))
            )
        })
        .collect();
    assert_eq!(updates.len(), 2, "{effects:?}");
    assert!(matches!(
        updates[0],
        Effect::Capture(CaptureCommand::Update { target: t, .. }) if *t == target
    ));
    let Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(params)) = updates[1] else {
        panic!("encoder update second: {updates:?}");
    };
    assert_eq!(params.fps, 60);
    assert_eq!(params.degradation, Degradation::MaintainFramerate);
    let GoLive::Live { params: live, .. } = &app.voice.streams.outgoing else {
        panic!("still live");
    };
    assert_eq!(live, params);

    // The capture reports the larger frames: the encoder follows, the capture is not told
    // again.
    let effects = app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 2560,
        height: 1440,
    }));
    let encodings: Vec<&EncodeParamsRef> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(params)) => Some(params),
            _ => None,
        })
        .collect();
    assert_eq!(encodings.len(), 1);
    assert_eq!((encodings[0].width, encodings[0].height), (2560, 1440));
    assert_eq!(encodings[0].max_bitrate, 6_000_000);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Capture(CaptureCommand::Update { .. })))
    );

    // A setting that changes nothing of the encoding sends nothing.
    let effects = set(&mut app, VoiceSettingChange::DisablePipPopout(true));
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::Capture(CaptureCommand::Update { .. })
            | Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(_))
    )));
    // The same Started again changes nothing either.
    let effects = app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 2560,
        height: 1440,
    }));
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(_))
    )));

    // A smaller preset: both are told at once, the encoder scaled into the new budget.
    let effects = set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Screenshare),
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Capture(CaptureCommand::Update {
            target: CaptureTarget {
                max_width: 1920,
                max_height: 1080,
                fps: 30,
            },
            ..
        })
    )));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(params))
            if (params.width, params.height, params.fps) == (1920, 1080, 30)
    )));
}

type EncodeParamsRef = flaxative_core::voice::EncodeParams;

#[test]
fn settings_change_while_not_live_sends_nothing() {
    let mut app = entitled_app(9_000_000);
    connect(&mut app);
    let effects = set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Gaming),
    );
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::Capture(_) | Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(_))
    )));
}

// ---------------------------------------------------------------------------------------
// The stream settings menu

#[test]
fn settings_model_hides_premium_without_premium_and_marks_it_with() {
    let free = free_app();
    let model = stream_settings_model(&free);
    assert_eq!(model.mode, StreamingMode::Screenshare);
    let labels: Vec<(&str, &str)> = model
        .modes
        .iter()
        .map(|option| (option.label, option.description))
        .collect();
    assert_eq!(
        labels,
        [
            ("Gaming", "Smooth 30 FPS at up to 720p"),
            ("Screen share", "Sharp text at 720p, up to 30 FPS"),
            ("Custom", "Dial in your own numbers"),
        ]
    );
    // No premium on this instance: only what the free tier allows is offered.
    let resolutions: Vec<ScreenshareResolution> = model
        .resolutions
        .iter()
        .map(|option| option.value)
        .collect();
    assert_eq!(
        resolutions,
        [
            ScreenshareResolution::Low480p,
            ScreenshareResolution::Medium
        ]
    );
    let rates: Vec<u32> = model
        .frame_rates
        .iter()
        .map(|option| option.value)
        .collect();
    assert_eq!(rates, [15, 30]);
    assert!(model.resolutions.iter().all(|option| !option.badge));
    let selected = model
        .resolutions
        .iter()
        .find(|option| option.selected)
        .expect("one selected");
    assert_eq!(selected.label, "720p");
    assert_eq!(selected.pick, QualityPick::None);
    // Picking 480p goes to the custom mode.
    let low = &model.resolutions[0];
    assert_eq!(
        low.pick,
        QualityPick::Write(vec![
            VoiceSettingChange::StreamingMode(StreamingMode::Custom),
            VoiceSettingChange::ScreenshareResolution(ScreenshareResolution::Low480p),
        ])
    );

    // An instance with premium, user not entitled: premium options shown with the badge,
    // and picking one opens the notice.
    let premium = app_with(well_known(None, Some(json!({"self_hosted": false}))));
    let model = stream_settings_model(&premium);
    let resolutions: Vec<(&str, bool)> = model
        .resolutions
        .iter()
        .map(|option| (option.label.as_str(), option.badge))
        .collect();
    assert_eq!(
        resolutions,
        [
            ("480p", false),
            ("720p", false),
            ("1080p", true),
            ("1440p", true),
            ("Source", true),
        ]
    );
    assert_eq!(model.resolutions[2].pick, QualityPick::Premium);
    let rates: Vec<(u32, bool, &str)> = model
        .frame_rates
        .iter()
        .map(|option| (option.value, option.badge, option.label.as_str()))
        .collect();
    assert_eq!(
        rates,
        [
            (15, false, "15 FPS"),
            (30, false, "30 FPS"),
            (60, true, "60 FPS")
        ]
    );
    assert_eq!(model.frame_rates[2].pick, QualityPick::Premium);

    // Entitled on a self-hosted instance: every option, no badge, real writes.
    let mut entitled = entitled_app(9_000_000);
    let model = stream_settings_model(&entitled);
    assert_eq!(model.resolutions.len(), 5);
    assert!(model.resolutions.iter().all(|option| !option.badge));
    assert_eq!(model.modes[0].description, "Smooth 60 FPS at up to 1440p");
    assert_eq!(
        model.modes[1].description,
        "Sharp text at up to 4K, up to 15 FPS"
    );
    assert_eq!(
        (model.resolution, model.frame_rate),
        (ScreenshareResolution::High, 30)
    );
    // Screen share mode is 1080p30; picking 60 FPS keeps 1080p in the custom mode.
    let sixty = model
        .frame_rates
        .iter()
        .find(|option| option.value == 60)
        .expect("60 offered");
    assert_eq!(
        sixty.pick,
        QualityPick::Write(vec![
            VoiceSettingChange::StreamingMode(StreamingMode::Custom),
            VoiceSettingChange::ScreenshareResolution(ScreenshareResolution::High),
            VoiceSettingChange::VideoFrameRate(60),
        ])
    );
    if let QualityPick::Write(changes) = &sixty.pick {
        for change in changes.clone() {
            set(&mut entitled, change);
        }
    }
    let model = stream_settings_model(&entitled);
    assert_eq!(model.mode, StreamingMode::Custom);
    assert_eq!(
        (model.resolution, model.frame_rate),
        (ScreenshareResolution::High, 60)
    );
}

// ---------------------------------------------------------------------------------------
// #876: a 3440×1440 monitor

/// The size the capture delivers for a `source` monitor under a box: fit, aspect kept, even,
/// never up (`flaxative-capture`'s `fit_even`).
fn box_fit((width, height): (u32, u32), target: CaptureTarget) -> (u32, u32) {
    let (mw, mh) = (target.max_width.min(width), target.max_height.min(height));
    let (w, h) = if u64::from(width) * u64::from(mh) >= u64::from(height) * u64::from(mw) {
        (
            mw,
            (u64::from(height) * u64::from(mw) / u64::from(width)) as u32,
        )
    } else {
        (
            (u64::from(width) * u64::from(mh) / u64::from(height)) as u32,
            mh,
        )
    };
    ((w & !1).max(2), (h & !1).max(2))
}

/// #876: what each resolution setting sends for an ultrawide monitor. The setting is a
/// 16:9 box; the capture fits the picture into it with its aspect kept, and the share is
/// published at exactly that size, no padding, at the setting's frame rate.
/// The sharer did not get less than they picked: the height of a 21:9 picture is just
/// smaller than the box's.
#[test]
fn an_ultrawide_monitor_is_sent_at_its_fit_in_the_box() {
    use ScreenshareResolution as R;
    let monitor = (3440, 1440);
    let table = [
        (R::Medium, (1280, 720), (1280, 534)),
        (R::High, (1920, 1080), (1920, 802)),
        (R::Ultra, (2560, 1440), (2560, 1070)),
        (R::Source, (3840, 2160), (3440, 1440)),
    ];
    for (setting, boxed, sent) in table {
        let mut app = entitled_app(9_000_000);
        set(
            &mut app,
            VoiceSettingChange::StreamingMode(StreamingMode::Custom),
        );
        set(&mut app, VoiceSettingChange::ScreenshareResolution(setting));
        set(&mut app, VoiceSettingChange::VideoFrameRate(60));
        codec_caps(
            &mut app,
            vec![CodecCap {
                codec: VideoCodec::H264,
                hardware: true,
            }],
        );
        let target = capture_target(&app);
        assert_eq!(
            (target.max_width, target.max_height, target.fps),
            (boxed.0, boxed.1, 60)
        );
        let captured = box_fit(monitor, target);
        assert_eq!(captured, sent, "{setting:?}");
        let params = encode_params(&app, captured.0, captured.1, VideoCodec::H264);
        assert_eq!(
            (params.width, params.height, params.fps),
            (sent.0, sent.1, 60)
        );
    }
}

/// #876, lead 1: the 720p30 clamp depends only on whether the codec probe found a hardware
/// H.264 encoder, never on "Encoder path": "Prefer software" with NVENC listed sends what was
/// picked; without a hardware H.264 encoder every path is held to 720p30, and other codecs
/// never are.
#[test]
fn the_software_clamp_follows_the_probe_not_the_encoder_path() {
    let mut app = entitled_app(9_000_000);
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Custom),
    );
    set(
        &mut app,
        VoiceSettingChange::ScreenshareResolution(ScreenshareResolution::High),
    );
    set(&mut app, VoiceSettingChange::VideoFrameRate(60));
    let h264 = |hardware| {
        vec![
            CodecCap {
                codec: VideoCodec::H264,
                hardware,
            },
            CodecCap {
                codec: VideoCodec::Vp9,
                hardware: false,
            },
        ]
    };
    for mode in [
        ScreenShareEncoderMode::Auto,
        ScreenShareEncoderMode::Hardware,
        ScreenShareEncoderMode::Software,
    ] {
        set(&mut app, VoiceSettingChange::EncoderMode(mode));
        codec_caps(&mut app, h264(true));
        let params = encode_params(&app, 1920, 1080, VideoCodec::H264);
        assert_eq!(
            (params.width, params.height, params.fps),
            (1920, 1080, 60),
            "{mode:?}"
        );
        codec_caps(&mut app, h264(false));
        let params = encode_params(&app, 1920, 1080, VideoCodec::H264);
        assert_eq!(
            (params.width, params.height, params.fps),
            (1280, 720, 30),
            "{mode:?}"
        );
        let params = encode_params(&app, 1920, 1080, VideoCodec::Vp9);
        assert_eq!(
            (params.width, params.height, params.fps),
            (1920, 1080, 60),
            "{mode:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// A capture device as the source (Capture card plan, Task 1; spec §4.1, §4.4)

const CARD_ID: &str = "/dev/v4l/by-id/usb-Acme_Game_Capture_SN42-video-index0";

fn card() -> SourceChoice {
    SourceChoice::Device(flaxative_core::voice::DeviceId(CARD_ID.to_owned()))
}

/// Starts a share of the card; returns the capture's start and the effects of its first
/// frame of `width` × `height`.
fn start_card(app: &mut App, width: u32, height: u32) -> (CaptureCommand, Vec<Effect>) {
    let effects = user(app, UserAction::StartScreenShare(card()));
    let start = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Capture(command @ CaptureCommand::Start { .. }) => Some(command.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no capture start in {effects:#?}"));
    let started = app.apply(CoreEvent::Capture(CaptureEvent::Started { width, height }));
    (start, started)
}

fn published_params(effects: &[Effect]) -> flaxative_core::voice::EncodeParams {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Voice(VoiceCommand::PublishScreenShare { params, .. }) => Some(params.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no publication in {effects:#?}"))
}

fn start_target(start: &CaptureCommand) -> CaptureTarget {
    match start {
        CaptureCommand::Start { target, .. } => *target,
        _ => panic!("not a start: {start:?}"),
    }
}

#[test]
fn device_context_maps_screenshare_to_gaming_and_source_to_1440p() {
    use ScreenshareResolution as R;
    use flaxative_core::voice::stream::{ShareContext, effective_quality_in};
    // The pure rule, entitled and not.
    let screen = video(StreamingMode::Screenshare, R::Medium, 30);
    assert_eq!(
        effective_quality_in(&screen, true, ShareContext::Device),
        (R::Ultra, 60)
    );
    assert_eq!(
        effective_quality_in(&screen, true, ShareContext::Display),
        (R::High, 30)
    );
    assert_eq!(
        effective_quality_in(&screen, false, ShareContext::Device),
        (R::Medium, 30)
    );
    let source = video(StreamingMode::Custom, R::Source, 60);
    assert_eq!(
        effective_quality_in(&source, true, ShareContext::Device),
        (R::Ultra, 60)
    );
    assert_eq!(
        effective_quality_in(&source, true, ShareContext::Display),
        (R::Source, 60)
    );
    assert_eq!(
        effective_quality_in(&source, false, ShareContext::Device),
        (R::Medium, 30)
    );
    let custom = video(StreamingMode::Custom, R::High, 60);
    assert_eq!(
        effective_quality_in(&custom, true, ShareContext::Device),
        (R::High, 60)
    );

    // Through the store: the defaults give the 1440p60 box, and a 1080p60 feed is sent at
    // its own size.
    let mut app = entitled_app(9_000_000);
    connect(&mut app);
    let (start, started) = start_card(&mut app, 1920, 1080);
    assert_eq!(
        start_target(&start),
        CaptureTarget {
            max_width: 2560,
            max_height: 1440,
            fps: 60,
        }
    );
    let params = published_params(&started);
    assert_eq!((params.width, params.height, params.fps), (1920, 1080, 60));
    assert_eq!(
        capture_target(&app),
        CaptureTarget {
            max_width: 2560,
            max_height: 1440,
            fps: 60,
        }
    );
    // Without the entitlement: 720p30.
    let mut app = free_app();
    connect(&mut app);
    let (start, _) = start_card(&mut app, 1280, 720);
    assert_eq!(
        start_target(&start),
        CaptureTarget {
            max_width: 1280,
            max_height: 720,
            fps: 30,
        }
    );
}

#[test]
fn device_share_is_motion_and_balanced_unless_text_or_detail() {
    let mut app = entitled_app(9_000_000);
    connect(&mut app);
    let (_, started) = start_card(&mut app, 1920, 1080);
    let params = published_params(&started);
    assert!(params.motion, "{params:?}");
    assert_eq!(params.degradation, Degradation::Balanced);
    // "Gaming": motion.
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Gaming),
    );
    let params = encode_params(&app, 1920, 1080, VideoCodec::Vp8);
    assert!(params.motion);
    assert_eq!(params.degradation, Degradation::Balanced);
    // Custom: the hint decides the motion; balanced whatever it is.
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Custom),
    );
    for (hint, motion) in [
        (ScreenShareContentHint::Text, false),
        (ScreenShareContentHint::Detail, false),
        (ScreenShareContentHint::Motion, true),
        (ScreenShareContentHint::Auto, true),
    ] {
        set(&mut app, VoiceSettingChange::ContentHint(hint));
        let params = encode_params(&app, 1920, 1080, VideoCodec::Vp8);
        assert_eq!(params.motion, motion, "{hint:?}");
        assert_eq!(params.degradation, Degradation::Balanced, "{hint:?}");
    }
    // A change reaches the running share's encoder.
    let effects = set(
        &mut app,
        VoiceSettingChange::ContentHint(ScreenShareContentHint::Text),
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(params)) if !params.motion
        )),
        "{effects:#?}"
    );
}

#[test]
fn screen_and_window_shares_encode_exactly_as_before() {
    let mut app = entitled_app(9_000_000);
    for mode in [
        StreamingMode::Screenshare,
        StreamingMode::Gaming,
        StreamingMode::Custom,
    ] {
        set(&mut app, VoiceSettingChange::StreamingMode(mode));
        for hint in [
            ScreenShareContentHint::Text,
            ScreenShareContentHint::Detail,
            ScreenShareContentHint::Motion,
            ScreenShareContentHint::Auto,
        ] {
            set(&mut app, VoiceSettingChange::ContentHint(hint));
            let params = encode_params(&app, 1920, 1080, VideoCodec::Vp9);
            assert!(!params.motion, "{mode:?} {hint:?}");
            assert_ne!(
                params.degradation,
                Degradation::Balanced,
                "{mode:?} {hint:?}"
            );
        }
    }
    // A live screen share publishes without motion, at the screen's box.
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Screenshare),
    );
    connect(&mut app);
    let started = go_live(&mut app, 1920, 1080);
    let params = published_params(&started);
    assert!(!params.motion);
    assert_eq!(params.degradation, Degradation::MaintainResolution);
    assert_eq!((params.width, params.height, params.fps), (1920, 1080, 30));
    // A device's mode report means nothing to a screen share.
    let effects = app.apply(CoreEvent::Capture(CaptureEvent::DeviceMode {
        width: 1920,
        height: 1080,
        fps: 15,
    }));
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(_))
        )),
        "{effects:#?}"
    );
}

#[test]
fn bitrate_follows_the_devices_rate() {
    let mut app = entitled_app(9_000_000);
    connect(&mut app);
    let (_, started) = start_card(&mut app, 1920, 1080);
    let at_60 = published_params(&started);
    assert_eq!(at_60.fps, 60);
    // The card delivers 30: the stream runs at 30 and its bitrate is computed for 30.
    let effects = app.apply(CoreEvent::Capture(CaptureEvent::DeviceMode {
        width: 1920,
        height: 1080,
        fps: 30,
    }));
    let updated = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(params)) => Some(params.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no update in {effects:#?}"));
    assert_eq!(updated.fps, 30);
    let expected = screen_share_bitrate(
        1920 * 1080,
        ScreenshareResolution::High,
        30,
        BitrateBudget {
            ceiling: 9_000_000,
            chosen: None,
        },
    );
    assert_eq!(updated.max_bitrate, expected);
    assert!(updated.max_bitrate < at_60.max_bitrate);
    // A mode reported before the first frame is used for the publication.
    let mut app = entitled_app(9_000_000);
    connect(&mut app);
    user(&mut app, UserAction::StartScreenShare(card()));
    app.apply(CoreEvent::Capture(CaptureEvent::DeviceMode {
        width: 1920,
        height: 1080,
        fps: 30,
    }));
    let started = app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 1920,
        height: 1080,
    }));
    assert_eq!(published_params(&started).fps, 30);
    // A device faster than the setting is held to the setting.
    let mut app = entitled_app(9_000_000);
    connect(&mut app);
    set(
        &mut app,
        VoiceSettingChange::StreamingMode(StreamingMode::Custom),
    );
    set(&mut app, VoiceSettingChange::VideoFrameRate(30));
    user(&mut app, UserAction::StartScreenShare(card()));
    app.apply(CoreEvent::Capture(CaptureEvent::DeviceMode {
        width: 1920,
        height: 1080,
        fps: 60,
    }));
    let started = app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 1920,
        height: 1080,
    }));
    assert_eq!(published_params(&started).fps, 30);
}
