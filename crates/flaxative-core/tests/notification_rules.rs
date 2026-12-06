//! Which messages notify, as the original decides it (Daily use plan, Task 13; spec §3.4
//! "Desktop notifications", §6.2 "Notifications"; `feat/ui/state/Notification.ts:187-256`,
//! `feat/messaging/utils/MessageUtils.ts`, `feat/threads/utils/ThreadNotificationUtils.ts`):
//! one table over do-not-disturb × `SUPPRESS_NOTIFICATIONS` × mute level × notification
//! level × suppress settings × mention kind × DM × thread joined/unjoined × blocked author.

use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, UserStatus, WellKnown};
use secrecy::SecretString;
use serde_json::{Map, Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
/// `USER_GUILD_SETTINGS_UPDATE` as the server dispatches it; its fields are reset per row.
const SETTINGS_UPDATE: &str =
    include_str!("../../../fixtures/gateway/user_guild_settings_update.json");

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The category "Lobby" and its text channel "general".
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The user's role "Moderators", and a role they do not have.
const MODERATORS: &str = "1554245932155928576";
const NOT_MINE: &str = "1554245932155928577";
/// A forum channel added to the guild, outside any category.
const FORUM: Snowflake = Snowflake(1_554_245_927_860_961_290);
/// Threads of "general": one the user joined, one they did not.
const JOINED: Snowflake = Snowflake(1_554_260_000_000_000_010);
const UNJOINED: Snowflake = Snowflake(1_554_260_000_000_000_020);
/// A post of the forum, which the user did not join; its first message has its id.
const POST: Snowflake = Snowflake(1_554_260_000_000_000_030);
/// A message newer than the threads.
const NEW: u64 = 1_554_260_000_000_000_100;

const ALL: u8 = 0;
const ONLY: u8 = 1;
const NOTHING: u8 = 2;
const INHERIT: u8 = 3;

/// Thread member flags (`C/ThreadConstants.ts:64-69`).
const T_ALL: u32 = 1 << 1;
const T_ONLY: u32 = 1 << 2;
const T_NO: u32 = 1 << 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// "general".
    Text,
    Dm,
    JoinedThread,
    UnjoinedThread,
    /// The first message of a forum post (its id is the post's).
    ForumPost,
    /// A later message of the forum post.
    ForumReply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mute {
    None,
    Guild,
    /// "Lobby", the category of "general".
    Category,
    /// "general" itself (the parent of the threads).
    Channel,
    Dm,
    /// The user's thread membership.
    ThreadMember,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mention {
    None,
    User,
    Everyone,
    Role,
    OtherRole,
}

#[derive(Clone, Copy, Debug)]
struct Row {
    place: Place,
    dnd: bool,
    suppress_flag: bool,
    mute: Mute,
    guild_level: u8,
    category_level: Option<u8>,
    channel_level: Option<u8>,
    thread_flags: u32,
    suppress_everyone: bool,
    suppress_roles: bool,
    mention: Mention,
    blocked: bool,
    notify: bool,
}

const fn row(place: Place, notify: bool) -> Row {
    Row {
        place,
        dnd: false,
        suppress_flag: false,
        mute: Mute::None,
        guild_level: ALL,
        category_level: None,
        channel_level: None,
        thread_flags: 0,
        suppress_everyone: false,
        suppress_roles: false,
        mention: Mention::None,
        blocked: false,
        notify,
    }
}

const fn level(place: Place, guild_level: u8, mention: Mention, notify: bool) -> Row {
    Row {
        guild_level,
        mention,
        ..row(place, notify)
    }
}

const fn muted(place: Place, mute: Mute, mention: Mention, notify: bool) -> Row {
    Row {
        mute,
        mention,
        ..row(place, notify)
    }
}

const fn thread(place: Place, thread_flags: u32, mention: Mention, notify: bool) -> Row {
    Row {
        thread_flags,
        mention,
        ..row(place, notify)
    }
}

use Mention as M;
use Place as P;

const TABLE: &[Row] = &[
    // A guild channel: the effective level decides.
    row(P::Text, true),
    level(P::Text, ONLY, M::None, false),
    level(P::Text, ONLY, M::User, true),
    level(P::Text, ONLY, M::Everyone, true),
    level(P::Text, ONLY, M::Role, true),
    level(P::Text, ONLY, M::OtherRole, false),
    level(P::Text, NOTHING, M::User, false),
    level(P::Text, NOTHING, M::Everyone, false),
    Row {
        suppress_everyone: true,
        ..level(P::Text, ONLY, M::Everyone, false)
    },
    Row {
        suppress_everyone: true,
        ..level(P::Text, ONLY, M::User, true)
    },
    Row {
        suppress_roles: true,
        ..level(P::Text, ONLY, M::Role, false)
    },
    Row {
        suppress_roles: true,
        ..level(P::Text, ONLY, M::Everyone, true)
    },
    // Overrides: the channel's, else its category's, else the guild's.
    Row {
        channel_level: Some(NOTHING),
        ..level(P::Text, ALL, M::User, false)
    },
    Row {
        channel_level: Some(ALL),
        ..level(P::Text, NOTHING, M::None, true)
    },
    Row {
        channel_level: Some(ALL),
        ..level(P::Text, ONLY, M::None, true)
    },
    Row {
        category_level: Some(ONLY),
        ..level(P::Text, NOTHING, M::User, true)
    },
    Row {
        category_level: Some(ONLY),
        ..level(P::Text, NOTHING, M::None, false)
    },
    Row {
        category_level: Some(NOTHING),
        channel_level: Some(INHERIT),
        ..level(P::Text, ALL, M::User, false)
    },
    // Muted at any level: nothing, mention or not.
    muted(P::Text, Mute::Guild, M::User, false),
    muted(P::Text, Mute::Category, M::User, false),
    muted(P::Text, Mute::Channel, M::User, false),
    muted(P::Text, Mute::Channel, M::None, false),
    muted(P::Text, Mute::Dm, M::None, true),
    // Before any level: do not disturb, the message's flag, a blocked author.
    Row {
        dnd: true,
        ..level(P::Text, ALL, M::User, false)
    },
    Row {
        suppress_flag: true,
        ..level(P::Text, ALL, M::User, false)
    },
    Row {
        blocked: true,
        ..level(P::Text, ALL, M::User, false)
    },
    Row {
        blocked: true,
        ..level(P::Text, ALL, M::None, false)
    },
    // DMs: always, unless muted.
    row(P::Dm, true),
    muted(P::Dm, Mute::Dm, M::None, false),
    muted(P::Dm, Mute::Dm, M::User, false),
    muted(P::Dm, Mute::Guild, M::None, true),
    Row {
        dnd: true,
        ..row(P::Dm, false)
    },
    Row {
        suppress_flag: true,
        ..row(P::Dm, false)
    },
    Row {
        blocked: true,
        ..row(P::Dm, false)
    },
    // A joined thread: its member level, else its parent's.
    thread(P::JoinedThread, 0, M::None, true),
    Row {
        guild_level: ONLY,
        ..thread(P::JoinedThread, 0, M::None, false)
    },
    Row {
        guild_level: NOTHING,
        ..thread(P::JoinedThread, T_ALL, M::None, true)
    },
    thread(P::JoinedThread, T_ONLY, M::None, false),
    thread(P::JoinedThread, T_ONLY, M::User, true),
    thread(P::JoinedThread, T_ONLY, M::Everyone, true),
    thread(P::JoinedThread, T_NO, M::User, false),
    Row {
        mute: Mute::ThreadMember,
        ..thread(P::JoinedThread, T_ALL, M::User, false)
    },
    Row {
        mute: Mute::Channel,
        ..thread(P::JoinedThread, T_ALL, M::User, false)
    },
    Row {
        mute: Mute::Category,
        ..thread(P::JoinedThread, T_ALL, M::User, false)
    },
    Row {
        dnd: true,
        ..thread(P::JoinedThread, T_ALL, M::User, false)
    },
    // An unjoined thread: only mentions, and @everyone does not count.
    thread(P::UnjoinedThread, 0, M::None, false),
    thread(P::UnjoinedThread, 0, M::User, true),
    thread(P::UnjoinedThread, 0, M::Everyone, false),
    thread(P::UnjoinedThread, 0, M::Role, true),
    muted(P::UnjoinedThread, Mute::Guild, M::User, false),
    // A forum post the user did not join: its first message at the forum's level.
    row(P::ForumPost, true),
    level(P::ForumPost, ONLY, M::None, false),
    level(P::ForumPost, ONLY, M::User, true),
    row(P::ForumReply, false),
];

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("typed dispatch"))
}

fn ready(row: &Row) -> Value {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut d = frame["d"].clone();
    if row.dnd {
        d["user_settings"]["status"] = json!("dnd");
    }
    // A forum, shaped as the fixture's channels.
    let mut forum = d["guilds"][0]["channels"][1].clone();
    forum["id"] = json!(FORUM.to_string());
    forum["name"] = json!("ideas");
    forum["type"] = json!(15);
    forum["parent_id"] = Value::Null;
    forum["position"] = json!(5);
    if let Some(channels) = d["guilds"][0]["channels"].as_array_mut() {
        channels.push(forum);
    }
    d
}

/// A thread as `THREAD_CREATE` carries it (`fixtures/gateway/thread_create.json`).
fn thread_json(id: Snowflake, parent: Snowflake, member: Option<(u32, bool)>) -> Value {
    let mut thread = json!({
        "id": id.to_string(),
        "type": 11,
        "guild_id": GUILD.to_string(),
        "parent_id": parent.to_string(),
        "owner_id": ADA.to_string(),
        "name": "a thread",
        "last_message_id": null,
        "last_pin_timestamp": null,
        "rate_limit_per_user": 0,
        "flags": 0,
        "thread_metadata": {
            "archived": false,
            "auto_archive_duration": 4320,
            "archive_timestamp": "2026-11-12T09:35:00.000Z",
            "locked": false,
            "create_timestamp": "2026-11-12T09:35:00.000Z"
        },
        "message_count": 1,
        "total_message_sent": 1,
        "member_count": 3
    });
    if let Some((flags, muted)) = member {
        thread["member"] = json!({
            "id": id.to_string(),
            "user_id": ME.to_string(),
            "join_timestamp": "2026-11-12T09:40:00.000Z",
            "flags": flags,
            "muted": muted,
            "mute_config": null
        });
    }
    thread
}

fn settings(guild: Option<Snowflake>, fields: Value) -> Value {
    let frame: Value = serde_json::from_str(SETTINGS_UPDATE).expect("settings fixture");
    let mut d = frame["d"].clone();
    d["guild_id"] = guild.map_or(Value::Null, |id| json!(id.to_string()));
    d["muted"] = json!(false);
    d["mute_config"] = Value::Null;
    d["channel_overrides"] = json!({});
    if let (Some(d), Some(fields)) = (d.as_object_mut(), fields.as_object()) {
        d.extend(fields.clone());
    }
    d
}

fn override_json(level: u8, muted: bool) -> Value {
    json!({
        "collapsed": false,
        "message_notifications": level,
        "muted": muted,
        "mute_config": null,
        "unread_badges": null
    })
}

/// A logged-in store set up as `row` says.
fn setup(row: &Row) -> App {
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
    app.apply(gateway("READY", ready(row)));
    if row.dnd {
        app.presence.me.chosen = UserStatus::Dnd;
    }

    let member_muted = row.mute == Mute::ThreadMember;
    app.apply(gateway(
        "THREAD_CREATE",
        thread_json(JOINED, GENERAL, Some((row.thread_flags, member_muted))),
    ));
    app.apply(gateway(
        "THREAD_CREATE",
        thread_json(UNJOINED, GENERAL, None),
    ));
    app.apply(gateway("THREAD_CREATE", thread_json(POST, FORUM, None)));

    let mut overrides = Map::new();
    let category_muted = row.mute == Mute::Category;
    if row.category_level.is_some() || category_muted {
        overrides.insert(
            LOBBY.to_string(),
            override_json(row.category_level.unwrap_or(INHERIT), category_muted),
        );
    }
    let channel_muted = row.mute == Mute::Channel;
    if row.channel_level.is_some() || channel_muted {
        overrides.insert(
            GENERAL.to_string(),
            override_json(row.channel_level.unwrap_or(INHERIT), channel_muted),
        );
    }
    app.apply(gateway(
        "USER_GUILD_SETTINGS_UPDATE",
        settings(
            Some(GUILD),
            json!({
                "message_notifications": row.guild_level,
                "muted": row.mute == Mute::Guild,
                "suppress_everyone": row.suppress_everyone,
                "suppress_roles": row.suppress_roles,
                "channel_overrides": overrides,
            }),
        ),
    ));
    if row.mute == Mute::Dm {
        app.apply(gateway(
            "USER_GUILD_SETTINGS_UPDATE",
            settings(
                None,
                json!({
                    "message_notifications": INHERIT,
                    "channel_overrides": { DM.to_string(): override_json(INHERIT, true) }
                }),
            ),
        ));
    }
    if row.blocked {
        app.apply(gateway(
            "RELATIONSHIP_UPDATE",
            json!({
                "id": ADA.to_string(),
                "type": 2,
                "since": "2026-11-14T10:00:00.000Z",
                "nickname": null
            }),
        ));
    }
    for channel in [GENERAL, DM, FORUM, JOINED, UNJOINED, POST] {
        assert!(app.channels.by_id.contains_key(&channel), "{channel}");
    }
    app
}

/// The message of `row`, by Ada.
fn message(row: &Row) -> Value {
    let (id, channel) = match row.place {
        P::Text => (NEW, GENERAL),
        P::Dm => (NEW, DM),
        P::JoinedThread => (NEW, JOINED),
        P::UnjoinedThread => (NEW, UNJOINED),
        P::ForumPost => (POST.0, POST),
        P::ForumReply => (NEW, POST),
    };
    let mut message = json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {
            "id": ADA.to_string(),
            "username": "ada",
            "discriminator": "0000",
            "global_name": "Ada L."
        },
        "type": 0,
        "flags": if row.suppress_flag { 1 << 12 } else { 0 },
        "content": "hello",
        "timestamp": "2026-11-14T14:00:00.000Z",
        "mention_everyone": row.mention == M::Everyone,
    });
    match row.mention {
        M::User => {
            message["mentions"] = json!([{
                "id": ME.to_string(),
                "username": "charlie",
                "discriminator": "0000"
            }]);
        }
        M::Role => message["mention_roles"] = json!([MODERATORS]),
        M::OtherRole => message["mention_roles"] = json!([NOT_MINE]),
        M::None | M::Everyone => {}
    }
    message
}

fn notifies(app: &mut App, row: &Row) -> bool {
    let effects = app.apply(gateway("MESSAGE_CREATE", message(row)));
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::Notify(_)))
}

#[test]
fn notification_decision_table() {
    assert!(TABLE.len() >= 36, "{} rows", TABLE.len());
    let mut wrong = Vec::new();
    for (index, row) in TABLE.iter().enumerate() {
        let mut app = setup(row);
        if notifies(&mut app, row) != row.notify {
            wrong.push(format!("row {index}: {row:?}"));
        }
    }
    assert!(wrong.is_empty(), "wrong decisions:\n{}", wrong.join("\n"));
}

#[test]
fn own_message_never_notifies_even_at_all_messages() {
    let base = row(P::Text, true);
    let mut app = setup(&base);
    let mut own = message(&base);
    own["author"]["id"] = json!(ME.to_string());
    let effects = app.apply(gateway("MESSAGE_CREATE", own));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Notify(_)))
    );
}
