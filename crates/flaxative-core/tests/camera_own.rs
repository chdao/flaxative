//! This client's own camera (Camera plan, Task 7; spec §6.1, §11, §12 "Status API", §13.1–2):
//! the preview, turning on and off and their order, every way a camera ends, reconnects,
//! device and quality changes, the gateway's camera limit, the other devices of the
//! account, the notices, and a property test that the capture is open exactly while
//! something uses it. Driven through `App::apply` with the scrubbed fixtures in `fixtures/`.

use std::time::Duration;

use flaxative_core::selectors::voice_status;
use flaxative_core::voice::camera::own::{
    CAMERA_DISCONNECTED, CAMERA_ERROR, CAMERA_IN_USE, CAPTURE_RESTART_TIMEOUT, FAILED_TO_ENABLE,
    NoticeView, PERMISSION_REQUIRED, PREVIEW_FAILED, PUBLISH_TIMEOUT, RECONNECT_TIMEOUT,
    SOMETHING_WENT_WRONG, STALL_GRACE, permission_required_body, preview_error_text,
};
use flaxative_core::voice::camera::{
    CameraAction, CameraCommand, CameraDeviceInfo, CameraEncode, CameraEnd, CameraEvent,
    CameraFailure, CameraId, CameraLayers, CameraNotice, CameraTarget, LocalPublication, OwnCamera,
    OwnCapture,
};
use flaxative_core::voice::{
    AudioCommand, CameraResolution, Chime, DeviceId, DisconnectReason, TrackSource, VideoCodec,
    VoiceCommand, VoiceConnection, VoiceEvent, VoiceSettingChange,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, TimerId, UserAction};
use fluxer_proto::gateway::{GatewayError, GatewayErrorCode, Opcode};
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

// Ids of `fixtures/gateway/ready.json`. Charlie owns "Forked"; its `@everyone` lacks STREAM.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The DM with Ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
// Not in any fixture: another voice channel of "Forked".
const STAGE: Snowflake = Snowflake(1_554_245_927_860_961_299);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "quiet-otter";
/// Another device of Charlie's.
const OTHER_DEVICE: &str = "other-device";

const MY_CAMERA: &str = "TR_my_camera";
const WEBCAM_ID: &str = "/dev/v4l/by-id/usb-Acme_Webcam_SN0123456789-video-index0";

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

fn cam(app: &mut App, event: CameraEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Camera(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn act(app: &mut App, action: CameraAction) -> Vec<Effect> {
    user(app, UserAction::Camera(action))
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
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
}

fn logged_in_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    log_in(&mut app);
    app
}

/// `d` of a `VOICE_STATE_UPDATE` in "Forked", with some fields replaced.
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

/// A logged-in app in the room of "Hangout", with Ada there.
fn connected_app() -> App {
    let mut app = logged_in_app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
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
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    state_update(&mut app, state_with(Some(HANGOUT), ADA, ADAS, json!({})));
    app
}

/// A logged-in app in the DM call with Ada.
fn dm_call_app() -> App {
    let mut app = logged_in_app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: None,
            channel_id: DM,
        },
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        json!({
            "token": "livekit-token",
            "endpoint": "wss://fluxer.example/livekit",
            "channel_id": DM.0.to_string(),
            "connection_id": MINE,
        }),
    );
    room(&mut app, VoiceEvent::Connected);
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    app
}

fn started() -> CameraEvent {
    CameraEvent::Started {
        width: 1280,
        height: 720,
        fps: 30,
    }
}

fn medium() -> CameraTarget {
    CameraTarget {
        width: 1280,
        height: 720,
        fps: 30,
    }
}

fn webcam() -> DeviceId {
    DeviceId(WEBCAM_ID.to_owned())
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

fn self_video(op4: &Value) -> bool {
    op4["self_video"]
        .as_bool()
        .expect("op 4 carries self_video")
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

fn camera_commands(effects: &[Effect]) -> Vec<CameraCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Camera(command) => Some(command.clone()),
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

fn position(effects: &[Effect], pred: impl Fn(&Effect) -> bool) -> usize {
    effects
        .iter()
        .position(pred)
        .unwrap_or_else(|| panic!("no such effect in {effects:#?}"))
}

fn is_stop(effect: &Effect) -> bool {
    matches!(effect, Effect::Camera(CameraCommand::Stop))
}

fn is_start(effect: &Effect) -> bool {
    matches!(effect, Effect::Camera(CameraCommand::Start { .. }))
}

fn is_publish(effect: &Effect) -> bool {
    matches!(effect, Effect::Voice(VoiceCommand::PublishCamera { .. }))
}

fn is_unpublish(effect: &Effect) -> bool {
    matches!(effect, Effect::Voice(VoiceCommand::UnpublishCamera))
}

fn is_video_op4(effect: &Effect, video: bool) -> bool {
    match effect {
        Effect::SendGateway(Envelope {
            op: Opcode::VoiceStateUpdate,
            d: Some(d),
            ..
        }) => self_video(d) == video,
        _ => false,
    }
}

fn is_chime(effect: &Effect, chime: Chime) -> bool {
    matches!(effect, Effect::Audio(AudioCommand::PlayChime(played)) if *played == chime)
}

fn has(effects: &[Effect], pred: impl Fn(&Effect) -> bool) -> bool {
    effects.iter().any(pred)
}

/// The camera publication asked for among `effects`.
fn published_camera(effects: &[Effect]) -> (CameraId, VideoCodec, CameraEncode) {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Voice(VoiceCommand::PublishCamera { id, codec, encode }) => {
                Some((*id, *codec, encode.clone()))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no camera publication in {effects:#?}"))
}

fn confirm(app: &mut App, id: CameraId, sid: &str) -> Vec<Effect> {
    room(
        app,
        VoiceEvent::LocalTrackPublished {
            sid: sid.to_owned(),
            source: TrackSource::Camera,
            publication: LocalPublication::Camera(id),
        },
    )
}

/// Turns the camera on with the shortcut and takes it to a publication the server
/// confirmed. Returns the publication's id.
fn go_live(app: &mut App) -> CameraId {
    act(app, CameraAction::Toggle);
    let effects = cam(app, started());
    let (id, _, _) = published_camera(&effects);
    confirm(app, id, MY_CAMERA);
    state_update(
        app,
        state_with(Some(HANGOUT), CHARLIE, MINE, json!({ "self_video": true })),
    );
    assert_eq!(
        app.voice.camera.own,
        OwnCamera::Live {
            sid: MY_CAMERA.to_owned()
        }
    );
    id
}

/// Takes STREAM away from Charlie: Ada becomes the owner of "Forked".
fn lose_permission(app: &mut App) -> Vec<Effect> {
    let mut guild = payload(READY)["guilds"][0]["properties"].clone();
    guild["owner_id"] = json!(ADA.0.to_string());
    dispatch(app, "GUILD_UPDATE", guild)
}

/// The camera is off and the capture closed.
fn assert_off(app: &App) {
    assert_eq!(app.voice.camera.own, OwnCamera::Off);
    assert!(!app.voice.camera.capture_open());
    assert!(!app.voice.camera.in_use());
}

#[test]
fn preview_opens_and_closes_capture() {
    let mut app = logged_in_app();
    // Listing opens nothing; the preview opens the system's camera at the quality's mode.
    cam(
        &mut app,
        CameraEvent::Devices(vec![CameraDeviceInfo {
            id: webcam(),
            name: "Acme Webcam".to_owned(),
        }]),
    );
    assert_eq!(app.machine.voice.camera_devices.len(), 1);
    assert!(!app.voice.camera.capture_open());

    let effects = act(&mut app, CameraAction::OpenPreview);
    assert_eq!(
        camera_commands(&effects),
        [CameraCommand::Start {
            device: DeviceId::system_default(),
            target: medium(),
        }]
    );
    assert_eq!(app.voice.camera.own, OwnCamera::Previewing { error: None });
    assert!(app.voice.camera.preview_open());
    assert_eq!(app.voice.camera.capture(), OwnCapture::Opening);
    // Opening it twice opens nothing more.
    assert!(camera_commands(&act(&mut app, CameraAction::OpenPreview)).is_empty());

    cam(&mut app, started());
    assert_eq!(
        app.voice.camera.capture(),
        OwnCapture::Open {
            width: 1280,
            height: 720,
            fps: 30
        }
    );
    // Without a connection nothing is published and the gateway hears nothing.
    let effects = act(&mut app, CameraAction::TurnOn);
    assert!(!has(&effects, is_publish), "{effects:#?}");
    assert!(op4(&effects).is_empty());

    let effects = act(&mut app, CameraAction::ClosePreview);
    assert_eq!(camera_commands(&effects), [CameraCommand::Stop]);
    assert_off(&app);
    // Closing again sends nothing.
    assert!(act(&mut app, CameraAction::ClosePreview).is_empty());
}

#[test]
fn preview_closes_with_the_window_and_the_session_lock() {
    use flaxative_core::shell::ports::{SessionEvent, ShellAction, ShellEvent, WindowRequest};
    let mut app = logged_in_app();
    act(&mut app, CameraAction::OpenPreview);
    let effects = user(
        &mut app,
        UserAction::Shell(ShellAction::Window(WindowRequest::Hidden)),
    );
    assert!(has(&effects, is_stop), "{effects:#?}");
    assert_off(&app);

    act(&mut app, CameraAction::OpenPreview);
    let effects = app.apply(CoreEvent::Shell(ShellEvent::Session(SessionEvent::Locked)));
    assert!(has(&effects, is_stop), "{effects:#?}");
    assert_off(&app);
}

#[test]
fn turn_on_keeps_preview_capture() {
    let mut app = connected_app();
    act(&mut app, CameraAction::OpenPreview);
    cam(&mut app, started());
    let effects = act(&mut app, CameraAction::TurnOn);
    // The running capture is published at once: no second open, no close.
    assert!(
        !has(&effects, is_start) && !has(&effects, is_stop),
        "{effects:#?}"
    );
    let (id, codec, encode) = published_camera(&effects);
    assert_eq!(codec, VideoCodec::Vp9);
    assert_eq!(
        encode,
        CameraEncode {
            width: 1280,
            height: 720,
            fps: 30,
            max_bitrate: 1_445_000,
            layers: CameraLayers::Svc("L3T3_KEY".to_owned()),
        }
    );
    assert_eq!(app.voice.camera.own, OwnCamera::Starting);
    // The modal closes; the publication keeps the capture.
    let effects = act(&mut app, CameraAction::ClosePreview);
    assert!(!has(&effects, is_stop), "{effects:#?}");
    assert!(app.voice.camera.capture_open());
    confirm(&mut app, id, MY_CAMERA);
    assert_eq!(
        app.voice.camera.own,
        OwnCamera::Live {
            sid: MY_CAMERA.to_owned()
        }
    );
}

#[test]
fn self_video_only_after_publication() {
    let mut app = connected_app();
    let effects = act(&mut app, CameraAction::Toggle);
    assert_eq!(
        camera_commands(&effects),
        [CameraCommand::Start {
            device: DeviceId::system_default(),
            target: medium(),
        }]
    );
    assert!(op4(&effects).iter().all(|d| !self_video(d)), "{effects:#?}");
    assert_eq!(app.voice.camera.own, OwnCamera::Starting);

    let effects = cam(&mut app, started());
    let (id, _, _) = published_camera(&effects);
    assert!(op4(&effects).iter().all(|d| !self_video(d)), "{effects:#?}");
    assert!(chimes(&effects).is_empty());

    // A gateway reconnect meanwhile still says no camera.
    let effects = dispatch(&mut app, "RESUMED", json!(null));
    assert!(op4(&effects).iter().all(|d| !self_video(d)), "{effects:#?}");

    // The room confirms: op 4 says the camera is on, then the chime plays.
    let effects = confirm(&mut app, id, MY_CAMERA);
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{effects:#?}");
    assert!(self_video(&sent[0]));
    assert_eq!(sent[0]["connection_id"], json!(MINE));
    assert_eq!(sent[0]["channel_id"], json!(HANGOUT.0.to_string()));
    assert!(
        position(&effects, |e| is_video_op4(e, true))
            < position(&effects, |e| is_chime(e, Chime::CameraOn))
    );

    // Every later op 4 keeps saying it, with the switches: a mute.
    let effects = user(&mut app, UserAction::ToggleSelfMute);
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{effects:#?}");
    assert!(self_video(&sent[0]));
    assert_eq!(sent[0]["self_mute"], json!(true));
}

#[test]
fn a_late_publication_of_an_ended_camera_is_not_taken() {
    let mut app = connected_app();
    act(&mut app, CameraAction::Toggle);
    let (first, _, _) = published_camera(&cam(&mut app, started()));
    act(&mut app, CameraAction::TurnOff);
    act(&mut app, CameraAction::Toggle);
    let (second, _, _) = published_camera(&cam(&mut app, started()));
    assert_ne!(first, second);
    let effects = confirm(&mut app, first, "TR_old");
    assert!(op4(&effects).is_empty(), "{effects:#?}");
    assert_eq!(app.voice.camera.own, OwnCamera::Starting);
    confirm(&mut app, second, MY_CAMERA);
    assert!(app.voice.camera.is_published());
}

#[test]
fn turn_off_stops_capture_first_then_op4_then_unpublish() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = act(&mut app, CameraAction::TurnOff);
    let stop = position(&effects, is_stop);
    let op4_off = position(&effects, |e| is_video_op4(e, false));
    let unpublish = position(&effects, is_unpublish);
    let chime = position(&effects, |e| is_chime(e, Chime::CameraOff));
    assert!(
        stop < op4_off && op4_off < unpublish && unpublish < chime,
        "{effects:#?}"
    );
    assert_eq!(op4(&effects).len(), 1);
    assert_off(&app);

    // The preview open meanwhile keeps the capture: only the publication goes.
    let mut app = connected_app();
    go_live(&mut app);
    act(&mut app, CameraAction::OpenPreview);
    let effects = act(&mut app, CameraAction::TurnOff);
    assert!(!has(&effects, is_stop), "{effects:#?}");
    assert!(has(&effects, is_unpublish));
    assert_eq!(app.voice.camera.own, OwnCamera::Previewing { error: None });
    assert!(app.voice.camera.capture_open());
}

#[test]
fn toggle_skips_preview() {
    let mut app = connected_app();
    act(&mut app, CameraAction::Toggle);
    assert!(!app.voice.camera.preview_open());
    assert_eq!(app.voice.camera.own, OwnCamera::Starting);
    let effects = act(&mut app, CameraAction::Toggle);
    assert!(has(&effects, is_stop));
    assert_off(&app);

    go_live(&mut app);
    let effects = act(&mut app, CameraAction::Toggle);
    assert!(has(&effects, is_unpublish) && has(&effects, is_stop));
    assert_off(&app);
}

#[test]
fn refused_when_not_connected_no_stream_or_limited() {
    // Not connected.
    let mut app = logged_in_app();
    for action in [CameraAction::Toggle, CameraAction::TurnOn] {
        let effects = act(&mut app, action);
        assert!(effects.is_empty(), "{effects:#?}");
        assert_off(&app);
    }
    // Without STREAM.
    let mut app = connected_app();
    lose_permission(&mut app);
    assert!(act(&mut app, CameraAction::Toggle).is_empty());
    act(&mut app, CameraAction::OpenPreview);
    let effects = act(&mut app, CameraAction::TurnOn);
    assert!(!has(&effects, is_publish), "{effects:#?}");
    assert!(!app.voice.camera.is_on());
    // At the camera limit.
    let mut app = connected_app();
    for n in 0..25_u64 {
        state_update(
            &mut app,
            state_with(
                Some(HANGOUT),
                Snowflake(1_600_000_000_000_000_000 + n),
                &format!("conn-{n}"),
                json!({ "self_video": true }),
            ),
        );
    }
    assert!(act(&mut app, CameraAction::Toggle).is_empty());
    assert_off(&app);
}

#[test]
fn dm_call_needs_no_permission() {
    let mut app = dm_call_app();
    let effects = act(&mut app, CameraAction::Toggle);
    assert!(has(&effects, is_start), "{effects:#?}");
    let (id, _, _) = published_camera(&cam(&mut app, started()));
    let effects = confirm(&mut app, id, MY_CAMERA);
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1);
    assert!(self_video(&sent[0]));
    assert_eq!(sent[0]["guild_id"], Value::Null);
    assert_eq!(sent[0]["channel_id"], json!(DM.0.to_string()));
}

// One test per ending of spec §6.1: each ends with the capture closed.

#[test]
fn leave() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = user(&mut app, UserAction::LeaveVoice);
    // The capture is closed before the room or the gateway hears anything.
    let stop = position(&effects, is_stop);
    let disconnect = position(&effects, |e| {
        matches!(e, Effect::Voice(VoiceCommand::Disconnect))
    });
    let leave = position(&effects, |e| is_video_op4(e, false));
    assert!(stop < disconnect && stop < leave, "{effects:#?}");
    assert_off(&app);
    // A new join starts with the camera off (row 50).
    let mut app2 = connected_app();
    go_live(&mut app2);
    user(&mut app2, UserAction::LeaveVoice);
    let effects = user(
        &mut app2,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    assert!(!has(&effects, is_start));
    assert!(op4(&effects).iter().all(|d| !self_video(d)));
}

#[test]
fn r#move() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: STAGE,
        },
    );
    // The move's op 4 says no camera; the room still up is told to unpublish.
    let sent = op4(&effects);
    assert!(!sent.is_empty());
    assert!(sent.iter().all(|d| !self_video(d)), "{effects:#?}");
    assert!(has(&effects, is_stop) && has(&effects, is_unpublish));
    assert_off(&app);
}

#[test]
fn room_lost() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = room(
        &mut app,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ServerShutdown,
        },
    );
    assert!(has(&effects, is_stop), "{effects:#?}");
    assert_off(&app);
}

#[test]
fn room_replaced() {
    let mut app = connected_app();
    go_live(&mut app);
    let mut update = payload(VOICE_SERVER_UPDATE);
    update["token"] = json!("another.livekit.jwt");
    let effects = dispatch(&mut app, "VOICE_SERVER_UPDATE", update);
    assert!(has(&effects, is_stop), "{effects:#?}");
    assert_off(&app);
}

#[test]
fn gateway_clears_flag() {
    let mut app = connected_app();
    go_live(&mut app);
    // An echo of an older op 4 before the server accepted the camera is not a refusal; once
    // it said `true`, a `false` is (STREAM lost on the server).
    let effects = state_update(
        &mut app,
        state_with(Some(HANGOUT), CHARLIE, MINE, json!({ "self_video": false })),
    );
    assert!(
        has(&effects, is_stop) && has(&effects, is_unpublish),
        "{effects:#?}"
    );
    // As the original: no message.
    assert_eq!(app.voice.camera.notice, None);
    assert_off(&app);

    let mut app = connected_app();
    act(&mut app, CameraAction::Toggle);
    let (id, _, _) = published_camera(&cam(&mut app, started()));
    confirm(&mut app, id, MY_CAMERA);
    let effects = state_update(
        &mut app,
        state_with(Some(HANGOUT), CHARLIE, MINE, json!({ "self_video": false })),
    );
    assert!(!has(&effects, is_stop), "not confirmed yet: {effects:#?}");
    assert!(app.voice.camera.is_published());
}

#[test]
fn stream_permission_lost() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = lose_permission(&mut app);
    let stop = position(&effects, is_stop);
    let op4_off = position(&effects, |e| is_video_op4(e, false));
    let unpublish = position(&effects, is_unpublish);
    assert!(stop < op4_off && op4_off < unpublish, "{effects:#?}");
    assert_eq!(app.voice.camera.notice, None);
    assert_off(&app);
}

#[test]
fn device_lost() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = cam(
        &mut app,
        CameraEvent::Ended {
            reason: CameraEnd::DeviceLost,
        },
    );
    assert!(
        has(&effects, is_stop) && has(&effects, is_unpublish),
        "{effects:#?}"
    );
    assert!(op4(&effects).iter().all(|d| !self_video(d)));
    assert!(chimes(&effects).contains(&Chime::CameraOff));
    assert_eq!(app.voice.camera.notice, Some(CameraNotice::Disconnected));
    assert_off(&app);

    // In the preview: the preview closes too, with the sound and the toast.
    let mut app = logged_in_app();
    act(&mut app, CameraAction::OpenPreview);
    cam(&mut app, started());
    let effects = cam(
        &mut app,
        CameraEvent::Ended {
            reason: CameraEnd::DeviceLost,
        },
    );
    assert!(chimes(&effects).contains(&Chime::CameraOff));
    assert_eq!(app.voice.camera.notice, Some(CameraNotice::Disconnected));
    assert_off(&app);
}

#[test]
fn stalled_capture_counts_as_lost_after_three_more_seconds() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = cam(&mut app, CameraEvent::Stalled);
    let [grace] = timers(&effects, STALL_GRACE)[..] else {
        panic!("one stall timer: {effects:#?}");
    };
    // Frames again: the stall is forgotten.
    cam(&mut app, CameraEvent::Resumed);
    assert!(!has(&fire(&mut app, grace), is_stop));
    assert!(app.voice.camera.is_published());

    let effects = cam(&mut app, CameraEvent::Stalled);
    let [grace] = timers(&effects, STALL_GRACE)[..] else {
        panic!("one stall timer: {effects:#?}");
    };
    let effects = fire(&mut app, grace);
    assert!(
        has(&effects, is_stop) && has(&effects, is_unpublish),
        "{effects:#?}"
    );
    assert_eq!(app.voice.camera.notice, Some(CameraNotice::Disconnected));
    assert_off(&app);
}

#[test]
fn capture_failed() {
    let mut app = connected_app();
    act(&mut app, CameraAction::Toggle);
    let effects = cam(
        &mut app,
        CameraEvent::Failed(CameraFailure::Other("driver error".to_owned())),
    );
    assert!(op4(&effects).is_empty(), "{effects:#?}");
    assert!(!has(&effects, is_publish));
    assert_eq!(app.voice.camera.notice, Some(CameraNotice::EnableFailed));
    assert_off(&app);

    // A capture that breaks while live.
    let mut app = connected_app();
    go_live(&mut app);
    let effects = cam(
        &mut app,
        CameraEvent::Failed(CameraFailure::Other("driver error".to_owned())),
    );
    assert!(has(&effects, is_unpublish));
    assert!(op4(&effects).iter().all(|d| !self_video(d)));
    assert_off(&app);
}

#[test]
fn publish_refused() {
    // The session reports nothing for a publication it could not make: the camera waits
    // `PUBLISH_TIMEOUT` for it.
    let mut app = connected_app();
    act(&mut app, CameraAction::Toggle);
    let effects = cam(&mut app, started());
    let [timeout] = timers(&effects, PUBLISH_TIMEOUT)[..] else {
        panic!("one publish timer: {effects:#?}");
    };
    let effects = fire(&mut app, timeout);
    assert!(
        has(&effects, is_stop) && has(&effects, is_unpublish),
        "{effects:#?}"
    );
    assert!(op4(&effects).is_empty());
    assert_eq!(app.voice.camera.notice, Some(CameraNotice::EnableFailed));
    assert_off(&app);

    // The room drops a publication it had: the same.
    let mut app = connected_app();
    go_live(&mut app);
    let effects = room(
        &mut app,
        VoiceEvent::LocalTrackUnpublished {
            sid: MY_CAMERA.to_owned(),
        },
    );
    assert!(has(&effects, is_stop), "{effects:#?}");
    assert!(op4(&effects).iter().all(|d| !self_video(d)));
    assert_eq!(app.voice.camera.notice, Some(CameraNotice::EnableFailed));
    assert_off(&app);
}

#[test]
fn reconnect_republishes_and_resends_op4() {
    let mut app = connected_app();
    let first = go_live(&mut app);
    room(&mut app, VoiceEvent::Reconnecting);
    // The room lost the publication on the way: the capture stays open.
    let effects = room(
        &mut app,
        VoiceEvent::LocalTrackUnpublished {
            sid: MY_CAMERA.to_owned(),
        },
    );
    assert!(!has(&effects, is_stop), "{effects:#?}");
    assert!(app.voice.camera.capture_open());
    assert_eq!(app.voice.camera.notice, None);

    let effects = room(&mut app, VoiceEvent::Reconnected);
    let (second, _, _) = published_camera(&effects);
    assert_ne!(first, second);
    assert!(!has(&effects, is_start));
    let effects = confirm(&mut app, second, "TR_again");
    assert!(op4(&effects).iter().any(self_video), "{effects:#?}");
    assert_eq!(
        app.voice.camera.own,
        OwnCamera::Live {
            sid: "TR_again".to_owned()
        }
    );
    assert!(!chimes(&effects).contains(&Chime::CameraOn));

    // A reconnect that kept the publication: op 4 is said again all the same.
    room(&mut app, VoiceEvent::Reconnecting);
    let effects = room(&mut app, VoiceEvent::Reconnected);
    assert!(!has(&effects, is_publish));
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{effects:#?}");
    assert!(self_video(&sent[0]));

    // The room restores the publication by itself: the camera takes its new id.
    confirm(&mut app, second, "TR_restored");
    assert_eq!(
        app.voice.camera.own,
        OwnCamera::Live {
            sid: "TR_restored".to_owned()
        }
    );

    // Not after 30 s without the room.
    let effects = room(&mut app, VoiceEvent::Reconnecting);
    let [timeout] = timers(&effects, RECONNECT_TIMEOUT)[..] else {
        panic!("one reconnect timer: {effects:#?}");
    };
    let effects = fire(&mut app, timeout);
    assert!(has(&effects, is_stop), "{effects:#?}");
    assert_off(&app);
}

#[test]
fn device_change_restarts_capture_keeps_publication() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = act(&mut app, CameraAction::SelectDevice(webcam()));
    assert_eq!(
        camera_commands(&effects),
        [
            CameraCommand::Stop,
            CameraCommand::Start {
                device: webcam(),
                target: medium(),
            }
        ]
    );
    assert!(!has(&effects, is_unpublish) && !has(&effects, is_publish));
    assert!(op4(&effects).is_empty(), "{effects:#?}");
    assert_eq!(app.machine.voice.settings.video_device, webcam());
    let [restart] = timers(&effects, CAPTURE_RESTART_TIMEOUT)[..] else {
        panic!("one restart timer: {effects:#?}");
    };
    // The same mode: the encoding stays.
    let effects = cam(&mut app, started());
    assert!(!has(&effects, |e| matches!(
        e,
        Effect::Voice(VoiceCommand::UpdateCameraEncoding(_))
    )));
    assert!(fire(&mut app, restart).is_empty());
    assert!(app.voice.camera.is_published());

    // A capture that does not come back in 5 s ends the camera.
    let effects = user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::VideoDevice(DeviceId::system_default())),
    );
    let [restart] = timers(&effects, CAPTURE_RESTART_TIMEOUT)[..] else {
        panic!("one restart timer: {effects:#?}");
    };
    let effects = fire(&mut app, restart);
    assert!(
        has(&effects, is_stop) && has(&effects, is_unpublish),
        "{effects:#?}"
    );
    assert_off(&app);
}

#[test]
fn quality_change_updates_encoding() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CameraResolution(CameraResolution::Low)),
    );
    assert_eq!(
        camera_commands(&effects),
        [
            CameraCommand::Stop,
            CameraCommand::Start {
                device: DeviceId::system_default(),
                target: CameraTarget {
                    width: 640,
                    height: 360,
                    fps: 20
                },
            }
        ]
    );
    let effects = cam(
        &mut app,
        CameraEvent::Started {
            width: 640,
            height: 360,
            fps: 20,
        },
    );
    // A new bitrate and layer set: the camera is published anew, as the original
    // unpublishes and republishes (#997); the room's sender cannot take them while published.
    assert!(
        !has(&effects, |e| matches!(
            e,
            Effect::Voice(VoiceCommand::UpdateCameraEncoding(_))
        )),
        "{effects:#?}"
    );
    let unpublish = effects.iter().position(is_unpublish).expect("unpublished");
    let publish = effects
        .iter()
        .position(is_publish)
        .expect("published again");
    assert!(unpublish < publish, "{effects:#?}");
    let (again, _, encode) = published_camera(&effects);
    assert_eq!(
        encode,
        CameraEncode {
            width: 640,
            height: 360,
            fps: 20,
            max_bitrate: 382_500,
            layers: CameraLayers::Svc("L3T3_KEY".to_owned()),
        }
    );
    // op 4 keeps saying the camera is on meanwhile, and no chime plays.
    assert!(op4(&effects).is_empty(), "{effects:#?}");
    assert!(chimes(&effects).is_empty(), "{effects:#?}");
    let toggled = user(&mut app, UserAction::ToggleSelfMute);
    assert!(
        has(&toggled, |e| is_video_op4(e, true)) && !has(&toggled, |e| is_video_op4(e, false)),
        "{toggled:#?}"
    );
    // The room confirms it: live on its new publication, without the camera-on chime.
    let effects = confirm(&mut app, again, "TR_my_camera_480p");
    assert!(chimes(&effects).is_empty(), "{effects:#?}");
    assert_eq!(
        app.voice.camera.own,
        OwnCamera::Live {
            sid: "TR_my_camera_480p".to_owned()
        }
    );
    assert!(!has(&effects, |e| is_video_op4(e, false)), "{effects:#?}");
    user(&mut app, UserAction::ToggleSelfMute);
    // Another setting changes nothing in the capture.
    let effects = user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::MirrorCamera(false)),
    );
    assert!(camera_commands(&effects).is_empty(), "{effects:#?}");
}

#[test]
fn camera_user_limit_error_shows_cap() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = app.apply(CoreEvent::GatewayError(GatewayError {
        code: GatewayErrorCode::VoiceCameraUserLimit,
        message: "too many cameras".to_owned(),
    }));
    assert!(
        has(&effects, is_stop) && has(&effects, is_unpublish),
        "{effects:#?}"
    );
    assert_eq!(app.voice.camera.notice, Some(CameraNotice::CameraLimit));
    assert_eq!(
        CameraNotice::CameraLimit.view(),
        NoticeView::Toast(
            "Camera limit reached — up to 25 people can share video in this channel.".to_owned()
        )
    );
    assert_off(&app);
    // The connection stays.
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    // Dismissed like the other voice notices; the next attempt clears it too.
    user(&mut app, UserAction::DismissVoiceError);
    assert_eq!(app.voice.camera.notice, None);
}

#[test]
fn other_device_camera_off_sends_its_connection() {
    let mut app = connected_app();
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            CHARLIE,
            OTHER_DEVICE,
            json!({ "self_video": true, "self_mute": true, "viewer_stream_keys": ["k"] }),
        ),
    );
    let effects = act(
        &mut app,
        CameraAction::TurnOffDevice(OTHER_DEVICE.to_owned()),
    );
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{effects:#?}");
    assert_eq!(sent[0]["connection_id"], json!(OTHER_DEVICE));
    assert_eq!(sent[0]["channel_id"], json!(HANGOUT.0.to_string()));
    assert_eq!(sent[0]["guild_id"], json!(FORKED.0.to_string()));
    assert!(!self_video(&sent[0]));
    // The device's other switches are left as they are.
    assert_eq!(sent[0]["self_mute"], json!(true));
    assert_eq!(sent[0]["viewer_stream_keys"], json!(["k"]));
    assert!(camera_commands(&effects).is_empty());

    // Another user's connection is not this user's to change.
    assert!(op4(&act(&mut app, CameraAction::TurnOffDevice(ADAS.to_owned()))).is_empty());

    // "Turn off all device cameras": each other device with a camera on.
    state_update(
        &mut app,
        state_with(
            Some(HANGOUT),
            CHARLIE,
            "third-device",
            json!({ "self_video": true }),
        ),
    );
    state_update(
        &mut app,
        state_with(Some(HANGOUT), CHARLIE, "fourth-device", json!({})),
    );
    go_live(&mut app);
    let effects = act(&mut app, CameraAction::TurnOffAllDevices);
    let mut connections: Vec<String> = op4(&effects)
        .iter()
        .map(|d| d["connection_id"].as_str().unwrap_or_default().to_owned())
        .collect();
    connections.sort();
    assert_eq!(connections, [OTHER_DEVICE, "third-device"], "{effects:#?}");
    // This connection's own camera stays on.
    assert!(app.voice.camera.is_published());
}

#[test]
fn every_failure_maps_to_its_notice() {
    // Spec §11, from the preview.
    let preview_table = [
        (CameraFailure::NotFound, Some(CameraFailure::NotFound), None),
        (CameraFailure::Busy, Some(CameraFailure::Busy), None),
        (
            CameraFailure::Other("x".to_owned()),
            Some(CameraFailure::Other("x".to_owned())),
            None,
        ),
        (
            CameraFailure::NotAllowed,
            None,
            Some(CameraNotice::PermissionRequired),
        ),
    ];
    for (failure, error, notice) in preview_table {
        let mut app = logged_in_app();
        act(&mut app, CameraAction::OpenPreview);
        let effects = cam(&mut app, CameraEvent::Failed(failure.clone()));
        assert!(has(&effects, is_stop), "{failure:?}: {effects:#?}");
        assert!(!app.voice.camera.capture_open(), "{failure:?}");
        assert_eq!(app.voice.camera.notice, notice, "{failure:?}");
        match error {
            Some(error) => assert_eq!(
                app.voice.camera.own,
                OwnCamera::Previewing { error: Some(error) },
                "{failure:?}"
            ),
            None => assert_eq!(app.voice.camera.own, OwnCamera::Off, "{failure:?}"),
        }
        // The preview with its error does not reopen the camera by itself.
        assert!(camera_commands(&act(&mut app, CameraAction::TurnOff)).is_empty());
    }

    // Spec §11, turning on without the preview (the shortcut).
    let toggle_table = [
        (CameraFailure::NotAllowed, CameraNotice::PermissionRequired),
        (CameraFailure::Busy, CameraNotice::InUse),
        (CameraFailure::NotFound, CameraNotice::EnableFailed),
        (CameraFailure::Unsupported, CameraNotice::EnableFailed),
        (
            CameraFailure::Other("x".to_owned()),
            CameraNotice::EnableFailed,
        ),
    ];
    for (failure, notice) in toggle_table {
        let mut app = connected_app();
        act(&mut app, CameraAction::Toggle);
        cam(&mut app, CameraEvent::Failed(failure.clone()));
        assert_eq!(app.voice.camera.notice, Some(notice), "{failure:?}");
        assert_off(&app);
    }

    // The words of each.
    assert_eq!(CAMERA_ERROR, "Camera error");
    assert_eq!(
        PREVIEW_FAILED,
        "Failed to start camera preview. Check your camera permissions."
    );
    assert_eq!(
        CAMERA_IN_USE,
        "Your camera is being used by another app. Close it and try again."
    );
    assert_eq!(CAMERA_DISCONNECTED, "Your camera was disconnected.");
    assert_eq!(FAILED_TO_ENABLE, "Failed to enable camera.");
    assert_eq!(SOMETHING_WENT_WRONG, "Something went wrong");
    assert_eq!(PERMISSION_REQUIRED, "Camera permission required");
    assert_eq!(
        permission_required_body(),
        "Fluxer needs access to your camera. Allow camera access in your operating system \
         privacy settings and restart the app."
    );
    assert_eq!(preview_error_text(&CameraFailure::Busy), CAMERA_IN_USE);
    assert_eq!(preview_error_text(&CameraFailure::NotFound), PREVIEW_FAILED);
    assert_eq!(
        preview_error_text(&CameraFailure::Other("x".to_owned())),
        PREVIEW_FAILED
    );
    assert_eq!(
        CameraNotice::PermissionRequired.view(),
        NoticeView::Modal {
            title: PERMISSION_REQUIRED,
            body: permission_required_body(),
        }
    );
    assert_eq!(
        CameraNotice::EnableFailed.view(),
        NoticeView::Modal {
            title: SOMETHING_WENT_WRONG,
            body: FAILED_TO_ENABLE.to_owned(),
        }
    );
    assert_eq!(
        CameraNotice::InUse.view(),
        NoticeView::Toast(CAMERA_IN_USE.to_owned())
    );
    assert_eq!(
        CameraNotice::Disconnected.view(),
        NoticeView::Toast(CAMERA_DISCONNECTED.to_owned())
    );
}

#[test]
fn a_failed_preview_retries_on_another_device() {
    let mut app = logged_in_app();
    act(&mut app, CameraAction::OpenPreview);
    cam(&mut app, CameraEvent::Failed(CameraFailure::Busy));
    let effects = act(&mut app, CameraAction::SelectDevice(webcam()));
    assert_eq!(
        camera_commands(&effects),
        [CameraCommand::Start {
            device: webcam(),
            target: medium(),
        }]
    );
    assert_eq!(app.voice.camera.own, OwnCamera::Previewing { error: None });
}

#[test]
fn a_stored_device_that_is_gone_uses_the_system_camera() {
    let mut app = logged_in_app();
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::VideoDevice(webcam())),
    );
    cam(
        &mut app,
        CameraEvent::Devices(vec![CameraDeviceInfo {
            id: DeviceId("/dev/v4l/by-id/usb-Other-video-index0".to_owned()),
            name: "Other".to_owned(),
        }]),
    );
    let effects = act(&mut app, CameraAction::OpenPreview);
    assert_eq!(
        camera_commands(&effects),
        [CameraCommand::Start {
            device: DeviceId::system_default(),
            target: medium(),
        }]
    );
    // The stored choice is kept (spec §16 D6).
    assert_eq!(app.machine.voice.settings.video_device, webcam());
}

#[test]
fn logout_closes_the_camera() {
    let mut app = connected_app();
    go_live(&mut app);
    let effects = user(&mut app, UserAction::Logout);
    assert!(has(&effects, is_stop), "{effects:#?}");
    assert_off(&app);
}

#[test]
fn status_payload_follows_machine() {
    let mut app = connected_app();
    let local = |app: &App| {
        let status = voice_status(app).expect("logged in");
        let me = status
            .channel
            .as_ref()
            .and_then(|channel| channel.participants.iter().find(|p| p.is_self))
            .map(|p| p.camera_on);
        (status.self_video, me)
    };
    assert_eq!(local(&app), (false, Some(false)));
    // From the moment the camera is starting (spec §12), before the server echoes it.
    act(&mut app, CameraAction::Toggle);
    assert_eq!(local(&app), (true, Some(true)));
    let (id, _, _) = published_camera(&cam(&mut app, started()));
    confirm(&mut app, id, MY_CAMERA);
    assert_eq!(local(&app), (true, Some(true)));
    act(&mut app, CameraAction::TurnOff);
    assert_eq!(local(&app), (false, Some(false)));
    // The preview alone is not a camera that is on.
    act(&mut app, CameraAction::OpenPreview);
    assert_eq!(local(&app), (false, Some(false)));
}

// ---------------------------------------------------------------------------------------
// The property of spec §11: no sequence of events leaves the capture open with nothing
// using it, or something using it with the capture closed.
// ---------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Step {
    OpenPreview,
    ClosePreview,
    TurnOn,
    TurnOff,
    Toggle,
    SelectDevice(bool),
    Quality(CameraResolution),
    Started,
    Failed(CameraFailure),
    Ended,
    Stalled,
    Resumed,
    Published,
    Unpublished,
    Reconnecting,
    Reconnected,
    RoomLost,
    Leave,
    Join,
    GatewaySelfVideo(bool),
    CameraLimit,
    LosePermission,
    WindowHidden,
    FireTimer(usize),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        Just(Step::OpenPreview),
        Just(Step::ClosePreview),
        Just(Step::TurnOn),
        Just(Step::TurnOff),
        Just(Step::Toggle),
        any::<bool>().prop_map(Step::SelectDevice),
        prop_oneof![
            Just(CameraResolution::Low),
            Just(CameraResolution::Medium),
            Just(CameraResolution::High)
        ]
        .prop_map(Step::Quality),
        Just(Step::Started),
        prop_oneof![
            Just(CameraFailure::NotFound),
            Just(CameraFailure::Busy),
            Just(CameraFailure::NotAllowed),
            Just(CameraFailure::Unsupported),
            Just(CameraFailure::Other("x".to_owned())),
        ]
        .prop_map(Step::Failed),
        Just(Step::Ended),
        Just(Step::Stalled),
        Just(Step::Resumed),
        Just(Step::Published),
        Just(Step::Unpublished),
        Just(Step::Reconnecting),
        Just(Step::Reconnected),
        Just(Step::RoomLost),
        Just(Step::Leave),
        Just(Step::Join),
        any::<bool>().prop_map(Step::GatewaySelfVideo),
        Just(Step::CameraLimit),
        Just(Step::LosePermission),
        Just(Step::WindowHidden),
        (0_usize..8).prop_map(Step::FireTimer),
    ]
}

/// What the backend would hold, from the commands it was sent.
#[derive(Default)]
struct Backend {
    open: bool,
    timers: Vec<TimerId>,
    last_publication: Option<CameraId>,
    sid: Option<String>,
    sids: u32,
}

impl Backend {
    fn take(&mut self, effects: &[Effect]) {
        for effect in effects {
            match effect {
                Effect::Camera(CameraCommand::Start { .. }) => self.open = true,
                Effect::Camera(CameraCommand::Stop) => self.open = false,
                Effect::Schedule { id, .. } => self.timers.push(*id),
                Effect::Voice(VoiceCommand::PublishCamera { id, .. }) => {
                    self.last_publication = Some(*id);
                }
                _ => {}
            }
        }
    }
}

fn run(app: &mut App, backend: &mut Backend, step: &Step) -> Vec<Effect> {
    match step {
        Step::OpenPreview => act(app, CameraAction::OpenPreview),
        Step::ClosePreview => act(app, CameraAction::ClosePreview),
        Step::TurnOn => act(app, CameraAction::TurnOn),
        Step::TurnOff => act(app, CameraAction::TurnOff),
        Step::Toggle => act(app, CameraAction::Toggle),
        Step::SelectDevice(webcam_chosen) => act(
            app,
            CameraAction::SelectDevice(if *webcam_chosen {
                webcam()
            } else {
                DeviceId::system_default()
            }),
        ),
        Step::Quality(resolution) => user(
            app,
            UserAction::SetVoiceSetting(VoiceSettingChange::CameraResolution(*resolution)),
        ),
        // The backend reports only for a capture it holds.
        Step::Started if backend.open => cam(app, started()),
        Step::Stalled if backend.open => cam(app, CameraEvent::Stalled),
        Step::Resumed if backend.open => cam(app, CameraEvent::Resumed),
        Step::Failed(failure) if backend.open => {
            backend.open = false;
            cam(app, CameraEvent::Failed(failure.clone()))
        }
        Step::Ended if backend.open => {
            backend.open = false;
            cam(
                app,
                CameraEvent::Ended {
                    reason: CameraEnd::DeviceLost,
                },
            )
        }
        Step::Published => match backend.last_publication {
            Some(id) => {
                backend.sids += 1;
                let sid = format!("TR_{}", backend.sids);
                backend.sid = Some(sid.clone());
                confirm(app, id, &sid)
            }
            None => Vec::new(),
        },
        Step::Unpublished => match backend.sid.take() {
            Some(sid) => room(app, VoiceEvent::LocalTrackUnpublished { sid }),
            None => Vec::new(),
        },
        Step::Reconnecting => room(app, VoiceEvent::Reconnecting),
        Step::Reconnected => room(app, VoiceEvent::Reconnected),
        Step::RoomLost => room(
            app,
            VoiceEvent::Disconnected {
                reason: DisconnectReason::ServerShutdown,
            },
        ),
        Step::Leave => user(app, UserAction::LeaveVoice),
        Step::Join => {
            let mut effects = user(
                app,
                UserAction::JoinVoice {
                    guild_id: Some(FORKED),
                    channel_id: HANGOUT,
                },
            );
            effects.extend(dispatch(
                app,
                "VOICE_SERVER_UPDATE",
                payload(VOICE_SERVER_UPDATE),
            ));
            effects.extend(room(app, VoiceEvent::Connected));
            effects
        }
        Step::GatewaySelfVideo(on) => state_update(
            app,
            state_with(Some(HANGOUT), CHARLIE, MINE, json!({ "self_video": on })),
        ),
        Step::CameraLimit => app.apply(CoreEvent::GatewayError(GatewayError {
            code: GatewayErrorCode::VoiceCameraUserLimit,
            message: String::new(),
        })),
        Step::LosePermission => lose_permission(app),
        Step::WindowHidden => {
            use flaxative_core::shell::ports::{ShellAction, WindowRequest};
            user(
                app,
                UserAction::Shell(ShellAction::Window(WindowRequest::Hidden)),
            )
        }
        Step::FireTimer(n) => {
            if backend.timers.is_empty() {
                Vec::new()
            } else {
                let at = backend.timers.len() - 1 - (n % backend.timers.len());
                let timer = backend.timers.remove(at);
                fire(app, timer)
            }
        }
        _ => Vec::new(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn capture_is_open_iff_something_uses_it(steps in prop::collection::vec(step(), 1..40)) {
        let mut app = connected_app();
        let mut backend = Backend::default();
        for step in &steps {
            let effects = run(&mut app, &mut backend, step);
            backend.take(&effects);
            let camera = &app.voice.camera;
            prop_assert_eq!(
                backend.open,
                camera.in_use(),
                "after {:?}: backend open {}, in use {} ({:?})",
                step,
                backend.open,
                camera.in_use(),
                camera.own
            );
            prop_assert_eq!(camera.capture_open(), backend.open, "after {:?}", step);
            // The gateway never hears of a camera that is not published.
            for d in op4(&effects) {
                if d["connection_id"] == json!(MINE) && self_video(&d) {
                    prop_assert!(camera.is_published(), "after {:?}: {}", step, d);
                }
            }
        }
    }
}
