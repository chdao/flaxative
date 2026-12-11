//! Codec negotiation as a sharer, and the capability advertisement (Screen share plan,
//! Task 12; spec §3.4 and §6.3 "Codec negotiation (sharer)"): the ranking of the codecs
//! this build encodes, the fork's selection rules (viewers only, 3000 ms grace, 10 000 ms
//! suppression, never upgrade, the codec kept when the last viewer leaves), op 14 on each
//! change, the republish, and the op 1 that claims only what this build decodes.

use flaxative_core::voice::LocalPublication;
use flaxative_core::voice::stream::{
    CODEC_ADVERTISEMENT_GRACE, CODEC_CHANGE_SUPPRESSION, GoLive, Selection, SelectionReason,
    ViewerCaps, hardware_encodes, rank_codecs, select_codec,
};
use flaxative_core::voice::{
    CaptureCapabilities, CaptureEvent, CaptureSourceInfo, CaptureSources, CodecCap,
    CodecPreference, ScreenShareEncoderMode, ScreenShareScalabilityMode, SourceChoice, SourceKind,
    TrackSource, VideoCodec, VideoSettings, VoiceCommand, VoiceConnection, VoiceEvent,
    VoiceSettingChange,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, TimerId, UserAction};
use fluxer_proto::rtc::{
    CODEC_NEGOTIATION_TOPIC, CodecKind, CodecMessage, CodecName, MIGRATION_TOPIC,
    NegotiationReason, SelectProtocol, SessionUpdate,
};
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

use VideoCodec::{Av1, H264, H265, Vp8, Vp9};

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`. Charlie owns "Forked", so he may stream.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

// Not in any fixture.
const BOB: Snowflake = Snowflake(1_554_249_000_000_000_002);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";
const BOBS: &str = "plain-marten";

const MY_VIDEO: &str = "TR_my_video";

// ---------------------------------------------------------------------------------------
// The ranking

fn sw(codec: VideoCodec) -> CodecCap {
    CodecCap {
        codec,
        hardware: false,
    }
}

fn hw(codec: VideoCodec) -> CodecCap {
    CodecCap {
        codec,
        hardware: true,
    }
}

fn settings(edit: impl FnOnce(&mut VideoSettings)) -> VideoSettings {
    let mut video = VideoSettings::default();
    edit(&mut video);
    video
}

/// Both switches on: AV1 (on by default since #1535) and H.265.
fn opted_in(video: &mut VideoSettings) {
    video.screen_share_av1 = true;
    video.screen_share_hevc_opt_in = true;
}

/// #231: with "Encoder path" = Prefer software, H.264 is encoded by OpenH264 even when a
/// hardware encoder lists it, so it is ranked as a software codec (after VP9); a pinned H.264
/// still goes first.
#[test]
fn prefer_software_ranks_h264_as_software() {
    let vaapi = [hw(H264), sw(Vp9), sw(Vp8)];
    let prefer_software = settings(|video| {
        video.encoder_mode = ScreenShareEncoderMode::Software;
    });
    assert_eq!(rank_codecs(&vaapi, &prefer_software), vec![Vp9, H264, Vp8]);
    // Other encoder paths keep the hardware H.264 first.
    for mode in [
        ScreenShareEncoderMode::Auto,
        ScreenShareEncoderMode::Hardware,
    ] {
        let video = settings(|video| video.encoder_mode = mode);
        assert_eq!(
            rank_codecs(&vaapi, &video),
            vec![H264, Vp9, Vp8],
            "{mode:?}"
        );
    }
    let pinned = settings(|video| {
        video.encoder_mode = ScreenShareEncoderMode::Software;
        video.preferred_screen_share_codec = CodecPreference::H264;
    });
    assert_eq!(rank_codecs(&vaapi, &pinned), vec![H264, Vp9, Vp8]);
}

/// #1535: AV1 is allowed by default, and "Automatic" uses it only where it is encoded in
/// hardware (libaom at 1080p and above takes more than a core even on a fast CPU, and nothing
/// clamps it); a pinned AV1 is honoured in software. Turned off, AV1 is gone, pinned or not.
#[test]
fn av1_by_default_only_in_hardware_unless_pinned() {
    let defaults = VideoSettings::default();
    assert!(defaults.screen_share_av1);
    // NVENC AV1 (an RTX 40): AV1 first.
    let nvidia = [hw(Av1), hw(H264), sw(Vp9), sw(Vp8)];
    assert_eq!(rank_codecs(&nvidia, &defaults), vec![Av1, H264, Vp9, Vp8]);
    // AV1 only in software (no hardware encoder at all; Windows; Linux without NVENC AV1):
    // never in "Automatic".
    let software = [sw(Av1), sw(H264), sw(Vp9), sw(Vp8)];
    assert_eq!(rank_codecs(&software, &defaults), vec![Vp9, Vp8, H264]);
    // Hardware H.264 (VAAPI) and software AV1: a viewer without H.264 gets VP9, not libaom.
    let vaapi = [sw(Av1), hw(H264), sw(Vp9), sw(Vp8)];
    assert_eq!(rank_codecs(&vaapi, &defaults), vec![H264, Vp9, Vp8]);
    assert_eq!(
        select_codec(
            &rank_codecs(&vaapi, &defaults),
            &[advertised(NATIVE)],
            None,
            None,
            false
        )
        .codec,
        Vp9
    );
    // "Temporal layers", which the NVENC AV1 encoder cannot make: AV1 would be software.
    let temporal = settings(|video| {
        video.scalability_mode = ScreenShareScalabilityMode::Temporal;
    });
    assert_eq!(rank_codecs(&nvidia, &temporal), vec![H264, Vp9, Vp8]);
    // "Prefer software": no AV1 in "Automatic", even with a hardware AV1 encoder, and H.264
    // (OpenH264 there) ranked as software (#231).
    let prefer_software = settings(|video| {
        video.encoder_mode = ScreenShareEncoderMode::Software;
    });
    assert_eq!(rank_codecs(&nvidia, &prefer_software), vec![Vp9, H264, Vp8]);
    // "Prefer hardware": AV1 in hardware first.
    let prefer_hardware = settings(|video| {
        video.encoder_mode = ScreenShareEncoderMode::Hardware;
    });
    assert_eq!(rank_codecs(&nvidia, &prefer_hardware)[0], Av1);
    // Pinned, AV1 is used in software too, on every encoder path.
    for mode in [
        ScreenShareEncoderMode::Auto,
        ScreenShareEncoderMode::Hardware,
        ScreenShareEncoderMode::Software,
    ] {
        let pinned = settings(|video| {
            video.encoder_mode = mode;
            video.preferred_screen_share_codec = CodecPreference::Av1;
        });
        assert_eq!(rank_codecs(&software, &pinned)[0], Av1, "{mode:?}");
    }
    // Turned off: no AV1, in hardware or pinned.
    let off = settings(|video| video.screen_share_av1 = false);
    assert_eq!(rank_codecs(&nvidia, &off), vec![H264, Vp9, Vp8]);
    let off_pinned = settings(|video| {
        video.screen_share_av1 = false;
        video.preferred_screen_share_codec = CodecPreference::Av1;
    });
    assert_eq!(rank_codecs(&nvidia, &off_pinned), vec![H264, Vp9, Vp8]);
}

/// #1535: what protects a viewer that cannot show AV1, now that AV1 is on by default.
#[test]
fn av1_by_default_never_reaches_a_viewer_that_cannot_decode_it() {
    let local = rank_codecs(
        &[hw(Av1), hw(H264), sw(Vp9), sw(Vp8)],
        &VideoSettings::default(),
    );
    assert_eq!(local[0], Av1);
    let pick = |viewers: &[ViewerCaps]| select_codec(&local, viewers, None, None, false).codec;
    // Every viewer decodes AV1: AV1.
    assert_eq!(pick(&[advertised(WEB), advertised(NATIVE)]), Av1);
    // A browser without AV1 decode (it advertises `decode: false` for AV1): the best codec
    // every viewer decodes.
    assert_eq!(pick(&[advertised(&[H264, Vp9, Vp8])]), H264);
    assert_eq!(
        pick(&[advertised(NATIVE), advertised(&[H264, Vp9, Vp8])]),
        Vp9
    );
    // A viewer that never advertised, once its grace is over: only H.264, VP9 or VP8.
    assert_eq!(pick(&[advertised(WEB), silent(true)]), H264);
    // A viewer that cannot decode AV1 joins a share published in AV1: it moves down (once
    // the suppression window allows).
    assert_eq!(
        select_codec(
            &local,
            &[advertised(WEB), advertised(&[H264, Vp8])],
            Some(Av1),
            Some(Av1),
            false
        ),
        changed(H264)
    );
}

/// #1163, "Automatic": hardware AV1 > hardware H.265 > hardware H.264 > software; an AV1
/// that would be encoded in software (no hardware encoder, or temporal layers asked for,
/// which the NVENC AV1 encoder cannot make) ranks behind every hardware codec.
#[test]
fn ranking_prefers_working_hardware_encoders_over_software_av1() {
    let nvidia = [hw(Av1), hw(H265), hw(H264), sw(Vp9), sw(Vp8)];
    assert_eq!(
        rank_codecs(&nvidia, &settings(opted_in)),
        vec![Av1, H265, H264, Vp9, Vp8]
    );
    // An RTX 30: no AV1 in NVENC, so no AV1 in "Automatic" (#1535).
    let ampere = [sw(Av1), hw(H265), hw(H264), sw(Vp9), sw(Vp8)];
    assert_eq!(
        rank_codecs(&ampere, &settings(opted_in)),
        vec![H265, H264, Vp9, Vp8]
    );
    // "Temporal layers" asked for: AV1 would be software, so it is left out (#1535).
    let temporal = settings(|video| {
        opted_in(video);
        video.scalability_mode = ScreenShareScalabilityMode::Temporal;
    });
    assert_eq!(rank_codecs(&nvidia, &temporal), vec![H265, H264, Vp9, Vp8]);
    assert!(!hardware_encodes(&nvidia, &temporal, Av1));
    assert!(hardware_encodes(&nvidia, &temporal, H264));
    assert!(hardware_encodes(&nvidia, &settings(opted_in), Av1));
    // An explicit AV1 is honoured, hardware or not.
    let pinned = settings(|video| {
        opted_in(video);
        video.preferred_screen_share_codec = CodecPreference::Av1;
    });
    assert_eq!(rank_codecs(&ampere, &pinned)[0], Av1);
}

#[test]
fn ranking_hardware_first_and_h264_not_hardware_order() {
    let everything_sw = [sw(Av1), sw(H265), sw(H264), sw(Vp9), sw(Vp8)];

    // Defaults: no software AV1 (#1535), no H.265. H.264 in software is clamped and comes
    // last.
    assert_eq!(
        rank_codecs(&everything_sw, &VideoSettings::default()),
        vec![Vp9, Vp8, H264]
    );
    // Both switches on: software AV1 and H.265 still only when pinned.
    assert_eq!(
        rank_codecs(&everything_sw, &settings(opted_in)),
        vec![Vp9, Vp8, H264]
    );
    // Hardware H.264: the default order, hardware codecs first.
    assert_eq!(
        rank_codecs(&[sw(Av1), hw(H264), sw(Vp9), sw(Vp8)], &settings(opted_in)),
        vec![H264, Vp9, Vp8]
    );
    // Hardware H.265 with its opt-in leads; without the opt-in it is gone.
    assert_eq!(
        rank_codecs(
            &[sw(Av1), hw(H265), hw(H264), sw(Vp9), sw(Vp8)],
            &settings(opted_in)
        ),
        vec![H265, H264, Vp9, Vp8]
    );
    assert_eq!(
        rank_codecs(
            &[sw(Av1), hw(H265), hw(H264), sw(Vp9), sw(Vp8)],
            &VideoSettings::default()
        ),
        vec![H264, Vp9, Vp8]
    );
    // The software encoder path: no hardware first, no H.265 or AV1 unless pinned, and H.264
    // in the software order (#231).
    assert_eq!(
        rank_codecs(
            &[sw(Av1), hw(H265), hw(H264), sw(Vp9), hw(Vp8)],
            &settings(|video| {
                opted_in(video);
                video.encoder_mode = ScreenShareEncoderMode::Software;
            })
        ),
        vec![Vp9, H264, Vp8]
    );
    // Hardware VP8 goes before software VP9.
    assert_eq!(
        rank_codecs(&[sw(Vp9), hw(Vp8)], &VideoSettings::default()),
        vec![Vp8, Vp9]
    );
    // A pin goes first, when it can be encoded and is allowed.
    assert_eq!(
        rank_codecs(
            &everything_sw,
            &settings(|video| video.preferred_screen_share_codec = CodecPreference::Vp8)
        ),
        vec![Vp8, Vp9, H264]
    );
    assert_eq!(
        rank_codecs(
            &everything_sw,
            &settings(|video| {
                opted_in(video);
                video.preferred_screen_share_codec = CodecPreference::H265;
            })
        ),
        vec![H265, Vp9, Vp8, H264]
    );
    // A pin whose switch is off, or that this build cannot encode, is ignored.
    assert_eq!(
        rank_codecs(
            &everything_sw,
            &settings(|video| {
                video.screen_share_av1 = false;
                video.preferred_screen_share_codec = CodecPreference::Av1;
            })
        ),
        vec![Vp9, Vp8, H264]
    );
    assert_eq!(
        rank_codecs(
            &everything_sw,
            &settings(|video| video.preferred_screen_share_codec = CodecPreference::H265)
        ),
        vec![Vp9, Vp8, H264]
    );
    assert_eq!(
        rank_codecs(
            &[sw(Vp9), sw(Vp8)],
            &settings(|video| video.preferred_screen_share_codec = CodecPreference::H264)
        ),
        vec![Vp9, Vp8]
    );
    // Nothing known: VP8, which every client has.
    assert_eq!(rank_codecs(&[], &VideoSettings::default()), vec![Vp8]);
}

// ---------------------------------------------------------------------------------------
// The selection

fn advertised(decode: &[VideoCodec]) -> ViewerCaps {
    ViewerCaps {
        decode: Some(decode.to_vec()),
        grace_over: false,
    }
}

/// A viewer that has not advertised; `grace_over` once its 3000 ms passed.
fn silent(grace_over: bool) -> ViewerCaps {
    ViewerCaps {
        decode: None,
        grace_over,
    }
}

const WEB: &[VideoCodec] = &[Av1, H264, Vp9, Vp8];
/// A native viewer: no H.264 decoder in the SDK's desktop builds.
const NATIVE: &[VideoCodec] = &[Av1, Vp9, Vp8];

struct Case {
    name: &'static str,
    caps: Vec<CodecCap>,
    video: VideoSettings,
    viewers: Vec<ViewerCaps>,
    published: Option<VideoCodec>,
    previous: Option<VideoCodec>,
    suppressed: bool,
    expected: Selection,
}

fn changed(codec: VideoCodec) -> Selection {
    Selection {
        codec,
        reason: SelectionReason::Changed,
    }
}

fn unchanged(codec: VideoCodec) -> Selection {
    Selection {
        codec,
        reason: SelectionReason::Unchanged,
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn selection_matches_fork_rules() {
    let all_hw = vec![hw(Av1), hw(H264), sw(Vp9), sw(Vp8)];
    let soft = vec![sw(Av1), sw(H264), sw(Vp9), sw(Vp8)];
    let base = |name, viewers| Case {
        name,
        caps: all_hw.clone(),
        video: settings(opted_in),
        viewers,
        published: None,
        previous: None,
        suppressed: false,
        expected: changed(Av1),
    };
    let cases = vec![
        Case {
            expected: changed(Av1),
            ..base(
                "all viewers advertise every codec",
                vec![advertised(WEB), advertised(WEB)],
            )
        },
        Case {
            expected: changed(Av1),
            ..base("no viewers: the best local codec", vec![])
        },
        Case {
            expected: changed(Av1),
            ..base(
                "a silent viewer within its grace does not count",
                vec![advertised(WEB), silent(false)],
            )
        },
        Case {
            expected: changed(H264),
            ..base(
                "a silent viewer after its grace restricts to H264/VP9/VP8",
                vec![advertised(WEB), silent(true)],
            )
        },
        Case {
            caps: soft.clone(),
            expected: changed(Vp9),
            ..base(
                "software H264 ranks after VP9 and VP8 for a silent viewer",
                vec![silent(true)],
            )
        },
        Case {
            caps: vec![hw(H264), sw(Vp9), sw(Vp8)],
            expected: changed(Vp9),
            ..base(
                "an H264-less native viewer forces VP9",
                vec![advertised(WEB), advertised(NATIVE)],
            )
        },
        Case {
            expected: changed(Vp8),
            ..base("a VP8-only viewer gets VP8", vec![advertised(&[Vp8])])
        },
        Case {
            caps: vec![sw(Vp9)],
            expected: changed(Vp8),
            ..base(
                "nothing in common: VP8 as the last resort",
                vec![advertised(&[H265])],
            )
        },
        Case {
            video: settings(|video| video.screen_share_av1 = false),
            expected: changed(H264),
            ..base("AV1 turned off removes it", vec![advertised(WEB)])
        },
        Case {
            video: VideoSettings::default(),
            expected: changed(Av1),
            ..base("hardware AV1 by default (#1535)", vec![advertised(WEB)])
        },
        Case {
            caps: soft.clone(),
            video: VideoSettings::default(),
            expected: changed(Vp9),
            ..base("no software AV1 by default (#1535)", vec![advertised(WEB)])
        },
        Case {
            video: settings(|video| {
                opted_in(video);
                video.preferred_screen_share_codec = CodecPreference::Vp9;
            }),
            expected: changed(Vp9),
            ..base(
                "a pinned codec every viewer decodes wins",
                vec![advertised(WEB), advertised(NATIVE)],
            )
        },
        Case {
            video: settings(|video| {
                opted_in(video);
                video.preferred_screen_share_codec = CodecPreference::Vp9;
            }),
            expected: changed(Av1),
            ..base(
                "a pinned codec a viewer cannot decode yields",
                vec![advertised(&[Av1, Vp8])],
            )
        },
        Case {
            previous: Some(Av1),
            published: Some(Av1),
            suppressed: true,
            expected: Selection {
                codec: Av1,
                reason: SelectionReason::Deferred { wanted: Vp9 },
            },
            ..base(
                "a change inside the suppression window is deferred",
                vec![advertised(&[Vp9, Vp8])],
            )
        },
        Case {
            previous: Some(Av1),
            published: Some(Av1),
            expected: changed(Vp9),
            ..base(
                "after the suppression window the change goes through",
                vec![advertised(&[Vp9, Vp8])],
            )
        },
        Case {
            suppressed: true,
            expected: changed(Vp9),
            ..base(
                "the first selection is never suppressed",
                vec![advertised(&[Vp9, Vp8])],
            )
        },
        Case {
            previous: Some(Vp8),
            published: Some(Vp8),
            expected: unchanged(Vp8),
            ..base(
                "never upgrade away from the published codec",
                vec![advertised(WEB)],
            )
        },
        Case {
            previous: Some(Vp9),
            published: Some(Vp9),
            expected: unchanged(Vp9),
            ..base("the codec is kept when the last viewer leaves", vec![])
        },
        Case {
            previous: Some(Vp9),
            published: None,
            expected: changed(Av1),
            ..base("without a publication there is nothing to keep", vec![])
        },
        Case {
            previous: Some(H264),
            published: Some(H264),
            expected: unchanged(H264),
            ..base(
                "the same codec again is no change",
                vec![advertised(WEB), silent(true)],
            )
        },
    ];
    assert!(cases.len() >= 12);
    for case in cases {
        let local = rank_codecs(&case.caps, &case.video);
        let selection = select_codec(
            &local,
            &case.viewers,
            case.published,
            case.previous,
            case.suppressed,
        );
        assert_eq!(selection, case.expected, "{}", case.name);
    }
}

// ---------------------------------------------------------------------------------------
// The store

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn room(app: &mut App, event: VoiceEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Voice(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn fire(app: &mut App, timer: TimerId) -> Vec<Effect> {
    app.apply(CoreEvent::Timer(timer))
}

fn log_in(app: &mut App) {
    user(
        app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(app, "READY", payload(READY));
}

fn state_with(user: Snowflake, connection: &str, overrides: Value) -> Value {
    let mut state = json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "user_id": user.0.to_string(),
        "connection_id": connection,
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
    });
    let fields = state.as_object_mut().expect("an object");
    for (key, value) in overrides.as_object().expect("an object") {
        fields.insert(key.clone(), value.clone());
    }
    state
}

fn identity(user: Snowflake, connection: &str) -> String {
    format!("user_{}_{connection}", user.0)
}

fn ada() -> String {
    identity(ADA, ADAS)
}

fn bob() -> String {
    identity(BOB, BOBS)
}

fn own_key() -> String {
    StreamKey::new(Some(FORKED), Some(HANGOUT), MINE).to_string()
}

/// Logged in and connected to "Hangout" as [`MINE`].
fn connected_app() -> (App, Vec<Effect>) {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    log_in(&mut app);
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_with(CHARLIE, MINE, json!({})),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    let effects = room(&mut app, VoiceEvent::Connected);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    (app, effects)
}

/// What this build reports: hardware H.264, software VP9 and VP8 and AV1; decodes AV1,
/// VP9 and VP8 (no H.264, as the SDK's desktop builds).
fn report_caps(app: &mut App) -> Vec<Effect> {
    room(
        app,
        VoiceEvent::CodecCapabilities {
            encode: vec![hw(H264), sw(Vp9), sw(Vp8), sw(Av1)],
            decode: vec![Av1, Vp9, Vp8],
        },
    )
}

/// A participant joins the room, with a voice state in "Hangout" (`overrides` on it).
fn joins(app: &mut App, user: Snowflake, connection: &str, overrides: Value) -> Vec<Effect> {
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        state_with(user, connection, overrides),
    );
    room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity(user, connection),
        },
    )
}

/// The op 1 of a client that decodes `decode` (and encodes nothing).
fn advert_decoding(decode: &[CodecName]) -> Vec<u8> {
    SelectProtocol::with_capabilities("rtc_theirs".to_owned(), &[], decode).encode()
}

fn data(app: &mut App, from: &str, topic: &str, payload: Vec<u8>) -> Vec<Effect> {
    room(
        app,
        VoiceEvent::Data {
            identity: from.to_owned(),
            topic: topic.to_owned(),
            payload,
        },
    )
}

/// The codec-negotiation messages among the effects, in order.
fn messages(effects: &[Effect]) -> Vec<CodecMessage> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::PublishData {
                topic,
                payload,
                reliable,
            }) if topic == CODEC_NEGOTIATION_TOPIC => {
                assert!(*reliable, "negotiation messages are reliable");
                Some(CodecMessage::parse(payload).expect("a valid codec message"))
            }
            _ => None,
        })
        .collect()
}

fn adverts(effects: &[Effect]) -> Vec<SelectProtocol> {
    messages(effects)
        .into_iter()
        .filter_map(|message| match message {
            CodecMessage::SelectProtocol(advert) => Some(advert),
            _ => None,
        })
        .collect()
}

fn session_updates(effects: &[Effect]) -> Vec<SessionUpdate> {
    messages(effects)
        .into_iter()
        .filter_map(|message| match message {
            CodecMessage::SessionUpdate(update) => Some(update),
            _ => None,
        })
        .collect()
}

fn republishes(effects: &[Effect]) -> Vec<VideoCodec> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::RepublishScreenShare { codec }) => Some(*codec),
            _ => None,
        })
        .collect()
}

fn published_codec(effects: &[Effect]) -> Option<VideoCodec> {
    effects.iter().find_map(|effect| match effect {
        Effect::Voice(VoiceCommand::PublishScreenShare { codec, .. }) => Some(*codec),
        _ => None,
    })
}

fn timers(effects: &[Effect], after: std::time::Duration) -> Vec<TimerId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after: wait } if *wait == after => Some(*id),
            _ => None,
        })
        .collect()
}

/// `(encode, decode)` of each video codec in an advertisement.
fn flags(advert: &SelectProtocol) -> Vec<(CodecName, bool, bool)> {
    advert
        .codecs
        .iter()
        .filter(|codec| codec.kind == CodecKind::Video)
        .map(|codec| (codec.name, codec.encode, codec.decode))
        .collect()
}

fn sources() -> CaptureSources {
    CaptureSources {
        sources: vec![CaptureSourceInfo {
            id: "screen-1".to_owned(),
            kind: SourceKind::Screen,
            title: "Screen 1".to_owned(),
            app_name: None,
            pid: None,
            hints: Default::default(),
        }],
        capabilities: CaptureCapabilities {
            in_app_picker: true,
            window_audio: true,
        },
    }
}

/// Starts a share up to the capture's start; returns the effects of that start.
fn start_share(app: &mut App) -> Vec<Effect> {
    app.apply(CoreEvent::Capture(CaptureEvent::Sources(sources())));
    user(app, UserAction::OpenScreenSharePicker { switch: false });
    user(
        app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 1920,
        height: 1080,
    }))
}

/// The room confirms the share's video; returns the effects.
fn video_published(app: &mut App, sid: &str) -> Vec<Effect> {
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    room(
        app,
        VoiceEvent::LocalTrackPublished {
            sid: sid.to_owned(),
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(share),
        },
    )
}

fn live_codec(app: &App) -> Option<VideoCodec> {
    match &app.voice.streams.outgoing {
        GoLive::Live { codec, .. } => Some(*codec),
        _ => None,
    }
}

const WEB_NAMES: &[CodecName] = &[
    CodecName::Av1,
    CodecName::H264,
    CodecName::Vp9,
    CodecName::Vp8,
];

#[test]
fn advert_switches_to_capabilities_and_never_claims_missing_decoder() {
    let (mut app, effects) = connected_app();
    // Before the capabilities: voice only.
    let sent = adverts(&effects);
    assert_eq!(sent.len(), 1);
    assert!(
        flags(&sent[0])
            .iter()
            .all(|(_, encode, decode)| !encode && !decode)
    );

    // The capabilities arrive in the room: the advertisement goes out again with them.
    let effects = report_caps(&mut app);
    let sent = adverts(&effects);
    assert_eq!(sent.len(), 1, "{effects:#?}");
    assert_eq!(
        flags(&sent[0]),
        vec![
            // AV1 is encoded in software only when pinned (#1535), H.265 not at all.
            (CodecName::Av1, false, true),
            (CodecName::H265, false, false),
            // No H.264 decoder: never claimed.
            (CodecName::H264, true, false),
            (CodecName::Vp9, true, true),
            (CodecName::Vp8, true, true),
        ]
    );
    assert_eq!(
        sent[0].rtc_connection_id.as_deref(),
        app.voice.advert.rtc_connection_id()
    );

    // Every later advertisement carries them too.
    let effects = room(&mut app, VoiceEvent::ParticipantJoined { identity: ada() });
    let sent = adverts(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(flags(&sent[0])[2], (CodecName::H264, true, false));

    // A settings change that changes what is encoded is advertised; one that does not, not.
    let effects = user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::PreferredScreenShareCodec(
            CodecPreference::Av1,
        )),
    );
    let sent = adverts(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(flags(&sent[0])[0], (CodecName::Av1, true, true));
    let effects = user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::VideoFrameRate(60)),
    );
    assert!(adverts(&effects).is_empty());

    // A next room starts with the capabilities already known.
    user(&mut app, UserAction::LeaveVoice);
    let effects = {
        user(
            &mut app,
            UserAction::JoinVoice {
                guild_id: Some(FORKED),
                channel_id: HANGOUT,
            },
        );
        dispatch(
            &mut app,
            "VOICE_STATE_UPDATE",
            state_with(CHARLIE, MINE, json!({})),
        );
        dispatch(
            &mut app,
            "VOICE_SERVER_UPDATE",
            payload(VOICE_SERVER_UPDATE),
        );
        room(&mut app, VoiceEvent::Connected)
    };
    let sent = adverts(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(flags(&sent[0])[2], (CodecName::H264, true, false));
}

#[test]
fn op14_on_change_only() {
    let (mut app, _) = connected_app();
    report_caps(&mut app);
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ScreenShareAv1(true)),
    );
    joins(&mut app, ADA, ADAS, json!({}));
    data(
        &mut app,
        &ada(),
        CODEC_NEGOTIATION_TOPIC,
        advert_decoding(WEB_NAMES),
    );

    // Nothing is announced before a share.
    let effects = start_share(&mut app);
    assert_eq!(published_codec(&effects), Some(H264));
    let updates = session_updates(&effects);
    assert_eq!(updates.len(), 1, "{effects:#?}");
    assert_eq!(updates[0].video_codec, CodecName::H264);
    assert!(updates[0].media_session_id.starts_with("media_"));
    // The sharer's own advertisement goes with it.
    assert!(
        updates[0]
            .codecs
            .iter()
            .any(|codec| codec.name == CodecName::H264 && codec.encode && !codec.decode)
    );
    let first_session = updates[0].media_session_id.clone();
    assert_eq!(
        app.voice.streams.negotiation.media_session_id(),
        Some(first_session.as_str())
    );
    video_published(&mut app, MY_VIDEO);

    // The same advertisement again, a participant that decodes everything: no change.
    let effects = data(
        &mut app,
        &ada(),
        CODEC_NEGOTIATION_TOPIC,
        advert_decoding(WEB_NAMES),
    );
    assert!(session_updates(&effects).is_empty());
    let effects = joins(&mut app, BOB, BOBS, json!({}));
    assert!(session_updates(&effects).is_empty());
    let effects = data(
        &mut app,
        &bob(),
        CODEC_NEGOTIATION_TOPIC,
        advert_decoding(WEB_NAMES),
    );
    assert!(session_updates(&effects).is_empty());

    // A viewer that cannot decode H.264 changes it; a new media session goes with it.
    let effects = data(
        &mut app,
        &bob(),
        CODEC_NEGOTIATION_TOPIC,
        advert_decoding(&[CodecName::Vp9, CodecName::Vp8]),
    );
    // Inside the 10 s after the publication: deferred.
    assert!(session_updates(&effects).is_empty());
    let suppression = app
        .voice
        .streams
        .negotiation
        .suppression_timer()
        .expect("a suppression window runs");
    let effects = fire(&mut app, suppression);
    let updates = session_updates(&effects);
    assert_eq!(updates.len(), 1, "{effects:#?}");
    assert_eq!(updates[0].video_codec, CodecName::Vp9);
    assert_eq!(updates[0].reason, NegotiationReason::Data);
    assert_ne!(updates[0].media_session_id, first_session);
    assert_eq!(timers(&effects, CODEC_CHANGE_SUPPRESSION).len(), 1);

    // Bob leaves: never an upgrade back.
    let effects = room(&mut app, VoiceEvent::ParticipantLeft { identity: bob() });
    assert!(session_updates(&effects).is_empty());
    assert!(republishes(&effects).is_empty());
    // Ada leaves too, the last one: the codec stays.
    let effects = room(&mut app, VoiceEvent::ParticipantLeft { identity: ada() });
    assert!(session_updates(&effects).is_empty());
    assert_eq!(live_codec(&app), Some(Vp9));
}

#[test]
fn republish_command_on_codec_change() {
    let (mut app, _) = connected_app();
    report_caps(&mut app);
    let effects = start_share(&mut app);
    // Nobody else in the room: the best local codec.
    assert_eq!(published_codec(&effects), Some(H264));
    video_published(&mut app, MY_VIDEO);
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_with(
            CHARLIE,
            MINE,
            json!({ "self_stream": true, "viewer_stream_keys": [own_key()] }),
        ),
    );

    // Ada joins without saying anything: within her grace nothing changes.
    let effects = joins(&mut app, ADA, ADAS, json!({}));
    assert!(republishes(&effects).is_empty());
    let grace = timers(&effects, CODEC_ADVERTISEMENT_GRACE);
    assert_eq!(grace.len(), 1, "{effects:#?}");
    // Her grace is over after the suppression window: H.264 is a compatibility codec, so
    // nothing changes either.
    let suppression = app
        .voice
        .streams
        .negotiation
        .suppression_timer()
        .expect("a suppression window runs");
    fire(&mut app, suppression);
    let effects = fire(&mut app, grace[0]);
    assert!(republishes(&effects).is_empty());
    assert!(session_updates(&effects).is_empty());

    // She says she decodes no H.264: break-before-make to VP9.
    let effects = data(
        &mut app,
        &ada(),
        CODEC_NEGOTIATION_TOPIC,
        advert_decoding(&[CodecName::Av1, CodecName::Vp9, CodecName::Vp8]),
    );
    assert_eq!(republishes(&effects), vec![Vp9], "{effects:#?}");
    let op14 = position(
        &effects,
        |effect| matches!(effect, Effect::Voice(VoiceCommand::PublishData { topic, .. }) if topic == CODEC_NEGOTIATION_TOPIC),
    );
    let republish = position(&effects, |effect| {
        matches!(
            effect,
            Effect::Voice(VoiceCommand::RepublishScreenShare { .. })
        )
    });
    assert!(op14 < republish, "op 14 announces the codec first");
    assert_eq!(live_codec(&app), Some(Vp9));
    // VP9 is encoded with temporal layers: the encoder hears of it after the republish.
    let update = effects.iter().position(|effect| {
        matches!(
            effect,
            Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(params))
                if params.scalability_mode.as_deref() == Some("L1T3")
        )
    });
    assert!(
        update.is_some_and(|update| update > republish),
        "{effects:#?}"
    );

    // The republished video: the share goes on under its new id, the gateway hears nothing.
    room(
        &mut app,
        VoiceEvent::LocalTrackUnpublished {
            sid: MY_VIDEO.to_owned(),
        },
    );
    let effects = video_published(&mut app, "TR_my_video_2");
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SendGateway(_))),
        "{effects:#?}"
    );
    assert!(matches!(
        &app.voice.streams.outgoing,
        GoLive::Live { video_sid: Some(sid), codec: Vp9, .. } if sid == "TR_my_video_2"
    ));
    // A new publication starts a new suppression window.
    assert_eq!(timers(&effects, CODEC_CHANGE_SUPPRESSION).len(), 1);

    // Stopping ends the negotiation of the share.
    user(&mut app, UserAction::StopScreenShare);
    assert_eq!(app.voice.streams.negotiation.selected(), None);
}

/// #842: a share published in H.265 (NVENC lists it, so the SDK keeps it) that the room says
/// goes out in VP8 (`livekit-server` 1.12 does not take H.265; WebRTC then sends libvpx) moves
/// at once to the next codec, hardware H.264, within the suppression window, and no share of
/// this room picks H.265 again. A share sent in the codec asked for changes nothing.
#[test]
fn a_codec_the_server_did_not_take_is_left_out_for_the_room() {
    let (mut app, _) = connected_app();
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ScreenShareHevcOptIn(true)),
    );
    room(
        &mut app,
        VoiceEvent::CodecCapabilities {
            encode: vec![hw(H265), hw(H264), sw(Vp9), sw(Vp8)],
            decode: vec![H264, Vp9, Vp8],
        },
    );
    let effects = start_share(&mut app);
    assert_eq!(published_codec(&effects), Some(H265));
    video_published(&mut app, MY_VIDEO);

    // NVENC runs H.265 as asked: nothing to do.
    let effects = room(
        &mut app,
        VoiceEvent::EncoderStats {
            codec: H265,
            implementation: "NVIDIA H265 Encoder".to_owned(),
            hardware: true,
            fps: 60.0,
            bitrate: 6_000_000,
        },
    );
    assert!(republishes(&effects).is_empty(), "{effects:#?}");
    assert!(app.voice.streams.negotiation.refused().is_empty());

    // The room says the share goes out in VP8: H.264 at once, though the window of the
    // publication still runs, announced (op 14) before the republish.
    assert!(app.voice.streams.negotiation.suppression_timer().is_some());
    let effects = room(
        &mut app,
        VoiceEvent::ScreenShareCodecRefused {
            asked: H265,
            sent: Vp8,
        },
    );
    assert_eq!(republishes(&effects), vec![H264], "{effects:#?}");
    let updates = session_updates(&effects);
    assert_eq!(updates.len(), 1, "{effects:#?}");
    assert_eq!(updates[0].video_codec, CodecName::H264);
    assert_eq!(live_codec(&app), Some(H264));
    assert_eq!(app.voice.streams.negotiation.refused(), &[H265]);

    // A late word on the first publication changes nothing more.
    let effects = room(
        &mut app,
        VoiceEvent::ScreenShareCodecRefused {
            asked: H265,
            sent: Vp8,
        },
    );
    assert!(republishes(&effects).is_empty(), "{effects:#?}");
    assert!(session_updates(&effects).is_empty(), "{effects:#?}");
    assert_eq!(live_codec(&app), Some(H264));

    // The next share of this room starts in H.264.
    room(
        &mut app,
        VoiceEvent::LocalTrackUnpublished {
            sid: MY_VIDEO.to_owned(),
        },
    );
    video_published(&mut app, "TR_my_video_2");
    user(&mut app, UserAction::StopScreenShare);
    room(
        &mut app,
        VoiceEvent::LocalTrackUnpublished {
            sid: "TR_my_video_2".to_owned(),
        },
    );
    let effects = start_share(&mut app);
    assert_eq!(published_codec(&effects), Some(H264), "{effects:#?}");
}

#[test]
fn viewers_are_those_watching_or_unknown() {
    let (mut app, _) = connected_app();
    report_caps(&mut app);
    // Ada watches nothing and decodes VP8 only; before the publication everybody counts.
    joins(&mut app, ADA, ADAS, json!({ "viewer_stream_keys": [] }));
    data(
        &mut app,
        &ada(),
        CODEC_NEGOTIATION_TOPIC,
        advert_decoding(&[CodecName::Vp8]),
    );
    let effects = start_share(&mut app);
    assert_eq!(published_codec(&effects), Some(Vp8));

    // Once published only viewers count; Ada is not one, but there is no upgrade.
    let (mut app, _) = connected_app();
    report_caps(&mut app);
    start_share(&mut app);
    video_published(&mut app, MY_VIDEO);
    let suppression = app
        .voice
        .streams
        .negotiation
        .suppression_timer()
        .expect("a suppression window runs");
    fire(&mut app, suppression);
    let effects = joins(&mut app, ADA, ADAS, json!({ "viewer_stream_keys": [] }));
    assert!(republishes(&effects).is_empty());
    let effects = data(
        &mut app,
        &ada(),
        CODEC_NEGOTIATION_TOPIC,
        advert_decoding(&[CodecName::Vp8]),
    );
    assert!(republishes(&effects).is_empty(), "{effects:#?}");
    // She starts watching: now she counts.
    let effects = dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_with(ADA, ADAS, json!({ "viewer_stream_keys": [own_key()] })),
    );
    assert_eq!(republishes(&effects), vec![Vp8], "{effects:#?}");
}

#[test]
fn migration_messages_ignored() {
    let (mut app, _) = connected_app();
    report_caps(&mut app);
    start_share(&mut app);
    video_published(&mut app, MY_VIDEO);
    joins(&mut app, ADA, ADAS, json!({}));
    for payload in [
        br#"{"op":1,"d":{"migration_id":"m1","from_track_sid":"TR_a","candidate_track_sid":"TR_b","codec":"VP9"}}"#.to_vec(),
        br#"{"op":3,"d":{}}"#.to_vec(),
        b"not json".to_vec(),
        vec![0xff; 8192],
        Vec::new(),
    ] {
        let effects = data(&mut app, &ada(), MIGRATION_TOPIC, payload);
        assert!(messages(&effects).is_empty(), "{effects:#?}");
        assert!(republishes(&effects).is_empty());
        assert_eq!(live_codec(&app), Some(H264));
    }
    // Garbage on the negotiation topic is dropped as well.
    let effects = data(&mut app, &ada(), CODEC_NEGOTIATION_TOPIC, b"{".to_vec());
    assert!(messages(&effects).is_empty());
    assert!(republishes(&effects).is_empty());
}

/// Where the first effect matching `pred` is.
fn position(effects: &[Effect], pred: impl Fn(&Effect) -> bool) -> usize {
    effects
        .iter()
        .position(pred)
        .unwrap_or_else(|| panic!("no such effect in {effects:#?}"))
}
