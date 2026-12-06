//! Stream details (#1166): the panel of a video tile's info mark. Its rows from recorded
//! statistics (a sender and a receiver, missing values, the software encoder where a
//! hardware one was expected), the units, and when the statistics are read: at once when
//! the panel opens, then once a second while it is open, never while none is.

use std::time::Duration;

use flaxative_core::voice::details::{
    self, AudioCarries, DetailRow, DetailsTarget, POLL_INTERVAL, QualityLimit, ReceivedStats,
    SenderContext, SentAudio, SentLayer, SentStats, ShareAudioInfo, TrackStats, bitrate_label,
    bitrate_of_label, received_rows, sent_rows, stream_details,
};
use flaxative_core::voice::stream::GoLive;
use flaxative_core::voice::{
    CaptureCapabilities, CaptureEvent, CaptureSourceInfo, CaptureSources, CodecCap,
    LocalPublication, SourceChoice, SourceKind, TrackSource, VideoCodec, VoiceCommand,
    VoiceConnection, VoiceEvent,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, TimerId, UserAction};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const GENERAL: Snowflake = Snowflake(1_554_245_927_860_961_281);

const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";
const MY_VIDEO: &str = "TR_my_video";
const MY_AUDIO: &str = "TR_my_audio";
const ADA_SCREEN: &str = "TR_ada_screen";

// ---------------------------------------------------------------------------------------
// The store, driven as the runtime drives it.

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

fn state_with(user: Snowflake, connection: &str, overrides: &Value) -> Value {
    let mut state = json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "user_id": user.0.to_string(),
        "connection_id": connection,
        "mute": false, "deaf": false, "self_mute": false, "self_deaf": false,
        "self_video": false, "self_stream": false,
    });
    let fields = state.as_object_mut().expect("an object");
    for (key, value) in overrides.as_object().expect("an object") {
        fields.insert(key.clone(), value.clone());
    }
    state
}

/// Logged in and connected to "Hangout", Ada there sharing her screen ([`ADA_SCREEN`]).
fn in_call() -> App {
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
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(&mut app, "READY", payload(READY));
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
        state_with(CHARLIE, MINE, &json!({})),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    room(&mut app, VoiceEvent::Connected);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_with(ADA, ADAS, &json!({ "self_stream": true })),
    );
    let identity = format!("user_{}_{ADAS}", ADA.0);
    room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: identity.clone(),
        },
    );
    room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity,
            sid: ADA_SCREEN.to_owned(),
            source: TrackSource::ScreenShare,
        },
    );
    app
}

/// Charlie shares a 2560×1440 screen on a build with a hardware encoder for every codec.
fn sharing() -> App {
    let mut app = in_call();
    room(
        &mut app,
        VoiceEvent::CodecCapabilities {
            encode: VideoCodec::ALL
                .iter()
                .map(|codec| CodecCap {
                    codec: *codec,
                    hardware: true,
                })
                .collect(),
            decode: VideoCodec::ALL.to_vec(),
        },
    );
    app.apply(CoreEvent::Capture(CaptureEvent::Sources(CaptureSources {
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
    })));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 2560,
        height: 1440,
    }));
    let share = app.voice.streams.own_share().expect("publishing");
    for (sid, source) in [
        (MY_VIDEO, TrackSource::ScreenShare),
        (MY_AUDIO, TrackSource::ScreenShareAudio),
    ] {
        room(
            &mut app,
            VoiceEvent::LocalTrackPublished {
                sid: sid.to_owned(),
                source,
                publication: LocalPublication::Share(share),
            },
        );
    }
    assert!(app.voice.streams.outgoing.is_published());
    app
}

fn reads(effects: &[Effect]) -> Vec<DetailsTarget> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::ReadStreamStats(target)) => Some(target.clone()),
            _ => None,
        })
        .collect()
}

fn poll_timer(effects: &[Effect]) -> Option<TimerId> {
    effects.iter().find_map(|effect| match effect {
        Effect::Schedule { id, after } if *after == POLL_INTERVAL => Some(*id),
        _ => None,
    })
}

fn remote() -> DetailsTarget {
    DetailsTarget::Remote {
        sid: ADA_SCREEN.to_owned(),
    }
}

fn row<'a>(rows: &'a [DetailRow], label: &str) -> Option<&'a DetailRow> {
    rows.iter().find(|row| row.label == label)
}

fn value(rows: &[DetailRow], label: &str) -> Option<String> {
    row(rows, label).map(|row| row.value.clone())
}

// ---------------------------------------------------------------------------------------
// Recorded statistics: what the room read of a real share (AV1, 2560×1440 at 60 fps) and
// of a received 1080p60 stream, one second apart.

const SECOND: i64 = 1_000_000;

fn sent(at: i64, bytes: u64, audio_bytes: u64) -> SentStats {
    SentStats {
        timestamp_us: at,
        codec: Some(VideoCodec::Av1),
        layers: vec![SentLayer {
            rid: String::new(),
            width: 2560,
            height: 1440,
            fps: 60.0,
            bytes_sent: bytes,
            frames_encoded: 600,
            active: true,
            encoder: "libaom".to_owned(),
            hardware: false,
            limitation: QualityLimit::Cpu,
            scalability_mode: String::new(),
        }],
        source: Some((3840, 2160)),
        round_trip: Some(0.024),
        fraction_lost: Some(0.003),
        audio: Some(SentAudio {
            timestamp_us: at,
            bytes_sent: audio_bytes,
        }),
    }
}

fn received(at: i64, bytes: u64, packets: u64, lost: i64, frames: u64) -> ReceivedStats {
    ReceivedStats {
        timestamp_us: at,
        codec: Some(VideoCodec::H264),
        width: 1920,
        height: 1080,
        fps: 0.0,
        frames_received: frames,
        frames_decoded: u32::try_from(frames).expect("small"),
        frames_dropped: 12,
        freeze_count: 1,
        bytes_received: bytes,
        packets_received: packets,
        packets_lost: lost,
        jitter: 0.004,
        decoder: "NVIDIA H264 Decoder".to_owned(),
        hardware: true,
        simulcast: false,
        published: None,
    }
}

fn share_context() -> SenderContext {
    SenderContext {
        codec: Some(VideoCodec::Av1),
        max_bitrate: Some(20_000_000),
        captured: Some((3840, 2160)),
        scalability_mode: Some("L1T3".to_owned()),
        hardware_expected: false,
        encoder: None,
        given_up: None,
        audio: Some(ShareAudioInfo::On(AudioCarries::System)),
    }
}

// ---------------------------------------------------------------------------------------
// Formatting.

#[test]
fn bit_rates_read_in_kbit_under_one_mbit_and_mbit_with_one_decimal_above() {
    assert_eq!(bitrate_label(0.0), "0 kbit/s");
    assert_eq!(bitrate_label(850_000.0), "850 kbit/s");
    assert_eq!(bitrate_label(999_400.0), "999 kbit/s");
    // Rounds up to a megabit: said in Mbit/s.
    assert_eq!(bitrate_label(999_700.0), "1.0 Mbit/s");
    assert_eq!(bitrate_label(1_000_000.0), "1.0 Mbit/s");
    assert_eq!(bitrate_label(8_420_000.0), "8.4 Mbit/s");
    assert_eq!(bitrate_label(-5.0), "0 kbit/s");
    assert_eq!(
        bitrate_of_label(8_420_000.0, 20_000_000.0),
        "8.4 of 20 Mbit/s"
    );
    assert_eq!(
        bitrate_of_label(8_420_000.0, 2_500_000.0),
        "8.4 of 2.5 Mbit/s"
    );
    assert_eq!(
        bitrate_of_label(850_000.0, 20_000_000.0),
        "850 kbit/s of 20 Mbit/s"
    );
    assert_eq!(bitrate_of_label(300_000.0, 600_000.0), "300 of 600 kbit/s");
    assert_eq!(details::size_label(2560, 1440), "2560 \u{d7} 1440");
    assert_eq!(details::codec_label(VideoCodec::H265), "H.265");
}

// ---------------------------------------------------------------------------------------
// The sender's rows.

#[test]
fn a_sent_share_shows_what_it_sends() {
    let before = sent(10 * SECOND, 1_000_000, 100_000);
    let now = sent(11 * SECOND, 2_050_000, 116_000);
    let rows = sent_rows(Some(&before), &now, &share_context());
    let labels: Vec<&str> = rows.iter().map(|row| row.label).collect();
    assert_eq!(
        labels,
        [
            details::RESOLUTION,
            details::CAPTURED,
            details::CODEC,
            details::ENCODER,
            details::BITRATE,
            details::QUALITY_LIMIT,
            details::LAYERS,
            details::AUDIO,
            details::ROUND_TRIP,
            details::PACKETS_LOST,
        ]
    );
    assert_eq!(
        value(&rows, details::RESOLUTION).as_deref(),
        Some("2560 \u{d7} 1440, 60 fps")
    );
    assert_eq!(
        value(&rows, details::CAPTURED).as_deref(),
        Some("3840 \u{d7} 2160")
    );
    assert_eq!(value(&rows, details::CODEC).as_deref(), Some("AV1"));
    // 1 050 000 bytes in one second.
    assert_eq!(
        value(&rows, details::BITRATE).as_deref(),
        Some("8.4 of 20 Mbit/s")
    );
    assert_eq!(
        value(&rows, details::ENCODER).as_deref(),
        Some("libaom, software")
    );
    assert!(!row(&rows, details::ENCODER).expect("encoder").warning);
    assert_eq!(value(&rows, details::QUALITY_LIMIT).as_deref(), Some("CPU"));
    assert_eq!(value(&rows, details::LAYERS).as_deref(), Some("L1T3"));
    // 16 000 bytes in one second.
    assert_eq!(
        value(&rows, details::AUDIO).as_deref(),
        Some("On, 128 kbit/s, whole system")
    );
    assert_eq!(value(&rows, details::ROUND_TRIP).as_deref(), Some("24 ms"));
    assert_eq!(
        value(&rows, details::PACKETS_LOST).as_deref(),
        Some("0.3 %")
    );
}

/// The first reading has no rates yet, and what the statistics do not report is left out:
/// no bitrate, no captured size equal to the sent one, no round trip, no layers of one.
#[test]
fn unknown_values_are_left_out() {
    let mut now = sent(SECOND, 1_000, 100);
    now.source = Some((2560, 1440));
    now.round_trip = None;
    now.fraction_lost = None;
    now.audio = None;
    now.codec = None;
    now.layers[0].fps = 0.0;
    now.layers[0].encoder = String::new();
    let context = SenderContext {
        captured: Some((2560, 1440)),
        scalability_mode: Some("L1T1".to_owned()),
        audio: Some(ShareAudioInfo::On(AudioCarries::Applications(2))),
        ..SenderContext::default()
    };
    let rows = sent_rows(None, &now, &context);
    let labels: Vec<&str> = rows.iter().map(|row| row.label).collect();
    assert_eq!(
        labels,
        [details::RESOLUTION, details::QUALITY_LIMIT, details::AUDIO]
    );
    assert_eq!(
        value(&rows, details::RESOLUTION).as_deref(),
        Some("2560 \u{d7} 1440")
    );
    assert_eq!(
        value(&rows, details::AUDIO).as_deref(),
        Some("On, 2 applications")
    );

    // Nothing reported at all: no row.
    assert!(sent_rows(None, &SentStats::default(), &SenderContext::default()).is_empty());
    assert!(received_rows(None, &ReceivedStats::default()).is_empty());
}

/// #1163: the share runs on a software encoder where a hardware one was expected. The row
/// is a warning, and one sentence says why when the reason is known.
#[test]
fn a_software_encoder_where_hardware_was_expected_is_a_warning() {
    let before = sent(10 * SECOND, 1_000_000, 0);
    let now = sent(11 * SECOND, 2_000_000, 0);
    let expected = SenderContext {
        hardware_expected: true,
        ..share_context()
    };
    let rows = sent_rows(Some(&before), &now, &expected);
    let encoder = row(&rows, details::ENCODER).expect("the encoder row");
    assert_eq!(encoder.value, "libaom, software");
    assert!(encoder.warning);
    assert_eq!(
        encoder.note.as_deref(),
        Some("A hardware encoder was expected for this codec.")
    );

    let given_up = SenderContext {
        given_up: Some("it stalled for 3 s.".to_owned()),
        ..expected.clone()
    };
    let rows = sent_rows(Some(&before), &now, &given_up);
    assert_eq!(
        row(&rows, details::ENCODER).and_then(|row| row.note.as_deref()),
        Some("The hardware encoder was given up: it stalled for 3 s.")
    );

    // The share's own statistics name the encoder that runs (the pre-encoded path's own
    // encoder on Windows): it wins over the RTC statistics, and a hardware one is no warning.
    let named = SenderContext {
        encoder: Some(("NVIDIA AV1 Encoder".to_owned(), true)),
        ..expected
    };
    let rows = sent_rows(Some(&before), &now, &named);
    let encoder = row(&rows, details::ENCODER).expect("the encoder row");
    assert_eq!(encoder.value, "NVIDIA AV1 Encoder, hardware");
    assert!(!encoder.warning);
    assert_eq!(encoder.note, None);
}

/// A simulcast camera: its layers, largest first; the bitrate is theirs together.
#[test]
fn simulcast_layers_are_listed() {
    let layer = |rid: &str, width, height, bytes| SentLayer {
        rid: rid.to_owned(),
        width,
        height,
        fps: 30.0,
        bytes_sent: bytes,
        active: true,
        encoder: "libvpx".to_owned(),
        ..SentLayer::default()
    };
    let stats = |at, scale: u64| SentStats {
        timestamp_us: at,
        codec: Some(VideoCodec::Vp8),
        layers: vec![
            layer("q", 320, 180, 10_000 * scale),
            layer("f", 1280, 720, 200_000 * scale),
            layer("h", 640, 360, 40_000 * scale),
        ],
        ..SentStats::default()
    };
    let context = SenderContext {
        max_bitrate: Some(2_500_000),
        ..SenderContext::default()
    };
    let rows = sent_rows(Some(&stats(0, 1)), &stats(2 * SECOND, 2), &context);
    assert_eq!(
        value(&rows, details::RESOLUTION).as_deref(),
        Some("1280 \u{d7} 720, 30 fps")
    );
    assert_eq!(
        value(&rows, details::LAYERS).as_deref(),
        Some("3 simulcast: 1280 \u{d7} 720, 640 \u{d7} 360, 320 \u{d7} 180")
    );
    // 250 000 bytes in two seconds.
    assert_eq!(
        value(&rows, details::BITRATE).as_deref(),
        Some("1.0 of 2.5 Mbit/s")
    );
}

// ---------------------------------------------------------------------------------------
// The receiver's rows.

#[test]
fn a_received_stream_shows_what_arrives() {
    let before = received(5 * SECOND, 3_000_000, 10_000, 10, 300);
    let now = received(6 * SECOND, 3_762_500, 10_995, 15, 360);
    let rows = received_rows(Some(&before), &now);
    let labels: Vec<&str> = rows.iter().map(|row| row.label).collect();
    assert_eq!(
        labels,
        [
            details::RESOLUTION,
            details::CODEC,
            details::DECODER,
            details::BITRATE,
            details::PACKETS_LOST,
            details::JITTER,
            details::FRAMES_DROPPED,
            details::FREEZES,
        ]
    );
    assert_eq!(
        value(&rows, details::RESOLUTION).as_deref(),
        Some("1920 \u{d7} 1080, 60 fps")
    );
    assert_eq!(value(&rows, details::CODEC).as_deref(), Some("H.264"));
    assert_eq!(
        value(&rows, details::DECODER).as_deref(),
        Some("NVIDIA H264 Decoder, hardware")
    );
    // 762 500 bytes in one second.
    assert_eq!(
        value(&rows, details::BITRATE).as_deref(),
        Some("6.1 Mbit/s")
    );
    // 5 lost of 1000.
    assert_eq!(
        value(&rows, details::PACKETS_LOST).as_deref(),
        Some("0.5 %")
    );
    assert_eq!(value(&rows, details::JITTER).as_deref(), Some("4 ms"));
    assert_eq!(value(&rows, details::FRAMES_DROPPED).as_deref(), Some("12"));
    assert_eq!(value(&rows, details::FREEZES).as_deref(), Some("1"));

    // Decoding falls behind what arrives: both rates.
    let mut slow = now.clone();
    slow.frames_decoded = 345;
    let rows = received_rows(Some(&before), &slow);
    assert_eq!(
        value(&rows, details::RESOLUTION).as_deref(),
        Some("1920 \u{d7} 1080, 45 fps decoded of 60 fps received")
    );

    // A sender of several layers: which one arrives.
    let mut layered = now;
    layered.simulcast = true;
    layered.published = Some((2560, 1440));
    let rows = received_rows(Some(&before), &layered);
    assert_eq!(
        value(&rows, details::LAYER_RECEIVED).as_deref(),
        Some("1920 \u{d7} 1080 of 2560 \u{d7} 1440")
    );
}

// ---------------------------------------------------------------------------------------
// The panel in the store.

#[test]
fn nothing_is_read_while_no_panel_is_open() {
    let mut app = in_call();
    assert!(!app.voice.details.is_open());
    assert_eq!(stream_details(&app), None);
    // Ticks and stray answers do nothing.
    let effects = app.apply(CoreEvent::Timer(TimerId(9_999)));
    assert!(reads(&effects).is_empty());
    room(
        &mut app,
        VoiceEvent::StreamStats {
            target: remote(),
            stats: Some(TrackStats::Received(received(SECOND, 1, 1, 0, 1))),
        },
    );
    assert_eq!(stream_details(&app), None);
}

#[test]
fn an_open_panel_reads_once_a_second_until_it_closes() {
    let mut app = in_call();
    let effects = user(&mut app, UserAction::OpenStreamDetails(remote()));
    assert_eq!(reads(&effects), [remote()], "read at once");
    let tick = poll_timer(&effects).expect("the next reading is scheduled");
    assert_eq!(app.voice.details.open_target(), Some(&remote()));
    let model = stream_details(&app).expect("the panel");
    assert!(model.rows.is_empty(), "nothing read yet");

    room(
        &mut app,
        VoiceEvent::StreamStats {
            target: remote(),
            stats: Some(TrackStats::Received(received(
                SECOND, 1_000_000, 1000, 0, 60,
            ))),
        },
    );
    let effects = app.apply(CoreEvent::Timer(tick));
    assert_eq!(reads(&effects), [remote()]);
    let tick = poll_timer(&effects).expect("and again");
    room(
        &mut app,
        VoiceEvent::StreamStats {
            target: remote(),
            stats: Some(TrackStats::Received(received(
                2 * SECOND,
                1_500_000,
                2000,
                0,
                120,
            ))),
        },
    );
    let model = stream_details(&app).expect("the panel");
    assert_eq!(
        value(&model.rows, details::BITRATE).as_deref(),
        Some("4.0 Mbit/s")
    );
    assert!(
        model
            .copy_text()
            .starts_with("Stream details\nResolution: 1920 \u{d7} 1080")
    );
    assert!(model.copy_text().contains("\nBitrate: 4.0 Mbit/s\n"));

    // The mark again closes it: the pending tick reads nothing.
    let effects = user(&mut app, UserAction::OpenStreamDetails(remote()));
    assert!(reads(&effects).is_empty());
    assert!(!app.voice.details.is_open());
    assert!(reads(&app.apply(CoreEvent::Timer(tick))).is_empty());
}

#[test]
fn escape_another_channel_or_a_gone_tile_close_it() {
    let mut app = in_call();
    let effects = user(&mut app, UserAction::OpenStreamDetails(remote()));
    let tick = poll_timer(&effects).expect("scheduled");
    user(&mut app, UserAction::CloseStreamDetails);
    assert!(!app.voice.details.is_open());
    assert!(reads(&app.apply(CoreEvent::Timer(tick))).is_empty());

    user(&mut app, UserAction::OpenStreamDetails(remote()));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    assert!(!app.voice.details.is_open());

    // Ada stops sharing: the next tick finds the video gone and closes the panel.
    let effects = user(&mut app, UserAction::OpenStreamDetails(remote()));
    let tick = poll_timer(&effects).expect("scheduled");
    room(
        &mut app,
        VoiceEvent::TrackUnpublished {
            identity: format!("user_{}_{ADAS}", ADA.0),
            sid: ADA_SCREEN.to_owned(),
        },
    );
    let effects = app.apply(CoreEvent::Timer(tick));
    assert!(reads(&effects).is_empty());
    assert_eq!(poll_timer(&effects), None);
    assert!(!app.voice.details.is_open());

    // A video that is not there does not open.
    let effects = user(&mut app, UserAction::OpenStreamDetails(remote()));
    assert!(reads(&effects).is_empty());
    assert!(!app.voice.details.is_open());
    let effects = user(
        &mut app,
        UserAction::OpenStreamDetails(DetailsTarget::OwnCamera),
    );
    assert!(reads(&effects).is_empty());
}

/// The own share's panel completes the statistics with what the client knows: the cap, the
/// captured size, the encoder its statistics named and that a hardware one was expected.
#[test]
fn the_own_share_adds_what_the_client_knows() {
    let mut app = sharing();
    let GoLive::Live { params, .. } = &app.voice.streams.outgoing else {
        panic!("live");
    };
    let cap = params.max_bitrate;
    let effects = user(
        &mut app,
        UserAction::OpenStreamDetails(DetailsTarget::OwnScreenShare),
    );
    assert_eq!(reads(&effects), [DetailsTarget::OwnScreenShare]);
    room(
        &mut app,
        VoiceEvent::EncoderStats {
            codec: VideoCodec::Av1,
            implementation: "libaom".to_owned(),
            hardware: false,
            fps: 60.0,
            bitrate: 0,
        },
    );
    for (at, bytes) in [(SECOND, 1_000_000), (2 * SECOND, 2_000_000)] {
        let mut stats = sent(at, bytes, 0);
        stats.source = None;
        stats.layers[0].encoder = String::new();
        room(
            &mut app,
            VoiceEvent::StreamStats {
                target: DetailsTarget::OwnScreenShare,
                stats: Some(TrackStats::Sent(stats)),
            },
        );
    }
    let rows = stream_details(&app).expect("the panel").rows;
    assert_eq!(
        value(&rows, details::BITRATE),
        Some(bitrate_of_label(8_000_000.0, f64::from(cap)))
    );
    // The capture delivered 2560×1440, which is what is sent: no captured row.
    assert_eq!(value(&rows, details::CAPTURED), None);
    let encoder = row(&rows, details::ENCODER).expect("the encoder row");
    assert_eq!(encoder.value, "libaom, software");
    assert!(
        encoder.warning,
        "a hardware encoder is listed: {:?}",
        app.voice.streams.outgoing
    );
    assert!(value(&rows, details::AUDIO).is_some());

    // The share ends: the next tick closes the panel.
    user(&mut app, UserAction::StopScreenShare);
    let effects = app.apply(CoreEvent::Timer(poll_timer(&effects).expect("scheduled")));
    assert!(reads(&effects).is_empty());
    assert!(!app.voice.details.is_open());
}

/// The interval the panel reads at.
#[test]
fn the_panel_reads_once_a_second() {
    assert_eq!(POLL_INTERVAL, Duration::from_secs(1));
}
