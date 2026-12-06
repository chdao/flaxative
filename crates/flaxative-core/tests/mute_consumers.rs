//! Mutes honoured by the read state and the sidebar (Daily use plan, Task 13; spec §3.4
//! "Consumers", §6.2 "Unread and badges" and "Mentions"): a muted channel is not unread but
//! its mentions still count, the guild pill ignores muted channels, "Hide muted channels"
//! hides muted channels and all-hidden categories unless selected, connected or with a
//! visible mention, a guild without settings follows `default_hide_muted_channels`, and a
//! DM counts as a mention unless it is muted.

use flaxative_core::notif_settings::{self, mentions_me};
use flaxative_core::selectors::{SidebarSection, channel_tree, dm_row};
use flaxative_core::{
    ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction, mention_count, unread,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
/// `USER_GUILD_SETTINGS_UPDATE` as the server dispatches it
/// (`api/user/services/UserAccountSettingsService.ts`); its fields are reset per test.
const SETTINGS_UPDATE: &str =
    include_str!("../../../fixtures/gateway/user_guild_settings_update.json");

/// The logged-in user ("charlie").
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// Ada, a friend.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The guild of the `READY` fixture.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its category "Lobby", and in it "general", "news" and the voice channel "Hangout".
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// "staff", outside any category.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The DM with Ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// Newer than every message of the fixtures.
const NEW: u64 = 1_554_260_000_000_000_000;

/// The `READY` fixture with every channel read: no unread message, no mention (the fixture
/// leaves one mention in "general").
fn ready_d() -> Value {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut d = frame["d"].clone();
    d["read_states"] = json!([]);
    for list in ["/guilds/0/channels", "/private_channels"] {
        for channel in d
            .pointer_mut(list)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            channel["last_message_id"] = Value::Null;
        }
    }
    d
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("typed dispatch"))
}

fn app_with_ready(ready: Value) -> App {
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
    app.apply(gateway("READY", ready));
    app
}

fn app() -> App {
    app_with_ready(ready_d())
}

/// The settings of `guild` (`None`: `@me`) as the server sends them: nothing muted, all
/// messages, no overrides, then `fields` on top.
fn settings(guild: Option<Snowflake>, fields: Value) -> Value {
    let frame: Value = serde_json::from_str(SETTINGS_UPDATE).expect("settings fixture");
    let mut d = frame["d"].clone();
    d["guild_id"] = guild.map_or(Value::Null, |id| json!(id.to_string()));
    d["message_notifications"] = json!(0);
    d["muted"] = json!(false);
    d["mute_config"] = Value::Null;
    d["suppress_everyone"] = json!(false);
    d["suppress_roles"] = json!(false);
    d["hide_muted_channels"] = json!(false);
    d["channel_overrides"] = json!({});
    if let (Some(d), Some(fields)) = (d.as_object_mut(), fields.as_object()) {
        d.extend(fields.clone());
    }
    d
}

/// A channel override as the server sends it, muted or not, inheriting its level.
fn over(muted: bool) -> Value {
    json!({
        "collapsed": false,
        "message_notifications": 3,
        "muted": muted,
        "mute_config": null,
        "unread_badges": null
    })
}

fn apply_settings(app: &mut App, guild: Option<Snowflake>, fields: Value) {
    app.apply(gateway(
        "USER_GUILD_SETTINGS_UPDATE",
        settings(guild, fields),
    ));
}

/// Mutes `channels` of the guild by their own overrides.
fn mute_channels(app: &mut App, channels: &[Snowflake], extra: Value) {
    let mut overrides = serde_json::Map::new();
    for channel in channels {
        overrides.insert(channel.to_string(), over(true));
    }
    let mut fields = json!({ "channel_overrides": overrides });
    if let (Some(fields), Some(extra)) = (fields.as_object_mut(), extra.as_object()) {
        fields.extend(extra.clone());
    }
    apply_settings(app, Some(GUILD), fields);
}

fn message_json(id: u64, channel: Snowflake, extra: Value) -> Value {
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {
            "id": ADA.to_string(),
            "username": "ada",
            "discriminator": "0000",
            "global_name": "Ada L."
        },
        "type": 0,
        "content": "hello",
        "timestamp": "2026-11-14T14:00:00.000Z",
    });
    if let (Some(fields), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        fields.extend(extra.clone());
    }
    value
}

fn message(id: u64, channel: Snowflake, extra: Value) -> Message {
    serde_json::from_value(message_json(id, channel, extra)).expect("message")
}

/// A new message from Ada in `channel`: the channel becomes unread.
fn receive(app: &mut App, id: u64, channel: Snowflake) {
    app.apply(gateway(
        "MESSAGE_CREATE",
        message_json(id, channel, json!({})),
    ));
}

/// The server says `channel` was read up to an old message, with `mentions` unread
/// mentions after it.
fn ack(app: &mut App, channel: Snowflake, mentions: u32) {
    app.apply(gateway(
        "MESSAGE_ACK",
        json!({
            "channel_id": channel.to_string(),
            "message_id": "1554245000000000000",
            "mention_count": mentions
        }),
    ));
}

/// The guild pill's unread dot, as the rail model computes it from the sidebar.
fn guild_unread(app: &App) -> bool {
    channel_tree(app, GUILD)
        .iter()
        .flat_map(|section| &section.channels)
        .any(|channel| unread(app, channel.id))
}

/// Section by section: the category (if any) and the listed channels.
fn tree(sections: &[SidebarSection]) -> Vec<(Option<Snowflake>, Vec<Snowflake>)> {
    sections
        .iter()
        .map(|section| {
            (
                section.category.as_ref().map(|category| category.id),
                section.channels.iter().map(|channel| channel.id).collect(),
            )
        })
        .collect()
}

fn full_tree() -> Vec<(Option<Snowflake>, Vec<Snowflake>)> {
    vec![
        (None, vec![STAFF]),
        (Some(LOBBY), vec![GENERAL, NEWS, HANGOUT]),
    ]
}

#[test]
fn muted_channel_not_unread_mentions_still_count() {
    let mut app = app();
    ack(&mut app, GENERAL, 2);
    receive(&mut app, NEW, GENERAL);
    assert!(unread(&app, GENERAL));
    assert_eq!(mention_count(&app, GENERAL), 2);

    mute_channels(&mut app, &[GENERAL], json!({}));
    assert!(
        !unread(&app, GENERAL),
        "a muted channel shows no unread dot"
    );
    assert_eq!(mention_count(&app, GENERAL), 2, "its mentions still count");
    // The read marker itself did not move: unmuting shows the dot again.
    assert!(notif_settings::is_muted(&app, GENERAL));
    mute_channels(&mut app, &[], json!({}));
    assert!(unread(&app, GENERAL));

    // Muted through its category, or through the guild: the same.
    apply_settings(
        &mut app,
        Some(GUILD),
        json!({ "channel_overrides": { LOBBY.to_string(): over(true) } }),
    );
    assert!(!unread(&app, GENERAL));
    apply_settings(&mut app, Some(GUILD), json!({ "muted": true }));
    assert!(!unread(&app, GENERAL));
    assert_eq!(mention_count(&app, GENERAL), 2);
}

#[test]
fn guild_unread_ignores_muted_channels() {
    let mut app = app();
    receive(&mut app, NEW, GENERAL);
    assert!(guild_unread(&app));

    mute_channels(&mut app, &[GENERAL], json!({}));
    assert!(!guild_unread(&app), "only a muted channel is unread");

    // Another, unmuted channel makes the guild unread again.
    receive(&mut app, NEW + 1, STAFF);
    assert!(guild_unread(&app));

    // A muted guild: nothing counts for unread, its mentions still do.
    apply_settings(&mut app, Some(GUILD), json!({ "muted": true }));
    assert!(!guild_unread(&app));
    ack(&mut app, STAFF, 1);
    receive(&mut app, NEW + 2, STAFF);
    let mentions: u32 = channel_tree(&app, GUILD)
        .iter()
        .flat_map(|section| &section.channels)
        .map(|channel| mention_count(&app, channel.id))
        .sum();
    assert_eq!(mentions, 1);
}

#[test]
fn sidebar_rows_carry_muted() {
    let mut app = app();
    mute_channels(&mut app, &[NEWS, LOBBY], json!({}));
    let sections = channel_tree(&app, GUILD);
    let lobby = sections
        .iter()
        .find(|section| section.category.as_ref().map(|c| c.id) == Some(LOBBY))
        .expect("lobby");
    // Dimmed as the original: the rows muted by their own override, and the category header.
    assert!(lobby.category_muted);
    assert!(lobby.muted.contains(&NEWS));
    assert!(!lobby.muted.contains(&GENERAL));
    let loose = sections
        .iter()
        .find(|section| section.category.is_none())
        .expect("uncategorised");
    assert!(!loose.category_muted);
    assert!(loose.muted.is_empty());

    // Not hidden: the guild does not hide muted channels.
    assert_eq!(tree(&sections), full_tree());
}

#[test]
fn hide_muted_channels_rules() {
    let mut app = app();
    mute_channels(&mut app, &[GENERAL, STAFF], json!({}));
    assert_eq!(tree(&channel_tree(&app, GUILD)), full_tree());

    mute_channels(
        &mut app,
        &[GENERAL, STAFF],
        json!({ "hide_muted_channels": true }),
    );
    // The uncategorised section had only "staff": it is gone.
    assert_eq!(
        tree(&channel_tree(&app, GUILD)),
        vec![(Some(LOBBY), vec![NEWS, HANGOUT])]
    );

    // A muted channel with an unread message stays hidden; one with a mention shows.
    receive(&mut app, NEW, GENERAL);
    assert_eq!(
        tree(&channel_tree(&app, GUILD)),
        vec![(Some(LOBBY), vec![NEWS, HANGOUT])]
    );
    ack(&mut app, STAFF, 1);
    receive(&mut app, NEW + 1, STAFF);
    assert_eq!(
        tree(&channel_tree(&app, GUILD)),
        vec![(None, vec![STAFF]), (Some(LOBBY), vec![NEWS, HANGOUT])]
    );

    // A muted category hides its channels; a guild mute alone hides nothing.
    let mut app = self::app();
    apply_settings(
        &mut app,
        Some(GUILD),
        json!({
            "hide_muted_channels": true,
            "muted": true,
            "channel_overrides": { LOBBY.to_string(): over(true) }
        }),
    );
    assert_eq!(tree(&channel_tree(&app, GUILD)), vec![(None, vec![STAFF])]);
}

#[test]
fn hide_muted_default_from_user_settings_when_no_entry() {
    // No settings entry for the guild: the synced "Hide muted channels by default".
    let mut ready = ready_d();
    ready["user_settings"]["default_hide_muted_channels"] = json!(true);
    ready["user_guild_settings"] = json!([settings(
        None,
        json!({ "channel_overrides": { DM.to_string(): over(true) } })
    )]);
    let app = app_with_ready(ready.clone());
    // Nothing of the guild is muted, so nothing is hidden.
    assert_eq!(tree(&channel_tree(&app, GUILD)), full_tree());
    assert!(notif_settings::hides_muted_channels(&app, GUILD));

    // Without it, the default is off.
    ready["user_settings"]["default_hide_muted_channels"] = json!(false);
    let app = app_with_ready(ready.clone());
    assert!(!notif_settings::hides_muted_channels(&app, GUILD));

    // With an entry, the entry decides, whatever the default.
    ready["user_settings"]["default_hide_muted_channels"] = json!(true);
    ready["user_guild_settings"] = json!([settings(
        Some(GUILD),
        json!({
            "hide_muted_channels": false,
            "channel_overrides": { STAFF.to_string(): over(true) }
        })
    )]);
    let app = app_with_ready(ready);
    assert!(!notif_settings::hides_muted_channels(&app, GUILD));
    assert_eq!(tree(&channel_tree(&app, GUILD)), full_tree());
}

#[test]
fn all_hidden_category_hidden() {
    let mut app = app();
    mute_channels(
        &mut app,
        &[GENERAL, NEWS, HANGOUT],
        json!({ "hide_muted_channels": true }),
    );
    // Every channel of "Lobby" is muted: the category goes with them.
    assert_eq!(tree(&channel_tree(&app, GUILD)), vec![(None, vec![STAFF])]);

    // One of them visible again (a mention): the category is back, with that one only.
    ack(&mut app, NEWS, 3);
    receive(&mut app, NEW, NEWS);
    assert_eq!(
        tree(&channel_tree(&app, GUILD)),
        vec![(None, vec![STAFF]), (Some(LOBBY), vec![NEWS])]
    );
}

#[test]
fn selected_muted_channel_still_shown() {
    let mut app = app();
    mute_channels(
        &mut app,
        &[GENERAL, NEWS, HANGOUT],
        json!({ "hide_muted_channels": true }),
    );
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    assert_eq!(
        tree(&channel_tree(&app, GUILD)),
        vec![(None, vec![STAFF]), (Some(LOBBY), vec![GENERAL])]
    );
}

#[test]
fn dm_counts_as_mention_unless_muted() {
    let mut app = app();
    let hello = message(NEW, DM, json!({}));
    assert!(mentions_me(&app, &hello), "a DM counts as a mention");
    assert!(!dm_row(&app, DM).expect("dm row").muted);

    apply_settings(
        &mut app,
        None,
        json!({ "channel_overrides": { DM.to_string(): over(true) } }),
    );
    assert!(!mentions_me(&app, &hello), "a muted DM does not");
    assert!(dm_row(&app, DM).expect("dm row").muted);
    // A muted DM is not unread either; its mentions still count.
    ack(&mut app, DM, 1);
    receive(&mut app, NEW, DM);
    assert!(!unread(&app, DM));
    assert_eq!(mention_count(&app, DM), 1);

    // Mentioned by name in a muted DM: still a mention.
    let named = message(
        NEW,
        DM,
        json!({ "mentions": [{ "id": ME.to_string(), "username": "charlie", "discriminator": "0000" }] }),
    );
    assert!(mentions_me(&app, &named));
}

/// `@everyone` in a one-to-one DM is a mention as in the original (`MessageUtils.isMentioned`),
/// so it badges a muted DM, unless the direct-message settings suppress it (#650).
#[test]
fn everyone_in_a_muted_dm_badges() {
    let mut app = app();
    ack(&mut app, DM, 0);
    apply_settings(
        &mut app,
        None,
        json!({ "channel_overrides": { DM.to_string(): over(true) } }),
    );
    let everyone = message(NEW, DM, json!({ "mention_everyone": true }));
    assert!(mentions_me(&app, &everyone));
    receive(&mut app, NEW, DM);
    assert_eq!(mention_count(&app, DM), 0, "a plain message in a muted DM");
    app.apply(gateway(
        "MESSAGE_CREATE",
        message_json(NEW + 1, DM, json!({ "mention_everyone": true })),
    ));
    assert_eq!(mention_count(&app, DM), 1, "the @everyone badges");

    apply_settings(
        &mut app,
        None,
        json!({
            "suppress_everyone": true,
            "channel_overrides": { DM.to_string(): over(true) }
        }),
    );
    assert!(!mentions_me(&app, &everyone), "suppressed for DMs");
}

#[test]
fn guild_mentions_follow_suppress_settings() {
    let mut app = app();
    let everyone = message(NEW, GENERAL, json!({ "mention_everyone": true }));
    // The user has the "Moderators" role of the fixture.
    let role = message(
        NEW,
        GENERAL,
        json!({ "mention_roles": ["1554245932155928576"] }),
    );
    let other_role = message(
        NEW,
        GENERAL,
        json!({ "mention_roles": ["1554245932155928577"] }),
    );
    let plain = message(NEW, GENERAL, json!({}));
    assert!(mentions_me(&app, &everyone));
    assert!(mentions_me(&app, &role));
    assert!(!mentions_me(&app, &other_role));
    assert!(
        !mentions_me(&app, &plain),
        "a guild message is not a mention by itself"
    );

    apply_settings(
        &mut app,
        Some(GUILD),
        json!({ "suppress_everyone": true, "suppress_roles": true }),
    );
    assert!(!mentions_me(&app, &everyone));
    assert!(!mentions_me(&app, &role));

    // A blocked author never mentions.
    let named = message(
        NEW,
        GENERAL,
        json!({ "mentions": [{ "id": ME.to_string(), "username": "charlie", "discriminator": "0000" }] }),
    );
    assert!(mentions_me(&app, &named));
    app.apply(gateway(
        "RELATIONSHIP_UPDATE",
        json!({ "id": ADA.to_string(), "type": 2, "since": "2026-11-14T10:00:00.000Z", "nickname": null }),
    ));
    assert!(!mentions_me(&app, &named));
}

/// A mention that arrives while the client runs badges its channel, muted or not
/// (`ReadStates.ts:566-576`, `recordUnread`: `shouldMentionFor` → `mentionCount + 1`); a
/// message that does not mention the user does not (#644).
#[test]
fn live_mention_badges_muted_channel() {
    let mut app = app();
    ack(&mut app, GENERAL, 0);
    mute_channels(&mut app, &[GENERAL], json!({}));
    receive(&mut app, NEW, GENERAL);
    assert_eq!(mention_count(&app, GENERAL), 0, "a plain message");
    app.apply(gateway(
        "MESSAGE_CREATE",
        message_json(
            NEW + 1,
            GENERAL,
            json!({
                "content": "<@1554240000000000001> look",
                "mentions": [{
                    "id": ME.to_string(),
                    "username": "charlie",
                    "discriminator": "0000"
                }]
            }),
        ),
    ));
    assert_eq!(mention_count(&app, GENERAL), 1, "the mention badges");
    assert!(!unread(&app, GENERAL), "muted: no unread dot");
}
