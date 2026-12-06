//! `PASSIVE_UPDATES` and the active guild (Daily use 24, spec §3.11, #196), driven only
//! through `App::apply` with `fixtures/gateway/passive_updates.json`
//! (`gw/guild/guild_passive_sync.erl:211-217`): each channel's `last_message_id` is raised
//! (`Channels.handlePassiveLastMessageUpdates`), so the unread rules see it, and the voice
//! states are applied (`MediaEngine.handlePassiveVoiceStates`); the selected guild is sent
//! as active with op 14 (`GatewayGuildSubscriptionSynchronizer.ts:43-50`).

use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::gateway::LazyRequest;
use fluxer_proto::{GatewayEvent, Opcode, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const PASSIVE: &str = include_str!("../../../fixtures/gateway/passive_updates.json");
const VOICE_STATE_UPDATE: &str = include_str!("../../../fixtures/gateway/voice_state_update.json");

/// The guild of the `READY` fixture.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "general" (text): unread in `READY`; the fixture raises it to `…100`.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// "news" (announcement): no message in `READY`; the fixture raises it to `…101`.
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
/// "staff" (text), which the fixture does not name.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// "Hangout" (voice).
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The guild's category "Lobby".
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
/// The DM of the `READY` fixture.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);

fn logged_in() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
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
    assert!(app.session.user().is_some());
    app
}

fn dispatch(frame: &str) -> CoreEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture");
    dispatch_value(&frame)
}

fn dispatch_value(frame: &Value) -> CoreEvent {
    let name = frame["t"].as_str().expect("t");
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("dispatch"))
}

/// Logged in, `READY` received, everything read.
fn app() -> App {
    let mut app = logged_in();
    app.apply(dispatch(READY));
    app.apply(CoreEvent::User(UserAction::MarkRead(GENERAL)));
    assert!(!flaxative_core::unread(&app, GENERAL));
    assert!(!flaxative_core::unread(&app, NEWS));
    app
}

/// `fixtures/gateway/passive_updates.json` with its `d` changed by `edit`.
fn passive(edit: impl FnOnce(&mut Value)) -> CoreEvent {
    let mut frame: Value = serde_json::from_str(PASSIVE).expect("fixture");
    edit(&mut frame["d"]);
    dispatch_value(&frame)
}

fn last_message(app: &App, channel: Snowflake) -> Option<Snowflake> {
    app.channels
        .by_id
        .get(&channel)
        .and_then(|channel| channel.last_message_id)
}

#[test]
fn passive_update_marks_unread() {
    let mut app = app();
    let staff_before = last_message(&app, STAFF);
    app.apply(dispatch(PASSIVE));

    assert_eq!(
        last_message(&app, GENERAL),
        Some(Snowflake(1_554_260_000_000_000_100))
    );
    assert_eq!(
        last_message(&app, NEWS),
        Some(Snowflake(1_554_260_000_000_000_101))
    );
    assert!(flaxative_core::unread(&app, GENERAL));
    assert!(flaxative_core::unread(&app, NEWS));
    // A channel the update does not name keeps what it had.
    assert_eq!(last_message(&app, STAFF), staff_before);

    // An older id never lowers it; once read, an older id leaves it read.
    app.apply(CoreEvent::User(UserAction::MarkRead(GENERAL)));
    app.apply(passive(|d| {
        d["channels"] = json!({ GENERAL.to_string(): "1554250000000000001" });
        d.as_object_mut().expect("d").remove("voice_states");
    }));
    assert_eq!(
        last_message(&app, GENERAL),
        Some(Snowflake(1_554_260_000_000_000_100))
    );
    assert!(!flaxative_core::unread(&app, GENERAL));
}

#[test]
fn passive_update_ignores_other_guilds_and_non_text_channels() {
    let mut app = app();
    let dm_before = last_message(&app, DM);
    app.apply(passive(|d| {
        d["channels"] = json!({
            // A DM is no channel of the guild.
            DM.to_string(): "1554260000000000200",
            // Nor is a channel nobody knows.
            "1999999999999999999": "1554260000000000201",
            // A category has no messages.
            LOBBY.to_string(): "1554260000000000202",
        });
        d.as_object_mut().expect("d").remove("voice_states");
    }));
    assert_eq!(last_message(&app, DM), dm_before);
    assert_eq!(last_message(&app, LOBBY), None);
    assert!(
        !app.channels
            .by_id
            .contains_key(&Snowflake(1_999_999_999_999_999_999))
    );

    // The update says it is for another guild: the guild's own channels are not touched.
    app.apply(passive(|d| {
        d["guild_id"] = json!("1554249000000000004");
    }));
    assert!(!flaxative_core::unread(&app, GENERAL));
    assert!(!flaxative_core::unread(&app, NEWS));
}

#[test]
fn passive_update_on_muted_channel_not_unread() {
    let mut app = app();
    // "general" muted by its override (`USER_GUILD_SETTINGS_UPDATE` shaped as
    // `fixtures/gateway/user_guild_settings_update.json`); the guild itself is not.
    let mut frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/user_guild_settings_update.json"
    ))
    .expect("settings fixture");
    frame["d"]["muted"] = json!(false);
    frame["d"]["mute_config"] = Value::Null;
    app.apply(dispatch_value(&frame));
    assert!(flaxative_core::notif_settings::is_muted(&app, GENERAL));

    app.apply(dispatch(PASSIVE));
    // It has newer messages, but muted it shows no unread dot.
    assert!(flaxative_core::has_unread_messages(&app, GENERAL));
    assert!(!flaxative_core::unread(&app, GENERAL));
    assert!(flaxative_core::unread(&app, NEWS));
}

#[test]
fn passive_voice_states_applied() {
    let mut app = app();
    // "relay" is in Hangout under the connection the fixture says left.
    let mut joined: Value = serde_json::from_str(VOICE_STATE_UPDATE).expect("fixture");
    joined["d"]["user_id"] = json!(RELAY.to_string());
    joined["d"]["connection_id"] = json!("quiet-otter");
    joined["d"]["session_id"] = json!("relay-session");
    joined["d"].as_object_mut().expect("d").remove("member");
    app.apply(dispatch_value(&joined));
    let in_hangout = |app: &App| {
        let mut users: Vec<Snowflake> = app
            .voice
            .states
            .in_channel(HANGOUT)
            .map(|state| state.user_id)
            .collect();
        users.sort();
        users
    };
    assert_eq!(in_hangout(&app), vec![RELAY]);

    app.apply(dispatch(PASSIVE));
    // ada joined (self-muted), relay left.
    assert_eq!(in_hangout(&app), vec![ADA]);
    let ada = app
        .voice
        .states
        .by_connection("amber-kestrel")
        .expect("ada's connection");
    assert!(ada.self_mute);
    assert_eq!(ada.guild_id, Some(GUILD));

    // A state without `guild_id` belongs to the update's guild.
    app.apply(passive(|d| {
        d["channels"] = json!({});
        d["voice_states"] = json!([{
            "channel_id": HANGOUT.to_string(),
            "user_id": RELAY.to_string(),
            "connection_id": "quiet-otter",
            "is_mobile": false,
            "mute": false,
            "deaf": false,
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
            "viewer_stream_keys": [],
            "suppress": false,
            "version": 10
        }]);
    }));
    let relay = app
        .voice
        .states
        .by_connection("quiet-otter")
        .expect("relay's connection");
    assert_eq!(relay.guild_id, Some(GUILD));
    assert_eq!(in_hangout(&app), vec![ADA, RELAY]);
}

fn lazy_requests(effects: &[Effect]) -> Vec<LazyRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(frame) if frame.op == Opcode::LazyRequest => {
                Some(serde_json::from_value(frame.d.clone().expect("d")).expect("a lazy request"))
            }
            _ => None,
        })
        .collect()
}

/// Whether `sent` marks the guild active with a sync (`{active: true, sync: true}`).
fn activated(sent: &[LazyRequest]) -> bool {
    sent.iter()
        .filter_map(|request| request.subscriptions.get(&GUILD))
        .any(|subscription| subscription.active == Some(true) && subscription.sync == Some(true))
}

#[test]
fn selected_guild_marked_active() {
    let mut app = app();
    let sent = lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD)))));
    assert!(activated(&sent), "{sent:?}");

    // Once per gateway session: the server keeps it active.
    app.apply(CoreEvent::User(UserAction::SelectGuild(None)));
    let again = lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD)))));
    assert!(!activated(&again), "{again:?}");

    // A new session forgot it: it is sent again.
    let after_ready = lazy_requests(&app.apply(dispatch(READY)));
    assert!(activated(&after_ready), "{after_ready:?}");
}
