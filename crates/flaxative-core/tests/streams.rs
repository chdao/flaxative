//! Screen-share streams: their state, the ports to the capture backend and the room, and
//! the selectors the UI reads (Screen share plan, Task 8; spec §6.1, §6.2 and §6.4), driven
//! through `App::apply` with the scrubbed fixtures in `fixtures/`.

use flaxative_core::selectors::{
    Spectator, is_streaming, spectators, stream_of, streams_in_channel,
};
use flaxative_core::voice::LocalPublication;
use flaxative_core::voice::{
    AppMatch, AudioCommand, AudioMode, AudioRule, CaptureCapabilities, CaptureCommand,
    CaptureEvent, CaptureSourceInfo, CaptureSources, CaptureTarget, Chime, CodecCap, Degradation,
    EncodeParams, EncoderBackend, EndReason, PlaybackSource, ShareId, SourceChoice, SourceKind,
    TrackSource, VideoCodec, VoiceCommand, VoiceConnection, VoiceEvent, VoiceTarget,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::stream::{StreamKey, StreamScope};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");
const STREAM_STATE_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_stream_state_update.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The DM between Charlie and Ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

// Not in any fixture.
const BOB: Snowflake = Snowflake(1_554_249_000_000_000_002);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";
const ADAS_PHONE: &str = "brisk-heron";
const BOBS: &str = "plain-marten";

const HANGOUT_TARGET: VoiceTarget = VoiceTarget {
    guild_id: Some(FORKED),
    channel_id: HANGOUT,
};

/// `d` of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    assert!(
        !matches!(event, GatewayEvent::Unknown { .. }),
        "{t} is not a typed dispatch"
    );
    app.apply(CoreEvent::Gateway(event))
}

fn room(app: &mut App, event: VoiceEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Voice(event))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn log_in(app: &mut App) {
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
}

/// `d` of a `VOICE_STATE_UPDATE` for a connection in "Forked", with some fields replaced.
fn state_with(
    channel: Option<Snowflake>,
    user: Snowflake,
    connection: &str,
    overrides: Value,
) -> Value {
    let mut state = json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": channel.map(|channel| channel.0.to_string()),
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

fn state_update(app: &mut App, d: Value) -> Vec<Effect> {
    dispatch(app, "VOICE_STATE_UPDATE", d)
}

/// A logged-in app, connected to "Hangout" as connection [`MINE`], with nobody else in it.
fn connected_app() -> App {
    let mut app = new_app();
    log_in(&mut app);
    app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: HANGOUT_TARGET.guild_id,
        channel_id: HANGOUT_TARGET.channel_id,
    }));
    state_update(
        &mut app,
        state_with(Some(HANGOUT), CHARLIE, MINE, json!({})),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    room(&mut app, VoiceEvent::Connected);
    assert!(
        matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if *target == HANGOUT_TARGET),
        "{:?}",
        app.voice.connection
    );
    app
}

/// The key of a connection's share in "Hangout".
fn hangout_key(connection: &str) -> StreamKey {
    StreamKey::new(Some(FORKED), Some(HANGOUT), connection)
}

/// The LiveKit identity of a connection.
fn identity(user: Snowflake, connection: &str) -> String {
    format!("user_{}_{connection}", user.0)
}

/// Ada shares from [`ADAS`], listing her own key as the original does.
fn ada_shares(app: &mut App) {
    state_update(
        app,
        state_with(
            Some(HANGOUT),
            ADA,
            ADAS,
            json!({
                "self_stream": true,
                "viewer_stream_keys": [hangout_key(ADAS).to_string()],
            }),
        ),
    );
}

#[test]
fn self_stream_state_lists_stream_in_channel() {
    let mut app = connected_app();
    ada_shares(&mut app);
    // Bob is in the channel but does not share.
    state_update(&mut app, state_with(Some(HANGOUT), BOB, BOBS, json!({})));
    // This client's own share, as the server confirms it.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            CHARLIE,
            MINE,
            json!({ "self_stream": true, "viewer_stream_keys": [hangout_key(MINE).to_string()] }),
        ),
    );

    let rows = streams_in_channel(&app, HANGOUT);
    let keys: Vec<StreamKey> = rows.iter().map(|row| row.key.clone()).collect();
    // In the sidebar's order: Ada before Charlie.
    assert_eq!(keys, vec![hangout_key(ADAS), hangout_key(MINE)]);
    let ada = &rows[0];
    assert_eq!(ada.user_id, ADA);
    assert_eq!(ada.connection_id, ADAS);
    assert!(!ada.own);
    assert!(!ada.watching, "nothing is watched yet");
    assert!(
        ada.viewers.is_empty(),
        "her own key does not make her a viewer"
    );
    assert!(!ada.has_audio);
    assert_eq!(
        ada.video_sid, None,
        "the room has not announced the track yet"
    );
    assert!(rows[1].own);
    assert_eq!(rows[1].user_id, CHARLIE);

    assert!(is_streaming(&app, ADA));
    assert!(is_streaming(&app, CHARLIE));
    assert!(!is_streaming(&app, BOB));
    assert_eq!(stream_of(&app, ADA, ADAS), Some(hangout_key(ADAS)));
    assert_eq!(stream_of(&app, ADA, ADAS_PHONE), None);
    assert_eq!(stream_of(&app, BOB, BOBS), None, "Bob does not share");
    assert_eq!(stream_of(&app, BOB, ADAS), None, "not Bob's connection");

    // The share ends: the stream is gone.
    state_update(
        &mut app,
        state_with(Some(HANGOUT), ADA, ADAS, json!({ "self_stream": false })),
    );
    assert_eq!(
        streams_in_channel(&app, HANGOUT)
            .iter()
            .map(|row| row.key.clone())
            .collect::<Vec<_>>(),
        vec![hangout_key(MINE)]
    );
    assert!(!is_streaming(&app, ADA));
    assert!(streams_in_channel(&app, Snowflake(1)).is_empty());
}

#[test]
fn stream_fixture_lists_its_stream() {
    let mut app = new_app();
    log_in(&mut app);
    dispatch(&mut app, "VOICE_STATE_UPDATE", payload(STREAM_STATE_UPDATE));

    let rows = streams_in_channel(&app, HANGOUT);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].key.to_string(),
        "1554245914976059392:1554245927860961280:amber-kestrel"
    );
    assert_eq!(rows[0].user_id, ADA);
    assert!(rows[0].viewers.is_empty());
}

#[test]
fn viewers_counted_from_viewer_keys_excluding_owner() {
    let mut app = connected_app();
    ada_shares(&mut app);
    let key = hangout_key(ADAS).to_string();
    // Bob watches from one device.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            BOB,
            BOBS,
            json!({ "viewer_stream_keys": [key], "is_mobile": true }),
        ),
    );
    // Ada's phone watches her own share: the streamer is not her own spectator.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            ADA,
            ADAS_PHONE,
            json!({ "viewer_stream_keys": [key] }),
        ),
    );
    // This client watches too; the original leaves the local connection out.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            CHARLIE,
            MINE,
            json!({ "viewer_stream_keys": [key] }),
        ),
    );

    let rows = streams_in_channel(&app, HANGOUT);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].viewers, vec![BOB]);
    let spectators = spectators(&app, &hangout_key(ADAS));
    assert_eq!(
        spectators,
        vec![Spectator {
            user_id: BOB,
            connection_id: BOBS.to_owned(),
            display_name: spectators[0].display_name.clone(),
            is_mobile: true,
        }]
    );
    assert!(!spectators[0].display_name.is_empty());

    // Bob opens a second device on the same stream: still one viewer, two spectators.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            BOB,
            "late-wren",
            json!({ "viewer_stream_keys": [key] }),
        ),
    );
    assert_eq!(streams_in_channel(&app, HANGOUT)[0].viewers, vec![BOB]);
    // One user: by connection id.
    assert_eq!(spectators_of(&app, ADAS), vec!["late-wren", BOBS]);

    // A key of another stream does not count.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            BOB,
            BOBS,
            json!({ "viewer_stream_keys": [hangout_key("someone-else").to_string()] }),
        ),
    );
    assert_eq!(spectators_of(&app, ADAS), vec!["late-wren"]);
}

fn spectators_of(app: &App, connection: &str) -> Vec<String> {
    spectators(app, &hangout_key(connection))
        .into_iter()
        .map(|spectator| spectator.connection_id)
        .collect()
}

#[test]
fn absent_viewer_keys_are_not_listed_as_watching() {
    let mut app = connected_app();
    ada_shares(&mut app);
    // Absent: the server did not say. Such a connection counts as a viewer in codec
    // selection (spec §3.4), but it is not shown watching.
    state_update(&mut app, state_with(Some(HANGOUT), BOB, BOBS, json!({})));
    assert!(spectators(&app, &hangout_key(ADAS)).is_empty());
    // `null` is the same as absent.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            BOB,
            BOBS,
            json!({ "viewer_stream_keys": null }),
        ),
    );
    assert!(spectators(&app, &hangout_key(ADAS)).is_empty());
    assert!(streams_in_channel(&app, HANGOUT)[0].viewers.is_empty());
    // An empty list watches nothing.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            BOB,
            BOBS,
            json!({ "viewer_stream_keys": [] }),
        ),
    );
    assert!(spectators(&app, &hangout_key(ADAS)).is_empty());
}

#[test]
fn screen_tracks_recorded_but_not_subscribed() {
    let mut app = connected_app();
    ada_shares(&mut app);
    let ada = identity(ADA, ADAS);
    room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: ada.clone(),
        },
    );

    let mut effects = Vec::new();
    for (sid, source) in [
        ("TR_video", TrackSource::ScreenShare),
        ("TR_audio", TrackSource::ScreenShareAudio),
    ] {
        effects.extend(room(
            &mut app,
            VoiceEvent::TrackPublished {
                identity: ada.clone(),
                sid: sid.to_owned(),
                source,
            },
        ));
    }

    let subscriptions: Vec<(String, TrackSource, bool)> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::SetSubscribed {
                identity,
                source,
                subscribed,
            }) => Some((identity.clone(), *source, *subscribed)),
            _ => None,
        })
        .collect();
    assert_eq!(
        subscriptions,
        vec![
            (ada.clone(), TrackSource::ScreenShare, false),
            (ada.clone(), TrackSource::ScreenShareAudio, false),
        ]
    );
    let participant = app
        .voice
        .live
        .participant(&ada)
        .expect("Ada is in the room");
    assert_eq!(
        participant.screen_share().map(|track| track.sid.as_str()),
        Some("TR_video")
    );
    assert_eq!(
        participant
            .screen_share_audio()
            .map(|track| track.sid.as_str()),
        Some("TR_audio")
    );
    assert!(!participant.has_microphone());

    let row = &streams_in_channel(&app, HANGOUT)[0];
    assert_eq!(row.video_sid.as_deref(), Some("TR_video"));
    assert!(row.has_audio);

    // The audio goes; the video stays.
    room(
        &mut app,
        VoiceEvent::TrackUnpublished {
            identity: ada.clone(),
            sid: "TR_audio".to_owned(),
        },
    );
    let row = &streams_in_channel(&app, HANGOUT)[0];
    assert_eq!(row.video_sid.as_deref(), Some("TR_video"));
    assert!(!row.has_audio);
    assert!(
        app.voice
            .live
            .participant(&ada)
            .is_some_and(|participant| participant.screen_share_audio().is_none())
    );
}

#[test]
fn dm_stream_keys() {
    let mut app = new_app();
    log_in(&mut app);
    state_update(
        &mut app,
        json!({
            "guild_id": null,
            "channel_id": DM.0.to_string(),
            "user_id": ADA.0.to_string(),
            "connection_id": ADAS,
            "self_stream": true,
            "viewer_stream_keys": [format!("dm:{}:{ADAS}", DM.0)],
        }),
    );
    state_update(
        &mut app,
        json!({
            "guild_id": null,
            "channel_id": DM.0.to_string(),
            "user_id": BOB.0.to_string(),
            "connection_id": BOBS,
            "viewer_stream_keys": [format!("dm:{}:{ADAS}", DM.0)],
        }),
    );

    let key = StreamKey::new(None, Some(DM), ADAS);
    assert_eq!(key.scope, StreamScope::Dm);
    assert_eq!(stream_of(&app, ADA, ADAS), Some(key.clone()));
    let rows = streams_in_channel(&app, DM);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, key);
    assert_eq!(rows[0].key.to_string(), format!("dm:{}:{ADAS}", DM.0));
    assert_eq!(rows[0].viewers, vec![BOB]);
    assert_eq!(spectators(&app, &key).len(), 1);
}

#[test]
fn capture_sources_are_kept_until_logout() {
    let mut app = new_app();
    log_in(&mut app);
    assert!(app.voice.streams.capture_sources.is_none());
    let sources = CaptureSources {
        sources: vec![CaptureSourceInfo {
            id: "screen:0".to_owned(),
            kind: SourceKind::Screen,
            title: "Screen 1".to_owned(),
            app_name: None,
            pid: None,
            hints: Default::default(),
        }],
        capabilities: CaptureCapabilities {
            in_app_picker: true,
            window_audio: false,
        },
    };
    let effects = app.apply(CoreEvent::Capture(CaptureEvent::Sources(sources.clone())));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(app.voice.streams.capture_sources, Some(sources));

    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.voice.streams.capture_sources.is_none());
}

#[test]
fn new_ports_have_debug_without_secrets() {
    let params = EncodeParams {
        width: 1920,
        height: 1080,
        fps: 30,
        max_bitrate: 4_500_000,
        degradation: Degradation::MaintainResolution,
        scalability_mode: Some("L1T3".to_owned()),
        backend: EncoderBackend::Auto,
        encoder_gpu: None,
        motion: false,
    };
    let target = CaptureTarget {
        max_width: 1920,
        max_height: 1080,
        fps: 30,
    };
    let rule = AudioRule {
        mode: AudioMode::Applications(vec![AppMatch::Pid(4242), AppMatch::Name("mpv".to_owned())]),
        ..AudioRule::default()
    };
    let effects = [
        Effect::Voice(VoiceCommand::PublishScreenShare {
            share: ShareId(1),
            codec: VideoCodec::Vp9,
            params: params.clone(),
            with_audio: true,
        }),
        Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(params)),
        Effect::Voice(VoiceCommand::RepublishScreenShare {
            codec: VideoCodec::Av1,
        }),
        Effect::Voice(VoiceCommand::UnpublishScreenShare),
        Effect::Voice(VoiceCommand::SetScreenShareAudioMuted(true)),
        Effect::Capture(CaptureCommand::ListSources { thumbnails: true }),
        Effect::Capture(CaptureCommand::Start {
            source: SourceChoice::SystemPicker,
            target,
            audio: Some(rule.clone()),
        }),
        Effect::Capture(CaptureCommand::Switch {
            source: SourceChoice::Source("window:7".to_owned()),
        }),
        Effect::Capture(CaptureCommand::Update {
            target,
            audio: None,
        }),
        Effect::Capture(CaptureCommand::Stop),
        Effect::Audio(AudioCommand::SetGain {
            source: PlaybackSource::Stream(identity(ADA, ADAS)),
            gain: 0.5,
        }),
        Effect::Audio(AudioCommand::PlayChime(Chime::ScreenShareStart)),
        Effect::Audio(AudioCommand::PlayChime(Chime::ScreenShareStop)),
    ];
    let events = [
        CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
            sid: "TR_local".to_owned(),
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(ShareId(1)),
        }),
        CoreEvent::Voice(VoiceEvent::LocalTrackUnpublished {
            sid: "TR_local".to_owned(),
        }),
        CoreEvent::Voice(VoiceEvent::CodecCapabilities {
            encode: vec![
                CodecCap {
                    codec: VideoCodec::H264,
                    hardware: true,
                },
                CodecCap {
                    codec: VideoCodec::Vp8,
                    hardware: false,
                },
            ],
            decode: vec![VideoCodec::Vp8, VideoCodec::Vp9, VideoCodec::Av1],
        }),
        CoreEvent::Voice(VoiceEvent::VideoFrameInfo {
            identity: identity(ADA, ADAS),
            sid: "TR_video".to_owned(),
            width: 1280,
            height: 720,
        }),
        CoreEvent::Voice(VoiceEvent::EncoderStats {
            codec: VideoCodec::H265,
            implementation: "libvpx".to_owned(),
            hardware: false,
            fps: 29.97,
            bitrate: 3_000_000,
        }),
        CoreEvent::Capture(CaptureEvent::Started {
            width: 1920,
            height: 1080,
        }),
        CoreEvent::Capture(CaptureEvent::Stalled),
        CoreEvent::Capture(CaptureEvent::Resumed),
        CoreEvent::Capture(CaptureEvent::Ended {
            reason: EndReason::SessionEnded,
        }),
        CoreEvent::Capture(CaptureEvent::Error("portal said no".to_owned())),
    ];
    let printed: Vec<String> = effects
        .iter()
        .map(|effect| format!("{effect:?}"))
        .chain(events.iter().map(|event| format!("{event:?}")))
        .collect();
    for text in &printed {
        assert!(!text.is_empty());
        for secret in ["token", "upload_url", "http"] {
            assert!(!text.contains(secret), "{text}");
        }
    }
    assert!(printed[0].contains("PublishScreenShare") && printed[0].contains("Vp9"));
    assert!(printed[6].contains("SystemPicker"));

    // The store takes all of them in without a panic and without a room.
    let mut app = new_app();
    log_in(&mut app);
    for event in events {
        app.apply(event);
    }
    let mut app = connected_app();
    for event in [
        CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
            sid: "TR_local".to_owned(),
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(ShareId(1)),
        }),
        CoreEvent::Capture(CaptureEvent::Ended {
            reason: EndReason::Cancelled,
        }),
    ] {
        app.apply(event);
    }
    assert!(app.voice.connection.is_live());
}
