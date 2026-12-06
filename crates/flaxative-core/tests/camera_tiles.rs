//! The camera tile states and the "Show non-video participants" filter (Camera plan, Task 8;
//! spec §8.2, §10.2, §10.3; rows 28, 33, 40). Driven through `App::apply` with the scrubbed
//! fixtures in `fixtures/`.

use std::time::Duration;

use flaxative_core::voice::camera::{
    CAMERA_FRAME_TIMEOUT, CameraAction, CameraVideoKey, TileCamera, has_live_camera,
    non_video_filter, tile_camera,
};
use flaxative_core::voice::{
    TrackSource, VoiceConnection, VoiceEvent, VoiceSettingChange, VoiceTarget,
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

// Ids of `fixtures/gateway/ready.json`.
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

const HANGOUT_TARGET: VoiceTarget = VoiceTarget {
    guild_id: Some(FORKED),
    channel_id: HANGOUT,
};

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

/// `d` of a `VOICE_STATE_UPDATE` for a connection in "Forked", with `overrides`.
fn state(channel: Option<Snowflake>, user: Snowflake, connection: &str, overrides: Value) -> Value {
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

fn connect(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    );
    state_update(app, state(Some(HANGOUT), CHARLIE, MINE, json!({})));
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    room(app, VoiceEvent::Connected);
    assert!(
        matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if *target == HANGOUT_TARGET),
        "{:?}",
        app.voice.connection
    );
}

fn connected_app() -> App {
    let mut app = new_app();
    log_in(&mut app);
    connect(&mut app);
    app
}

fn identity(user: Snowflake, connection: &str) -> String {
    format!("user_{}_{connection}", user.0)
}

/// A participant comes in with a microphone and a camera on: the voice state says
/// `self_video`, the room announces both tracks. Returns the camera publication's effects.
fn enter_with_camera(app: &mut App, user: Snowflake, connection: &str) -> Vec<Effect> {
    state_update(
        app,
        state(
            Some(HANGOUT),
            user,
            connection,
            json!({ "self_video": true }),
        ),
    );
    room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity(user, connection),
        },
    );
    room(
        app,
        VoiceEvent::TrackPublished {
            identity: identity(user, connection),
            sid: format!("TR_mic_{connection}"),
            source: TrackSource::Microphone,
        },
    );
    room(
        app,
        VoiceEvent::TrackPublished {
            identity: identity(user, connection),
            sid: cam_sid(connection),
            source: TrackSource::Camera,
        },
    )
}

fn cam_sid(connection: &str) -> String {
    format!("TR_cam_{connection}")
}

fn shown(app: &mut App, connections: &[&str]) -> Vec<Effect> {
    camera(
        app,
        CameraAction::SetShown(connections.iter().map(|&c| c.to_owned()).collect()),
    )
}

/// The timers among the effects that run for `after`.
fn timers(effects: &[Effect], after: Duration) -> Vec<TimerId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after: delay } if *delay == after => Some(*id),
            _ => None,
        })
        .collect()
}

fn fire(app: &mut App, id: TimerId) -> Vec<Effect> {
    app.apply(CoreEvent::Timer(id))
}

fn set(app: &mut App, change: VoiceSettingChange) {
    user(app, UserAction::SetVoiceSetting(change));
}

fn frame(app: &mut App, user: Snowflake, connection: &str) {
    room(
        app,
        VoiceEvent::VideoFrameInfo {
            identity: identity(user, connection),
            sid: cam_sid(connection),
            width: 1280,
            height: 720,
        },
    );
}

fn remote_video(connection: &str) -> TileCamera {
    TileCamera::Video {
        key: CameraVideoKey::Remote {
            sid: cam_sid(connection),
        },
        mirrored: false,
    }
}

#[test]
fn tile_states() {
    let mut app = connected_app();
    // Nobody has a camera: avatars.
    state_update(&mut app, state(Some(HANGOUT), BOB, BOBS, json!({})));
    assert_eq!(tile_camera(&app, MINE), TileCamera::None, "own, off");
    assert_eq!(tile_camera(&app, BOBS), TileCamera::None, "remote, off");
    assert_eq!(tile_camera(&app, "nobody"), TileCamera::None, "unknown");

    // The own camera on: the local picture, mirrored with the setting; hidden with
    // "Show my own camera" off.
    state_update(
        &mut app,
        state(Some(HANGOUT), CHARLIE, MINE, json!({ "self_video": true })),
    );
    assert_eq!(
        tile_camera(&app, MINE),
        TileCamera::Video {
            key: CameraVideoKey::LocalCamera,
            mirrored: true
        },
        "own on"
    );
    set(&mut app, VoiceSettingChange::MirrorCamera(false));
    assert_eq!(
        tile_camera(&app, MINE),
        TileCamera::Video {
            key: CameraVideoKey::LocalCamera,
            mirrored: false
        },
        "own on, not mirrored"
    );
    set(&mut app, VoiceSettingChange::ShowMyOwnCamera(false));
    assert_eq!(tile_camera(&app, MINE), TileCamera::Hidden, "own hidden");
    set(&mut app, VoiceSettingChange::ShowMyOwnCamera(true));

    // A remote camera: loading until its first frame, then its video, never mirrored.
    enter_with_camera(&mut app, ADA, ADAS);
    assert_eq!(
        tile_camera(&app, ADAS),
        TileCamera::Loading,
        "not shown yet"
    );
    shown(&mut app, &[ADAS]);
    assert_eq!(tile_camera(&app, ADAS), TileCamera::Loading, "subscribed");
    frame(&mut app, ADA, ADAS);
    assert_eq!(tile_camera(&app, ADAS), remote_video(ADAS), "video");

    // Disabled locally: the slashed camera over the avatar.
    camera(
        &mut app,
        CameraAction::SetDisabledLocally {
            connection_id: ADAS.to_owned(),
            disabled: true,
        },
    );
    assert_eq!(tile_camera(&app, ADAS), TileCamera::DisabledLocally);
    camera(
        &mut app,
        CameraAction::SetDisabledLocally {
            connection_id: ADAS.to_owned(),
            disabled: false,
        },
    );
    assert_eq!(
        tile_camera(&app, ADAS),
        TileCamera::Loading,
        "subscribed anew"
    );

    // The publisher muted the camera: no camera.
    room(
        &mut app,
        VoiceEvent::TrackMuted {
            identity: identity(ADA, ADAS),
            sid: cam_sid(ADAS),
            muted: true,
        },
    );
    assert_eq!(
        tile_camera(&app, ADAS),
        TileCamera::None,
        "muted publication"
    );
    room(
        &mut app,
        VoiceEvent::TrackMuted {
            identity: identity(ADA, ADAS),
            sid: cam_sid(ADAS),
            muted: false,
        },
    );
    frame(&mut app, ADA, ADAS);
    assert_eq!(tile_camera(&app, ADAS), remote_video(ADAS));
}

#[test]
fn undecodable_camera_is_unavailable_after_five_seconds() {
    let mut app = connected_app();
    enter_with_camera(&mut app, ADA, ADAS);
    let effects = shown(&mut app, &[ADAS]);
    assert_eq!(CAMERA_FRAME_TIMEOUT, Duration::from_secs(5));
    let timeout = timers(&effects, CAMERA_FRAME_TIMEOUT);
    assert_eq!(timeout.len(), 1, "{effects:?}");
    assert_eq!(tile_camera(&app, ADAS), TileCamera::Loading);
    fire(&mut app, timeout[0]);
    assert_eq!(tile_camera(&app, ADAS), TileCamera::Unavailable);
    // A late frame still plays.
    frame(&mut app, ADA, ADAS);
    assert_eq!(tile_camera(&app, ADAS), remote_video(ADAS));

    // A frame in time: the timeout's end changes nothing.
    enter_with_camera(&mut app, BOB, BOBS);
    let effects = shown(&mut app, &[ADAS, BOBS]);
    let timeout = timers(&effects, CAMERA_FRAME_TIMEOUT);
    frame(&mut app, BOB, BOBS);
    fire(&mut app, timeout[0]);
    assert_eq!(tile_camera(&app, BOBS), remote_video(BOBS));

    // The room could not receive it: unavailable at once.
    room(
        &mut app,
        VoiceEvent::TrackUnpublished {
            identity: identity(BOB, BOBS),
            sid: cam_sid(BOBS),
        },
    );
    room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: identity(BOB, BOBS),
            sid: cam_sid(BOBS),
            source: TrackSource::Camera,
        },
    );
    assert_eq!(tile_camera(&app, BOBS), TileCamera::Loading, "republished");
    room(
        &mut app,
        VoiceEvent::SubscriptionFailed {
            identity: identity(BOB, BOBS),
            sid: cam_sid(BOBS),
            error: "no decoder".to_owned(),
        },
    );
    assert_eq!(tile_camera(&app, BOBS), TileCamera::Unavailable);
}

#[test]
fn non_video_filter_uses_publication_then_voice_state() {
    let mut app = connected_app();
    // The voice state says Bob's camera is on; the room has said nothing about one.
    state_update(
        &mut app,
        state(Some(HANGOUT), BOB, BOBS, json!({ "self_video": true })),
    );
    assert!(
        has_live_camera(&app, BOBS),
        "voice state while the room has not said"
    );
    // The room has his camera, muted: that wins over the voice state.
    enter_with_camera(&mut app, BOB, BOBS);
    room(
        &mut app,
        VoiceEvent::TrackMuted {
            identity: identity(BOB, BOBS),
            sid: cam_sid(BOBS),
            muted: true,
        },
    );
    assert!(!has_live_camera(&app, BOBS), "muted publication");
    // Ada's voice state says no camera, but the room has one, not muted.
    state_update(&mut app, state(Some(HANGOUT), ADA, ADAS, json!({})));
    room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: identity(ADA, ADAS),
        },
    );
    room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: identity(ADA, ADAS),
            sid: cam_sid(ADAS),
            source: TrackSource::Camera,
        },
    );
    assert!(has_live_camera(&app, ADAS), "publication");
    // The own connection: its voice state.
    assert!(!has_live_camera(&app, MINE));
    state_update(
        &mut app,
        state(Some(HANGOUT), CHARLIE, MINE, json!({ "self_video": true })),
    );
    assert!(has_live_camera(&app, MINE));

    let all = [MINE, ADAS, BOBS].map(str::to_owned);
    assert_eq!(
        non_video_filter(&app, &all),
        vec![MINE.to_owned(), ADAS.to_owned()]
    );
}

#[test]
fn nobody_with_camera_shows_everybody() {
    let mut app = connected_app();
    state_update(&mut app, state(Some(HANGOUT), ADA, ADAS, json!({})));
    state_update(&mut app, state(Some(HANGOUT), BOB, BOBS, json!({})));
    let all = [MINE, ADAS, BOBS].map(str::to_owned);
    assert_eq!(non_video_filter(&app, &all), all.to_vec());
    assert_eq!(non_video_filter(&app, &[]), Vec::<String>::new());
    // One camera: only that one.
    state_update(
        &mut app,
        state(Some(HANGOUT), BOB, BOBS, json!({ "self_video": true })),
    );
    assert_eq!(non_video_filter(&app, &all), vec![BOBS.to_owned()]);
}
