//! The quick switcher (Daily use plan, Task 19; spec §3.7, §6.2 "Quick switcher"): the
//! default sections from the recent visits, the mentions and the unread channels of the
//! current guild; the prefixes and their headers; the per-category limits; the original's
//! scoring (`SearchTextMatching.ts:41-47`, `ForwardDestinationSearch.ts`), the listing
//! scores (`QuickSwitcherResultGenerators.ts:84-90,410-416`) and the diacritics fold; the
//! wraparound; the "Go to message" link; Enter selects and the visit is recorded and
//! persisted (`SelectedChannel.ts`).

use flaxative_core::switcher::{
    NO_MATCHES, NO_MATCHES_HINT, PLACEHOLDER, SwitcherModel, SwitcherRowKind, score_search_term,
    switcher,
};
use flaxative_core::{
    ApiResult, App, Auth, ChannelVisit, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp,
    PersistResult, SwitcherAction, UserAction,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SETTINGS_UPDATE: &str =
    include_str!("../../../fixtures/gateway/user_guild_settings_update.json");

/// Ada, a friend with a DM.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The guild of the `READY` fixture, "Forked".
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// In its category "Lobby": "general", "news" and the voice channel "Hangout".
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// "staff", outside any category.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The DM with Ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// A second guild, "Gaming", with the text channel "lfg" and the voice channel "Party".
const GAMING: Snowflake = Snowflake(1_554_245_914_976_059_400);
const LFG: Snowflake = Snowflake(1_554_245_931_000_000_001);
const PARTY: Snowflake = Snowflake(1_554_245_931_000_000_002);
/// A group DM named "Café crew".
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_800);
/// Newer than every message of the fixtures.
const NEW: u64 = 1_554_260_000_000_000_000;

/// The extra text channels `chan-0` … `chan-7` of [`GUILD`].
fn chan(index: u64) -> Snowflake {
    Snowflake(1_554_245_930_000_000_000 + index)
}

/// The `READY` fixture with every channel read, plus a second guild, eight more channels in
/// the first, a group DM and a few users; `edit` changes it further.
fn ready_with(edit: impl FnOnce(&mut Value)) -> Value {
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
    let template = d["guilds"][0]["channels"][1].clone();
    let channel = |id: Snowflake, guild: Snowflake, name: &str, kind: u8, position: u64| {
        let mut channel = template.clone();
        channel["id"] = json!(id.to_string());
        channel["guild_id"] = json!(guild.to_string());
        channel["name"] = json!(name);
        channel["type"] = json!(kind);
        channel["position"] = json!(position);
        channel["parent_id"] = Value::Null;
        channel["topic"] = Value::Null;
        channel
    };
    if let Some(channels) = d["guilds"][0]["channels"].as_array_mut() {
        for index in 0..8 {
            channels.push(channel(
                chan(index),
                GUILD,
                &format!("chan-{index}"),
                0,
                10 + index,
            ));
        }
    }
    let mut gaming = d["guilds"][0].clone();
    gaming["id"] = json!(GAMING.to_string());
    gaming["properties"]["id"] = json!(GAMING.to_string());
    gaming["properties"]["name"] = json!("Gaming");
    gaming["channels"] = json!([
        channel(LFG, GAMING, "lfg", 0, 0),
        channel(PARTY, GAMING, "Party", 2, 1),
    ]);
    if let Some(roles) = gaming["roles"].as_array_mut() {
        for role in roles {
            if role["id"] == json!(GUILD.to_string()) {
                role["id"] = json!(GAMING.to_string());
            }
        }
    }
    if let Some(guilds) = d["guilds"].as_array_mut() {
        guilds.push(gaming);
    }
    let mut group = d["private_channels"][0].clone();
    group["id"] = json!(GROUP.to_string());
    group["type"] = json!(3);
    group["name"] = json!("Café crew");
    if let Some(private) = d["private_channels"].as_array_mut() {
        private.push(group);
    }
    let user_template = d["users"][0].clone();
    if let Some(users) = d["users"].as_array_mut() {
        let mut zoe = user_template.clone();
        zoe["id"] = json!("1554240000000000020");
        zoe["username"] = json!("zbeta");
        zoe["global_name"] = json!("Zoë");
        users.push(zoe);
        for index in 0..8 {
            let mut user = user_template.clone();
            user["id"] = json!((1_554_240_000_000_000_100_u64 + index).to_string());
            user["username"] = json!(format!("tester{index}"));
            user["global_name"] = Value::Null;
            users.push(user);
        }
    }
    edit(&mut d);
    d
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("typed dispatch"))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn log_in(app: &mut App, ready: Value) {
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
}

fn local_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(19), "status-token-fixture".to_owned())
}

fn load(app: &mut App, settings: LocalSettings) {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
}

/// Settings loaded (nothing stored), logged in, `READY` received.
fn app_with(ready: Value) -> App {
    let mut app = new_app();
    load(&mut app, local_settings());
    log_in(&mut app, ready);
    app
}

fn app() -> App {
    app_with(ready_with(|_| {}))
}

fn act(app: &mut App, action: SwitcherAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Switcher(action)))
}

fn open_with(app: &mut App, query: &str) -> SwitcherModel {
    act(app, SwitcherAction::Open);
    act(app, SwitcherAction::Edit(query.to_owned()));
    switcher(app)
}

fn select(app: &mut App, guild: Option<Snowflake>, channel: Option<Snowflake>) {
    app.apply(CoreEvent::User(UserAction::SelectGuild(guild)));
    if let Some(channel) = channel {
        app.apply(CoreEvent::User(UserAction::SelectChannel(channel)));
    }
}

fn headers(model: &SwitcherModel) -> Vec<Option<String>> {
    model
        .sections
        .iter()
        .map(|section| section.header.clone())
        .collect()
}

fn titles(model: &SwitcherModel) -> Vec<String> {
    model
        .sections
        .iter()
        .flat_map(|section| section.rows.iter().map(|row| row.title.clone()))
        .collect()
}

fn section_titles(model: &SwitcherModel, header: &str) -> Vec<String> {
    model
        .sections
        .iter()
        .find(|section| section.header.as_deref() == Some(header))
        .map(|section| section.rows.iter().map(|row| row.title.clone()).collect())
        .unwrap_or_default()
}

fn channel_of(kind: &SwitcherRowKind) -> Option<Snowflake> {
    match kind {
        SwitcherRowKind::TextChannel { channel_id, .. }
        | SwitcherRowKind::VoiceChannel { channel_id, .. }
        | SwitcherRowKind::GroupDm { channel_id } => Some(*channel_id),
        SwitcherRowKind::User { dm_channel_id, .. } => *dm_channel_id,
        _ => None,
    }
}

fn settings_update(fields: Value) -> Value {
    let frame: Value = serde_json::from_str(SETTINGS_UPDATE).expect("settings fixture");
    let mut d = frame["d"].clone();
    d["guild_id"] = json!(GUILD.to_string());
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

/// Sets the last message of `channel` in a `READY` being built: unread, never read.
fn unread_in(d: &mut Value, channel: Snowflake) {
    for list in ["/guilds/0/channels", "/private_channels"] {
        for entry in d
            .pointer_mut(list)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if entry["id"] == json!(channel.to_string()) {
                entry["last_message_id"] = json!(NEW.to_string());
            }
        }
    }
}

#[test]
fn empty_query_sections_and_caps() {
    // Nothing but visits: up to seven previous channels.
    let mut app = app();
    select(&mut app, Some(GUILD), None);
    for index in 0..8 {
        app.apply(CoreEvent::User(UserAction::SelectChannel(chan(index))));
    }
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    let model = open_with(&mut app, "");
    assert_eq!(model.placeholder, PLACEHOLDER);
    assert_eq!(model.mode_header, None);
    assert_eq!(headers(&model), vec![Some("Previous channels".to_owned())]);
    assert_eq!(
        titles(&model),
        (1..8)
            .rev()
            .map(|i| format!("chan-{i}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(model.selected, Some(0));
    assert_eq!(model.empty, None);

    // With a mention elsewhere: three previous channels, then "Mentions".
    let mut app = app_with(ready_with(|d| {
        unread_in(d, STAFF);
        d["read_states"] = json!([{
            "id": STAFF.to_string(),
            "mention_count": 1,
            "last_message_id": null,
            "last_pin_timestamp": null
        }]);
    }));
    select(&mut app, Some(GUILD), None);
    for index in 0..8 {
        app.apply(CoreEvent::User(UserAction::SelectChannel(chan(index))));
    }
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    let model = open_with(&mut app, "");
    assert_eq!(
        headers(&model),
        vec![
            Some("Previous channels".to_owned()),
            Some("Mentions".to_owned())
        ]
    );
    assert_eq!(
        section_titles(&model, "Previous channels"),
        vec!["chan-7", "chan-6", "chan-5"]
    );
    assert_eq!(section_titles(&model, "Mentions"), vec!["staff"]);
    let staff = &model.sections[1].rows[0];
    assert_eq!(staff.mentions, 1);
    assert!(staff.unread);
    assert_eq!(staff.meta.as_deref(), Some("Forked"));
}

#[test]
fn previous_excludes_current_and_dedups() {
    let mut app = app_with(ready_with(|d| {
        unread_in(d, STAFF);
        d["read_states"] = json!([{
            "id": STAFF.to_string(),
            "mention_count": 1,
            "last_message_id": null,
            "last_pin_timestamp": null
        }]);
    }));
    select(&mut app, Some(GUILD), Some(STAFF));
    for channel in [GENERAL, NEWS, GENERAL, HANGOUT] {
        app.apply(CoreEvent::User(UserAction::SelectChannel(channel)));
    }
    let model = open_with(&mut app, "");
    // Hangout is the current channel; general is listed once; staff, among the three first
    // previous channels, is not repeated under "Mentions" (which is then empty).
    assert_eq!(headers(&model), vec![Some("Previous channels".to_owned())]);
    let previous: Vec<Option<Snowflake>> = model.sections[0]
        .rows
        .iter()
        .map(|row| channel_of(&row.kind))
        .collect();
    assert_eq!(previous, vec![Some(GENERAL), Some(NEWS), Some(STAFF)]);
    assert_eq!(model.sections[0].rows[0].subtitle.as_deref(), Some("Lobby"));
    // The store keeps one visit per channel, newest first.
    let visits: Vec<Snowflake> = app
        .switcher
        .recent_visits
        .iter()
        .map(|visit| visit.channel_id)
        .collect();
    assert_eq!(visits, vec![HANGOUT, GENERAL, NEWS, STAFF]);
}

#[test]
fn previous_survives_restart() {
    let mut settings = local_settings();
    settings.navigation.recent_visits = vec![
        ChannelVisit {
            channel_id: NEWS,
            guild_id: Some(GUILD),
            ts: 2_000,
        },
        ChannelVisit {
            channel_id: DM,
            guild_id: None,
            ts: 1_000,
        },
    ];
    let mut app = new_app();
    load(&mut app, settings);
    log_in(&mut app, ready_with(|_| {}));
    let model = open_with(&mut app, "");
    assert_eq!(headers(&model), vec![Some("Previous channels".to_owned())]);
    let kinds: Vec<SwitcherRowKind> = model.sections[0]
        .rows
        .iter()
        .map(|row| row.kind.clone())
        .collect();
    assert_eq!(
        kinds,
        vec![
            SwitcherRowKind::TextChannel {
                channel_id: NEWS,
                guild_id: Some(GUILD)
            },
            SwitcherRowKind::User {
                user_id: ADA,
                dm_channel_id: Some(DM)
            },
        ]
    );
    assert_eq!(model.sections[0].rows[1].title, "Ada L.");

    // A new visit is written back with the stored ones.
    act(&mut app, SwitcherAction::Close);
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    let effects = app.apply(CoreEvent::User(UserAction::SelectChannel(STAFF)));
    let written = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Persist(PersistOp::Navigation(navigation)) => Some(navigation.clone()),
            _ => None,
        })
        .expect("the visit is persisted");
    let channels: Vec<Snowflake> = written
        .recent_visits
        .iter()
        .map(|visit| visit.channel_id)
        .collect();
    assert_eq!(channels, vec![STAFF, NEWS, DM]);
}

#[test]
fn prefix_modes_and_headers() {
    let mut app = app();
    select(&mut app, Some(GUILD), None);
    let header = |app: &mut App, query: &str| open_with(app, query).mode_header;
    assert_eq!(
        header(&mut app, "@"),
        Some("Searching friends and members of Forked".to_owned())
    );
    assert_eq!(
        header(&mut app, "@@"),
        Some("Searching all users".to_owned())
    );
    assert_eq!(
        header(&mut app, "#"),
        Some("Searching text channels".to_owned())
    );
    assert_eq!(
        header(&mut app, "!"),
        Some("Searching voice channels".to_owned())
    );
    assert_eq!(
        header(&mut app, "*"),
        Some("Searching communities".to_owned())
    );
    assert_eq!(header(&mut app, "ada"), None);

    // Listings with no text: the current guild's text channels, its voice channels, every
    // guild.
    let model = open_with(&mut app, "#");
    let mut expected = vec!["general".to_owned(), "news".to_owned(), "staff".to_owned()];
    expected.extend((0..8).map(|i| format!("chan-{i}")));
    assert_eq!(titles(&model), expected);
    assert_eq!(titles(&open_with(&mut app, "!")), vec!["Hangout"]);
    assert_eq!(titles(&open_with(&mut app, "*")), vec!["Forked", "Gaming"]);
    // `@` lists the recent authors: none here, so the empty state shows.
    let model = open_with(&mut app, "@");
    assert!(titles(&model).is_empty());
    assert_eq!(
        model.empty,
        Some((NO_MATCHES.to_owned(), NO_MATCHES_HINT.to_owned()))
    );
    // A prefix with text searches its kind only.
    assert_eq!(titles(&open_with(&mut app, "#gen")), vec!["general"]);
    assert_eq!(titles(&open_with(&mut app, "*gam")), vec!["Gaming"]);

    // In the DM list `@` searches all users.
    select(&mut app, None, None);
    assert_eq!(
        header(&mut app, "@"),
        Some("Searching all users".to_owned())
    );
}

#[test]
fn category_limits_5_then_100() {
    let mut app = app();
    // Only users match: all eight.
    let model = open_with(&mut app, "tester");
    assert_eq!(model.mode_header, None);
    assert_eq!(
        titles(&model),
        (0..8).map(|i| format!("tester{i}")).collect::<Vec<_>>()
    );
    // A channel matches too: five users, then the channel.
    let mut app = app_with(ready_with(|d| {
        if let Some(channels) = d["guilds"][0]["channels"].as_array_mut() {
            channels[5]["name"] = json!("tester-chat");
        }
    }));
    let model = open_with(&mut app, "tester");
    assert_eq!(
        titles(&model),
        vec![
            "tester0",
            "tester1",
            "tester2",
            "tester3",
            "tester4",
            "tester-chat"
        ]
    );
}

#[test]
fn scoring_exact_prefix_substring_words_fuzzy() {
    let table: [(&str, &str, u8); 9] = [
        ("general", "general", 10),
        ("General", "GENERAL", 10),
        ("general", "gen", 7),
        ("general-chat", "general", 7),
        ("general", "ner", 5),
        ("off topic", "topic off", 3),
        ("off topic", "topic,off", 3),
        ("general", "gnrl", 1),
        ("general", "xyz", 0),
    ];
    for (value, query, score) in table {
        assert_eq!(
            score_search_term(value, query),
            score,
            "{value:?} searched with {query:?}"
        );
    }
}

#[test]
fn listing_scores_and_recent_bonus() {
    let mut app = app();
    select(&mut app, Some(GUILD), Some(HANGOUT));
    app.apply(CoreEvent::User(UserAction::SelectChannel(STAFF)));
    select(&mut app, None, None);
    // Outside a guild `#` lists every text channel at 7 and every voice channel at 6, plus
    // 3 for a recently used one (capped at 10, 7 for a voice channel); then by guild order
    // and position.
    let model = open_with(&mut app, "#");
    let titles = titles(&model);
    let mut expected = vec![
        "staff".to_owned(),
        "general".to_owned(),
        "news".to_owned(),
        "Hangout".to_owned(),
    ];
    expected.extend((0..8).map(|i| format!("chan-{i}")));
    expected.extend(["lfg".to_owned(), "Party".to_owned()]);
    assert_eq!(titles, expected);
    // `!`: voice channels at 7, a recent one at 10.
    assert_eq!(
        self::titles(&open_with(&mut app, "!")),
        vec!["Hangout", "Party"]
    );
}

#[test]
fn diacritics_fold() {
    let mut app = app();
    let model = open_with(&mut app, "zoe");
    assert_eq!(titles(&model), vec!["Zoë"]);
    assert!(matches!(
        model.sections[0].rows[0].kind,
        SwitcherRowKind::User { .. }
    ));
    let model = open_with(&mut app, "cafe crew");
    assert_eq!(titles(&model), vec!["Café crew"]);
    assert_eq!(
        model.sections[0].rows[0].kind,
        SwitcherRowKind::GroupDm { channel_id: GROUP }
    );
}

#[test]
fn unread_excludes_muted() {
    let mut app = app_with(ready_with(|d| {
        for channel in [GENERAL, NEWS, STAFF] {
            unread_in(d, channel);
        }
    }));
    let mut overrides = serde_json::Map::new();
    overrides.insert(
        NEWS.to_string(),
        json!({
            "collapsed": false,
            "message_notifications": 3,
            "muted": true,
            "mute_config": null,
            "unread_badges": null
        }),
    );
    app.apply(gateway(
        "USER_GUILD_SETTINGS_UPDATE",
        settings_update(json!({ "channel_overrides": overrides })),
    ));
    select(&mut app, Some(GUILD), None);
    let model = open_with(&mut app, "");
    assert_eq!(headers(&model), vec![Some("Unread channels".to_owned())]);
    assert_eq!(
        section_titles(&model, "Unread channels"),
        vec!["general", "staff"]
    );

    // A guild that notifies only mentions has no unread section.
    app.apply(gateway(
        "USER_GUILD_SETTINGS_UPDATE",
        settings_update(json!({ "message_notifications": 1 })),
    ));
    let model = open_with(&mut app, "");
    assert!(model.sections.is_empty());
    assert_eq!(model.empty, None);
}

/// #570: a guild level of INHERIT or NULL, or no guild settings at all, is the guild's
/// effective default (`resolvedGuildUnreadBadgesLevel` through
/// `getGuildMessageNotifications`), not all messages.
#[test]
fn unread_follows_the_guild_default_level() {
    // A guild defaulting to only mentions, no settings: no unread section.
    let mut app = app_with(ready_with(|d| {
        d["guilds"][0]["properties"]["default_message_notifications"] = json!(1);
        unread_in(d, GENERAL);
    }));
    select(&mut app, Some(GUILD), None);
    let model = open_with(&mut app, "");
    assert!(model.sections.is_empty(), "{:?}", headers(&model));

    // The same with the guild level INHERIT or NULL.
    for level in [-1, 3] {
        app.apply(gateway(
            "USER_GUILD_SETTINGS_UPDATE",
            settings_update(json!({ "message_notifications": level })),
        ));
        let model = open_with(&mut app, "");
        assert!(model.sections.is_empty(), "level {level}");
    }

    // A large guild (over 250 members) defaulting to all messages: only mentions.
    let mut app = app_with(ready_with(|d| {
        d["guilds"][0]["member_count"] = json!(251);
        unread_in(d, GENERAL);
    }));
    select(&mut app, Some(GUILD), None);
    assert!(open_with(&mut app, "").sections.is_empty());

    // An explicit all messages still lists it.
    app.apply(gateway(
        "USER_GUILD_SETTINGS_UPDATE",
        settings_update(json!({ "message_notifications": 0 })),
    ));
    assert_eq!(
        section_titles(&open_with(&mut app, ""), "Unread channels"),
        vec!["general"]
    );
}

#[test]
fn selection_wraps_skipping_headers() {
    let mut app = app_with(ready_with(|d| {
        for channel in [GENERAL, STAFF] {
            unread_in(d, channel);
        }
    }));
    select(&mut app, Some(GAMING), Some(LFG));
    select(&mut app, Some(GUILD), None);
    let model = open_with(&mut app, "");
    assert_eq!(
        headers(&model),
        vec![
            Some("Previous channels".to_owned()),
            Some("Unread channels".to_owned())
        ]
    );
    assert_eq!(titles(&model), vec!["lfg", "general", "staff"]);
    assert_eq!(model.selected, Some(0));
    act(&mut app, SwitcherAction::Up);
    assert_eq!(switcher(&app).selected, Some(2));
    act(&mut app, SwitcherAction::Down);
    assert_eq!(switcher(&app).selected, Some(0));
    act(&mut app, SwitcherAction::Down);
    act(&mut app, SwitcherAction::Down);
    assert_eq!(switcher(&app).selected, Some(2));
    act(&mut app, SwitcherAction::Select(None));
    assert_eq!(app.ui.selected_channel, Some(STAFF));
    assert!(!app.switcher.open);

    // A new query selects its first row again.
    let model = open_with(&mut app, "");
    assert_eq!(model.selected, Some(0));
    act(&mut app, SwitcherAction::Down);
    act(&mut app, SwitcherAction::Edit("lf".to_owned()));
    assert_eq!(switcher(&app).selected, Some(0));
}

#[test]
fn link_row_first() {
    let mut app = app();
    let message = Snowflake(1_554_250_000_000_000_002);
    let link = format!("https://fluxer.forked.io/channels/{GUILD}/{GENERAL}/{message}");
    let model = open_with(&mut app, &link);
    let first = &model.sections[0].rows[0];
    assert_eq!(first.title, "Go to message");
    assert_eq!(first.subtitle.as_deref(), Some(link.as_str()));
    assert_eq!(
        first.kind,
        SwitcherRowKind::Link {
            guild_id: Some(GUILD),
            channel_id: Some(GENERAL),
            message_id: Some(message)
        }
    );
    act(&mut app, SwitcherAction::Select(None));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(GENERAL));
    let jump = app.chat.nav.jump.expect("jumps to the message");
    assert_eq!((jump.channel_id, jump.message_id), (GENERAL, message));
    assert!(!app.switcher.open);

    // A link to another site is searched as text.
    let other = format!("https://example.com/channels/{GUILD}/{GENERAL}/{message}");
    let model = open_with(&mut app, &other);
    assert!(
        model
            .sections
            .iter()
            .flat_map(|section| &section.rows)
            .all(|row| !matches!(row.kind, SwitcherRowKind::Link { .. }))
    );
}

#[test]
fn enter_selects_and_records_visit() {
    let mut app = app();
    act(&mut app, SwitcherAction::Toggle);
    assert!(app.switcher.open);
    act(&mut app, SwitcherAction::Edit("staff".to_owned()));
    let model = switcher(&app);
    assert_eq!(titles(&model)[0], "staff");
    let effects = act(&mut app, SwitcherAction::Select(None));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(STAFF));
    assert!(!app.switcher.open);
    assert_eq!(app.switcher.query, "");
    assert_eq!(app.switcher.recent_visits[0].channel_id, STAFF);
    assert_eq!(app.switcher.recent_visits[0].guild_id, Some(GUILD));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persist(PersistOp::Navigation(navigation))
            if navigation.recent_visits.first().map(|visit| visit.channel_id) == Some(STAFF)
    )));

    // A user with a DM opens it; a guild opens its last channel.
    open_with(&mut app, "ada");
    act(&mut app, SwitcherAction::Select(None));
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, Some(DM));
    open_with(&mut app, "*forked");
    act(&mut app, SwitcherAction::Select(None));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(STAFF));

    // Toggle closes; Escape (Close) too; a click selects its row.
    act(&mut app, SwitcherAction::Toggle);
    act(&mut app, SwitcherAction::Toggle);
    assert!(!app.switcher.open);
    // `#` in the guild: staff (recent, 10) first, then general and news (7).
    open_with(&mut app, "#");
    act(&mut app, SwitcherAction::Select(Some(2)));
    assert_eq!(app.ui.selected_channel, Some(NEWS));
    open_with(&mut app, "");
    act(&mut app, SwitcherAction::Close);
    assert!(!app.switcher.open);
    assert_eq!(switcher(&app).sections, Vec::new());
}

#[test]
fn selecting_the_open_channel_keeps_recording_visits() {
    // Review of #505: the open channel chosen from a search left the switcher waiting for
    // it, and every later visit was dropped.
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    assert_eq!(app.ui.selected_channel, Some(GENERAL));
    assert_eq!(app.switcher.recent_visits[0].channel_id, GENERAL);

    open_with(&mut app, "general");
    act(&mut app, SwitcherAction::Select(None));
    assert_eq!(app.ui.selected_channel, Some(GENERAL));

    let effects = app.apply(CoreEvent::User(UserAction::SelectChannel(NEWS)));
    assert_eq!(app.ui.selected_channel, Some(NEWS));
    assert_eq!(app.switcher.recent_visits[0].channel_id, NEWS);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persist(PersistOp::Navigation(navigation))
            if navigation.recent_visits.first().map(|visit| visit.channel_id) == Some(NEWS)
    )));
}
