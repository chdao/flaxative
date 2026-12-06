//! Going live (Screen share plan, Task 10; spec §3.1 and §6.3 "Go live", "Stop", "Change
//! stream", "Sharer audio mute"): the picker, the start order (capture, publication, the two
//! op 4s, the chime), the stop order, the triggers that end a share and the permission,
//! driven through `App::apply` with the scrubbed fixtures in `fixtures/`.

use flaxative_core::voice::LocalPublication;
use std::time::Duration;

use flaxative_core::voice::stream::{
    CannotStream, GoLive, START_TIMEOUT, STOP_TIMEOUT, can_stream, own_capture_stalled,
};
use flaxative_core::voice::{
    AudioCommand, CaptureCapabilities, CaptureCommand, CaptureEvent, CaptureSourceInfo,
    CaptureSources, Chime, CodecCap, DisconnectReason, EncoderBackend, EncoderGpu, EndReason,
    GpuKind, RefusalKind, RefusalModal, ScreenShareEncoderMode, ShareId, SourceChoice, SourceKind,
    TrackSource, VideoCodec, VoiceCommand, VoiceConnection, VoiceEvent, VoiceSettingChange,
    voice_refusal,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, TimerId, UserAction};
use fluxer_proto::gateway::Opcode;
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{Envelope, GatewayEvent, Snowflake};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`. Charlie owns "Forked"; its `@everyone` role lacks
// STREAM.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

// Not in any fixture: another voice channel of "Forked".
const STAGE: Snowflake = Snowflake(1_554_245_927_860_961_299);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";

const MY_VIDEO: &str = "TR_my_video";
const MY_AUDIO: &str = "TR_my_audio";

/// STREAM (`1 << 9`) added to the `@everyone` permissions of the fixture.
const EVERYONE_WITH_STREAM: u64 = 1_117_184 | (1 << 9);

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

fn capture(app: &mut App, event: CaptureEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Capture(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn fire(app: &mut App, timer: TimerId) -> Vec<Effect> {
    app.apply(CoreEvent::Timer(timer))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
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

/// Joins "Hangout" as connection [`MINE`] and connects the room.
fn connect(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    state_update(app, state_with(Some(HANGOUT), CHARLIE, MINE, json!({})));
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    room(app, VoiceEvent::Connected);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
}

/// A logged-in app connected to "Hangout", with Ada there.
fn connected_app() -> App {
    let mut app = new_app();
    log_in(&mut app);
    connect(&mut app);
    state_update(&mut app, state_with(Some(HANGOUT), ADA, ADAS, json!({})));
    app
}

fn sources(in_app_picker: bool) -> CaptureSources {
    CaptureSources {
        sources: vec![
            CaptureSourceInfo {
                id: "screen-1".to_owned(),
                kind: SourceKind::Screen,
                title: "Screen 1".to_owned(),
                app_name: None,
                pid: None,
                hints: Default::default(),
            },
            CaptureSourceInfo {
                id: "window-2".to_owned(),
                kind: SourceKind::Window,
                title: "Editor".to_owned(),
                app_name: Some("editor".to_owned()),
                pid: Some(4242),
                hints: Default::default(),
            },
        ],
        capabilities: CaptureCapabilities {
            in_app_picker,
            window_audio: true,
        },
    }
}

fn screen() -> SourceChoice {
    SourceChoice::Source("screen-1".to_owned())
}

fn own_key() -> String {
    StreamKey::new(Some(FORKED), Some(HANGOUT), MINE).to_string()
}

/// The op 4 payloads among the effects, in order.
fn op4(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(Envelope {
                op: Opcode::VoiceStateUpdate,
                d,
                ..
            }) => Some(d.clone().expect("op 4 has a payload")),
            _ => None,
        })
        .collect()
}

fn keys_of(op4: &Value) -> Vec<String> {
    op4["viewer_stream_keys"]
        .as_array()
        .expect("op 4 always carries the list")
        .iter()
        .map(|key| key.as_str().expect("a key is text").to_owned())
        .collect()
}

fn self_stream(op4: &Value) -> bool {
    op4["self_stream"]
        .as_bool()
        .expect("op 4 carries self_stream")
}

fn chimes(effects: &[Effect]) -> Vec<Chime> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(AudioCommand::PlayChime(chime)) => Some(*chime),
            _ => None,
        })
        .collect()
}

fn captures(effects: &[Effect]) -> Vec<CaptureCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Capture(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn timers(effects: &[Effect], after: Duration) -> Vec<TimerId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after: wait } if *wait == after => Some(*id),
            _ => None,
        })
        .collect()
}

/// Where the first effect matching `pred` is.
fn position(effects: &[Effect], pred: impl Fn(&Effect) -> bool) -> usize {
    effects
        .iter()
        .position(pred)
        .unwrap_or_else(|| panic!("no such effect in {effects:#?}"))
}

fn is_op4_with(effect: &Effect, stream: bool, with_own_key: bool) -> bool {
    match effect {
        Effect::SendGateway(Envelope {
            op: Opcode::VoiceStateUpdate,
            d: Some(d),
            ..
        }) => self_stream(d) == stream && keys_of(d).contains(&own_key()) == with_own_key,
        _ => false,
    }
}

fn is_publish(effect: &Effect) -> bool {
    matches!(
        effect,
        Effect::Voice(VoiceCommand::PublishScreenShare { .. })
    )
}

/// The share id of the publication among `effects`.
fn published_share(effects: &[Effect]) -> ShareId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Voice(VoiceCommand::PublishScreenShare { share, .. }) => Some(*share),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no publication in {effects:#?}"))
}

fn is_unpublish(effect: &Effect) -> bool {
    matches!(effect, Effect::Voice(VoiceCommand::UnpublishScreenShare))
}

fn is_capture_stop(effect: &Effect) -> bool {
    matches!(effect, Effect::Capture(CaptureCommand::Stop))
}

fn is_chime(effect: &Effect, chime: Chime) -> bool {
    matches!(effect, Effect::Audio(AudioCommand::PlayChime(played)) if *played == chime)
}

/// Opens the picker with an in-app picker and starts sharing the screen; the capture
/// starts. Returns the effects of the capture's start.
fn start_capture(app: &mut App) -> Vec<Effect> {
    capture(app, CaptureEvent::Sources(sources(true)));
    user(app, UserAction::OpenScreenSharePicker { switch: false });
    user(app, UserAction::StartScreenShare(screen()));
    capture(
        app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    )
}

/// Takes `app` all the way to a published share (video and audio) the server confirmed.
fn go_live(app: &mut App) {
    start_capture(app);
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    room(
        app,
        VoiceEvent::LocalTrackPublished {
            sid: MY_VIDEO.to_owned(),
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(share),
        },
    );
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    room(
        app,
        VoiceEvent::LocalTrackPublished {
            sid: MY_AUDIO.to_owned(),
            source: TrackSource::ScreenShareAudio,
            publication: LocalPublication::Share(share),
        },
    );
    state_update(
        app,
        state_with(
            Some(HANGOUT),
            CHARLIE,
            MINE,
            json!({ "self_stream": true, "viewer_stream_keys": [own_key()] }),
        ),
    );
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Live {
            video_sid: Some(_),
            ..
        }
    ));
}

/// Takes STREAM away from Charlie: Ada becomes the owner of "Forked".
fn lose_permission(app: &mut App) -> Vec<Effect> {
    let mut guild = payload(READY)["guilds"][0]["properties"].clone();
    guild["owner_id"] = json!(ADA.0.to_string());
    dispatch(app, "GUILD_UPDATE", guild)
}

/// Gives `@everyone` of "Forked" STREAM.
fn grant_stream_to_everyone(app: &mut App) -> Vec<Effect> {
    let mut role = payload(READY)["guilds"][0]["roles"][0].clone();
    role["permissions"] = json!(EVERYONE_WITH_STREAM.to_string());
    dispatch(
        app,
        "GUILD_ROLE_UPDATE",
        json!({ "guild_id": FORKED.0.to_string(), "role": role }),
    )
}

#[test]
fn start_order_capture_publish_op4_ownkey_chime() {
    let mut app = connected_app();
    assert_eq!(can_stream(&app), Ok(()));

    // Nothing listed yet: the picker asks the backend.
    let effects = user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::ListSources { thumbnails: true }]
    );
    assert_eq!(
        app.voice.streams.outgoing,
        GoLive::Picking { switch: false }
    );
    capture(&mut app, CaptureEvent::Sources(sources(true)));
    assert_eq!(
        app.voice.streams.outgoing,
        GoLive::Picking { switch: false }
    );

    // A card starts the capture at once; nothing is said to the gateway or the room yet.
    let effects = user(&mut app, UserAction::StartScreenShare(screen()));
    let started = captures(&effects);
    assert!(
        matches!(started.as_slice(), [CaptureCommand::Start { source, .. }] if *source == screen()),
        "{effects:#?}"
    );
    assert_eq!(timers(&effects, START_TIMEOUT).len(), 1);
    assert!(op4(&effects).is_empty());
    assert!(!effects.iter().any(is_publish));
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Starting { ref source, .. } if *source == screen()
    ));

    // The capture runs: the share is published.
    let effects = capture(
        &mut app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    assert_eq!(
        effects.iter().filter(|effect| is_publish(effect)).count(),
        1
    );
    assert!(op4(&effects).is_empty());
    assert!(chimes(&effects).is_empty());
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Live {
            video_sid: None,
            ..
        }
    ));

    // The publication is reported: op 4 `self_stream: true`, then op 4 adding the own key,
    // then the chime.
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    let effects = room(
        &mut app,
        VoiceEvent::LocalTrackPublished {
            sid: MY_VIDEO.to_owned(),
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(share),
        },
    );
    let sent = op4(&effects);
    assert_eq!(sent.len(), 2, "{effects:#?}");
    assert!(self_stream(&sent[0]));
    assert!(keys_of(&sent[0]).is_empty());
    assert!(self_stream(&sent[1]));
    assert_eq!(keys_of(&sent[1]), vec![own_key()]);
    for op in &sent {
        assert_eq!(op["connection_id"], json!(MINE));
        assert_eq!(op["self_mute"], json!(false));
        assert_eq!(op["self_deaf"], json!(false));
    }
    let first = position(&effects, |effect| is_op4_with(effect, true, false));
    let second = position(&effects, |effect| is_op4_with(effect, true, true));
    let chime = position(&effects, |effect| is_chime(effect, Chime::ScreenShareStart));
    assert!(first < second && second < chime);
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Live { video_sid: Some(ref sid), .. } if sid == MY_VIDEO
    ));

    // Every later op 4 carries the flags and the own key.
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1);
    assert!(self_stream(&sent[0]));
    assert_eq!(sent[0]["self_mute"], json!(true));
    assert_eq!(keys_of(&sent[0]), vec![own_key()]);

    // At most one share.
    let effects = user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("window-2".to_owned())),
    );
    assert!(captures(&effects).is_empty());
    let effects = user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert!(captures(&effects).is_empty());
}

#[test]
fn self_stream_never_true_before_publication() {
    let mut app = connected_app();
    start_capture(&mut app);

    // The audio track is published first, and the user changes their switches meanwhile.
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    let effects = room(
        &mut app,
        VoiceEvent::LocalTrackPublished {
            sid: MY_AUDIO.to_owned(),
            source: TrackSource::ScreenShareAudio,
            publication: LocalPublication::Share(share),
        },
    );
    assert!(op4(&effects).iter().all(|op| !self_stream(op)));
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1);
    assert!(!self_stream(&sent[0]));
    assert!(keys_of(&sent[0]).is_empty());
    // A new gateway session (which kept the connection) resends the state, still without
    // the stream.
    let mut ready = payload(READY);
    let forked = ready["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == json!(FORKED.0.to_string()))
        .expect("Forked");
    forked["voice_states"]
        .as_array_mut()
        .expect("voice states")
        .push(json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
            "mute": false,
            "deaf": false,
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
        }));
    let effects = dispatch(&mut app, "READY", ready);
    assert!(op4(&effects).iter().all(|op| !self_stream(op)));
    assert!(chimes(&effects).is_empty());

    // Only the video publication makes the share known.
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    let effects = room(
        &mut app,
        VoiceEvent::LocalTrackPublished {
            sid: MY_VIDEO.to_owned(),
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(share),
        },
    );
    let sent = op4(&effects);
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(self_stream));
    assert_eq!(sent[0]["self_mute"], json!(true));
}

#[test]
fn stop_order_op4_before_unpublish() {
    let mut app = connected_app();
    go_live(&mut app);

    let effects = user(&mut app, UserAction::StopScreenShare);
    let sent = op4(&effects);
    assert_eq!(sent.len(), 2, "{effects:#?}");
    let not_streaming = position(&effects, |effect| is_op4_with(effect, false, true));
    let unpublish = position(&effects, is_unpublish);
    let stop = position(&effects, is_capture_stop);
    let key_removed = position(&effects, |effect| is_op4_with(effect, false, false));
    let chime = position(&effects, |effect| is_chime(effect, Chime::ScreenShareStop));
    assert!(not_streaming < unpublish);
    assert!(unpublish < stop);
    assert!(stop < key_removed);
    assert!(key_removed < chime);
    assert_eq!(app.voice.streams.outgoing, GoLive::Stopping);

    // The room confirms: the share is over.
    let effects = room(
        &mut app,
        VoiceEvent::LocalTrackUnpublished {
            sid: MY_VIDEO.to_owned(),
        },
    );
    assert!(op4(&effects).is_empty());
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
    assert!(captures(&effects).is_empty());

    // Without the room's answer, stopping ends all the same after a while.
    go_live(&mut app);
    let effects = user(&mut app, UserAction::StopScreenShare);
    let timer = timers(&effects, STOP_TIMEOUT);
    assert_eq!(timer.len(), 1);
    fire(&mut app, timer[0]);
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
}

#[test]
fn capture_ended_stops_share() {
    for reason in [EndReason::SourceClosed, EndReason::SessionEnded] {
        let mut app = connected_app();
        go_live(&mut app);
        let effects = capture(&mut app, CaptureEvent::Ended { reason });
        let not_streaming = position(&effects, |effect| is_op4_with(effect, false, true));
        let unpublish = position(&effects, is_unpublish);
        let key_removed = position(&effects, |effect| is_op4_with(effect, false, false));
        assert!(not_streaming < unpublish && unpublish < key_removed);
        assert_eq!(chimes(&effects), vec![Chime::ScreenShareStop]);
        assert_eq!(app.voice.streams.outgoing, GoLive::Stopping);
    }
}

/// The capture's `Stalled` is kept for the own stream tile until `Resumed` or the share's
/// end, and leaves the share live (#246).
#[test]
fn capture_stall_is_recorded_until_resumed_or_stopped() {
    let mut app = connected_app();
    // No share: nothing to record.
    capture(&mut app, CaptureEvent::Stalled);
    assert!(!own_capture_stalled(&app));
    go_live(&mut app);
    assert!(!own_capture_stalled(&app));
    let effects = capture(&mut app, CaptureEvent::Stalled);
    assert!(own_capture_stalled(&app));
    assert!(matches!(app.voice.streams.outgoing, GoLive::Live { .. }));
    assert!(!effects.iter().any(is_capture_stop), "{effects:#?}");
    capture(&mut app, CaptureEvent::Resumed);
    assert!(!own_capture_stalled(&app));
    // A stall ends with the share, and the next share starts without it.
    capture(&mut app, CaptureEvent::Stalled);
    user(&mut app, UserAction::StopScreenShare);
    assert!(!own_capture_stalled(&app));
    let mut app = connected_app();
    go_live(&mut app);
    capture(&mut app, CaptureEvent::Stalled);
    capture(
        &mut app,
        CaptureEvent::Ended {
            reason: EndReason::SourceClosed,
        },
    );
    assert!(!own_capture_stalled(&app));
}

#[test]
fn portal_cancel_returns_idle_without_op4() {
    let mut app = connected_app();
    // Wayland: no in-app picker, the system's picker chooses.
    capture(&mut app, CaptureEvent::Sources(sources(false)));
    let effects = user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert!(
        matches!(
            captures(&effects).as_slice(),
            [CaptureCommand::Start {
                source: SourceChoice::SystemPicker,
                ..
            }]
        ),
        "{effects:#?}"
    );
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Starting {
            source: SourceChoice::SystemPicker,
            ..
        }
    ));

    let effects = capture(
        &mut app,
        CaptureEvent::Ended {
            reason: EndReason::Cancelled,
        },
    );
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
    assert!(op4(&effects).is_empty());
    assert!(!effects.iter().any(is_publish));
    assert!(!effects.iter().any(is_unpublish));
    assert!(chimes(&effects).is_empty());

    // Not knowing yet whether there is an in-app picker: the listing decides.
    let mut app = connected_app();
    let effects = user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::ListSources { thumbnails: true }]
    );
    let effects = capture(&mut app, CaptureEvent::Sources(sources(false)));
    assert!(matches!(
        captures(&effects).as_slice(),
        [CaptureCommand::Start {
            source: SourceChoice::SystemPicker,
            ..
        }]
    ));

    // Closing the in-app picker sends nothing.
    let mut app = connected_app();
    capture(&mut app, CaptureEvent::Sources(sources(true)));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let effects = user(&mut app, UserAction::CloseScreenSharePicker);
    assert!(effects.is_empty(), "{effects:#?}");
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
}

#[test]
fn start_timeout_30s() {
    assert_eq!(START_TIMEOUT, Duration::from_secs(30));
    let mut app = connected_app();
    capture(&mut app, CaptureEvent::Sources(sources(false)));
    let effects = user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let timer = timers(&effects, START_TIMEOUT);
    assert_eq!(timer.len(), 1);

    let effects = fire(&mut app, timer[0]);
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
    assert!(effects.iter().any(is_capture_stop));
    assert!(op4(&effects).is_empty());
    assert!(chimes(&effects).is_empty());

    // A capture that starts late is not published.
    let effects = capture(
        &mut app,
        CaptureEvent::Started {
            width: 1280,
            height: 720,
        },
    );
    assert!(!effects.iter().any(is_publish));
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);

    // The timer of a capture that started in time does nothing.
    let mut app = connected_app();
    capture(&mut app, CaptureEvent::Sources(sources(true)));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let effects = user(&mut app, UserAction::StartScreenShare(screen()));
    let timer = timers(&effects, START_TIMEOUT)[0];
    capture(
        &mut app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    let effects = fire(&mut app, timer);
    assert!(effects.is_empty(), "{effects:#?}");
    assert!(matches!(app.voice.streams.outgoing, GoLive::Live { .. }));
}

#[test]
fn permission_loss_stops_share() {
    // The client sees the permission go.
    let mut app = connected_app();
    go_live(&mut app);
    let effects = lose_permission(&mut app);
    assert_eq!(can_stream(&app), Err(CannotStream::NoPermission));
    let not_streaming = position(&effects, |effect| is_op4_with(effect, false, true));
    let unpublish = position(&effects, is_unpublish);
    assert!(not_streaming < unpublish);
    assert!(effects.iter().any(is_capture_stop));
    assert_eq!(chimes(&effects), vec![Chime::ScreenShareStop]);
    assert_eq!(app.voice.streams.outgoing, GoLive::Stopping);

    // The gateway clears the flag it had accepted.
    let mut app = connected_app();
    go_live(&mut app);
    let effects = state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            CHARLIE,
            MINE,
            json!({ "self_stream": false }),
        ),
    );
    assert!(effects.iter().any(is_unpublish));
    assert!(effects.iter().any(is_capture_stop));
    assert!(op4(&effects).iter().all(|op| !self_stream(op)));
    assert_eq!(app.voice.streams.outgoing, GoLive::Stopping);

    // An open picker or a starting capture ends too.
    let mut app = connected_app();
    capture(&mut app, CaptureEvent::Sources(sources(true)));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    lose_permission(&mut app);
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
    let mut app = connected_app();
    capture(&mut app, CaptureEvent::Sources(sources(false)));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let effects = lose_permission(&mut app);
    assert!(effects.iter().any(is_capture_stop));
    assert!(op4(&effects).is_empty());
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
}

#[test]
fn disconnect_and_move_reset_stream() {
    // Leaving: the leave op 4 says it all; the capture stops.
    let mut app = connected_app();
    go_live(&mut app);
    let effects = user(&mut app, UserAction::LeaveVoice);
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{effects:#?}");
    assert!(!self_stream(&sent[0]));
    assert!(keys_of(&sent[0]).is_empty());
    assert!(effects.iter().any(is_capture_stop));
    assert!(chimes(&effects).contains(&Chime::ScreenShareStop));
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);

    // Moving: the move op 4 carries `self_stream: false` and not the old key, before the
    // share is unpublished.
    let mut app = connected_app();
    go_live(&mut app);
    let effects = user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: STAGE,
        },
    );
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{effects:#?}");
    assert!(!self_stream(&sent[0]));
    assert_eq!(sent[0]["channel_id"], json!(STAGE.0.to_string()));
    assert!(keys_of(&sent[0]).is_empty());
    let moved = position(&effects, |effect| is_op4_with(effect, false, false));
    let unpublish = position(&effects, is_unpublish);
    assert!(moved < unpublish);
    assert!(effects.iter().any(is_capture_stop));
    assert_eq!(
        chimes(&effects),
        vec![Chime::UserMove, Chime::ScreenShareStop]
    );
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);

    // The room is lost.
    let mut app = connected_app();
    go_live(&mut app);
    let effects = room(
        &mut app,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ConnectionLost,
        },
    );
    assert!(effects.iter().any(is_capture_stop));
    assert!(op4(&effects).iter().all(|op| !self_stream(op)));
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);

    // A capture still starting is given up with the connection.
    let mut app = connected_app();
    capture(&mut app, CaptureEvent::Sources(sources(false)));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let effects = user(&mut app, UserAction::LeaveVoice);
    assert!(effects.iter().any(is_capture_stop));
    assert!(!chimes(&effects).contains(&Chime::ScreenShareStop));
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
}

#[test]
fn change_source_keeps_publication() {
    let mut app = connected_app();
    go_live(&mut app);

    let effects = user(&mut app, UserAction::OpenScreenSharePicker { switch: true });
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::ListSources { thumbnails: true }]
    );
    assert_eq!(app.voice.streams.outgoing, GoLive::Picking { switch: true });
    // Still live meanwhile: a mute change keeps the stream and the key.
    let sent = op4(&user(&mut app, UserAction::ToggleSelfMute));
    assert!(self_stream(&sent[0]));
    assert_eq!(keys_of(&sent[0]), vec![own_key()]);

    let window = SourceChoice::Source("window-2".to_owned());
    let effects = user(
        &mut app,
        UserAction::ChangeScreenShareSource(window.clone()),
    );
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::Switch {
            source: window.clone()
        }]
    );
    assert!(op4(&effects).is_empty());
    assert!(!effects.iter().any(is_unpublish));
    assert!(!effects.iter().any(is_publish));
    assert!(chimes(&effects).is_empty());
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Live { ref source, video_sid: Some(ref sid), .. }
            if *source == window && sid == MY_VIDEO
    ));

    // Closing the switch picker goes back to the share as it was.
    user(&mut app, UserAction::OpenScreenSharePicker { switch: true });
    let effects = user(&mut app, UserAction::CloseScreenSharePicker);
    assert!(effects.is_empty(), "{effects:#?}");
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Live { ref source, .. } if *source == window
    ));

    // A card picked in switch mode changes the source too.
    user(&mut app, UserAction::OpenScreenSharePicker { switch: true });
    let effects = user(&mut app, UserAction::StartScreenShare(screen()));
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::Switch { source: screen() }]
    );
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Live { ref source, .. } if *source == screen()
    ));

    // The switch picker is only for a share.
    let mut app = connected_app();
    let effects = user(&mut app, UserAction::OpenScreenSharePicker { switch: true });
    assert!(effects.is_empty());
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
}

#[test]
fn no_permission_blocks_start_with_reason() {
    let mut app = new_app();
    log_in(&mut app);
    assert_eq!(can_stream(&app), Err(CannotStream::NotConnected));
    let effects = user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert!(effects.is_empty());
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);

    connect(&mut app);
    assert_eq!(can_stream(&app), Ok(()));
    lose_permission(&mut app);
    assert_eq!(can_stream(&app), Err(CannotStream::NoPermission));
    assert!(
        user(
            &mut app,
            UserAction::OpenScreenSharePicker { switch: false }
        )
        .is_empty()
    );
    assert!(user(&mut app, UserAction::StartScreenShare(screen())).is_empty());
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);

    // STREAM through a role is enough.
    grant_stream_to_everyone(&mut app);
    assert_eq!(can_stream(&app), Ok(()));
    let effects = user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert_eq!(
        captures(&effects),
        vec![CaptureCommand::ListSources { thumbnails: true }]
    );
}

#[test]
fn sharer_audio_mute_mutes_published_track() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = user(&mut app, UserAction::SetMuteStreamAudio(true));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Voice(VoiceCommand::SetScreenShareAudioMuted(true))
    )));
    assert!(app.machine.voice.settings.video.mute_stream_audio);

    // A share that starts with the setting on mutes its audio track when it is published.
    user(&mut app, UserAction::StopScreenShare);
    room(
        &mut app,
        VoiceEvent::LocalTrackUnpublished {
            sid: MY_VIDEO.to_owned(),
        },
    );
    start_capture(&mut app);
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    let effects = room(
        &mut app,
        VoiceEvent::LocalTrackPublished {
            sid: MY_AUDIO.to_owned(),
            source: TrackSource::ScreenShareAudio,
            publication: LocalPublication::Share(share),
        },
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Voice(VoiceCommand::SetScreenShareAudioMuted(true))
    )));
}

/// #751: the stream audio a share asked for could not start. As the original
/// (`ScreenShareStartFlow.ts` `failRequestedAudioCapture`, `ScreenSharePickerModal.tsx`), the
/// share does not go on silently: it ends, and "Screen share audio couldn't start" shows
/// until it is closed.
#[test]
fn stream_audio_failure_ends_the_share_and_says_so() {
    // While the capture starts (the backend reports it before the first frame).
    let mut app = connected_app();
    capture(&mut app, CaptureEvent::Sources(sources(true)));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let effects = user(&mut app, UserAction::StartScreenShare(screen()));
    assert!(
        captures(&effects)
            .iter()
            .any(|c| matches!(c, CaptureCommand::Start { audio: Some(_), .. })),
        "the share asks for its sound: {effects:?}"
    );
    assert_eq!(voice_refusal(&app), None);
    let effects = capture(
        &mut app,
        CaptureEvent::AudioFailed("no PipeWire daemon (cannot connect)".to_owned()),
    );
    assert!(effects.iter().any(is_capture_stop), "{effects:?}");
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
    let modal = voice_refusal(&app).expect("the sharer is told");
    assert_eq!(modal, RefusalModal::STREAM_AUDIO);
    assert_eq!(modal.kind, RefusalKind::StreamAudio);
    assert_eq!(modal.title, "Screen share audio couldn't start");
    assert_eq!(
        modal.body,
        "Turn off audio sharing for this source or try again in a moment."
    );
    user(&mut app, UserAction::DismissVoiceError);
    assert_eq!(voice_refusal(&app), None);

    // A live share stops in the usual order.
    let mut app = connected_app();
    go_live(&mut app);
    let effects = capture(&mut app, CaptureEvent::AudioFailed("gone".to_owned()));
    assert!(effects.iter().any(is_unpublish), "{effects:?}");
    assert_eq!(chimes(&effects), vec![Chime::ScreenShareStop]);
    assert_eq!(app.voice.streams.outgoing, GoLive::Stopping);
    assert_eq!(voice_refusal(&app), Some(RefusalModal::STREAM_AUDIO));

    // With no share, a late report changes nothing.
    let mut app = connected_app();
    let effects = capture(&mut app, CaptureEvent::AudioFailed("late".to_owned()));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(voice_refusal(&app), None);
}

/// The encoder statistics of the running share, as the room reports them about once a second.
fn encoder_stats(codec: VideoCodec, implementation: &str, hardware: bool) -> VoiceEvent {
    VoiceEvent::EncoderStats {
        codec,
        implementation: implementation.to_owned(),
        hardware,
        fps: 60.0,
        bitrate: 6_000_000,
    }
}

/// A live H.264 share with "Encoder path" set to `mode`, on a build whose H.264 encoder is
/// hardware when `h264_hardware`.
fn live_h264(mode: ScreenShareEncoderMode, h264_hardware: bool) -> App {
    let mut app = connected_app();
    room(
        &mut app,
        VoiceEvent::CodecCapabilities {
            encode: vec![CodecCap {
                codec: VideoCodec::H264,
                hardware: h264_hardware,
            }],
            decode: vec![VideoCodec::H264],
        },
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::EncoderMode(mode)),
    );
    go_live(&mut app);
    assert!(
        matches!(
            app.voice.streams.outgoing,
            GoLive::Live {
                codec: VideoCodec::H264,
                ..
            }
        ),
        "{:?}",
        app.voice.streams.outgoing
    );
    app
}

/// #764: "Prefer hardware" asked for the hardware encoder, it could not start (NVENC refused
/// the stream) and WebRTC encodes in software. The share goes on, and the sharer is told
/// once, in this run, not at every statistics report or every share.
#[test]
fn prefer_hardware_on_the_software_encoder_says_so_once() {
    let mut app = live_h264(ScreenShareEncoderMode::Hardware, true);
    // The hardware encoder runs: nothing to say.
    room(
        &mut app,
        encoder_stats(VideoCodec::H264, "NVIDIA H264 Encoder", true),
    );
    assert_eq!(voice_refusal(&app), None);
    // No encoder named yet (before the first frame): nothing either.
    room(&mut app, encoder_stats(VideoCodec::H264, "", false));
    assert_eq!(voice_refusal(&app), None);

    let effects = room(&mut app, encoder_stats(VideoCodec::H264, "OpenH264", false));
    assert!(
        !effects.iter().any(is_unpublish),
        "the share goes on: {effects:?}"
    );
    assert!(matches!(app.voice.streams.outgoing, GoLive::Live { .. }));
    let modal = voice_refusal(&app).expect("the sharer is told");
    assert_eq!(modal, RefusalModal::ENCODER_FALLBACK);
    assert_eq!(modal.kind, RefusalKind::EncoderFallback);
    assert_eq!(modal.title, "Hardware encoder unavailable");
    user(&mut app, UserAction::DismissVoiceError);
    assert_eq!(voice_refusal(&app), None);

    // Said once: neither the next reports nor the next share say it again.
    room(&mut app, encoder_stats(VideoCodec::H264, "OpenH264", false));
    assert_eq!(voice_refusal(&app), None);
    user(&mut app, UserAction::StopScreenShare);
    room(
        &mut app,
        VoiceEvent::LocalTrackUnpublished {
            sid: MY_VIDEO.to_owned(),
        },
    );
    go_live(&mut app);
    room(&mut app, encoder_stats(VideoCodec::H264, "OpenH264", false));
    assert_eq!(voice_refusal(&app), None);
}

/// #229 (Windows): a hardware encoder the share gave up (a failed self-test, an error, a
/// stall, a broken stream) is said once per run, whatever the "Encoder path", with the way to
/// turn hardware encoding off; the share goes on.
#[test]
fn a_hardware_encoder_given_up_is_said_once_with_the_escape_hatch() {
    for mode in [
        ScreenShareEncoderMode::Auto,
        ScreenShareEncoderMode::Hardware,
    ] {
        let mut app = live_h264(mode, true);
        let given_up = VoiceEvent::HardwareEncoderFallback {
            codec: VideoCodec::H264,
            from: "NVIDIA H.264 Encoder MFT on NVIDIA GeForce RTX 4070".to_owned(),
            reason: "self-test failed: keyframe-on-request: no IDR at frame 3".to_owned(),
            to: None,
        };
        let effects = room(&mut app, given_up.clone());
        assert!(
            !effects.iter().any(is_unpublish),
            "{mode:?}: the share goes on"
        );
        let modal = voice_refusal(&app).expect("the sharer is told");
        assert_eq!(modal, RefusalModal::ENCODER_FAILED, "{mode:?}");
        assert_eq!(modal.kind, RefusalKind::EncoderFallback);
        assert!(modal.body.contains("Encoder path to Prefer software"));
        user(&mut app, UserAction::DismissVoiceError);
        // Once per run: neither the next encoder given up nor the software statistics say
        // it again.
        room(&mut app, given_up);
        room(&mut app, encoder_stats(VideoCodec::H264, "OpenH264", false));
        assert_eq!(voice_refusal(&app), None, "{mode:?}");
    }
}

/// Software is what was asked for, or all there is: no notice.
#[test]
fn software_encoder_is_no_news_unless_hardware_was_preferred_and_listed() {
    for (mode, h264_hardware) in [
        (ScreenShareEncoderMode::Auto, true),
        (ScreenShareEncoderMode::Software, true),
        // "No hardware encoder was found on this device, so Prefer hardware works like
        // Automatic."
        (ScreenShareEncoderMode::Hardware, false),
    ] {
        let mut app = live_h264(mode, h264_hardware);
        room(&mut app, encoder_stats(VideoCodec::H264, "OpenH264", false));
        assert_eq!(voice_refusal(&app), None, "{mode:?} {h264_hardware}");
    }
    // Statistics of another codec than the share's (a report from before a republish).
    let mut app = live_h264(ScreenShareEncoderMode::Hardware, true);
    room(&mut app, encoder_stats(VideoCodec::Vp8, "libvpx", false));
    assert_eq!(voice_refusal(&app), None);
}

/// #857: a GPU picked in "Encoding GPU" is tried alone; when its encoder cannot start and
/// WebRTC encodes in software, the sharer is told once, with words about the picked GPU.
#[test]
fn a_picked_gpu_on_the_software_encoder_says_so_once() {
    let mut app = connected_app();
    room(
        &mut app,
        VoiceEvent::CodecCapabilities {
            encode: vec![CodecCap {
                codec: VideoCodec::H264,
                hardware: true,
            }],
            decode: vec![VideoCodec::H264],
        },
    );
    room(&mut app, VoiceEvent::EncoderGpus(two_gpus()));
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::EncoderGpu(Some(IGPU.to_owned()))),
    );
    go_live(&mut app);
    let GoLive::Live { params, .. } = &app.voice.streams.outgoing else {
        panic!("{:?}", app.voice.streams.outgoing);
    };
    assert_eq!(params.encoder_gpu.as_deref(), Some(IGPU));
    assert_eq!(params.backend, EncoderBackend::Auto);

    room(
        &mut app,
        encoder_stats(VideoCodec::H264, "VAAPI H264 Encoder", true),
    );
    assert_eq!(voice_refusal(&app), None);
    room(&mut app, encoder_stats(VideoCodec::H264, "OpenH264", false));
    assert!(matches!(app.voice.streams.outgoing, GoLive::Live { .. }));
    let modal = voice_refusal(&app).expect("the sharer is told");
    assert_eq!(modal, RefusalModal::ENCODER_GPU_FALLBACK);
    assert_eq!(modal.kind, RefusalKind::EncoderFallback);
    user(&mut app, UserAction::DismissVoiceError);
    room(&mut app, encoder_stats(VideoCodec::H264, "OpenH264", false));
    assert_eq!(voice_refusal(&app), None);
}

const IGPU: &str = "1002:13c0@0000:13:00.0";

/// This machine's two GPUs (#857): an RTX driving the display, an AMD iGPU.
fn two_gpus() -> Vec<EncoderGpu> {
    vec![
        EncoderGpu {
            id: IGPU.to_owned(),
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
    ]
}

/// One step of [`any_event_order_keeps_golive_consistent`].
#[derive(Clone, Debug)]
enum Step {
    Open(bool),
    Close,
    Start(bool),
    Change,
    Stop,
    Sources(bool),
    CaptureStarted,
    CaptureEnded(u8),
    CaptureError,
    /// The video (or the audio) of the last share published, or of the one before it.
    Published(bool, bool),
    Unpublished(bool),
    FireLatestTimer,
    Mute,
    Leave,
    Rejoin,
    RoomLost,
    LosePermission,
    ServerClearsStream,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        1 => any::<bool>().prop_map(Step::Open),
        1 => Just(Step::Close),
        1 => any::<bool>().prop_map(Step::Start),
        1 => Just(Step::Change),
        1 => Just(Step::Stop),
        1 => any::<bool>().prop_map(Step::Sources),
        3 => Just(Step::CaptureStarted),
        1 => (0..3u8).prop_map(Step::CaptureEnded),
        1 => Just(Step::CaptureError),
        3 => (any::<bool>(), any::<bool>()).prop_map(|(video, earlier)| Step::Published(video, earlier)),
        1 => any::<bool>().prop_map(Step::Unpublished),
        2 => Just(Step::FireLatestTimer),
        1 => Just(Step::Mute),
        1 => Just(Step::Leave),
        1 => Just(Step::Rejoin),
        1 => Just(Step::RoomLost),
        1 => Just(Step::LosePermission),
        1 => Just(Step::ServerClearsStream),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Whatever happens in whatever order: no panic; an op 4 says `self_stream: true` only
    /// while the share's video is published; the own key is announced only with it; at most
    /// one capture is started at a time; a publish follows only a started capture.
    #[test]
    fn any_event_order_keeps_golive_consistent(steps in proptest::collection::vec(step(), 1..40)) {
        let mut app = connected_app();
        let mut latest_timer: Option<TimerId> = None;
        let mut capture_running = false;
        let mut last_share = ShareId(0);
        for step in steps {
            let effects = match step.clone() {
                Step::Open(switch) => user(&mut app, UserAction::OpenScreenSharePicker { switch }),
                Step::Close => user(&mut app, UserAction::CloseScreenSharePicker),
                Step::Start(system) => user(&mut app, UserAction::StartScreenShare(if system {
                    SourceChoice::SystemPicker
                } else {
                    screen()
                })),
                Step::Change => user(
                    &mut app,
                    UserAction::ChangeScreenShareSource(SourceChoice::Source("window-2".to_owned())),
                ),
                Step::Stop => user(&mut app, UserAction::StopScreenShare),
                Step::Sources(in_app) => capture(&mut app, CaptureEvent::Sources(sources(in_app))),
                Step::CaptureStarted => capture(&mut app, CaptureEvent::Started { width: 1280, height: 720 }),
                Step::CaptureEnded(reason) => capture(&mut app, CaptureEvent::Ended {
                    reason: [EndReason::SourceClosed, EndReason::SessionEnded, EndReason::Cancelled]
                        [usize::from(reason)],
                }),
                Step::CaptureError => capture(&mut app, CaptureEvent::Error("gone".to_owned())),
                Step::Published(video, earlier) => {
                    // The last share published, or the one before it (#923).
                    let share = if earlier { ShareId(last_share.0.saturating_sub(1)) } else { last_share };
                    let before = app.voice.streams.outgoing.clone();
                    let effects = room(&mut app, VoiceEvent::LocalTrackPublished {
                        sid: if video { MY_VIDEO } else { MY_AUDIO }.to_owned(),
                        source: if video { TrackSource::ScreenShare } else { TrackSource::ScreenShareAudio },
                        publication: LocalPublication::Share(share),
                    });
                    if app.voice.streams.own_share() != Some(share) {
                        prop_assert_eq!(&app.voice.streams.outgoing, &before, "another share's publication");
                        prop_assert!(op4(&effects).is_empty() && chimes(&effects).is_empty());
                    }
                    effects
                }
                Step::Unpublished(video) => room(&mut app, VoiceEvent::LocalTrackUnpublished {
                    sid: if video { MY_VIDEO } else { MY_AUDIO }.to_owned(),
                }),
                Step::FireLatestTimer => match latest_timer.take() {
                    Some(timer) => fire(&mut app, timer),
                    None => Vec::new(),
                },
                Step::Mute => user(&mut app, UserAction::ToggleSelfMute),
                Step::Leave => user(&mut app, UserAction::LeaveVoice),
                Step::Rejoin => {
                    if matches!(app.voice.connection, VoiceConnection::Connected { .. }) {
                        Vec::new()
                    } else {
                        user(&mut app, UserAction::LeaveVoice);
                        connect(&mut app);
                        Vec::new()
                    }
                }
                Step::RoomLost => room(&mut app, VoiceEvent::Disconnected {
                    reason: DisconnectReason::ConnectionLost,
                }),
                Step::LosePermission => {
                    let effects = lose_permission(&mut app);
                    grant_stream_to_everyone(&mut app);
                    effects
                }
                Step::ServerClearsStream => state_update(
                    &mut app,
                    state_with(Some(HANGOUT), CHARLIE, MINE, json!({ "self_stream": false })),
                ),
            };

            let published = matches!(
                app.voice.streams.outgoing,
                GoLive::Live { video_sid: Some(_), .. } | GoLive::Picking { switch: true }
            );
            if let Some(last) = op4(&effects).last() {
                prop_assert!(!self_stream(last) || published, "{:?}", app.voice.streams.outgoing);
                prop_assert!(
                    !keys_of(last).contains(&own_key()) || published,
                    "{:?}", app.voice.streams.outgoing
                );
            }
            for effect in &effects {
                match effect {
                    Effect::Capture(CaptureCommand::Start { .. }) => {
                        prop_assert!(!capture_running, "a second capture started");
                        capture_running = true;
                    }
                    Effect::Capture(CaptureCommand::Stop) => capture_running = false,
                    Effect::Schedule { id, .. } => latest_timer = Some(*id),
                    Effect::Voice(VoiceCommand::PublishScreenShare { share, .. }) => {
                        prop_assert!(*share > last_share, "share ids are not reused");
                        last_share = *share;
                    }
                    _ => {}
                }
            }
            if matches!(step, Step::CaptureEnded(_) | Step::CaptureError) {
                capture_running = false;
            }
            if effects.iter().any(is_publish) {
                let publishing = matches!(
                    app.voice.streams.outgoing,
                    GoLive::Live { video_sid: None, .. }
                );
                prop_assert!(publishing, "published from {:?}", app.voice.streams.outgoing);
            }
            // Every way back to no share stops a capture that was started.
            if matches!(
                app.voice.streams.outgoing,
                GoLive::Idle | GoLive::Picking { switch: false }
            ) {
                prop_assert!(!capture_running, "{:?}", step);
            }
        }
    }
}

/// #913: the display is kept awake while the own share runs (the original's streaming
/// priority, `fluxer_desktop/src/main/StreamingPriority.ts`: from the start of the share until
/// it stops), while a stream is watched or a camera is shown (Chromium's wake lock for a
/// playing video); never for a voice-only call.
#[test]
fn display_kept_awake_while_sharing_watching_or_showing_a_camera() {
    use flaxative_core::selectors::keep_awake::{AwakeReason, keep_awake_reasons};
    use flaxative_core::selectors::keep_display_awake;

    let mut app = connected_app();
    assert!(!keep_display_awake(&app), "a voice-only call");
    // Ada's camera is published, but cameras are not received: nothing is shown.
    state_update(
        &mut app,
        state_with(Some(HANGOUT), ADA, ADAS, json!({ "self_video": true })),
    );
    room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: format!("user_{}_{ADAS}", ADA.0),
        },
    );
    room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: format!("user_{}_{ADAS}", ADA.0),
            sid: "TR_ada_camera".to_owned(),
            source: TrackSource::Camera,
        },
    );
    assert!(!keep_display_awake(&app), "a remote camera not received");

    // Ada streams and this client watches.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            ADA,
            ADAS,
            json!({ "self_stream": true, "self_video": true }),
        ),
    );
    let adas_stream = StreamKey::new(Some(FORKED), Some(HANGOUT), ADAS);
    user(&mut app, UserAction::WatchStream(adas_stream.clone()));
    assert!(app.voice.streams.is_watching(&adas_stream));
    assert_eq!(
        keep_awake_reasons(&app.voice),
        vec![AwakeReason::Watching],
        "watching a stream"
    );
    // The own camera comes on (the server's state of the own connection): two reasons.
    state_update(
        &mut app,
        state_with(Some(HANGOUT), CHARLIE, MINE, json!({ "self_video": true })),
    );
    assert_eq!(
        keep_awake_reasons(&app.voice),
        vec![AwakeReason::Watching, AwakeReason::Camera]
    );
    state_update(
        &mut app,
        state_with(Some(HANGOUT), CHARLIE, MINE, json!({ "self_video": false })),
    );
    // Ada stops streaming: the watch is dropped, nothing is left.
    state_update(
        &mut app,
        state_with(Some(HANGOUT), ADA, ADAS, json!({ "self_stream": false })),
    );
    assert!(!app.voice.streams.is_watching(&adas_stream));
    assert!(!keep_display_awake(&app), "the watched stream ended");

    // The in-app picker comes before the original's `setEnabled(true)`.
    capture(&mut app, CaptureEvent::Sources(sources(true)));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert!(!keep_display_awake(&app), "in-app picker open");
    user(&mut app, UserAction::StartScreenShare(screen()));
    assert!(keep_display_awake(&app), "capture starting");
    user(&mut app, UserAction::StopScreenShare);
    assert!(!keep_display_awake(&app), "start given up");

    go_live(&mut app);
    assert!(keep_display_awake(&app), "live");
    user(&mut app, UserAction::OpenScreenSharePicker { switch: true });
    assert!(keep_display_awake(&app), "switching the source");
    user(
        &mut app,
        UserAction::ChangeScreenShareSource(SourceChoice::Source("window-2".to_owned())),
    );
    assert!(keep_display_awake(&app), "source switched");
    user(&mut app, UserAction::StopScreenShare);
    assert_eq!(app.voice.streams.outgoing, GoLive::Stopping);
    assert!(!keep_display_awake(&app), "stopping");
    room(
        &mut app,
        VoiceEvent::LocalTrackUnpublished {
            sid: MY_VIDEO.to_owned(),
        },
    );
    assert!(!keep_display_awake(&app), "stopped");

    // The system picker (Wayland) is part of the start, and its cancel ends it.
    let mut app = connected_app();
    capture(&mut app, CaptureEvent::Sources(sources(false)));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert!(keep_display_awake(&app), "system picker open");
    capture(
        &mut app,
        CaptureEvent::Ended {
            reason: EndReason::Cancelled,
        },
    );
    assert!(!keep_display_awake(&app), "system picker cancelled");

    // The room is lost, the call is left, the account logs out.
    let mut app = connected_app();
    go_live(&mut app);
    room(
        &mut app,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ConnectionLost,
        },
    );
    assert!(!keep_display_awake(&app), "room lost");
    let mut app = connected_app();
    go_live(&mut app);
    user(&mut app, UserAction::LeaveVoice);
    assert!(!keep_display_awake(&app), "left the call");
    let mut app = connected_app();
    go_live(&mut app);
    user(&mut app, UserAction::Logout);
    assert!(!keep_display_awake(&app), "logged out");
}

/// #921: a share torn down while its publication is on its way (the room has not confirmed
/// the video) ends at once, asks the room to unpublish what the publication produces, and
/// stops the capture; the gateway was never told, and the room's late answers change
/// nothing: no `self_stream`, no own key, no chime, still no share.
#[test]
fn teardown_while_publishing_unpublishes_and_ignores_the_late_publication() {
    type Teardown = fn(&mut App) -> Vec<Effect>;
    let teardowns: [(&str, Teardown); 5] = [
        ("stream audio failed", |app| {
            capture(app, CaptureEvent::AudioFailed("no PipeWire".to_owned()))
        }),
        ("stopped by the user", |app| {
            user(app, UserAction::StopScreenShare)
        }),
        ("source closed", |app| {
            capture(
                app,
                CaptureEvent::Ended {
                    reason: EndReason::SourceClosed,
                },
            )
        }),
        ("capture failed", |app| {
            capture(app, CaptureEvent::Error("gone".to_owned()))
        }),
        ("room lost", |app| {
            room(
                app,
                VoiceEvent::Disconnected {
                    reason: DisconnectReason::ConnectionLost,
                },
            )
        }),
    ];
    for (name, teardown) in teardowns {
        let mut app = connected_app();
        let effects = start_capture(&mut app);
        let share = published_share(&effects);
        assert!(matches!(
            app.voice.streams.outgoing,
            GoLive::Live {
                video_sid: None,
                ..
            }
        ));

        let effects = teardown(&mut app);
        assert_eq!(app.voice.streams.outgoing, GoLive::Idle, "{name}");
        assert!(effects.iter().any(is_unpublish), "{name}: {effects:?}");
        assert!(effects.iter().any(is_capture_stop), "{name}: {effects:?}");
        assert!(
            op4(&effects).iter().all(|d| !self_stream(d)),
            "{name}: {effects:?}"
        );
        assert!(no_share_chime(&effects), "{name}: {effects:?}");

        // The publication lands, then the unpublication the store asked for.
        let mut late = room(
            &mut app,
            VoiceEvent::LocalTrackPublished {
                sid: MY_VIDEO.to_owned(),
                source: TrackSource::ScreenShare,
                publication: LocalPublication::Share(share),
            },
        );
        late.extend(room(
            &mut app,
            VoiceEvent::LocalTrackPublished {
                sid: MY_AUDIO.to_owned(),
                source: TrackSource::ScreenShareAudio,
                publication: LocalPublication::Share(share),
            },
        ));
        for sid in [MY_VIDEO, MY_AUDIO] {
            late.extend(room(
                &mut app,
                VoiceEvent::LocalTrackUnpublished {
                    sid: sid.to_owned(),
                },
            ));
        }
        assert_eq!(app.voice.streams.outgoing, GoLive::Idle, "{name}");
        assert!(
            op4(&late)
                .iter()
                .all(|d| !self_stream(d) && !keys_of(d).contains(&own_key())),
            "{name}: {late:?}"
        );
        assert!(no_share_chime(&late), "{name}: {late:?}");
        assert!(
            !late
                .iter()
                .any(|effect| is_publish(effect) || is_unpublish(effect)),
            "{name}: {late:?}"
        );
    }
}

/// No start or stop chime of the own share (leaving or losing the room has its own).
fn no_share_chime(effects: &[Effect]) -> bool {
    !chimes(effects)
        .iter()
        .any(|chime| matches!(chime, Chime::ScreenShareStart | Chime::ScreenShareStop))
}

/// #923: a share stopped while its publication is on its way, and a new share started at
/// once, so that the new capture starts before the old publication lands. The late
/// publication belongs to the ended share: the new share does not take it (no
/// `self_stream`, no own key, no chime, no publication id), nor its unpublication, and goes
/// live only with its own publication.
#[test]
fn a_late_publication_of_an_ended_share_is_not_taken_by_the_next_share() {
    let mut app = connected_app();
    let ended = published_share(&start_capture(&mut app));
    user(&mut app, UserAction::StopScreenShare);
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);

    let next = published_share(&start_capture(&mut app));
    assert_ne!(next, ended, "each share has its own id");
    let waiting = app.voice.streams.outgoing.clone();
    let negotiation = app.voice.streams.negotiation.clone();
    assert!(matches!(
        waiting,
        GoLive::Live {
            video_sid: None,
            audio_sid: None,
            ..
        }
    ));

    // The ended share's publication lands, then the unpublication the store asked for.
    let mut late = Vec::new();
    for (sid, source) in [
        (MY_VIDEO, TrackSource::ScreenShare),
        (MY_AUDIO, TrackSource::ScreenShareAudio),
    ] {
        late.extend(room(
            &mut app,
            VoiceEvent::LocalTrackPublished {
                sid: sid.to_owned(),
                source,
                publication: LocalPublication::Share(ended),
            },
        ));
    }
    assert_eq!(app.voice.streams.outgoing, waiting, "{late:#?}");
    // Nor does the codec negotiation take it for the share's publication.
    assert_eq!(app.voice.streams.negotiation, negotiation);
    for sid in [MY_VIDEO, MY_AUDIO] {
        late.extend(room(
            &mut app,
            VoiceEvent::LocalTrackUnpublished {
                sid: sid.to_owned(),
            },
        ));
    }
    assert_eq!(app.voice.streams.outgoing, waiting, "{late:#?}");
    assert!(
        op4(&late)
            .iter()
            .all(|d| !self_stream(d) && !keys_of(d).contains(&own_key())),
        "{late:#?}"
    );
    assert!(no_share_chime(&late), "{late:#?}");

    // The new share's own publication makes it known.
    let effects = room(
        &mut app,
        VoiceEvent::LocalTrackPublished {
            sid: "TR_my_video_2".to_owned(),
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(next),
        },
    );
    let sent = op4(&effects);
    assert_eq!(sent.len(), 2, "{effects:#?}");
    assert!(sent.iter().all(self_stream));
    assert_eq!(keys_of(&sent[1]), vec![own_key()]);
    assert!(chimes(&effects).contains(&Chime::ScreenShareStart));
    room(
        &mut app,
        VoiceEvent::LocalTrackPublished {
            sid: "TR_my_audio_2".to_owned(),
            source: TrackSource::ScreenShareAudio,
            publication: LocalPublication::Share(next),
        },
    );
    assert!(matches!(
        &app.voice.streams.outgoing,
        GoLive::Live {
            video_sid: Some(video),
            audio_sid: Some(audio),
            ..
        } if video == "TR_my_video_2" && audio == "TR_my_audio_2"
    ));
}

// ---------------------------------------------------------------------------------------
// A capture device as the source (Capture card plan, Task 1; spec §3)

const CARD_ID: &str = "/dev/v4l/by-id/usb-Acme_Game_Capture_SN42-video-index0";

fn card() -> SourceChoice {
    SourceChoice::Device(flaxative_core::voice::DeviceId(CARD_ID.to_owned()))
}

#[test]
fn device_source_goes_live_through_same_machine() {
    let mut app = connected_app();
    // The Devices-only picker (no in-app picker): it lists the cameras and opens nothing.
    let effects = user(&mut app, UserAction::OpenDevicePicker { switch: false });
    assert!(captures(&effects).is_empty(), "{effects:#?}");
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Camera(flaxative_core::voice::camera::CameraCommand::List)
    )));
    assert_eq!(
        app.voice.streams.outgoing,
        GoLive::Picking { switch: false }
    );
    assert!(app.voice.streams.device.only_devices);
    // A backend without an in-app picker does not take the Devices-only picker over.
    let effects = capture(&mut app, CaptureEvent::Sources(sources(false)));
    assert!(captures(&effects).is_empty(), "{effects:#?}");
    assert_eq!(
        app.voice.streams.outgoing,
        GoLive::Picking { switch: false }
    );

    // "Stream": Starting → Live → published, in the screen's order.
    let effects = user(&mut app, UserAction::StartScreenShare(card()));
    assert!(
        matches!(captures(&effects).as_slice(), [CaptureCommand::Start { source, audio: None, .. }] if *source == card()),
        "{effects:#?}"
    );
    assert_eq!(timers(&effects, START_TIMEOUT).len(), 1);
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Starting { ref source, .. } if *source == card()
    ));
    assert!(!app.voice.streams.device.only_devices);
    let effects = capture(
        &mut app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    assert!(effects.iter().any(is_publish));
    assert!(op4(&effects).is_empty());
    let share = published_share(&effects);
    let effects = room(
        &mut app,
        VoiceEvent::LocalTrackPublished {
            sid: MY_VIDEO.to_owned(),
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(share),
        },
    );
    let streaming = op4(&effects);
    assert!(streaming.iter().any(self_stream), "{effects:#?}");
    assert_eq!(chimes(&effects), [Chime::ScreenShareStart]);

    // Stop: op 4 first, then the line input, the unpublish and the capture.
    let effects = user(&mut app, UserAction::StopScreenShare);
    let said = position(&effects, |effect| is_op4_with(effect, false, true));
    let unpublish = position(&effects, is_unpublish);
    let stop = position(&effects, is_capture_stop);
    assert!(said < unpublish && unpublish < stop, "{effects:#?}");
    assert_eq!(app.voice.streams.outgoing, GoLive::Stopping);
    room(
        &mut app,
        VoiceEvent::LocalTrackUnpublished {
            sid: MY_VIDEO.to_owned(),
        },
    );
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);

    // The Devices-only picker closes like the other: nothing to stop.
    user(&mut app, UserAction::OpenDevicePicker { switch: false });
    let effects = user(&mut app, UserAction::CloseScreenSharePicker);
    assert!(captures(&effects).is_empty(), "{effects:#?}");
    assert_eq!(app.voice.streams.outgoing, GoLive::Idle);
    assert!(!app.voice.streams.device.only_devices);
}

#[test]
fn switch_between_screen_and_device() {
    let mut app = connected_app();
    go_live(&mut app);
    // "Change stream" to the card, from the Devices-only picker of the active-share menu.
    let effects = user(&mut app, UserAction::OpenDevicePicker { switch: true });
    assert!(captures(&effects).is_empty());
    assert_eq!(app.voice.streams.outgoing, GoLive::Picking { switch: true });
    let effects = user(&mut app, UserAction::StartScreenShare(card()));
    let commands = captures(&effects);
    assert!(
        matches!(commands.first(), Some(CaptureCommand::Switch { source }) if *source == card()),
        "{effects:#?}"
    );
    // The device's box and no stream audio rule: the screen's sound stops.
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, CaptureCommand::Update { audio: None, .. })),
        "{effects:#?}"
    );
    assert!(!effects.iter().any(is_unpublish));
    assert!(matches!(
        app.voice.streams.outgoing,
        GoLive::Live { ref source, video_sid: Some(_), .. } if *source == card()
    ));
    // The device's sound: its line input (it has no pair here, so none opens).
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Audio(AudioCommand::OpenLineInput { .. })))
    );
    // And back to the screen: its stream audio rule again, the share still published.
    let effects = user(&mut app, UserAction::ChangeScreenShareSource(screen()));
    let commands = captures(&effects);
    assert!(
        matches!(commands.first(), Some(CaptureCommand::Switch { source }) if *source == screen()),
        "{effects:#?}"
    );
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, CaptureCommand::Update { audio: Some(_), .. })),
        "{effects:#?}"
    );
    assert!(app.voice.streams.outgoing.is_published());
    // Screen to window says nothing more than the switch, as before.
    let effects = user(
        &mut app,
        UserAction::ChangeScreenShareSource(SourceChoice::Source("window-2".to_owned())),
    );
    assert_eq!(captures(&effects).len(), 1, "{effects:#?}");
}
