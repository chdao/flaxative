//! Remote cameras (Camera plan, Task 8; spec §8.2, §9, §10.3): which cameras the room
//! receives, "Disable video locally", the pinned participant, the default focus, the guild's
//! voice badge and the display kept awake by a shown camera. Driven through `App::apply` with
//! the scrubbed fixtures in `fixtures/`.

use std::time::Duration;

use flaxative_core::selectors::{
    AwakeReason, VoiceBadge, guild_voice_badge, keep_awake_reasons, keep_display_awake,
};
use flaxative_core::voice::camera::{
    CAMERA_UNSUBSCRIBE_GRACE, CameraAction, CameraVideoKey, ConnectionRef, FocusDefault,
    TileCamera, focus_default, has_live_camera, tile_camera,
};
use flaxative_core::voice::{
    CallLayout, TrackSource, VoiceCommand, VoiceConnection, VoiceEvent, VoiceSettingChange,
    VoiceTarget,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, TimerId, UserAction};
use fluxer_proto::stream::StreamKey;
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

/// `(identity, subscribed)` of every camera `SetSubscribed` among the effects, in order.
fn camera_subscriptions(effects: &[Effect]) -> Vec<(String, bool)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::SetSubscribed {
                identity,
                source: TrackSource::Camera,
                subscribed,
            }) => Some((identity.clone(), *subscribed)),
            _ => None,
        })
        .collect()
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

#[test]
fn camera_published_is_not_subscribed_until_shown() {
    let mut app = connected_app();
    // The room is told once that the camera is not wanted, as the original does.
    let effects = enter_with_camera(&mut app, ADA, ADAS);
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), false)],
        "{effects:?}"
    );
    // Nothing else changes hands until the call view shows the tile.
    let effects = room(&mut app, VoiceEvent::Rtt(Duration::from_millis(20)));
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
    // A set without Ada (and with this client's own connection, which is never received).
    let effects = shown(&mut app, &[MINE, BOBS]);
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
}

#[test]
fn shown_subscribes_at_once() {
    let mut app = connected_app();
    enter_with_camera(&mut app, ADA, ADAS);
    let effects = shown(&mut app, &[ADAS]);
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), true)],
        "{effects:?}"
    );
    // Shown before the camera is published: subscribed as soon as it is.
    state_update(&mut app, state(Some(HANGOUT), BOB, BOBS, json!({})));
    shown(&mut app, &[ADAS, BOBS]);
    let effects = enter_with_camera(&mut app, BOB, BOBS);
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(BOB, BOBS), true)],
        "{effects:?}"
    );
    // The same set again tells the room nothing.
    let effects = shown(&mut app, &[BOBS, ADAS]);
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
    // A new publication of a shown camera is received too.
    room(
        &mut app,
        VoiceEvent::TrackUnpublished {
            identity: identity(ADA, ADAS),
            sid: cam_sid(ADAS),
        },
    );
    let effects = room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: identity(ADA, ADAS),
            sid: "TR_cam_again".to_owned(),
            source: TrackSource::Camera,
        },
    );
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), true)],
        "{effects:?}"
    );
}

#[test]
fn hidden_unsubscribes_after_grace_not_before() {
    let mut app = connected_app();
    enter_with_camera(&mut app, ADA, ADAS);
    shown(&mut app, &[ADAS]);
    let effects = shown(&mut app, &[]);
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
    let grace = timers(&effects, CAMERA_UNSUBSCRIBE_GRACE);
    assert_eq!(grace.len(), 1, "{effects:?}");
    assert_eq!(CAMERA_UNSUBSCRIBE_GRACE, Duration::from_millis(2000));
    // Other events within the grace change nothing.
    let effects = room(&mut app, VoiceEvent::Rtt(Duration::from_millis(20)));
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
    // Its end does: unsubscribed, once.
    let effects = fire(&mut app, grace[0]);
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), false)],
        "{effects:?}"
    );
    let effects = fire(&mut app, grace[0]);
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
}

#[test]
fn reshown_within_grace_keeps_subscription() {
    let mut app = connected_app();
    enter_with_camera(&mut app, ADA, ADAS);
    shown(&mut app, &[ADAS]);
    let first = timers(&shown(&mut app, &[]), CAMERA_UNSUBSCRIBE_GRACE);
    let effects = shown(&mut app, &[ADAS]);
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
    // The first grace's end is stale: nothing flaps.
    let effects = fire(&mut app, first[0]);
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
    // Hidden again: a new grace, and only its end unsubscribes.
    let second = timers(&shown(&mut app, &[]), CAMERA_UNSUBSCRIBE_GRACE);
    assert_eq!(second.len(), 1);
    assert_ne!(second, first);
    let effects = fire(&mut app, first[0]);
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
    let effects = fire(&mut app, second[0]);
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), false)],
        "{effects:?}"
    );
}

#[test]
fn disabled_locally_never_subscribed_and_unsubscribes_at_once() {
    let mut app = connected_app();
    enter_with_camera(&mut app, ADA, ADAS);
    enter_with_camera(&mut app, BOB, BOBS);
    camera(
        &mut app,
        CameraAction::SetDisabledLocally {
            connection_id: BOBS.to_owned(),
            disabled: true,
        },
    );
    assert!(app.voice.camera.remote.is_disabled_locally(BOBS));
    // Shown, Bob is not received; Ada is.
    let effects = shown(&mut app, &[ADAS, BOBS]);
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), true)],
        "{effects:?}"
    );
    // Disabling a received camera stops it at once, without a grace.
    let effects = camera(
        &mut app,
        CameraAction::SetDisabledLocally {
            connection_id: ADAS.to_owned(),
            disabled: true,
        },
    );
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), false)],
        "{effects:?}"
    );
    assert!(timers(&effects, CAMERA_UNSUBSCRIBE_GRACE).is_empty());
    // Enabling it again while shown receives it again.
    let effects = camera(
        &mut app,
        CameraAction::SetDisabledLocally {
            connection_id: ADAS.to_owned(),
            disabled: false,
        },
    );
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), true)],
        "{effects:?}"
    );
    // Disabled during the grace: unsubscribed at once, the grace's end changes nothing.
    let grace = timers(&shown(&mut app, &[]), CAMERA_UNSUBSCRIBE_GRACE);
    let effects = camera(
        &mut app,
        CameraAction::SetDisabledLocally {
            connection_id: ADAS.to_owned(),
            disabled: true,
        },
    );
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), false)]
    );
    assert!(camera_subscriptions(&fire(&mut app, grace[0])).is_empty());
}

#[test]
fn leaving_drops_all() {
    let mut app = connected_app();
    enter_with_camera(&mut app, ADA, ADAS);
    shown(&mut app, &[ADAS]);
    camera(
        &mut app,
        CameraAction::SetDisabledLocally {
            connection_id: BOBS.to_owned(),
            disabled: true,
        },
    );
    camera(
        &mut app,
        CameraAction::Focus(ConnectionRef {
            user_id: ADA,
            connection_id: ADAS.to_owned(),
        }),
    );
    user(&mut app, UserAction::LeaveVoice);
    let remote = &app.voice.camera.remote;
    assert!(!remote.is_disabled_locally(BOBS));
    assert_eq!(remote.pinned(), None);
    assert!(!remote.is_received(&identity(ADA, ADAS)));
    // Outside a call, a set shown subscribes nothing. The set is the call view's (it says
    // when it no longer draws the tiles, #1160).
    let effects = shown(&mut app, &[]);
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.camera.remote.shown().count(), 0);
    // Back in the call: nothing is received until the call view says what it shows.
    connect(&mut app);
    let effects = enter_with_camera(&mut app, ADA, ADAS);
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), false)],
        "{effects:?}"
    );
}

/// #1160: a camera already on when this client joins. The call view draws the channel's
/// tiles, Ada's on camera from her voice state, while the join still waits for the server,
/// and reports them then, once; the camera is received as soon as the room announces it.
#[test]
fn camera_on_before_joining_is_received() {
    let mut app = new_app();
    log_in(&mut app);
    state_update(
        &mut app,
        state(Some(HANGOUT), ADA, ADAS, json!({ "self_video": true })),
    );
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: HANGOUT_TARGET.guild_id,
            channel_id: HANGOUT_TARGET.channel_id,
        },
    );
    assert!(
        matches!(app.voice.connection, VoiceConnection::AwaitingServer { .. }),
        "{:?}",
        app.voice.connection
    );
    assert!(has_live_camera(&app, ADAS), "the voice state says it is on");
    assert_eq!(tile_camera(&app, ADAS), TileCamera::Loading);
    let effects = shown(&mut app, &[ADAS]);
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");

    state_update(&mut app, state(Some(HANGOUT), CHARLIE, MINE, json!({})));
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    room(&mut app, VoiceEvent::Connected);
    room(
        &mut app,
        VoiceEvent::ParticipantJoined {
            identity: identity(ADA, ADAS),
        },
    );
    let effects = room(
        &mut app,
        VoiceEvent::TrackPublished {
            identity: identity(ADA, ADAS),
            sid: cam_sid(ADAS),
            source: TrackSource::Camera,
        },
    );
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), true)],
        "{effects:?}"
    );
    room(
        &mut app,
        VoiceEvent::VideoFrameInfo {
            identity: identity(ADA, ADAS),
            sid: cam_sid(ADAS),
            width: 640,
            height: 360,
        },
    );
    assert_eq!(
        tile_camera(&app, ADAS),
        TileCamera::Video {
            key: CameraVideoKey::Remote { sid: cam_sid(ADAS) },
            mirrored: false,
        }
    );
}

#[test]
fn reconnect_subscribes_again() {
    let mut app = connected_app();
    enter_with_camera(&mut app, ADA, ADAS);
    enter_with_camera(&mut app, BOB, BOBS);
    shown(&mut app, &[ADAS]);
    room(&mut app, VoiceEvent::Reconnecting);
    let effects = room(&mut app, VoiceEvent::Reconnected);
    // What was received is asked for again; what was not stays unasked.
    assert_eq!(
        camera_subscriptions(&effects),
        [(identity(ADA, ADAS), true)],
        "{effects:?}"
    );
}

#[test]
fn pin_and_unpin() {
    let mut app = connected_app();
    enter_with_camera(&mut app, ADA, ADAS);
    assert_eq!(app.voice.camera.remote.pinned(), None);
    let ada = ConnectionRef {
        user_id: ADA,
        connection_id: ADAS.to_owned(),
    };
    let effects = camera(&mut app, CameraAction::Focus(ada.clone()));
    assert!(camera_subscriptions(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.camera.remote.pinned(), Some(&ada));
    // Pinning another replaces it; the own connection can be pinned too.
    let mine = ConnectionRef {
        user_id: CHARLIE,
        connection_id: MINE.to_owned(),
    };
    camera(&mut app, CameraAction::Focus(mine.clone()));
    assert_eq!(app.voice.camera.remote.pinned(), Some(&mine));
    camera(&mut app, CameraAction::Unfocus);
    assert_eq!(app.voice.camera.remote.pinned(), None);
    // Pinning outside a call does nothing.
    user(&mut app, UserAction::LeaveVoice);
    camera(&mut app, CameraAction::Focus(ada));
    assert_eq!(app.voice.camera.remote.pinned(), None);
}

#[test]
fn focus_default_prefers_stream_then_recent_speaker_camera() {
    let mut app = connected_app();
    // Nobody with a camera, no stream: nothing is focused (the grid shows).
    assert_eq!(focus_default(&app), None);
    enter_with_camera(&mut app, ADA, ADAS);
    enter_with_camera(&mut app, BOB, BOBS);
    // Cameras, nobody has spoken: the first camera in the participants' order.
    let first = focus_default(&app);
    assert!(
        matches!(&first, Some(FocusDefault::Camera(connection)) if connection.connection_id == ADAS || connection.connection_id == BOBS),
        "{first:?}"
    );
    // Bob speaks: his camera.
    room(
        &mut app,
        VoiceEvent::ActiveSpeakers(vec![identity(BOB, BOBS)]),
    );
    assert_eq!(
        focus_default(&app),
        Some(FocusDefault::Camera(ConnectionRef {
            user_id: BOB,
            connection_id: BOBS.to_owned()
        }))
    );
    // Then Ada; once both are quiet the most recent one stays.
    room(
        &mut app,
        VoiceEvent::ActiveSpeakers(vec![identity(ADA, ADAS)]),
    );
    room(&mut app, VoiceEvent::ActiveSpeakers(Vec::new()));
    assert_eq!(
        focus_default(&app),
        Some(FocusDefault::Camera(ConnectionRef {
            user_id: ADA,
            connection_id: ADAS.to_owned()
        }))
    );
    // Speaking now beats having spoken more recently.
    room(
        &mut app,
        VoiceEvent::ActiveSpeakers(vec![identity(BOB, BOBS)]),
    );
    assert!(
        matches!(focus_default(&app), Some(FocusDefault::Camera(connection)) if connection.connection_id == BOBS)
    );
    // In "Grid view" no camera is focused by default.
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(CallLayout::Grid)),
    );
    assert_eq!(focus_default(&app), None);
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(CallLayout::Focus)),
    );
    // A watched stream comes first.
    state_update(
        &mut app,
        state(
            Some(HANGOUT),
            ADA,
            ADAS,
            json!({ "self_video": true, "self_stream": true }),
        ),
    );
    let adas_stream = StreamKey::new(Some(FORKED), Some(HANGOUT), ADAS);
    user(&mut app, UserAction::WatchStream(adas_stream.clone()));
    assert_eq!(focus_default(&app), Some(FocusDefault::Stream(adas_stream)));
}

#[test]
fn badge_kind() {
    let mut app = new_app();
    log_in(&mut app);
    assert_eq!(guild_voice_badge(&app, FORKED), None);
    state_update(&mut app, state(Some(HANGOUT), ADA, ADAS, json!({})));
    assert_eq!(guild_voice_badge(&app, FORKED), Some(VoiceBadge::Voice));
    state_update(
        &mut app,
        state(Some(HANGOUT), BOB, BOBS, json!({ "self_video": true })),
    );
    assert_eq!(guild_voice_badge(&app, FORKED), Some(VoiceBadge::Video));
    state_update(
        &mut app,
        state(Some(HANGOUT), ADA, ADAS, json!({ "self_stream": true })),
    );
    assert_eq!(
        guild_voice_badge(&app, FORKED),
        Some(VoiceBadge::ScreenShare)
    );
    // Another guild has nobody.
    assert_eq!(guild_voice_badge(&app, Snowflake(1)), None);
    state_update(&mut app, state(None, ADA, ADAS, json!({})));
    state_update(&mut app, state(None, BOB, BOBS, json!({})));
    assert_eq!(guild_voice_badge(&app, FORKED), None);
}

#[test]
fn keep_awake_with_remote_camera() {
    let mut app = connected_app();
    enter_with_camera(&mut app, ADA, ADAS);
    assert!(!keep_display_awake(&app), "a remote camera not shown");
    shown(&mut app, &[ADAS]);
    assert_eq!(keep_awake_reasons(&app.voice), vec![AwakeReason::Camera]);
    // Disabled locally: not received, not shown.
    camera(
        &mut app,
        CameraAction::SetDisabledLocally {
            connection_id: ADAS.to_owned(),
            disabled: true,
        },
    );
    assert!(!keep_display_awake(&app));
    camera(
        &mut app,
        CameraAction::SetDisabledLocally {
            connection_id: ADAS.to_owned(),
            disabled: false,
        },
    );
    assert!(keep_display_awake(&app));
    // The window minimised or in the tray: the camera is not seen (#916); shown again: it is.
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .window
        .minimized = true;
    assert!(!keep_display_awake(&app), "minimised");
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .window
        .minimized = false;
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .window
        .visible = false;
    assert!(!keep_display_awake(&app), "in the tray");
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .window
        .visible = true;
    assert!(keep_display_awake(&app), "shown again");
    // Off screen: the display may sleep at once, even while the grace keeps receiving it.
    shown(&mut app, &[]);
    assert!(!keep_display_awake(&app));
}
