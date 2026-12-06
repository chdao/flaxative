//! A member list row is drawn from the presence its own list entry carried (#1537), never from
//! the account-wide store, so it can never contradict its section. The user's own row shows
//! the own presence at once. (The account-wide store itself is unchanged: last write wins.)
//!
//! The scene: `READY` in the real server's shape (ada is a friend: the account-wide path says
//! she is idle), `#general` of the guild subscribed, then member lists built from
//! `fixtures/gateway/guild_member_list_update.json`'s rows with the presences each test needs.

use flaxative_core::selectors::members::{
    MemberGroup, MemberGroupKind, RowLines, listed_games, member_list,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::{GatewayEvent, Snowflake, UserStatus};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The second guild (`guild_create.json`) and its only channel.
const OTHER: Snowflake = Snowflake(1_554_245_914_976_059_393);
const LOUNGE: Snowflake = Snowflake(1_554_247_000_000_000_001);
const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// A friend: the account-wide path reports her.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// Not a friend: only the guilds report him.
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);

fn frame_d(frame: &str) -> Value {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    frame["d"].clone()
}

fn event(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("typed dispatch"))
}

/// `READY` as the real server sends it: each guild's only member is the user's own, no guild
/// presences; ada's account-wide presence (idle) is in the top-level `presences`.
fn real_ready() -> Value {
    let mut d = frame_d(READY);
    for guild in d["guilds"].as_array_mut().expect("guilds") {
        if let Some(members) = guild["members"].as_array_mut() {
            members.retain(|member| member["user"]["id"] == json!(CHARLIE.to_string()));
        }
        guild["presences"] = json!([]);
    }
    d
}

fn ready_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(event("READY", real_ready()));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app
}

/// The fixture's member item of `user` (charlie, ada or relay), without its presence.
fn member_item(user: Snowflake) -> Value {
    let items = frame_d(LIST)["ops"][0]["items"].clone();
    items
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["member"]["user"]["id"] == json!(user.to_string()))
        .cloned()
        .expect("a member of the fixture")
}

/// The server's offline row presence.
fn offline() -> Value {
    json!({"status": "offline", "mobile": false, "afk": false})
}

/// An online row presence of `user`: `status`, a custom status text, a game.
fn online(user: Snowflake, status: &str, custom: Option<&str>, game: Option<&str>) -> Value {
    let full = member_item(user)["member"]["user"].clone();
    let activities: Vec<Value> = game
        .map(|name| json!({"type": 0, "name": name, "started_at": 1_795_285_800_000_i64}))
        .into_iter()
        .collect();
    json!({
        "user": full,
        "status": status,
        "mobile": false,
        "afk": false,
        "custom_status": custom.map(|text| json!({"text": text})),
        "activities": activities,
    })
}

/// A member list of `guild`'s `channel`: charlie under "Moderators" (`with_charlie`), then the
/// `online` rows, then the `offline` ones, each a (user, row presence).
fn list_of(
    guild: Snowflake,
    channel: Snowflake,
    with_charlie: bool,
    online_rows: &[(Snowflake, Value)],
    offline_rows: &[(Snowflake, Value)],
) -> Value {
    let row = |(user, presence): &(Snowflake, Value)| {
        let mut item = member_item(*user);
        item["member"]["presence"] = presence.clone();
        item["member"]["roles"] = json!([]);
        item
    };
    let mut groups = Vec::new();
    let mut items = Vec::new();
    if with_charlie {
        groups.push(json!({"id": MODERATORS.to_string(), "count": 1}));
        items.push(json!({"group": {"id": MODERATORS.to_string(), "count": 1}}));
        let mut me = member_item(CHARLIE);
        me["member"]["presence"] = online(CHARLIE, "online", None, None);
        items.push(me);
    }
    for (id, rows) in [("online", online_rows), ("offline", offline_rows)] {
        if rows.is_empty() {
            continue;
        }
        let group = json!({"id": id, "count": rows.len()});
        groups.push(group.clone());
        items.push(json!({"group": group}));
        items.extend(rows.iter().map(row));
    }
    let count = items.len();
    json!({
        "guild_id": guild.to_string(),
        "id": channel.to_string(),
        "channel_id": channel.to_string(),
        "member_count": count - groups.len(),
        "online_count": online_rows.len() + usize::from(with_charlie),
        "groups": groups,
        "ops": [{"op": "SYNC", "range": [0, 99], "items": items}],
    })
}

fn general(online_rows: &[(Snowflake, Value)], offline_rows: &[(Snowflake, Value)]) -> CoreEvent {
    event(
        "GUILD_MEMBER_LIST_UPDATE",
        list_of(GUILD, GENERAL, true, online_rows, offline_rows),
    )
}

/// A `PRESENCE_UPDATE` of `user`: the account-wide path's without `guild`, a guild's with it.
fn presence_update(guild: Option<Snowflake>, mut presence: Value) -> CoreEvent {
    if let Some(guild) = guild {
        presence["guild_id"] = json!(guild.to_string());
    }
    event("PRESENCE_UPDATE", presence)
}

/// ada's presence offline, from the account-wide path (with her full user: not a dropped
/// subscription).
fn ada_offline() -> Value {
    json!({"user": member_item(ADA)["member"]["user"], "status": "offline"})
}

/// `user`'s row in `groups`: the group's kind, the status drawn, the lines.
fn row(groups: &[MemberGroup], user: Snowflake) -> (MemberGroupKind, UserStatus, RowLines) {
    groups
        .iter()
        .find_map(|group| {
            group
                .members
                .iter()
                .zip(&group.lines)
                .find(|((member, _), _)| member.user.id() == user)
                .map(|((_, status), lines)| (group.kind, status.clone(), lines.clone()))
        })
        .unwrap_or_else(|| panic!("no row for {user}"))
}

fn custom_text(lines: &RowLines) -> Option<String> {
    lines
        .custom_status
        .as_ref()
        .and_then(|custom| custom.text.clone())
}

fn game(lines: &RowLines) -> Option<String> {
    lines.activity.as_ref().map(|game| game.name.clone())
}

/// The reported case (#1537): the community's list says ada is offline, then the friends path
/// says she is online. Her row stays in "Offline" and is drawn offline, without her custom
/// status and game.
#[test]
fn a_friend_online_after_the_list_said_offline_stays_offline_in_the_row() {
    let mut app = ready_app();
    app.apply(general(&[], &[(ADA, offline()), (RELAY, offline())]));
    app.apply(presence_update(
        None,
        online(ADA, "online", Some("back"), Some("Example Quest")),
    ));

    let groups = member_list(&app, GUILD);
    let (kind, status, lines) = row(&groups, ADA);
    assert_eq!(
        kind,
        MemberGroupKind::Offline,
        "the section is the server's"
    );
    assert_eq!(status, UserStatus::Offline, "and the row says what it says");
    assert_eq!(lines, RowLines::default(), "no custom status, no game");
    assert_eq!(listed_games(&app, GUILD), Some(Vec::new()));
}

/// The reverse of the report: the list says ada is idle with a custom status; then the friends
/// path says offline, or dnd with another custom status. The row keeps the list's word.
#[test]
fn a_friend_presence_never_changes_a_row_of_an_online_section() {
    let mut app = ready_app();
    app.apply(general(
        &[(ADA, online(ADA, "idle", Some("row"), None))],
        &[],
    ));

    app.apply(presence_update(
        None,
        online(ADA, "dnd", Some("friends"), None),
    ));
    let (kind, status, lines) = row(&member_list(&app, GUILD), ADA);
    assert_eq!(
        (kind, status, custom_text(&lines)),
        (
            MemberGroupKind::Online,
            UserStatus::Idle,
            Some("row".to_owned())
        )
    );

    app.apply(presence_update(None, ada_offline()));
    let (kind, status, lines) = row(&member_list(&app, GUILD), ADA);
    assert_eq!(
        (kind, status, custom_text(&lines)),
        (
            MemberGroupKind::Online,
            UserStatus::Idle,
            Some("row".to_owned())
        ),
        "not grey inside an online section"
    );
}

/// A `PRESENCE_UPDATE` carrying this guild's id is the row's own news: the row follows it
/// while it keeps the row's side of online/offline; one that would cross waits for the list's
/// `SYNC`, which then moves the row. Another guild's update leaves the row alone.
#[test]
fn a_guild_presence_update_and_a_sync_move_the_row() {
    let mut app = ready_app();
    app.apply(general(&[(ADA, online(ADA, "idle", None, None))], &[]));

    app.apply(presence_update(
        Some(GUILD),
        online(ADA, "dnd", Some("busy"), Some("Example Quest")),
    ));
    let (kind, status, lines) = row(&member_list(&app, GUILD), ADA);
    assert_eq!(kind, MemberGroupKind::Online);
    assert_eq!(status, UserStatus::Dnd);
    assert_eq!(custom_text(&lines), Some("busy".to_owned()));
    assert_eq!(game(&lines), Some("Example Quest".to_owned()));

    // Another guild's word is not this row's.
    app.apply(presence_update(
        Some(OTHER),
        online(ADA, "online", Some("elsewhere"), None),
    ));
    let (_, status, lines) = row(&member_list(&app, GUILD), ADA);
    assert_eq!(
        (status, custom_text(&lines)),
        (UserStatus::Dnd, Some("busy".to_owned()))
    );

    // Offline would contradict "Online": the row waits for the SYNC.
    app.apply(presence_update(Some(GUILD), ada_offline()));
    let (kind, status, _) = row(&member_list(&app, GUILD), ADA);
    assert_eq!((kind, status), (MemberGroupKind::Online, UserStatus::Dnd));

    // The SYNC moves her to "Offline"; a later one back to "Online".
    app.apply(general(&[], &[(ADA, offline())]));
    let (kind, status, lines) = row(&member_list(&app, GUILD), ADA);
    assert_eq!(
        (kind, status, lines),
        (
            MemberGroupKind::Offline,
            UserStatus::Offline,
            RowLines::default()
        )
    );
    // While offline, an online guild update waits for the SYNC too.
    app.apply(presence_update(
        Some(GUILD),
        online(ADA, "online", None, None),
    ));
    assert_eq!(row(&member_list(&app, GUILD), ADA).1, UserStatus::Offline);
    app.apply(general(&[(ADA, online(ADA, "online", None, None))], &[]));
    let (kind, status, _) = row(&member_list(&app, GUILD), ADA);
    assert_eq!(
        (kind, status),
        (MemberGroupKind::Online, UserStatus::Online)
    );
}

/// Two guilds disagree about a user: each list's row shows its own word, whatever the order
/// they spoke in.
#[test]
fn two_guilds_disagreeing_each_keep_their_rows() {
    let mut app = ready_app();
    let mut other = frame_d(GUILD_CREATE);
    other["presences"] = json!([]);
    app.apply(event("GUILD_CREATE", other));

    app.apply(general(
        &[(ADA, online(ADA, "online", None, Some("Example Quest")))],
        &[(RELAY, offline())],
    ));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(OTHER))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(LOUNGE)));
    let lounge = |online_rows: &[(Snowflake, Value)], offline_rows: &[(Snowflake, Value)]| {
        event(
            "GUILD_MEMBER_LIST_UPDATE",
            list_of(OTHER, LOUNGE, false, online_rows, offline_rows),
        )
    };
    app.apply(lounge(
        &[(RELAY, online(RELAY, "dnd", Some("lounging"), None))],
        &[(ADA, offline())],
    ));

    let here = member_list(&app, GUILD);
    let there = member_list(&app, OTHER);
    assert_eq!(row(&here, RELAY).1, UserStatus::Offline);
    assert_eq!(row(&there, RELAY).1, UserStatus::Dnd);
    assert_eq!(
        custom_text(&row(&there, RELAY).2),
        Some("lounging".to_owned())
    );
    assert_eq!(row(&here, ADA).1, UserStatus::Online);
    assert_eq!(game(&row(&here, ADA).2), Some("Example Quest".to_owned()));
    assert_eq!(row(&there, ADA).1, UserStatus::Offline);
    assert_eq!(row(&there, ADA).2, RowLines::default());

    // #general says relay is offline again, after the lounge said dnd: still dnd.
    app.apply(general(
        &[(ADA, online(ADA, "online", None, Some("Example Quest")))],
        &[(RELAY, offline())],
    ));
    // The lounge says offline too: now he is.
    app.apply(lounge(&[], &[(ADA, offline()), (RELAY, offline())]));
    assert_eq!(row(&member_list(&app, OTHER), RELAY).1, UserStatus::Offline);
    assert_eq!(row(&member_list(&app, GUILD), ADA).1, UserStatus::Online);
}

/// The game a row and the Activity section show is the row's own.
#[test]
fn a_rows_game_is_its_own() {
    let mut app = ready_app();
    app.apply(general(
        &[
            (ADA, online(ADA, "online", None, Some("Example Quest"))),
            (RELAY, online(RELAY, "online", None, Some("Relay Racer"))),
        ],
        &[],
    ));
    let groups = member_list(&app, GUILD);
    assert_eq!(game(&row(&groups, ADA).2), Some("Example Quest".to_owned()));
    let games: Vec<(Snowflake, String)> = listed_games(&app, GUILD)
        .expect("a server list")
        .into_iter()
        .map(|(user, game)| (user, game.name))
        .collect();
    assert_eq!(
        games,
        [
            (ADA, "Example Quest".to_owned()),
            (RELAY, "Relay Racer".to_owned())
        ]
    );

    // The friends path says ada plays something else: the row keeps the list's game.
    app.apply(presence_update(
        None,
        online(ADA, "online", None, Some("Other Game")),
    ));
    assert_eq!(
        game(&row(&member_list(&app, GUILD), ADA).2),
        Some("Example Quest".to_owned())
    );

    // The list moves ada to "Offline": no game in her row, and none in the Activity section.
    app.apply(general(
        &[(RELAY, online(RELAY, "online", None, Some("Relay Racer")))],
        &[(ADA, offline())],
    ));
    assert_eq!(game(&row(&member_list(&app, GUILD), ADA).2), None);
    assert_eq!(
        listed_games(&app, GUILD)
            .expect("a server list")
            .into_iter()
            .map(|(user, _)| user)
            .collect::<Vec<_>>(),
        [RELAY]
    );
}

/// The user's own row follows the own presence at once, whatever section the server put it
/// in: going invisible draws it offline before the `SYNC` moves it, and coming back draws it
/// online again.
#[test]
fn the_own_row_follows_the_own_status_at_once() {
    let mut app = ready_app();
    app.apply(general(&[(ADA, online(ADA, "online", None, None))], &[]));
    let (kind, status, _) = row(&member_list(&app, GUILD), CHARLIE);
    assert_eq!(kind, MemberGroupKind::Role);
    assert_eq!(status, UserStatus::Online);

    app.apply(CoreEvent::User(UserAction::SetStatus {
        status: UserStatus::Invisible,
        duration: None,
    }));
    let (kind, status, lines) = row(&member_list(&app, GUILD), CHARLIE);
    assert_eq!(
        kind,
        MemberGroupKind::Role,
        "the section is still the server's"
    );
    assert_eq!(
        status,
        UserStatus::Invisible,
        "but the row is the user's own truth"
    );
    assert_eq!(lines, RowLines::default());

    app.apply(CoreEvent::User(UserAction::SetStatus {
        status: UserStatus::Dnd,
        duration: None,
    }));
    assert_eq!(row(&member_list(&app, GUILD), CHARLIE).1, UserStatus::Dnd);
}
