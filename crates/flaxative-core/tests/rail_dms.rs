//! The DMs of the guild rail (#783; `GuildsLayout.tsx` `getUnreadDMChannels`,
//! `GuildListDMItem.tsx`): which DMs and group DMs get their own entry above the communities,
//! in which order, with which badge, and when the entry goes.

use flaxative_core::selectors::rail_dms;
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::{Channel, GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GROUP_DM: &str = include_str!("../../../fixtures/rest/group_dm.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const BOB: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// The DM with ada of the `READY` fixture, read up to its last message.
const ADA_DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The group DM of `group_dm.json` (ada and bob), without messages.
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_760);
/// A guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);

/// Logged in, `READY` received, the group DM known; nothing unread.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let group: Channel = serde_json::from_str(GROUP_DM).expect("group_dm fixture");
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        group,
    ))));
    app
}

fn gateway(app: &mut App, name: &str, d: Value) {
    let event = GatewayEvent::from_dispatch(name, d).expect("a typed dispatch");
    app.apply(CoreEvent::Gateway(event));
}

/// `MESSAGE_CREATE` of message `id` by `author` in the private channel `channel`.
fn message(app: &mut App, channel: Snowflake, author: Snowflake, id: u64) {
    let frame: Value = serde_json::from_str(MESSAGE_CREATE).expect("message_create fixture");
    let mut d = frame["d"].clone();
    d["id"] = json!(id.to_string());
    d["channel_id"] = json!(channel.to_string());
    d["author"]["id"] = json!(author.to_string());
    d["author"]["username"] = json!(format!("user{}", author.0 % 100));
    d.as_object_mut().expect("an object").remove("guild_id");
    d.as_object_mut().expect("an object").remove("member");
    gateway(app, "MESSAGE_CREATE", d);
}

fn ids(app: &App) -> Vec<Snowflake> {
    rail_dms(app).iter().map(|row| row.channel_id).collect()
}

/// A message id `n` milliseconds after the fixtures' messages.
fn later(n: u64) -> u64 {
    1_554_260_000_000_000_000 + (n << 22)
}

#[test]
fn unread_dms_are_listed_newest_first_with_their_mentions() {
    let mut app = app();
    assert!(ids(&app).is_empty(), "nothing is unread after READY");

    // Ada writes in the DM: it gets an entry, its badge counts her message.
    message(&mut app, ADA_DM, ADA, later(1));
    let rows = rail_dms(&app);
    assert_eq!(ids(&app), [ADA_DM]);
    assert_eq!(rows[0].mention_count, 1);
    assert!(rows[0].unread);
    assert!(!rows[0].muted);
    message(&mut app, ADA_DM, ADA, later(2));
    assert_eq!(rail_dms(&app)[0].mention_count, 2);

    // Bob writes in the group afterwards: the group comes first (most recently active).
    message(&mut app, GROUP, BOB, later(3));
    assert_eq!(ids(&app), [GROUP, ADA_DM]);
    assert_eq!(rail_dms(&app)[0].mention_count, 1);

    // Ada again: the DM moves back to the top.
    message(&mut app, ADA_DM, ADA, later(4));
    assert_eq!(ids(&app), [ADA_DM, GROUP]);

    // A message in a guild channel adds nothing.
    let frame: Value = serde_json::from_str(MESSAGE_CREATE).expect("message_create fixture");
    let mut d = frame["d"].clone();
    d["id"] = json!(later(5).to_string());
    d["channel_id"] = json!(TEXT.to_string());
    gateway(&mut app, "MESSAGE_CREATE", d);
    assert_eq!(ids(&app), [ADA_DM, GROUP]);
}

#[test]
fn an_entry_goes_once_its_conversation_is_read() {
    let mut app = app();
    message(&mut app, ADA_DM, ADA, later(1));
    message(&mut app, GROUP, BOB, later(2));
    assert_eq!(ids(&app), [GROUP, ADA_DM]);

    // "Mark as read" (or opening it): the group goes, the DM stays.
    app.apply(CoreEvent::User(UserAction::MarkRead(GROUP)));
    assert_eq!(ids(&app), [ADA_DM]);

    // Read on another device: `MESSAGE_ACK` from the gateway.
    gateway(
        &mut app,
        "MESSAGE_ACK",
        json!({
            "channel_id": ADA_DM.to_string(),
            "message_id": later(1).to_string(),
            "mention_count": 0,
        }),
    );
    assert!(ids(&app).is_empty());

    // The user's own message does not make a conversation unread.
    message(&mut app, ADA_DM, ME, later(3));
    assert!(ids(&app).is_empty());
}

#[test]
fn a_muted_dm_is_listed_dimmed_without_pill_or_badge() {
    let mut app = app();
    // The user mutes the group (`@me` settings, its channel override).
    gateway(
        &mut app,
        "USER_GUILD_SETTINGS_UPDATE",
        json!({
            "guild_id": null,
            "message_notifications": 1,
            "muted": false,
            "mute_config": null,
            "mobile_push": true,
            "suppress_everyone": false,
            "suppress_roles": false,
            "hide_muted_channels": false,
            "channel_overrides": {
                GROUP.to_string(): {
                    "collapsed": false,
                    "message_notifications": 3,
                    "muted": true,
                    "mute_config": null,
                },
            },
            "version": 3,
        }),
    );
    message(&mut app, GROUP, BOB, later(1));
    let rows = rail_dms(&app);
    assert_eq!(
        ids(&app),
        [GROUP],
        "a muted group with news is still listed"
    );
    assert!(rows[0].muted);
    assert!(!rows[0].unread, "no unread pill for a muted one");
    assert_eq!(
        rows[0].mention_count, 0,
        "a muted DM's messages are no mentions"
    );
}

#[test]
fn a_dm_with_a_blocked_user_is_not_listed() {
    let mut app = app();
    message(&mut app, ADA_DM, ADA, later(1));
    assert_eq!(ids(&app), [ADA_DM]);
    gateway(
        &mut app,
        "RELATIONSHIP_ADD",
        json!({
            "id": ADA.to_string(),
            "type": 2,
            "user": {
                "id": ADA.to_string(),
                "username": "ada",
                "discriminator": "0000",
                "global_name": null,
                "avatar": null,
                "avatar_color": null,
                "flags": 0,
            },
            "since": "2026-11-12T08:00:00.000Z",
            "nickname": null,
        }),
    );
    assert!(ids(&app).is_empty(), "{:?}", rail_dms(&app));
}

/// `VOICE_STATE_UPDATE` of `user` in the call of the private channel `channel` (`None`: left).
fn call_state(app: &mut App, channel: Option<Snowflake>, user: Snowflake, overrides: Value) {
    let mut d = json!({
        "guild_id": null,
        "channel_id": channel.map(|channel| channel.0.to_string()),
        "user_id": user.0.to_string(),
        "connection_id": format!("conn-{}", user.0 % 100),
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
    });
    let fields = d.as_object_mut().expect("an object");
    for (key, value) in overrides.as_object().expect("an object") {
        fields.insert(key.clone(), value.clone());
    }
    gateway(app, "VOICE_STATE_UPDATE", d);
}

/// #1579 (`GuildListDMItem.tsx:197`): a DM's rail entry wears the voice badge while somebody
/// is in its call: the speaker, the camera when one is on, the screen share when somebody
/// shares; none once the call is empty.
#[test]
fn a_dm_in_a_call_wears_the_voice_badge() {
    use flaxative_core::selectors::VoiceBadge;
    let mut app = app();
    message(&mut app, GROUP, ADA, later(1));
    let badge = |app: &App| rail_dms(app)[0].voice;
    assert_eq!(badge(&app), None);
    call_state(&mut app, Some(GROUP), ADA, json!({}));
    assert_eq!(badge(&app), Some(VoiceBadge::Voice));
    call_state(&mut app, Some(GROUP), BOB, json!({ "self_video": true }));
    assert_eq!(badge(&app), Some(VoiceBadge::Video));
    call_state(&mut app, Some(GROUP), ADA, json!({ "self_stream": true }));
    assert_eq!(badge(&app), Some(VoiceBadge::ScreenShare));
    call_state(&mut app, None, ADA, json!({}));
    call_state(&mut app, None, BOB, json!({}));
    assert_eq!(badge(&app), None);
}

/// #1579: who the gateway announced in the call (`CALL_CREATE`) counts too, before any voice
/// state of theirs arrives; a call that only rings has no badge.
#[test]
fn an_announced_call_wears_the_voice_badge() {
    use flaxative_core::selectors::VoiceBadge;
    let mut app = app();
    message(&mut app, ADA_DM, ADA, later(1));
    let call = |app: &mut App, in_call: &[Snowflake], self_video: bool| {
        let voice_states: Vec<Value> = in_call
            .iter()
            .map(|user| json!({ "user_id": user.to_string(), "self_video": self_video }))
            .collect();
        gateway(
            app,
            "CALL_CREATE",
            json!({
                "channel_id": ADA_DM.to_string(),
                "message_id": later(2).to_string(),
                "ringing": [ME.to_string()],
                "voice_states": voice_states,
            }),
        );
    };
    call(&mut app, &[], false);
    assert_eq!(rail_dms(&app)[0].voice, None);
    call(&mut app, &[ADA], false);
    assert_eq!(rail_dms(&app)[0].voice, Some(VoiceBadge::Voice));
    call(&mut app, &[ADA], true);
    assert_eq!(rail_dms(&app)[0].voice, Some(VoiceBadge::Video));
}
