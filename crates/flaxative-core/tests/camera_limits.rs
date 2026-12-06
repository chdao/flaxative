//! When the own camera may be turned on (Camera plan, Task 7; spec §6.1 "Limits", inventory
//! rows 2–3 and 6): the camera button of the control bar and of the voice panel, their
//! tooltips, and the reducer refusing what the button would refuse.

use flaxative_core::voice::camera::limits::{
    self, CAMERA_USER_LIMIT, CameraButton, CameraButtonState, CameraDisabled, CameraSurface,
    NO_CAMERA_PERMISSION, TURN_OFF_CAMERA, TURN_ON_CAMERA, UNSUPPORTED, WAITING_FOR_CONNECTION,
};
use flaxative_core::voice::camera::{CameraAction, CameraCommand, CameraEvent, CameraFailure};
use flaxative_core::voice::{VoiceConnection, VoiceEvent};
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

// Ids of `fixtures/gateway/ready.json`. Charlie owns "Forked"; its `@everyone` lacks STREAM.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const MINE: &str = "amber-kestrel";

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

fn camera(app: &mut App, action: CameraAction) -> Vec<Effect> {
    user(app, UserAction::Camera(action))
}

fn logged_in_app() -> App {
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
    app
}

fn state(user: Snowflake, connection: &str, self_video: bool) -> Value {
    json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "user_id": user.0.to_string(),
        "connection_id": connection,
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": self_video,
        "self_stream": false,
    })
}

fn join(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
}

fn connected_app() -> App {
    let mut app = logged_in_app();
    join(&mut app);
    dispatch(&mut app, "VOICE_STATE_UPDATE", state(CHARLIE, MINE, false));
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    app
}

/// `count` other users in "Hangout", the first `with_camera` of them with their camera on.
fn fill(app: &mut App, count: u64, with_camera: u64) {
    for n in 0..count {
        let other = Snowflake(1_600_000_000_000_000_000 + n);
        dispatch(
            app,
            "VOICE_STATE_UPDATE",
            state(other, &format!("conn-{n}"), n < with_camera),
        );
    }
}

/// Takes STREAM away from Charlie: Ada becomes the owner of "Forked".
fn lose_permission(app: &mut App) {
    let mut guild = payload(READY)["guilds"][0]["properties"].clone();
    guild["owner_id"] = json!(ADA.0.to_string());
    dispatch(app, "GUILD_UPDATE", guild);
}

fn starts(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Camera(CameraCommand::Start { .. })))
        .count()
}

fn disabled(reason: CameraDisabled, tooltip: &str) -> CameraButton {
    CameraButton {
        state: CameraButtonState::Disabled(reason),
        tooltip: tooltip.to_owned(),
    }
}

#[test]
fn strings_are_the_originals() {
    assert_eq!(CAMERA_USER_LIMIT, 25);
    assert_eq!(TURN_ON_CAMERA, "Turn on camera");
    assert_eq!(TURN_OFF_CAMERA, "Turn off camera");
    assert_eq!(
        NO_CAMERA_PERMISSION,
        "You can't turn on your camera in this channel"
    );
    assert_eq!(WAITING_FOR_CONNECTION, "Waiting for connection...");
    assert_eq!(
        limits::cameras_off_above(),
        "Cameras are off above 25 participants"
    );
    assert_eq!(
        limits::camera_limit_reached(),
        "Camera limit reached — up to 25 people can share video in this channel."
    );
}

#[test]
fn button_off_then_on_with_tooltips() {
    let mut app = connected_app();
    for surface in [CameraSurface::ControlBar, CameraSurface::VoicePanel] {
        assert_eq!(
            limits::camera_button_on(&app, surface),
            CameraButton {
                state: CameraButtonState::Off,
                tooltip: TURN_ON_CAMERA.to_owned(),
            }
        );
    }
    assert_eq!(
        limits::camera_button(&app),
        limits::camera_button_on(&app, CameraSurface::ControlBar)
    );
    camera(&mut app, CameraAction::Toggle);
    for surface in [CameraSurface::ControlBar, CameraSurface::VoicePanel] {
        assert_eq!(
            limits::camera_button_on(&app, surface),
            CameraButton {
                state: CameraButtonState::On,
                tooltip: TURN_OFF_CAMERA.to_owned(),
            }
        );
    }
}

#[test]
fn not_connected_waits_for_connection() {
    let mut app = logged_in_app();
    let waiting = disabled(CameraDisabled::NotConnected, WAITING_FOR_CONNECTION);
    assert_eq!(limits::camera_button(&app), waiting);
    join(&mut app);
    assert_eq!(
        limits::camera_button_on(&app, CameraSurface::VoicePanel),
        waiting
    );
    assert_eq!(
        limits::camera_block(&app, CameraSurface::ControlBar),
        Some(CameraDisabled::NotConnected)
    );
}

#[test]
fn no_stream_permission_disables_with_its_tooltip() {
    let mut app = connected_app();
    lose_permission(&mut app);
    let refused = disabled(CameraDisabled::NoPermission, NO_CAMERA_PERMISSION);
    for surface in [CameraSurface::ControlBar, CameraSurface::VoicePanel] {
        assert_eq!(limits::camera_button_on(&app, surface), refused);
    }
    assert_eq!(starts(&camera(&mut app, CameraAction::Toggle)), 0);
}

#[test]
fn more_than_25_participants_disables_the_control_bar_only() {
    let mut app = connected_app();
    // 25 participants, Charlie among them: still allowed.
    fill(&mut app, 24, 0);
    assert_eq!(limits::camera_button(&app).state, CameraButtonState::Off);
    // 26: the control bar says why; the voice panel has no participant check (row 6).
    fill(&mut app, 25, 0);
    assert_eq!(
        limits::camera_button(&app),
        disabled(
            CameraDisabled::TooManyParticipants,
            "Cameras are off above 25 participants"
        )
    );
    assert_eq!(
        limits::camera_button_on(&app, CameraSurface::VoicePanel).state,
        CameraButtonState::Off
    );
    // The shortcut follows the control bar; the preview's "Turn on camera" the voice panel.
    assert_eq!(starts(&camera(&mut app, CameraAction::Toggle)), 0);
    assert!(!app.voice.camera.is_on());
    camera(&mut app, CameraAction::OpenPreview);
    camera(&mut app, CameraAction::TurnOn);
    assert!(app.voice.camera.is_on());
}

#[test]
fn twenty_five_camera_users_disable_both_surfaces() {
    let mut app = connected_app();
    fill(&mut app, 25, 24);
    let panel = |app: &App| limits::camera_button_on(app, CameraSurface::VoicePanel);
    assert_eq!(panel(&app).state, CameraButtonState::Off);
    // The 25th distinct user with a camera.
    fill(&mut app, 25, 25);
    let capped = disabled(
        CameraDisabled::CameraLimit,
        "Camera limit reached — up to 25 people can share video in this channel.",
    );
    assert_eq!(panel(&app), capped);
    // 26 participants: the control bar names the participant limit first, as the original's
    // `selectCameraLabel`.
    assert_eq!(
        limits::camera_block(&app, CameraSurface::ControlBar),
        Some(CameraDisabled::TooManyParticipants)
    );
    assert_eq!(starts(&camera(&mut app, CameraAction::Toggle)), 0);
    camera(&mut app, CameraAction::OpenPreview);
    camera(&mut app, CameraAction::TurnOn);
    assert!(!app.voice.camera.is_on());

    // Another device of this user with its camera on: this user is among the 25.
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state(CHARLIE, "other-device", true),
    );
    assert_eq!(panel(&app).state, CameraButtonState::Off);
}

#[test]
fn a_user_counts_once_whatever_their_devices() {
    let mut app = connected_app();
    fill(&mut app, 24, 24);
    // The first user's second device: still 24 users (and 26 connections, which only the
    // control bar counts).
    let other = Snowflake(1_600_000_000_000_000_000);
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state(other, "second-device", true),
    );
    assert_eq!(
        limits::camera_button_on(&app, CameraSurface::VoicePanel).state,
        CameraButtonState::Off
    );
}

#[test]
fn unsupported_backend_disables_with_the_reason() {
    let mut app = connected_app();
    camera(&mut app, CameraAction::Toggle);
    app.apply(CoreEvent::Camera(CameraEvent::Failed(
        CameraFailure::Unsupported,
    )));
    assert_eq!(
        limits::camera_button(&app),
        disabled(CameraDisabled::Unsupported, UNSUPPORTED)
    );
    assert_eq!(starts(&camera(&mut app, CameraAction::Toggle)), 0);
}

#[test]
fn an_on_camera_is_never_disabled() {
    // The original computes every disabled state with the camera off only.
    let mut app = connected_app();
    camera(&mut app, CameraAction::Toggle);
    fill(&mut app, 30, 25);
    assert_eq!(limits::camera_button(&app).state, CameraButtonState::On);
}
