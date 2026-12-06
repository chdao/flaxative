//! Notification settings and mutes (Daily use plan, Task 12; spec §3.2 mute submenu, §3.4,
//! §6.2 "Mute state"): the settings from `READY`, `USER_GUILD_SETTINGS_UPDATE` and the API
//! answers; the mute writes (immediate, the whole `channel_overrides` map for channels,
//! categories and DMs); the expiry timers; the 3 s debounce of the modal; the selectors and
//! the mute row of the menus.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use flaxative_core::menus::{self, MenuItem, MenuItemKind};
use flaxative_core::notif_settings::{self, Clock, MuteState};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId, GuildKey,
    GuildNotifChange, MuteDuration, MuteTarget, OverrideChange, TimerId, UserAction,
};
use fluxer_proto::models::{
    ChannelOverride, MessageNotifications, MuteConfig, UserGuildSettings, UserGuildSettingsPatch,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, Timestamp, WellKnown};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD_SETTINGS: &str = include_str!("../../../fixtures/rest/user_guild_settings.json");
const ME_SETTINGS: &str = include_str!("../../../fixtures/rest/user_guild_settings_me.json");
const SETTINGS_UPDATE: &str =
    include_str!("../../../fixtures/gateway/user_guild_settings_update.json");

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
/// The channel of the `@me` settings fixture's override (not in `READY`).
const ME_OVERRIDE: Snowflake = Snowflake(1_554_250_000_000_000_010);

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

/// An hour before the guild mute of the settings fixture ends (19:00).
fn noon_ish() -> Timestamp {
    at("2026-11-14T18:00:00.000Z")
}

fn guild_settings() -> UserGuildSettings {
    serde_json::from_str(GUILD_SETTINGS).expect("guild settings fixture")
}

fn me_settings() -> UserGuildSettings {
    serde_json::from_str(ME_SETTINGS).expect("@me settings fixture")
}

fn ready(settings: Vec<UserGuildSettings>) -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let mut ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    ready.user_guild_settings = settings;
    ready
}

/// A logged-in store whose clock reads `now`, before `READY`.
fn logged_in(now: Timestamp) -> App {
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
    app.notif_settings.set_clock(Clock::Fixed(now));
    app
}

/// A store at [`noon_ish`] that received `READY` with `settings`.
fn app_with(settings: Vec<UserGuildSettings>) -> (App, Vec<Effect>) {
    let mut app = logged_in(noon_ish());
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready(
        settings,
    )))));
    (app, effects)
}

/// A store at [`noon_ish`] with no notification settings at all.
fn fresh() -> App {
    app_with(Vec::new()).0
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

/// The settings writes among `effects`.
fn patches(effects: &[Effect]) -> Vec<(EffectId, GuildKey, UserGuildSettingsPatch)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PatchUserGuildSettings { guild, patch },
            } => Some((*id, *guild, (**patch).clone())),
            _ => None,
        })
        .collect()
}

/// The one settings write among `effects`.
fn only_patch(effects: &[Effect]) -> (EffectId, GuildKey, UserGuildSettingsPatch) {
    let mut found = patches(effects);
    assert_eq!(found.len(), 1, "expected one settings write: {effects:?}");
    found.remove(0)
}

/// The timers among `effects`.
fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn timer_after(effects: &[Effect], after: Duration) -> TimerId {
    timers(effects)
        .into_iter()
        .find(|(_, d)| *d == after)
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("no timer of {after:?} in {effects:?}"))
}

/// The server answers the write of `key` on its way with the settings as shown (what it
/// has after that write); a write of the scope made since goes then.
fn answer(app: &mut App, key: GuildKey) -> Vec<Effect> {
    let settings = stored(app, key);
    app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        settings,
    ))))
}

fn stored(app: &App, key: GuildKey) -> UserGuildSettings {
    app.notif_settings
        .by_guild
        .get(&key)
        .cloned()
        .unwrap_or_else(|| panic!("no settings for {key:?}"))
}

fn level_of(item: &MenuItem) -> String {
    format!("{:?}", item.kind)
}

#[test]
fn mute_channel_15_min_writes_full_override_map() {
    let (mut app, _) = app_with(vec![guild_settings()]);
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(STAFF), MuteDuration::Minutes(15)),
    );
    // Written at once (menu mutes are immediate), to the guild's scope.
    let (_, key, patch) = only_patch(&effects);
    assert_eq!(key, GuildKey::Guild(GUILD));
    let body = serde_json::to_value(&patch).expect("patch serialises");
    // Only the overrides, and all of them: the server replaces the map.
    assert_eq!(
        body.as_object()
            .map(|o| o.keys().cloned().collect::<Vec<_>>()),
        Some(vec!["channel_overrides".to_owned()])
    );
    let overrides = body["channel_overrides"].as_object().expect("a map");
    assert_eq!(overrides.len(), 4, "{overrides:?}");
    for kept in [LOBBY, GENERAL, NEWS] {
        assert_eq!(
            overrides[&kept.to_string()],
            serde_json::to_value(&guild_settings().channel_overrides[&kept]).expect("override"),
            "the override of {kept} is sent unchanged"
        );
    }
    let staff = &overrides[&STAFF.to_string()];
    assert_eq!(staff["muted"], json!(true));
    assert_eq!(staff["message_notifications"], json!(3));
    assert_eq!(staff["collapsed"], json!(false));
    assert_eq!(
        staff["mute_config"],
        json!({"end_time": "2026-11-14T18:15:00.000Z", "selected_time_window": 900_000})
    );
    // The expiry timer, and the mute is in force at once.
    timer_after(&effects, Duration::from_secs(15 * 60));
    assert!(notif_settings::is_muted(&app, STAFF));
    assert_eq!(
        notif_settings::muted_until(&app, MuteTarget::Channel(STAFF)),
        Some(MuteState {
            end_time: Some(at("2026-11-14T18:15:00.000Z"))
        })
    );

    // Unmuting writes the whole map again, the override now unmuted.
    answer(&mut app, GuildKey::Guild(GUILD));
    let effects = user(&mut app, UserAction::Unmute(MuteTarget::Channel(STAFF)));
    let (_, key, patch) = only_patch(&effects);
    assert_eq!(key, GuildKey::Guild(GUILD));
    let overrides = patch
        .channel_overrides
        .clone()
        .flatten()
        .expect("the whole map");
    assert_eq!(overrides.len(), 4);
    assert!(!overrides[&STAFF].muted);
    assert_eq!(overrides[&STAFF].mute_config, None);
    assert_eq!(
        notif_settings::muted_until(&app, MuteTarget::Channel(STAFF)),
        None
    );

    // A category is an override too.
    answer(&mut app, GuildKey::Guild(GUILD));
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Category(LOBBY), MuteDuration::Hours(3)),
    );
    let (_, _, patch) = only_patch(&effects);
    let overrides = patch.channel_overrides.flatten().expect("the whole map");
    assert!(overrides[&LOBBY].muted);
    assert!(
        overrides[&LOBBY].collapsed,
        "the rest of the override is kept"
    );
    assert_eq!(
        overrides[&LOBBY]
            .mute_config
            .map(|c| c.selected_time_window),
        Some(3 * 3_600_000)
    );
}

#[test]
fn mute_guild_writes_only_scalars() {
    let mut app = fresh();
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Guild(GUILD), MuteDuration::Hours(1)),
    );
    let (_, key, patch) = only_patch(&effects);
    assert_eq!(key, GuildKey::Guild(GUILD));
    assert_eq!(
        serde_json::to_value(&patch).expect("patch"),
        json!({
            "muted": true,
            "mute_config": {"end_time": "2026-11-14T19:00:00.000Z", "selected_time_window": 3_600_000}
        })
    );
    timer_after(&effects, Duration::from_secs(3600));
    for channel in [LOBBY, GENERAL, NEWS, HANGOUT, STAFF] {
        assert!(notif_settings::is_muted(&app, channel), "{channel}");
    }
    assert!(!notif_settings::is_muted(&app, DM));

    answer(&mut app, GuildKey::Guild(GUILD));
    let effects = user(&mut app, UserAction::Unmute(MuteTarget::Guild(GUILD)));
    let (_, _, patch) = only_patch(&effects);
    assert_eq!(
        serde_json::to_value(&patch).expect("patch"),
        json!({"muted": false, "mute_config": null})
    );
    assert!(!notif_settings::is_muted(&app, GENERAL));
}

#[test]
fn dm_mute_goes_to_me_scope() {
    let (mut app, _) = app_with(vec![guild_settings(), me_settings()]);
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Dm(DM), MuteDuration::Hours(8)),
    );
    let (_, key, patch) = only_patch(&effects);
    assert_eq!(key, GuildKey::Me);
    let overrides = patch.channel_overrides.flatten().expect("the whole map");
    // The `@me` map: the override already there and the DM's.
    assert_eq!(
        overrides.keys().copied().collect::<Vec<_>>(),
        vec![DM, ME_OVERRIDE]
    );
    assert!(overrides[&DM].muted);
    assert!(notif_settings::is_muted(&app, DM));
    // The guild's settings are untouched.
    assert_eq!(stored(&app, GuildKey::Guild(GUILD)), guild_settings());

    // A DM without settings for `@me` at all still writes to `@me`.
    let mut app = fresh();
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Dm(DM), MuteDuration::Forever),
    );
    let (_, key, patch) = only_patch(&effects);
    assert_eq!(key, GuildKey::Me);
    assert_eq!(patch.channel_overrides.flatten().map(|m| m.len()), Some(1));
    assert!(notif_settings::is_muted(&app, DM));
    assert!(!notif_settings::is_muted(&app, GENERAL));
}

#[test]
fn forever_sends_null_config() {
    let mut app = fresh();
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(GENERAL), MuteDuration::Forever),
    );
    let (_, _, patch) = only_patch(&effects);
    let body = serde_json::to_value(&patch).expect("patch");
    assert_eq!(
        body["channel_overrides"][GENERAL.to_string()]["mute_config"],
        serde_json::Value::Null
    );
    assert_eq!(
        body["channel_overrides"][GENERAL.to_string()]["muted"],
        json!(true)
    );
    // Nothing to expire.
    assert!(timers(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        notif_settings::muted_until(&app, MuteTarget::Channel(GENERAL)),
        Some(MuteState { end_time: None })
    );

    answer(&mut app, GuildKey::Guild(GUILD));
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Guild(GUILD), MuteDuration::Forever),
    );
    let (_, _, patch) = only_patch(&effects);
    assert_eq!(
        serde_json::to_value(&patch).expect("patch"),
        json!({"muted": true, "mute_config": null})
    );
    assert!(timers(&effects).is_empty());
}

#[test]
fn expiry_timer_unmutes_locally_and_writes_nothing() {
    let mut app = fresh();
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(GENERAL), MuteDuration::Minutes(15)),
    );
    let timer = timer_after(&effects, Duration::from_secs(15 * 60));
    assert!(notif_settings::is_muted(&app, GENERAL));
    // The write is answered.
    let (_, _, _) = only_patch(&effects);

    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T18:15:00.000Z")));
    let effects = app.apply(CoreEvent::Timer(timer));
    assert!(patches(&effects).is_empty(), "{effects:?}");
    assert!(!notif_settings::is_muted(&app, GENERAL));
    let over = &stored(&app, GuildKey::Guild(GUILD)).channel_overrides[&GENERAL];
    assert!(!over.muted);
    assert_eq!(over.mute_config, None);

    // The guild's own timer, from `READY`, unmutes the guild.
    let (mut app, effects) = app_with(vec![guild_settings()]);
    assert!(notif_settings::is_muted(&app, STAFF));
    let timer = timer_after(&effects, Duration::from_secs(3600));
    let effects = app.apply(CoreEvent::Timer(timer));
    assert!(patches(&effects).is_empty());
    assert!(!notif_settings::is_muted(&app, STAFF));
    assert!(!stored(&app, GuildKey::Guild(GUILD)).muted);
    // "general" stays muted by its own override (no end time).
    assert!(notif_settings::is_muted(&app, GENERAL));

    // A timer for a mute that was replaced since does nothing.
    let mut app = fresh();
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(GENERAL), MuteDuration::Minutes(15)),
    );
    let stale = timer_after(&effects, Duration::from_secs(15 * 60));
    user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(GENERAL), MuteDuration::Forever),
    );
    let effects = app.apply(CoreEvent::Timer(stale));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(notif_settings::is_muted(&app, GENERAL));
}

#[test]
fn expired_mute_dropped_on_ready() {
    // 20:00: the guild mute of the fixture ended at 19:00, the `@me` one ends tomorrow.
    let mut app = logged_in(at("2026-11-14T20:00:00.000Z"));
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready(
        vec![guild_settings(), me_settings()],
    )))));
    let guild = stored(&app, GuildKey::Guild(GUILD));
    assert!(!guild.muted);
    assert_eq!(guild.mute_config, None);
    assert_eq!(
        notif_settings::muted_until(&app, MuteTarget::Guild(GUILD)),
        None
    );
    assert!(!notif_settings::is_muted(&app, STAFF));
    // The rest of the entry is the server's.
    assert_eq!(guild.channel_overrides, guild_settings().channel_overrides);
    assert_eq!(
        guild.message_notifications,
        MessageNotifications::OnlyMentions
    );
    // Dropping it writes nothing; the live `@me` mute gets its timer (22 h).
    assert!(patches(&effects).is_empty());
    timer_after(&effects, Duration::from_secs(22 * 3600));
    assert!(
        !timers(&effects)
            .iter()
            .any(|(_, after)| *after == Duration::ZERO),
        "no timer for the expired mute"
    );
    assert_eq!(
        notif_settings::muted_until(&app, MuteTarget::Dm(ME_OVERRIDE)),
        Some(MuteState {
            end_time: Some(at("2026-11-15T18:00:00.000Z"))
        })
    );

    // An expired channel mute is dropped the same way.
    let mut settings = guild_settings();
    settings.channel_overrides.insert(
        STAFF,
        ChannelOverride {
            muted: true,
            mute_config: Some(MuteConfig {
                end_time: Some(at("2026-11-14T17:00:00.000Z")),
                selected_time_window: 900_000,
            }),
            ..ChannelOverride::default()
        },
    );
    let (app, _) = app_with(vec![settings]);
    let staff = &stored(&app, GuildKey::Guild(GUILD)).channel_overrides[&STAFF];
    assert!(!staff.muted);
    assert_eq!(staff.mute_config, None);
}

#[test]
fn inheritance_channel_category_guild() {
    let (mut app, _) = app_with(vec![guild_settings()]);
    // The fixture: guild ONLY_MENTIONS; Lobby INHERIT; general NO_MESSAGES (muted); news
    // ALL_MESSAGES; Hangout and staff without overrides.
    let level = |app: &App, channel| notif_settings::level(app, channel);
    assert_eq!(level(&app, GENERAL), MessageNotifications::NoMessages);
    assert_eq!(level(&app, NEWS), MessageNotifications::AllMessages);
    assert_eq!(level(&app, HANGOUT), MessageNotifications::OnlyMentions);
    assert_eq!(level(&app, STAFF), MessageNotifications::OnlyMentions);
    assert_eq!(level(&app, LOBBY), MessageNotifications::OnlyMentions);
    // A DM without `@me` settings: all messages.
    assert_eq!(level(&app, DM), MessageNotifications::AllMessages);

    // The category's level reaches its channels without one of their own.
    user(
        &mut app,
        UserAction::SetGuildNotifications {
            guild: GuildKey::Guild(GUILD),
            change: GuildNotifChange::Override {
                channel_id: LOBBY,
                change: OverrideChange::Level(MessageNotifications::NoMessages),
            },
        },
    );
    assert_eq!(level(&app, HANGOUT), MessageNotifications::NoMessages);
    assert_eq!(level(&app, NEWS), MessageNotifications::AllMessages);
    assert_eq!(level(&app, STAFF), MessageNotifications::OnlyMentions);
    // NULL at the guild falls back to all messages.
    user(
        &mut app,
        UserAction::SetGuildNotifications {
            guild: GuildKey::Guild(GUILD),
            change: GuildNotifChange::Level(MessageNotifications::Null),
        },
    );
    assert_eq!(level(&app, STAFF), MessageNotifications::AllMessages);

    // Mutes: the channel's own, its category's, its guild's.
    let mut settings = guild_settings();
    settings.muted = false;
    settings.mute_config = None;
    let (mut app, _) = app_with(vec![settings]);
    assert!(notif_settings::is_muted(&app, GENERAL), "its own override");
    assert!(!notif_settings::is_muted(&app, NEWS));
    assert!(!notif_settings::is_muted(&app, HANGOUT));
    user(
        &mut app,
        UserAction::Mute(MuteTarget::Category(LOBBY), MuteDuration::Forever),
    );
    assert!(notif_settings::is_muted(&app, NEWS), "its category");
    assert!(notif_settings::is_muted(&app, HANGOUT), "its category");
    assert!(notif_settings::is_muted(&app, LOBBY));
    assert!(!notif_settings::is_muted(&app, STAFF));
    // The hint is the target's own: the channel is not itself muted.
    assert_eq!(
        notif_settings::muted_until(&app, MuteTarget::Channel(NEWS)),
        None
    );
    user(
        &mut app,
        UserAction::Mute(MuteTarget::Guild(GUILD), MuteDuration::Forever),
    );
    assert!(notif_settings::is_muted(&app, STAFF), "its guild");
    // Unknown channels are not muted, whatever the guild says.
    assert!(!notif_settings::is_muted(&app, Snowflake(42)));
}

#[test]
fn event_replaces_guild_settings() {
    let mut app = fresh();
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(STAFF), MuteDuration::Forever),
    );
    let (write, _, _) = only_patch(&effects);
    assert!(notif_settings::is_muted(&app, STAFF));
    let frame: serde_json::Value = serde_json::from_str(SETTINGS_UPDATE).expect("fixture");
    let event: GatewayEvent = serde_json::from_value(frame).expect("USER_GUILD_SETTINGS_UPDATE");
    assert!(matches!(event, GatewayEvent::UserGuildSettingsUpdate(_)));
    let effects = app.apply(CoreEvent::Gateway(event));
    // The whole entry is the server's, with the write still on its way on top (#559): the
    // server's guild mute and level, the write's override map.
    let shown = stored(&app, GuildKey::Guild(GUILD));
    assert_eq!(shown.mute_config, guild_settings().mute_config);
    assert_eq!(
        shown.message_notifications,
        guild_settings().message_notifications
    );
    assert!(shown.channel_overrides[&STAFF].muted);
    assert!(patches(&effects).is_empty());
    // Its mute ends at 19:00: a timer for it.
    timer_after(&effects, Duration::from_secs(3600));
    // The write fails: the entry is the server's alone, the local staff override gone.
    app.apply(CoreEvent::EffectFailed {
        id: write,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(stored(&app, GuildKey::Guild(GUILD)), guild_settings());
    assert!(
        !stored(&app, GuildKey::Guild(GUILD))
            .channel_overrides
            .contains_key(&STAFF),
        "the local staff override is replaced"
    );

    // So does the answer to a write.
    let mut answer = guild_settings();
    answer.suppress_roles = true;
    answer.channel_overrides.clear();
    app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        answer.clone(),
    ))));
    assert_eq!(stored(&app, GuildKey::Guild(GUILD)), answer);

    // `@me` answers go to `@me`.
    app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        me_settings(),
    ))));
    assert_eq!(stored(&app, GuildKey::Me), me_settings());
}

#[test]
fn modal_changes_debounced_3s_and_merged() {
    let (mut app, _) = app_with(vec![guild_settings()]);
    let change = |change| UserAction::SetGuildNotifications {
        guild: GuildKey::Guild(GUILD),
        change,
    };
    let three = Duration::from_secs(3);

    let effects = user(
        &mut app,
        change(GuildNotifChange::Level(MessageNotifications::AllMessages)),
    );
    assert!(patches(&effects).is_empty(), "not at once: {effects:?}");
    let first = timer_after(&effects, three);
    // Shown at once.
    assert_eq!(
        stored(&app, GuildKey::Guild(GUILD)).message_notifications,
        MessageNotifications::AllMessages
    );

    let effects = user(&mut app, change(GuildNotifChange::SuppressEveryone(false)));
    assert!(patches(&effects).is_empty());
    let second = timer_after(&effects, three);
    let effects = user(&mut app, change(GuildNotifChange::MobilePush(false)));
    let third = timer_after(&effects, three);
    let effects = user(
        &mut app,
        change(GuildNotifChange::Override {
            channel_id: STAFF,
            change: OverrideChange::Add,
        }),
    );
    let fourth = timer_after(&effects, three);
    let effects = user(
        &mut app,
        change(GuildNotifChange::Override {
            channel_id: STAFF,
            change: OverrideChange::Mute(true),
        }),
    );
    let fifth = timer_after(&effects, three);
    let effects = user(&mut app, change(GuildNotifChange::Mute(false)));
    let last = timer_after(&effects, three);

    // Earlier timers were superseded: they send nothing.
    for stale in [first, second, third, fourth, fifth] {
        assert!(app.apply(CoreEvent::Timer(stale)).is_empty());
    }
    let effects = app.apply(CoreEvent::Timer(last));
    let (_, key, patch) = only_patch(&effects);
    assert_eq!(key, GuildKey::Guild(GUILD));
    let mut overrides = guild_settings().channel_overrides;
    overrides.insert(
        STAFF,
        ChannelOverride {
            muted: true,
            ..ChannelOverride::default()
        },
    );
    assert_eq!(
        patch,
        UserGuildSettingsPatch {
            message_notifications: Some(MessageNotifications::AllMessages),
            suppress_everyone: Some(false),
            mobile_push: Some(false),
            channel_overrides: Some(Some(overrides)),
            // The switch sends `{muted}` only.
            muted: Some(false),
            ..UserGuildSettingsPatch::default()
        }
    );
    // Sent once.
    assert!(app.apply(CoreEvent::Timer(last)).is_empty());

    // An immediate write takes the pending changes with it.
    answer(&mut app, GuildKey::Guild(GUILD));
    let effects = user(&mut app, change(GuildNotifChange::SuppressRoles(true)));
    let pending = timer_after(&effects, three);
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Guild(GUILD), MuteDuration::Forever),
    );
    let (_, _, patch) = only_patch(&effects);
    assert_eq!(patch.suppress_roles, Some(true));
    assert_eq!(patch.muted, Some(true));
    assert_eq!(patch.mute_config, Some(None));
    assert!(app.apply(CoreEvent::Timer(pending)).is_empty());

    // "Remove override" drops it from the map; removing the last sends `null`.
    let mut app = fresh();
    user(
        &mut app,
        UserAction::SetGuildNotifications {
            guild: GuildKey::Guild(GUILD),
            change: GuildNotifChange::Override {
                channel_id: STAFF,
                change: OverrideChange::Add,
            },
        },
    );
    let effects = user(
        &mut app,
        UserAction::SetGuildNotifications {
            guild: GuildKey::Guild(GUILD),
            change: GuildNotifChange::RemoveOverride { channel_id: STAFF },
        },
    );
    let effects = app.apply(CoreEvent::Timer(timer_after(&effects, three)));
    let (_, _, patch) = only_patch(&effects);
    assert_eq!(
        serde_json::to_value(&patch).expect("patch"),
        json!({"channel_overrides": null})
    );
}

#[test]
fn failure_reverts() {
    let (mut app, _) = app_with(vec![guild_settings()]);
    let before = stored(&app, GuildKey::Guild(GUILD));
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(STAFF), MuteDuration::Hours(1)),
    );
    let (id, _, _) = only_patch(&effects);
    assert!(notif_settings::is_muted(&app, STAFF));
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert!(patches(&effects).is_empty());
    assert_eq!(stored(&app, GuildKey::Guild(GUILD)), before);
    // Still muted by the guild, not by its own override any more.
    assert_eq!(
        notif_settings::muted_until(&app, MuteTarget::Channel(STAFF)),
        None
    );

    // A failed debounced write reverts too; a change still pending stays shown.
    let effects = user(
        &mut app,
        UserAction::SetGuildNotifications {
            guild: GuildKey::Guild(GUILD),
            change: GuildNotifChange::SuppressRoles(true),
        },
    );
    let effects = app.apply(CoreEvent::Timer(timer_after(
        &effects,
        Duration::from_secs(3),
    )));
    let (id, _, _) = only_patch(&effects);
    user(
        &mut app,
        UserAction::SetGuildNotifications {
            guild: GuildKey::Guild(GUILD),
            change: GuildNotifChange::MobilePush(false),
        },
    );
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    let now = stored(&app, GuildKey::Guild(GUILD));
    assert!(!now.suppress_roles, "the failed change is reverted");
    assert!(!now.mobile_push, "the pending change is kept");

    // Someone else's failure changes nothing.
    let snapshot = app.notif_settings.clone();
    app.apply(CoreEvent::EffectFailed {
        id: EffectId(9_999_999),
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(app.notif_settings, snapshot);
}

/// #559: with a write of a scope on its way and the next one waiting for its answer, that
/// answer does not hide the second's change; the second goes then, and its answer confirms
/// it. A failure of a later write then goes back to the last answer.
#[test]
fn the_answer_to_one_write_keeps_the_next_write_shown() {
    let (mut app, _) = app_with(vec![guild_settings()]);
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Guild(GUILD), MuteDuration::Hours(1)),
    );
    let (_, _, first_patch) = only_patch(&effects);
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(STAFF), MuteDuration::Hours(1)),
    );
    assert!(patches(&effects).is_empty(), "the second write waits");
    assert!(stored(&app, GuildKey::Guild(GUILD)).muted);
    assert!(stored(&app, GuildKey::Guild(GUILD)).channel_overrides[&STAFF].muted);

    // The server's answer to the first write: the guild muted, STAFF not yet.
    let mut server = guild_settings();
    server_apply(&mut server, &first_patch);
    let effects = app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        server.clone(),
    ))));
    let (_, _, second_patch) = only_patch(&effects);
    let shown = stored(&app, GuildKey::Guild(GUILD));
    assert!(shown.muted);
    assert!(
        shown.channel_overrides[&STAFF].muted,
        "the second write's change stays shown"
    );

    // Its own answer confirms it.
    server_apply(&mut server, &second_patch);
    app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        server.clone(),
    ))));
    assert_eq!(stored(&app, GuildKey::Guild(GUILD)), server);

    // A failure of a later write goes back to the last answer.
    let effects = user(&mut app, UserAction::Unmute(MuteTarget::Guild(GUILD)));
    let (third, _, _) = only_patch(&effects);
    assert!(!stored(&app, GuildKey::Guild(GUILD)).muted);
    app.apply(CoreEvent::EffectFailed {
        id: third,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(stored(&app, GuildKey::Guild(GUILD)), server);
}

/// A channel unmuted, then its category muted at once (the read-aloud e2e flake of CI run
/// 638): the second write waits for the answer to the first, so the server applies them in
/// the order they were made. Sent together, the server could apply the category's mute
/// first and the channel's unmute, whose override map has no category mute, after it: the
/// category ended unmuted on the server and here.
#[test]
fn a_write_waits_for_the_answer_to_the_last_one_of_its_scope() {
    let (mut app, _) = app_with(vec![guild_settings()]);
    let mut server = guild_settings();
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(GENERAL), MuteDuration::Forever),
    );
    let (_, _, mute_channel) = only_patch(&effects);
    server_apply(&mut server, &mute_channel);
    app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        server.clone(),
    ))));

    let effects = user(&mut app, UserAction::Unmute(MuteTarget::Channel(GENERAL)));
    let (_, _, unmute_channel) = only_patch(&effects);
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Category(LOBBY), MuteDuration::Forever),
    );
    assert!(
        patches(&effects).is_empty(),
        "the category's mute waits for the answer to the unmute: {effects:?}"
    );
    assert!(notif_settings::muted_until(&app, MuteTarget::Category(LOBBY)).is_some());
    assert!(notif_settings::muted_until(&app, MuteTarget::Channel(GENERAL)).is_none());

    // The unmute is answered: the category's mute goes, and stays shown meanwhile.
    server_apply(&mut server, &unmute_channel);
    let effects = app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        server.clone(),
    ))));
    assert!(notif_settings::muted_until(&app, MuteTarget::Category(LOBBY)).is_some());
    let (_, key, mute_category) = only_patch(&effects);
    assert_eq!(key, GuildKey::Guild(GUILD));
    let overrides = mute_category
        .channel_overrides
        .clone()
        .flatten()
        .expect("the whole override map");
    assert!(overrides[&LOBBY].muted);
    assert!(!overrides[&GENERAL].muted);

    // Its answer confirms both.
    server_apply(&mut server, &mute_category);
    app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        server.clone(),
    ))));
    assert_eq!(stored(&app, GuildKey::Guild(GUILD)), server);
    assert!(notif_settings::muted_until(&app, MuteTarget::Category(LOBBY)).is_some());
}

/// Writes made while one is on its way go together after its answer, the later on top; a
/// failure of the one on its way does not lose them.
#[test]
fn the_writes_waiting_go_together_also_after_a_failure() {
    let (mut app, _) = app_with(vec![guild_settings()]);
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(STAFF), MuteDuration::Forever),
    );
    let (first, _, _) = only_patch(&effects);
    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Category(LOBBY), MuteDuration::Forever),
    );
    assert!(patches(&effects).is_empty());
    let effects = user(&mut app, UserAction::Unmute(MuteTarget::Guild(GUILD)));
    assert!(patches(&effects).is_empty());

    let effects = app.apply(CoreEvent::EffectFailed {
        id: first,
        error: CoreError::Network("offline".to_owned()),
    });
    let (_, _, together) = only_patch(&effects);
    assert_eq!(together.muted, Some(false));
    let overrides = together
        .channel_overrides
        .clone()
        .flatten()
        .expect("the whole override map");
    assert!(overrides[&LOBBY].muted);
    // The map was made with the first write shown, as the user saw it.
    assert!(overrides[&STAFF].muted);
    let shown = stored(&app, GuildKey::Guild(GUILD));
    assert!(!shown.muted);
    assert!(shown.channel_overrides[&LOBBY].muted);
}

/// The gateway's echo of a write can come after the answer to the next one: it is older
/// (a lower `version`) than what the store has and is dropped, instead of undoing the next
/// write until its own echo comes.
#[test]
fn an_older_echo_does_not_undo_a_newer_answer() {
    let (mut app, _) = app_with(vec![guild_settings()]);
    let mut server = guild_settings();
    let effects = user(&mut app, UserAction::Unmute(MuteTarget::Channel(GENERAL)));
    let (_, _, unmute_channel) = only_patch(&effects);
    server_apply(&mut server, &unmute_channel);
    let echo_of_unmute = server.clone();
    let effects = app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        server.clone(),
    ))));
    assert!(patches(&effects).is_empty());

    let effects = user(
        &mut app,
        UserAction::Mute(MuteTarget::Category(LOBBY), MuteDuration::Forever),
    );
    let (_, _, mute_category) = only_patch(&effects);
    server_apply(&mut server, &mute_category);
    app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        server.clone(),
    ))));
    assert!(notif_settings::muted_until(&app, MuteTarget::Category(LOBBY)).is_some());

    // The unmute's echo, late.
    app.apply(CoreEvent::Gateway(GatewayEvent::UserGuildSettingsUpdate(
        echo_of_unmute,
    )));
    assert!(
        notif_settings::muted_until(&app, MuteTarget::Category(LOBBY)).is_some(),
        "the late echo of the unmute undid the category's mute"
    );
    assert_eq!(stored(&app, GuildKey::Guild(GUILD)), server);

    // The mute's own echo, and a newer write from another device, are taken.
    app.apply(CoreEvent::Gateway(GatewayEvent::UserGuildSettingsUpdate(
        server.clone(),
    )));
    assert_eq!(stored(&app, GuildKey::Guild(GUILD)), server);
    server.suppress_roles = true;
    server.version = server.version.map(|version| version + 1);
    app.apply(CoreEvent::Gateway(GatewayEvent::UserGuildSettingsUpdate(
        server.clone(),
    )));
    assert_eq!(stored(&app, GuildKey::Guild(GUILD)), server);
}

#[test]
fn mute_item_durations_and_unmute_hint() {
    let (mut app, _) = app_with(vec![guild_settings()]);
    let target = MuteTarget::Channel(STAFF);
    let item = menus::mute::item(&app, target, "Mute channel");
    assert_eq!(item.label, "Mute channel");
    assert_eq!(item.hint, None);
    let MenuItemKind::Submenu { items, on_press } = &item.kind else {
        panic!("a submenu: {item:?}");
    };
    assert_eq!(
        items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
        [
            "For 15 minutes",
            "For 30 minutes",
            "For 1 hour",
            "For 3 hours",
            "For 4 hours",
            "For 8 hours",
            "For 24 hours",
            "For 3 days",
            "Until I turn it back on",
        ]
    );
    for (row, duration) in items.iter().zip(MuteDuration::ALL) {
        assert_eq!(
            level_of(row),
            format!(
                "{:?}",
                MenuItemKind::Action(UserAction::Mute(target, duration))
            )
        );
    }
    // Clicking the row itself mutes until turned back on.
    assert_eq!(
        format!("{on_press:?}"),
        format!(
            "{:?}",
            Some(UserAction::Mute(target, MuteDuration::Forever))
        )
    );

    // Muted for a while: one "Unmute …" row with the end in its hint.
    user(
        &mut app,
        UserAction::Mute(target, MuteDuration::Minutes(15)),
    );
    let item = menus::mute::item(&app, target, "Mute channel");
    assert_eq!(item.label, "Unmute channel");
    assert_eq!(
        item.hint.as_deref(),
        Some("Muted until 11/14/2026, 6:15 PM")
    );
    assert_eq!(
        level_of(&item),
        format!("{:?}", MenuItemKind::Action(UserAction::Unmute(target)))
    );
    // Until turned back on: "Muted".
    let item = menus::mute::item(&app, MuteTarget::Channel(GENERAL), "Mute channel");
    assert_eq!(item.label, "Unmute channel");
    assert_eq!(item.hint.as_deref(), Some("Muted"));
    // The guild (muted until 19:00 by the fixture), a category, a DM.
    let item = menus::mute::item(&app, MuteTarget::Guild(GUILD), "Mute community");
    assert_eq!(item.label, "Unmute community");
    assert_eq!(
        item.hint.as_deref(),
        Some("Muted until 11/14/2026, 7:00 PM")
    );
    let item = menus::mute::item(&app, MuteTarget::Category(LOBBY), "Mute category");
    assert_eq!(item.label, "Mute category");
    user(
        &mut app,
        UserAction::Mute(MuteTarget::Dm(DM), MuteDuration::Hours(24)),
    );
    let item = menus::mute::item(&app, MuteTarget::Dm(DM), "Mute @ada");
    assert_eq!(item.label, "Unmute @ada");
    assert_eq!(
        item.hint.as_deref(),
        Some("Muted until 11/15/2026, 6:00 PM")
    );
    // Midnight and noon on a 12-hour clock.
    user(&mut app, UserAction::Unmute(MuteTarget::Dm(DM)));
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T11:30:00.000Z")));
    user(
        &mut app,
        UserAction::Mute(MuteTarget::Dm(DM), MuteDuration::Minutes(30)),
    );
    let item = menus::mute::item(&app, MuteTarget::Dm(DM), "Mute @ada");
    assert_eq!(
        item.hint.as_deref(),
        Some("Muted until 11/14/2026, 12:00 PM")
    );
}

#[test]
fn guild_settings_modal_rows() {
    let (mut app, _) = app_with(vec![guild_settings()]);
    let model = notif_settings::guild_settings_modal(&app, GUILD).expect("a known guild");
    assert_eq!(model.title, "Notification settings");
    assert_eq!(model.mute.label, "Mute Forked");
    assert_eq!(
        model.mute.description.as_deref(),
        Some("Muting a community hides its unread badge and prevents notifications from appearing")
    );
    assert!(model.mute.checked);
    assert_eq!(model.level_title, "Community notification settings");
    assert_eq!(
        model
            .levels
            .iter()
            .map(|l| (l.label.as_str(), l.level, l.selected))
            .collect::<Vec<_>>(),
        [
            ("All messages", MessageNotifications::AllMessages, false),
            ("Only mentions", MessageNotifications::OnlyMentions, true),
            ("Nothing", MessageNotifications::NoMessages, false),
        ]
    );
    assert_eq!(
        model.suppress_everyone.label,
        "Suppress @everyone and @here"
    );
    assert!(model.suppress_everyone.checked);
    assert_eq!(model.suppress_roles.label, "Suppress all role mentions");
    assert!(!model.suppress_roles.checked);
    assert_eq!(model.mobile_push.label, "Mobile push notifications");
    assert!(model.mobile_push.checked);
    assert_eq!(model.overrides_title, "Notification overrides");
    assert_eq!(model.picker_placeholder, "Select a channel or category");
    assert_eq!(
        model.columns,
        ["Channel or category", "All", "Mentions", "Nothing", "Mute"]
    );
    assert_eq!(model.remove_label, "Remove override");
    // The picker: categories, then the other channels.
    assert_eq!(
        model
            .picker
            .iter()
            .map(|o| (o.channel_id, o.is_category))
            .collect::<Vec<_>>()
            .first(),
        Some(&(LOBBY, true))
    );
    assert!(model.picker.iter().any(|o| o.channel_id == STAFF));
    let general = model
        .picker
        .iter()
        .find(|o| o.channel_id == GENERAL)
        .expect("general in the picker");
    assert_eq!(general.category_name.as_deref(), Some("Lobby"));

    // The overrides, as the channel list sorts them, with the resolved columns.
    let rows: Vec<_> = model
        .overrides
        .iter()
        .map(|row| (row.channel_id, row.checked, row.muted))
        .collect();
    assert_eq!(
        rows,
        [
            // Lobby: INHERIT shows the guild's ONLY_MENTIONS.
            (LOBBY, [false, true, false], false),
            (GENERAL, [false, false, true], true),
            (NEWS, [true, false, false], false),
        ]
    );
    assert_eq!(model.overrides[0].category, None);
    assert!(model.overrides[0].is_category);
    assert_eq!(model.overrides[1].category.as_deref(), Some("Lobby"));
    assert_eq!(model.overrides[1].name, "general");

    // An uncategorised channel says so.
    user(
        &mut app,
        UserAction::SetGuildNotifications {
            guild: GuildKey::Guild(GUILD),
            change: GuildNotifChange::Override {
                channel_id: STAFF,
                change: OverrideChange::Add,
            },
        },
    );
    let model = notif_settings::guild_settings_modal(&app, GUILD).expect("a known guild");
    let staff = model
        .overrides
        .iter()
        .find(|row| row.channel_id == STAFF)
        .expect("the new override");
    assert_eq!(staff.category.as_deref(), Some("No category"));
    assert_eq!(staff.level, MessageNotifications::Inherit);
    assert!(notif_settings::guild_settings_modal(&app, Snowflake(42)).is_none());
}

/// A store at [`noon_ish`] whose `READY` guild was changed by `edit` first.
fn app_with_guild(
    settings: Vec<UserGuildSettings>,
    edit: impl FnOnce(&mut fluxer_proto::GuildReadyData),
) -> App {
    let mut app = logged_in(noon_ish());
    let mut ready = ready(settings);
    edit(&mut ready.guilds[0]);
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn set_default(guild: &mut fluxer_proto::GuildReadyData, level: MessageNotifications) {
    guild
        .properties
        .as_mut()
        .expect("guild properties")
        .default_message_notifications = level;
}

fn selected_level(app: &App) -> MessageNotifications {
    notif_settings::guild_settings_modal(app, GUILD)
        .expect("a known guild")
        .levels
        .iter()
        .find(|option| option.selected)
        .expect("a selected level")
        .level
}

/// #558: without a level of its own (none, INHERIT or NULL) a guild channel follows the
/// guild's effective default (`getGuildMessageNotifications` →
/// `Guild.effectiveMessageNotifications`): `default_message_notifications`, or only
/// mentions in a large guild. DMs keep all messages.
#[test]
fn guild_default_is_the_fallback_level() {
    let only = MessageNotifications::OnlyMentions;
    let all = MessageNotifications::AllMessages;

    // No settings at all, the guild defaults to only mentions.
    let app = app_with_guild(Vec::new(), |guild| set_default(guild, only));
    assert_eq!(notif_settings::level(&app, STAFF), only);
    assert_eq!(notif_settings::level(&app, GENERAL), only);
    assert_eq!(notif_settings::level(&app, LOBBY), only);
    assert_eq!(notif_settings::level(&app, DM), all);
    assert_eq!(selected_level(&app), only);

    // The guild level INHERIT or NULL falls back the same way; an explicit one wins.
    for (stored, expected) in [
        (MessageNotifications::Inherit, only),
        (MessageNotifications::Null, only),
        (all, all),
        (
            MessageNotifications::NoMessages,
            MessageNotifications::NoMessages,
        ),
    ] {
        let mut settings = guild_settings();
        settings.message_notifications = stored;
        let app = app_with_guild(vec![settings], |guild| set_default(guild, only));
        assert_eq!(notif_settings::level(&app, STAFF), expected, "{stored:?}");
        assert_eq!(selected_level(&app), expected, "{stored:?}");
        // The fixture's NEWS override (all messages) is its own.
        assert_eq!(notif_settings::level(&app, NEWS), all);
        // Lobby's INHERIT override shows the resolved guild level in the modal.
        let model = notif_settings::guild_settings_modal(&app, GUILD).expect("a known guild");
        let lobby = model
            .overrides
            .iter()
            .find(|row| row.channel_id == LOBBY)
            .expect("Lobby's override");
        assert_eq!(
            lobby.checked,
            [
                expected == all,
                expected == only,
                expected == MessageNotifications::NoMessages
            ],
            "{stored:?}"
        );
    }

    // A large guild: more than 250 members, or one of the override features.
    let app = app_with_guild(Vec::new(), |guild| guild.member_count = 251);
    assert_eq!(notif_settings::level(&app, STAFF), only);
    assert_eq!(selected_level(&app), only);
    let app = app_with_guild(Vec::new(), |guild| guild.member_count = 250);
    assert_eq!(notif_settings::level(&app, STAFF), all);
    for feature in ["LARGE_GUILD_OVERRIDE", "VERY_LARGE_GUILD"] {
        let app = app_with_guild(Vec::new(), |guild| {
            guild
                .properties
                .as_mut()
                .expect("guild properties")
                .features
                .push(feature.to_owned());
        });
        assert_eq!(notif_settings::level(&app, STAFF), only, "{feature}");
    }
}

/// One step of [`writes_and_events_converge_to_server_state`].
#[derive(Clone, Debug)]
enum Step {
    Mute(usize, usize),
    Unmute(usize),
    Change(usize),
    /// Fire every debounce timer that is due.
    Flush,
    /// The server answers the oldest write.
    Answer,
    /// The server sends `USER_GUILD_SETTINGS_UPDATE` for a scope.
    Event(bool),
}

fn targets() -> [MuteTarget; 5] {
    [
        MuteTarget::Guild(GUILD),
        MuteTarget::Category(LOBBY),
        MuteTarget::Channel(GENERAL),
        MuteTarget::Channel(STAFF),
        MuteTarget::Dm(DM),
    ]
}

fn changes() -> Vec<UserAction> {
    let guild = |change| UserAction::SetGuildNotifications {
        guild: GuildKey::Guild(GUILD),
        change,
    };
    vec![
        guild(GuildNotifChange::Level(MessageNotifications::NoMessages)),
        guild(GuildNotifChange::Level(MessageNotifications::AllMessages)),
        guild(GuildNotifChange::SuppressEveryone(true)),
        guild(GuildNotifChange::SuppressRoles(true)),
        guild(GuildNotifChange::MobilePush(false)),
        guild(GuildNotifChange::Mute(true)),
        guild(GuildNotifChange::Mute(false)),
        guild(GuildNotifChange::Override {
            channel_id: NEWS,
            change: OverrideChange::Add,
        }),
        guild(GuildNotifChange::Override {
            channel_id: STAFF,
            change: OverrideChange::Level(MessageNotifications::OnlyMentions),
        }),
        guild(GuildNotifChange::Override {
            channel_id: LOBBY,
            change: OverrideChange::Mute(true),
        }),
        guild(GuildNotifChange::RemoveOverride {
            channel_id: GENERAL,
        }),
        UserAction::SetGuildNotifications {
            guild: GuildKey::Me,
            change: GuildNotifChange::Override {
                channel_id: DM,
                change: OverrideChange::Mute(true),
            },
        },
    ]
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0..5usize, 0..9usize).prop_map(|(t, d)| Step::Mute(t, d)),
        (0..5usize).prop_map(Step::Unmute),
        (0..12usize).prop_map(Step::Change),
        Just(Step::Flush),
        Just(Step::Answer),
        any::<bool>().prop_map(Step::Event),
    ]
}

/// The server's side of `PATCH /users/@me/guilds/{id}/settings`
/// (`UserAccountSettingsService.ts:300-375`): scalars are partial, the overrides map is
/// replaced whole (`null` clears it).
fn server_apply(settings: &mut UserGuildSettings, patch: &UserGuildSettingsPatch) {
    if let Some(level) = patch.message_notifications {
        settings.message_notifications = level;
    }
    if let Some(muted) = patch.muted {
        settings.muted = muted;
    }
    if let Some(config) = patch.mute_config {
        settings.mute_config = config;
    }
    if let Some(push) = patch.mobile_push {
        settings.mobile_push = push;
    }
    if let Some(value) = patch.suppress_everyone {
        settings.suppress_everyone = value;
    }
    if let Some(value) = patch.suppress_roles {
        settings.suppress_roles = value;
    }
    if let Some(value) = patch.hide_muted_channels {
        settings.hide_muted_channels = value;
    }
    if let Some(overrides) = &patch.channel_overrides {
        settings.channel_overrides = overrides.clone().unwrap_or_default();
    }
    settings.version = Some(settings.version.unwrap_or(0) + 1);
}

/// Runs `steps`, then lets every write finish, and returns the store and the server.
fn converge(steps: &[Step]) -> (App, BTreeMap<GuildKey, UserGuildSettings>) {
    let mut server: BTreeMap<GuildKey, UserGuildSettings> = BTreeMap::new();
    server.insert(GuildKey::Guild(GUILD), guild_settings());
    // `@me` (`guild_id: null`), with the defaults.
    server.insert(GuildKey::Me, UserGuildSettings::default());
    // Clear the fixture's timed guild mute so that no expiry falls inside the run.
    if let Some(guild) = server.get_mut(&GuildKey::Guild(GUILD)) {
        guild.mute_config = None;
    }
    let (mut app, _) = app_with(server.values().cloned().collect());
    let mut debounce: Vec<TimerId> = Vec::new();
    let mut in_flight: Vec<(GuildKey, UserGuildSettingsPatch)> = Vec::new();
    let absorb = |effects: Vec<Effect>,
                  debounce: &mut Vec<TimerId>,
                  in_flight: &mut Vec<(GuildKey, UserGuildSettingsPatch)>| {
        for effect in effects {
            match effect {
                Effect::Schedule { id, after } if after == Duration::from_secs(3) => {
                    debounce.push(id);
                }
                Effect::Api {
                    req: ApiRequest::PatchUserGuildSettings { guild, patch },
                    ..
                } => in_flight.push((guild, *patch)),
                _ => {}
            }
        }
    };
    let answer = |app: &mut App,
                  server: &mut BTreeMap<GuildKey, UserGuildSettings>,
                  (key, patch): (GuildKey, UserGuildSettingsPatch)|
     -> Vec<Effect> {
        let settings = server.entry(key).or_default();
        server_apply(settings, &patch);
        app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
            settings.clone(),
        ))))
    };
    let all_targets = targets();
    let all_changes = changes();
    for step in steps {
        let effects = match step {
            Step::Mute(t, d) => user(
                &mut app,
                UserAction::Mute(all_targets[*t], MuteDuration::ALL[*d]),
            ),
            Step::Unmute(t) => user(&mut app, UserAction::Unmute(all_targets[*t])),
            Step::Change(c) => user(&mut app, all_changes[*c].clone()),
            Step::Flush => {
                let mut out = Vec::new();
                for id in std::mem::take(&mut debounce) {
                    out.extend(app.apply(CoreEvent::Timer(id)));
                }
                out
            }
            Step::Answer => {
                if in_flight.is_empty() {
                    Vec::new()
                } else {
                    let write = in_flight.remove(0);
                    answer(&mut app, &mut server, write)
                }
            }
            Step::Event(me) => {
                let key = if *me {
                    GuildKey::Me
                } else {
                    GuildKey::Guild(GUILD)
                };
                let settings = server.get(&key).cloned().unwrap_or_default();
                app.apply(CoreEvent::Gateway(GatewayEvent::UserGuildSettingsUpdate(
                    settings,
                )))
            }
        };
        absorb(effects, &mut debounce, &mut in_flight);
    }
    // Let everything finish: the debounced writes go out and every write is answered.
    while !debounce.is_empty() || !in_flight.is_empty() {
        let mut effects = Vec::new();
        for id in std::mem::take(&mut debounce) {
            effects.extend(app.apply(CoreEvent::Timer(id)));
        }
        while !in_flight.is_empty() {
            let write = in_flight.remove(0);
            effects.extend(answer(&mut app, &mut server, write));
        }
        absorb(effects, &mut debounce, &mut in_flight);
    }
    (app, server)
}

#[test]
fn converge_example() {
    let (app, server) = converge(&[
        Step::Mute(2, 0),
        Step::Change(2),
        Step::Mute(4, 8),
        Step::Change(9),
        Step::Answer,
        Step::Event(false),
        Step::Flush,
    ]);
    let local: HashMap<_, _> = app.notif_settings.by_guild.clone();
    for (key, settings) in &server {
        assert_eq!(local.get(key), Some(settings), "{key:?}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn writes_and_events_converge_to_server_state(steps in prop::collection::vec(step(), 0..24)) {
        let (app, server) = converge(&steps);
        for (key, settings) in &server {
            prop_assert_eq!(app.notif_settings.by_guild.get(key), Some(settings), "{:?}", key);
        }
    }
}
