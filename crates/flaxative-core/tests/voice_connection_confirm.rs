//! "Voice connection confirmation" (#1539): a join while the user is in that voice channel
//! on another device asks first, as the original's `checkMultipleConnections`
//! (`VoiceChannelConnector.tsx`) does; this client's own stale connections never count as
//! another device.

use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::VoiceRejoin;
use flaxative_core::voice::confirm::{CANCEL, JUST_JOIN, SWITCH_DEVICE, TITLE};
use flaxative_core::voice::{
    VoiceConnection, VoiceConnectionChoice, VoiceEvent, VoiceTarget, connection_confirm,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, GatewayState, LocalSettings,
    PersistResult, UserAction,
};
use fluxer_proto::{
    CallEligibility, Envelope, GatewayEvent, Opcode, ReadyPayload, Snowflake, Timestamp,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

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
const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The session of the `READY` fixture.
const READY_SESSION: &str = "c0ffee5e55104d1e8a2b1f0e9d8c7b6a";

// Not in any fixture.
const ELSEWHERE: Snowflake = Snowflake(1_554_249_000_000_000_005);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";
/// Charlie's phone and tablet, on gateway sessions of their own.
const PHONE: &str = "quiet-otter";
const TABLET: &str = "brave-heron";
const PHONE_SESSION: &str = "phone-session";
const TABLET_SESSION: &str = "tablet-session";

const RESTART: &str = "2026-11-17T12:00:00.000Z";
const NEXT_START: &str = "2026-11-17T12:00:20.000Z";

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
    assert!(
        !matches!(event, GatewayEvent::Unknown { .. }),
        "{t} is not a typed dispatch"
    );
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn choose(app: &mut App, choice: VoiceConnectionChoice) -> Vec<Effect> {
    user(app, UserAction::ConfirmVoiceConnection(choice))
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
}

/// Logged in, the `READY` fixture (`ready`) received, the gateway live.
fn ready_app_with(ready: Value) -> App {
    let mut app = new_app();
    log_in(&mut app);
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: READY_SESSION.to_owned(),
    }));
    dispatch(&mut app, "READY", ready);
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

fn ready_app() -> App {
    ready_app_with(payload(READY))
}

/// `d` of a `VOICE_STATE_UPDATE` for a connection in "Forked" (`channel: None`: it left).
fn state_json(
    channel: Option<Snowflake>,
    user: Snowflake,
    connection: &str,
    session: &str,
) -> Value {
    json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": channel.map(|channel| channel.0.to_string()),
        "user_id": user.0.to_string(),
        "connection_id": connection,
        "session_id": session,
        "self_mute": false,
        "self_deaf": false,
    })
}

/// A connection of charlie's in a channel of "Forked", on `session`.
fn device_in(app: &mut App, channel: Snowflake, connection: &str, session: &str) {
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        state_json(Some(channel), CHARLIE, connection, session),
    );
}

/// A connection of charlie's in the DM call with ada.
fn device_in_dm(app: &mut App, connection: &str, session: &str) {
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": null,
            "channel_id": DM_ADA.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": connection,
            "session_id": session,
        }),
    );
}

fn join_hangout(app: &mut App) -> Vec<Effect> {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    )
}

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

/// `sendVoiceStateDisconnect(guildId, connectionId)`, as the original sends it.
fn disconnect_of(guild: Option<Snowflake>, connection: &str) -> Value {
    json!({
        "guild_id": guild.map(|guild| guild.0.to_string()),
        "channel_id": null,
        "self_mute": true,
        "self_deaf": true,
        "self_video": false,
        "self_stream": false,
        "viewer_stream_keys": [],
        "connection_id": connection,
    })
}

#[track_caller]
fn assert_join_of(sent: &Value, guild: Option<Snowflake>, channel: Snowflake) {
    assert_eq!(
        sent["guild_id"],
        json!(guild.map(|guild| guild.0.to_string()))
    );
    assert_eq!(sent["channel_id"], json!(channel.0.to_string()));
    assert_eq!(sent["connection_id"], Value::Null, "a fresh join: {sent}");
}

#[track_caller]
fn assert_awaiting(app: &App, channel: Snowflake) {
    assert!(
        matches!(
            app.voice.connection,
            VoiceConnection::AwaitingServer { channel_id, .. } if channel_id == channel
        ),
        "{:?}",
        app.voice.connection
    );
}

// --- when it asks ---------------------------------------------------------------------

#[test]
fn joining_a_channel_the_user_is_in_on_another_device_asks_and_sends_nothing() {
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);

    let effects = join_hangout(&mut app);

    assert!(
        op4(&effects).is_empty(),
        "nothing before the answer: {effects:?}"
    );
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
    let modal = connection_confirm(&app).expect("the modal");
    assert_eq!(modal.target, HANGOUT_TARGET);
    assert_eq!(modal.title, TITLE);
    assert_eq!(modal.title, "Voice connection confirmation");
    assert_eq!(modal.others, 1);
    assert_eq!(
        modal.body,
        "You're already connected to this voice channel from 1 other device. What would you \
         like to do?"
    );
    assert!(modal.just_join);
    assert_eq!(modal.limit, 5, "the default connection limit");
    assert_eq!(SWITCH_DEVICE, "Switch to this device");
    assert_eq!(JUST_JOIN, "Just join (keep other connections)");
    assert_eq!(CANCEL, "Do nothing, I don't want to join");
}

#[test]
fn several_other_devices_are_counted_in_the_text() {
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    device_in(&mut app, HANGOUT, TABLET, TABLET_SESSION);

    join_hangout(&mut app);

    let modal = connection_confirm(&app).expect("the modal");
    assert_eq!(modal.others, 2);
    assert_eq!(
        modal.body,
        "You're already connected to this voice channel from 2 other devices. What would you \
         like to do?"
    );
}

#[test]
fn no_other_device_joins_at_once() {
    let mut app = ready_app();
    let effects = join_hangout(&mut app);
    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_join_of(&sent[0], Some(FORKED), HANGOUT);
    assert!(connection_confirm(&app).is_none());
    assert_awaiting(&app, HANGOUT);
}

#[test]
fn another_channel_the_user_is_in_elsewhere_does_not_ask() {
    // The original compares the voice states of the channel being joined only.
    let mut app = ready_app();
    device_in(&mut app, ELSEWHERE, PHONE, PHONE_SESSION);
    let effects = join_hangout(&mut app);
    assert_eq!(op4(&effects).len(), 1);
    assert!(connection_confirm(&app).is_none());
}

#[test]
fn other_users_in_the_channel_do_not_ask() {
    let mut app = ready_app();
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(Some(HANGOUT), ADA, PHONE, PHONE_SESSION),
    );
    let effects = join_hangout(&mut app);
    assert_eq!(op4(&effects).len(), 1);
    assert!(connection_confirm(&app).is_none());
}

#[test]
fn without_a_live_gateway_nothing_is_asked() {
    // `if (!GatewaySessions.foregroundConnection.socket) return true;`
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    let effects = join_hangout(&mut app);
    assert_eq!(op4(&effects).len(), 1, "joins as today: {effects:?}");
    assert!(connection_confirm(&app).is_none());

    // Live again: it asks.
    user(&mut app, UserAction::LeaveVoice);
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: READY_SESSION.to_owned(),
    }));
    join_hangout(&mut app);
    assert!(connection_confirm(&app).is_some());
}

#[test]
fn a_move_from_another_channel_asks_too() {
    let mut app = ready_app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: ELSEWHERE,
        },
    );
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(Some(ELSEWHERE), CHARLIE, MINE, READY_SESSION),
    );
    let mut update = payload(VOICE_SERVER_UPDATE);
    update["channel_id"] = json!(ELSEWHERE.0.to_string());
    dispatch(&mut app, "VOICE_SERVER_UPDATE", update);
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);

    let effects = join_hangout(&mut app);
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert!(connection_confirm(&app).is_some());
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));

    // "Just join": the connection moves, with its own id.
    let sent = op4(&choose(&mut app, VoiceConnectionChoice::JustJoin));
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["channel_id"], json!(HANGOUT.0.to_string()));
    assert_eq!(sent[0]["connection_id"], json!(MINE));
}

#[test]
fn a_gateway_reconnect_resends_the_connection_without_asking() {
    // In Hangout on this device and the phone ("Just join"); the gateway session is replaced.
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    join_hangout(&mut app);
    choose(&mut app, VoiceConnectionChoice::JustJoin);
    device_in(&mut app, HANGOUT, MINE, READY_SESSION);
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));

    let mut ready = payload(READY);
    ready["session_id"] = json!("second-session");
    ready["guilds"][0]["voice_states"] = json!([
        state_json(Some(HANGOUT), CHARLIE, MINE, READY_SESSION),
        state_json(Some(HANGOUT), CHARLIE, PHONE, PHONE_SESSION),
    ]);
    let effects = dispatch(&mut app, "READY", ready);

    let sent = op4(&effects);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["connection_id"], json!(MINE), "the same connection");
    assert!(connection_confirm(&app).is_none(), "no question");
}

// --- the answers --------------------------------------------------------------------------

#[test]
fn switch_to_this_device_disconnects_each_other_connection_then_joins() {
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    device_in(&mut app, HANGOUT, TABLET, TABLET_SESSION);
    join_hangout(&mut app);

    let effects = choose(&mut app, VoiceConnectionChoice::SwitchDevice);

    let sent = op4(&effects);
    assert_eq!(sent.len(), 3, "{sent:?}");
    // In connection-id order, as the store lists them.
    assert_eq!(sent[0], disconnect_of(Some(FORKED), TABLET));
    assert_eq!(sent[1], disconnect_of(Some(FORKED), PHONE));
    assert_join_of(&sent[2], Some(FORKED), HANGOUT);
    assert_awaiting(&app, HANGOUT);
    assert!(connection_confirm(&app).is_none());

    // The server ends them; the join goes on as any.
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(None, CHARLIE, PHONE, PHONE_SESSION),
    );
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(None, CHARLIE, TABLET, TABLET_SESSION),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connecting { .. }
    ));
}

#[test]
fn just_join_joins_with_the_users_own_switches_and_ends_nothing() {
    // The original's `onJustJoin` is the plain join: neither connection is muted or
    // deafened by it.
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    join_hangout(&mut app);

    let sent = op4(&choose(&mut app, VoiceConnectionChoice::JustJoin));

    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_join_of(&sent[0], Some(FORKED), HANGOUT);
    assert_eq!(sent[0]["self_mute"], json!(false));
    assert_eq!(sent[0]["self_deaf"], json!(false));
    assert_awaiting(&app, HANGOUT);
    assert!(connection_confirm(&app).is_none());
}

#[test]
fn just_join_keeps_a_muted_users_switches() {
    let mut app = ready_app();
    user(&mut app, UserAction::ToggleSelfDeaf);
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    join_hangout(&mut app);
    let sent = op4(&choose(&mut app, VoiceConnectionChoice::JustJoin));
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["self_mute"], json!(true));
    assert_eq!(sent[0]["self_deaf"], json!(true));
}

#[test]
fn do_nothing_joins_nothing() {
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    join_hangout(&mut app);

    let effects = choose(&mut app, VoiceConnectionChoice::Cancel);

    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.voice.connection, VoiceConnection::Idle);
    assert!(connection_confirm(&app).is_none());
    // A stray answer afterwards does nothing.
    assert!(op4(&choose(&mut app, VoiceConnectionChoice::SwitchDevice)).is_empty());
}

#[test]
fn at_the_connection_limit_just_join_is_not_offered() {
    let mut ready = payload(READY);
    let hangout = ready["guilds"][0]["channels"]
        .as_array_mut()
        .expect("channels")
        .iter_mut()
        .find(|channel| channel["id"] == json!(HANGOUT.0.to_string()))
        .expect("Hangout");
    hangout["voice_connection_limit"] = json!(1);
    let mut app = ready_app_with(ready.clone());
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    join_hangout(&mut app);

    let modal = connection_confirm(&app).expect("the modal");
    assert!(!modal.just_join);
    assert_eq!(
        modal.body,
        "You're already using the one allowed connection for this voice channel. Switch to \
         this device or cancel."
    );
    // "Just join" cannot be had even when asked for.
    assert!(op4(&choose(&mut app, VoiceConnectionChoice::JustJoin)).is_empty());
    assert_eq!(app.voice.connection, VoiceConnection::Idle);

    // A limit of 2 with two devices: "all 2".
    let hangout = ready["guilds"][0]["channels"]
        .as_array_mut()
        .expect("channels")
        .iter_mut()
        .find(|channel| channel["id"] == json!(HANGOUT.0.to_string()))
        .expect("Hangout");
    hangout["voice_connection_limit"] = json!(2);
    let mut app = ready_app_with(ready);
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    device_in(&mut app, HANGOUT, TABLET, TABLET_SESSION);
    join_hangout(&mut app);
    let modal = connection_confirm(&app).expect("the modal");
    assert!(!modal.just_join);
    assert_eq!(
        modal.body,
        "You're already using all 2 allowed connections for this voice channel. Switch to this \
         device or cancel."
    );
    let sent = op4(&choose(&mut app, VoiceConnectionChoice::SwitchDevice));
    assert_eq!(sent.len(), 3, "{sent:?}");
}

// --- failure paths ----------------------------------------------------------------------

#[test]
fn a_device_that_leaves_while_the_modal_is_open_is_not_disconnected() {
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    device_in(&mut app, HANGOUT, TABLET, TABLET_SESSION);
    join_hangout(&mut app);
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(None, CHARLIE, PHONE, PHONE_SESSION),
    );

    // The text keeps the count it was asked with, as the original's.
    assert_eq!(connection_confirm(&app).expect("still open").others, 2);
    let sent = op4(&choose(&mut app, VoiceConnectionChoice::SwitchDevice));
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], disconnect_of(Some(FORKED), TABLET));
    assert_join_of(&sent[1], Some(FORKED), HANGOUT);
}

#[test]
fn every_device_gone_while_the_modal_is_open_still_joins_on_switch() {
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    join_hangout(&mut app);
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(None, CHARLIE, PHONE, PHONE_SESSION),
    );
    assert!(connection_confirm(&app).is_some());
    let sent = op4(&choose(&mut app, VoiceConnectionChoice::SwitchDevice));
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_join_of(&sent[0], Some(FORKED), HANGOUT);
}

#[test]
fn a_disconnect_the_server_does_not_carry_out_leaves_the_join_going() {
    // The gateway answers a refused disconnect with nothing; the other connection stays and
    // this one joins all the same, as with "Just join". The next join asks again.
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    join_hangout(&mut app);
    choose(&mut app, VoiceConnectionChoice::SwitchDevice);
    device_in(&mut app, HANGOUT, MINE, READY_SESSION);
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

    user(&mut app, UserAction::LeaveVoice);
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(None, CHARLIE, MINE, READY_SESSION),
    );
    join_hangout(&mut app);
    assert_eq!(connection_confirm(&app).expect("asked again").others, 1);
}

#[test]
fn a_logout_forgets_the_question() {
    let mut app = ready_app();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);
    join_hangout(&mut app);
    user(&mut app, UserAction::Logout);
    assert!(connection_confirm(&app).is_none());
}

// --- this client's own stale connections -----------------------------------------------

#[test]
fn a_leftover_of_this_run_is_ended_without_asking() {
    // A connection of an earlier gateway session of this run (a join answered after its
    // timeout, a session replaced while the connection was being set up).
    let mut app = ready_app();
    let mut ready = payload(READY);
    ready["session_id"] = json!("second-session");
    ready["guilds"][0]["voice_states"] =
        json!([state_json(Some(HANGOUT), CHARLIE, PHONE, READY_SESSION)]);
    dispatch(&mut app, "READY", ready);

    let sent = op4(&join_hangout(&mut app));

    assert!(connection_confirm(&app).is_none(), "not another device");
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], disconnect_of(Some(FORKED), PHONE));
    assert_join_of(&sent[1], Some(FORKED), HANGOUT);
}

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

/// A start after a crash: the stored token, the cached `READY` of the last run (session
/// `old-session`), then the live `READY` (`live`) on a new session.
fn restarted(local: LocalSettings, live: Value) -> (App, Vec<Effect>) {
    let mut cached = payload(READY);
    cached["session_id"] = json!("old-session");
    let cached: ReadyPayload = serde_json::from_value(cached).expect("the READY fixture");
    let mut app = new_app();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: Some(SecretString::from("stored-token")),
        settings: local,
        cached_ready: Some(Box::new(cached.clone())),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(cached.user))));
    app.notif_settings.set_clock(Clock::Fixed(at(NEXT_START)));
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "new-session".to_owned(),
    }));
    let effects = dispatch(&mut app, "READY", live);
    (app, effects)
}

/// The live `READY` after the restart: charlie's connection of the last run still in
/// Hangout, and `others` besides.
fn live_ready_with_ghost(others: &[Value]) -> Value {
    let mut ready = payload(READY);
    ready["session_id"] = json!("new-session");
    let mut states = vec![state_json(Some(HANGOUT), CHARLIE, MINE, "old-session")];
    states.extend(others.iter().cloned());
    ready["guilds"][0]["voice_states"] = json!(states);
    ready
}

fn settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

#[test]
fn the_ghost_of_the_last_run_is_not_another_device() {
    // Flaxative crashed in Hangout; its connection is still listed when it starts again.
    let (mut app, _) = restarted(settings(), live_ready_with_ghost(&[]));
    assert!(
        app.voice
            .states
            .in_channel(HANGOUT)
            .any(|state| state.connection_id == MINE),
        "the ghost is listed"
    );

    let sent = op4(&join_hangout(&mut app));

    assert!(
        connection_confirm(&app).is_none(),
        "never asked about itself"
    );
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], disconnect_of(Some(FORKED), MINE), "the ghost ends");
    assert_join_of(&sent[1], Some(FORKED), HANGOUT);
}

#[test]
fn the_ghost_does_not_hide_a_real_other_device() {
    let phone = state_json(Some(HANGOUT), CHARLIE, PHONE, PHONE_SESSION);
    let (mut app, _) = restarted(settings(), live_ready_with_ghost(&[phone]));
    join_hangout(&mut app);
    assert_eq!(
        connection_confirm(&app).expect("the phone counts").others,
        1
    );

    // "Switch to this device" ends both: the phone as the original does, the ghost as ours.
    let sent = op4(&choose(&mut app, VoiceConnectionChoice::SwitchDevice));
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert_eq!(sent[0], disconnect_of(Some(FORKED), PHONE));
    assert_eq!(sent[1], disconnect_of(Some(FORKED), MINE));
    assert_join_of(&sent[2], Some(FORKED), HANGOUT);
}

#[test]
fn the_rejoin_after_the_apps_own_restart_is_not_asked_about_its_ghost() {
    let mut local = settings();
    local.rejoin_voice = Some(Box::new(VoiceRejoin {
        user_id: CHARLIE,
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
        self_mute: false,
        self_deaf: false,
        at_ms: u64::try_from(at(RESTART).unix_millis()).expect("after 1970"),
        account: None,
    }));
    let (app, effects) = restarted(local, live_ready_with_ghost(&[]));

    assert!(connection_confirm(&app).is_none());
    let sent = op4(&effects);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], disconnect_of(Some(FORKED), MINE));
    assert_join_of(&sent[1], Some(FORKED), HANGOUT);
    assert_awaiting(&app, HANGOUT);
}

#[test]
fn the_rejoin_asks_when_the_user_is_in_the_channel_on_another_device() {
    // As the original's "Reconnect" of its restart nagbar, which joins through the check.
    let mut local = settings();
    local.rejoin_voice = Some(Box::new(VoiceRejoin {
        user_id: CHARLIE,
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
        self_mute: false,
        self_deaf: false,
        at_ms: u64::try_from(at(RESTART).unix_millis()).expect("after 1970"),
        account: None,
    }));
    let phone = state_json(Some(HANGOUT), CHARLIE, PHONE, PHONE_SESSION);
    let (app, effects) = restarted(local, live_ready_with_ghost(&[phone]));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert_eq!(connection_confirm(&app).expect("asked").others, 1);
}

// --- DM calls -------------------------------------------------------------------------------

#[test]
fn accepting_a_call_the_user_is_in_on_another_device_asks() {
    let mut app = ready_app();
    device_in_dm(&mut app, PHONE, PHONE_SESSION);

    let effects = user(&mut app, UserAction::AcceptCall(DM_ADA));

    assert!(op4(&effects).is_empty(), "{effects:?}");
    let modal = connection_confirm(&app).expect("the modal");
    assert_eq!(
        modal.target,
        VoiceTarget {
            guild_id: None,
            channel_id: DM_ADA
        }
    );
    assert!(modal.just_join, "a DM call's limit is the default");

    let sent = op4(&choose(&mut app, VoiceConnectionChoice::SwitchDevice));
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], disconnect_of(None, PHONE));
    assert_join_of(&sent[1], None, DM_ADA);
}

#[test]
fn starting_a_call_rings_nobody_until_the_user_goes_ahead() {
    let mut app = ready_app();
    device_in_dm(&mut app, PHONE, PHONE_SESSION);
    user(&mut app, UserAction::StartCall(DM_ADA));
    let effects = app.apply(CoreEvent::Api(ApiResult::CallEligibility {
        channel_id: DM_ADA,
        eligibility: CallEligibility {
            ringable: true,
            silent: false,
        },
    }));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert!(connection_confirm(&app).is_some());

    // Cancelled: nothing joins and nothing rings, even once a room would be joined.
    choose(&mut app, VoiceConnectionChoice::Cancel);
    assert_eq!(app.voice.connection, VoiceConnection::Idle);

    // Again, and "Just join": the join, then the ring once in the room.
    user(&mut app, UserAction::StartCall(DM_ADA));
    app.apply(CoreEvent::Api(ApiResult::CallEligibility {
        channel_id: DM_ADA,
        eligibility: CallEligibility {
            ringable: true,
            silent: false,
        },
    }));
    let sent = op4(&choose(&mut app, VoiceConnectionChoice::JustJoin));
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_join_of(&sent[0], None, DM_ADA);
    let mut update = payload(VOICE_SERVER_UPDATE);
    update["guild_id"] = Value::Null;
    update["channel_id"] = json!(DM_ADA.0.to_string());
    dispatch(&mut app, "VOICE_SERVER_UPDATE", update);
    let effects = app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::Ring { channel_id, .. },
                ..
            } if *channel_id == DM_ADA
        )),
        "{effects:?}"
    );
}

#[test]
fn rejoining_before_the_server_confirmed_the_leave_does_not_ask() {
    // This client's own connection is still listed (the server's leave is on its way, or
    // the session id is not given): it is never another device.
    let mut app = ready_app();
    join_hangout(&mut app);
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
        }),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    user(&mut app, UserAction::LeaveVoice);

    let sent = op4(&join_hangout(&mut app));

    assert!(connection_confirm(&app).is_none());
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_join_of(&sent[0], Some(FORKED), HANGOUT);
}

/// In `ELSEWHERE` on this device, connected.
fn connected_elsewhere() -> App {
    let mut app = ready_app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: ELSEWHERE,
        },
    );
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(Some(ELSEWHERE), CHARLIE, MINE, READY_SESSION),
    );
    let mut update = payload(VOICE_SERVER_UPDATE);
    update["channel_id"] = json!(ELSEWHERE.0.to_string());
    dispatch(&mut app, "VOICE_SERVER_UPDATE", update);
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { target, .. } if target.channel_id == ELSEWHERE
    ));
    app
}

#[test]
fn a_move_into_a_channel_with_another_device_asks_and_switch_completes_it() {
    let mut app = connected_elsewhere();
    device_in(&mut app, HANGOUT, PHONE, PHONE_SESSION);

    // "Do nothing": still connected where the user was, nothing sent.
    let effects = join_hangout(&mut app);
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert!(connection_confirm(&app).is_some());
    let effects = choose(&mut app, VoiceConnectionChoice::Cancel);
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { target, ref connection_id, .. }
            if target.channel_id == ELSEWHERE && connection_id == MINE
    ));

    // Again, "Switch to this device": the phone ends, then the move with this connection.
    join_hangout(&mut app);
    let sent = op4(&choose(&mut app, VoiceConnectionChoice::SwitchDevice));
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], disconnect_of(Some(FORKED), PHONE));
    assert_eq!(sent[1]["channel_id"], json!(HANGOUT.0.to_string()));
    assert_eq!(sent[1]["connection_id"], json!(MINE));

    // The gateway's answer to the move (#1540): this connection's own null state first, the
    // phone's, then the server update and the state in Hangout. Neither null state is
    // another device or a ghost: nothing more is sent and nothing is asked.
    let mut effects = dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(None, CHARLIE, MINE, READY_SESSION),
    );
    effects.extend(dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(None, CHARLIE, PHONE, PHONE_SESSION),
    ));
    let mut update = payload(VOICE_SERVER_UPDATE);
    update["channel_id"] = json!(HANGOUT.0.to_string());
    effects.extend(dispatch(&mut app, "VOICE_SERVER_UPDATE", update));
    effects.extend(app.apply(CoreEvent::Voice(VoiceEvent::Connected)));
    effects.extend(dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        state_json(Some(HANGOUT), CHARLIE, MINE, READY_SESSION),
    ));
    assert!(op4(&effects).is_empty(), "{effects:?}");
    assert!(connection_confirm(&app).is_none());
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { target, ref connection_id, .. }
            if target == HANGOUT_TARGET && connection_id == MINE
    ));

    // Back to ELSEWHERE and into Hangout again: only this connection is listed there now, so
    // nothing is asked.
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: ELSEWHERE,
        },
    );
    assert!(connection_confirm(&app).is_none());
}
