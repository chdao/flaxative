//! The windowed selector (member list ranges plan, Task 4; spec §5.5, §5.6, §9):
//! `member_window` gives the rows of a range of the list shown, headers from the groups,
//! members held, placeholders for the rest; `resident_players` and `resident_has` read rows
//! 0–99 only.
//!
//! The scene: `READY` in the real server's shape, `#general` of the guild open, then member
//! lists of generated members. Rows past the first page are held the way the client comes to
//! hold them: a viewport over them (its settle timer fired, once the subscription acts on
//! it), then the server's `SYNC`.

use std::time::Duration;

use flaxative_core::selectors::members::{
    MemberGroupKind, MemberWindow, WindowRow, member_list, member_window, resident_has,
    resident_players,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::{GatewayEvent, Snowflake, UserStatus};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);
/// The logged-in user.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// A friend: the account-wide path says she is idle.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// Not a friend: only the guilds report him.
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// The generated members' ids start here.
const GENERATED: u64 = 1_600_000_000_000_000_000;

fn frame_d(frame: &str) -> Value {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    frame["d"].clone()
}

fn event(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("typed dispatch"))
}

/// Logged in, `READY` received (`real`: each guild's only member is the user's own, as the
/// real server sends it), `#general` open.
fn app_with(real: bool) -> App {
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
    let mut d = frame_d(READY);
    if real {
        for guild in d["guilds"].as_array_mut().expect("guilds") {
            if let Some(members) = guild["members"].as_array_mut() {
                members.retain(|member| member["user"]["id"] == json!(CHARLIE.to_string()));
            }
            guild["presences"] = json!([]);
        }
    }
    app.apply(event("READY", d));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app
}

/// A row presence: `status`, and a game when `game` names one.
fn presence(user: Snowflake, status: &str, game: Option<&str>) -> Value {
    let activities: Vec<Value> = game
        .map(|name| json!({"type": 0, "name": name, "started_at": 1_795_285_800_000_i64}))
        .into_iter()
        .collect();
    json!({
        "user": {"id": user.to_string()},
        "status": status,
        "mobile": false,
        "afk": false,
        "activities": activities,
    })
}

/// A member item of `user` whose row carries `presence`.
fn member(user: Snowflake, presence: Value) -> Value {
    json!({"member": {
        "user": {"id": user.to_string(), "username": format!("m{}", user.0 % 1_000_000), "discriminator": "0000"},
        "roles": [],
        "joined_at": "2026-10-05T09:30:00.000Z",
        "presence": presence,
    }})
}

/// The generated member of `row` in a list whose first member row is row `1`: online.
fn generated(row: u64) -> Value {
    let user = Snowflake(GENERATED + row);
    member(user, presence(user, "online", None))
}

fn group(id: &str, count: u64) -> Value {
    json!({"id": id, "count": count})
}

/// A `GUILD_MEMBER_LIST_UPDATE` of `#general` with `groups` and `ops`.
fn update(groups: &[Value], ops: Value) -> CoreEvent {
    let count: u64 = groups
        .iter()
        .map(|g| g["count"].as_u64().expect("count"))
        .sum();
    event(
        "GUILD_MEMBER_LIST_UPDATE",
        json!({
            "guild_id": GUILD.to_string(),
            "id": GENERAL.to_string(),
            "channel_id": GENERAL.to_string(),
            "member_count": count,
            "online_count": count,
            "groups": groups,
            "ops": ops,
        }),
    )
}

fn sync(start: u64, end: u64, items: Vec<Value>) -> Value {
    json!({"op": "SYNC", "range": [start, end], "items": items})
}

/// Applies `event` and fires the settle timers it schedules (the subscription's 50 ms), so
/// that the ranges a viewport asks for become the ones the client keeps. The recovery's
/// longer timers are left alone.
fn apply_settled(app: &mut App, event: CoreEvent) {
    let mut effects = app.apply(event);
    while let Some(id) = effects.iter().find_map(|effect| match effect {
        Effect::Schedule { id, after } if *after < Duration::from_millis(500) => Some(*id),
        _ => None,
    }) {
        effects = app.apply(CoreEvent::Timer(id));
    }
}

/// Holds the rows of a viewport over `first..=last` and `buffer` rows either side (whole
/// pages): the viewport, then their `SYNC`, each row from `row`.
fn hold(
    app: &mut App,
    groups: &[Value],
    (first, last, buffer): (u64, u64, u16),
    row: &dyn Fn(u64) -> Value,
) {
    apply_settled(
        app,
        CoreEvent::User(UserAction::MemberListViewport {
            guild_id: GUILD,
            channel_id: GENERAL,
            first,
            last,
            buffer,
        }),
    );
    let (first, last) = (first - u64::from(buffer), last + u64::from(buffer));
    let mut ops = Vec::new();
    let mut start = first;
    while start <= last {
        let end = (start + 99).min(last);
        ops.push(sync(start, end, (start..=end).map(row).collect()));
        start = end + 1;
    }
    apply_settled(app, update(groups, json!(ops)));
}

/// What the window's rows are, in short: `H(group)`, a member's id offset from
/// [`GENERATED`], or `_` for a missing row.
fn shape(window: &MemberWindow) -> Vec<String> {
    window
        .rows
        .iter()
        .map(|row| match row {
            WindowRow::Header(group) => format!("H{group}"),
            WindowRow::Member(member) => {
                format!("{}", member.member.user.id().0.wrapping_sub(GENERATED))
            }
            WindowRow::Missing => "_".to_owned(),
        })
        .collect()
}

/// A 3,000-row list: "Moderators" (charlie, rows 0–1), "Online" (rows 2–1500: its header,
/// then 1,498 members), "Offline" (rows 1501–2999: its header, then 1,498 members). The
/// generated member of row `r` is `GENERATED + r`.
fn three_thousand() -> Vec<Value> {
    vec![
        group(&MODERATORS.to_string(), 1),
        group("online", 1498),
        group("offline", 1498),
    ]
}

fn three_thousand_row(row: u64) -> Value {
    match row {
        0 => json!({"group": group(&MODERATORS.to_string(), 1)}),
        1 => member(CHARLIE, presence(CHARLIE, "online", None)),
        2 => json!({"group": group("online", 1498)}),
        1501 => json!({"group": group("offline", 1498)}),
        1502.. => {
            let user = Snowflake(GENERATED + row);
            member(
                user,
                json!({"status": "offline", "mobile": false, "afk": false}),
            )
        }
        _ => generated(row),
    }
}

/// The 3,000-row list holding rows 0–99 and 1200–1299.
fn three_thousand_app() -> App {
    let mut app = app_with(true);
    let groups = three_thousand();
    apply_settled(
        &mut app,
        update(
            &groups,
            json!([sync(0, 99, (0..=99).map(three_thousand_row).collect())]),
        ),
    );
    hold(&mut app, &groups, (1200, 1299, 0), &three_thousand_row);
    app
}

#[test]
fn a_window_has_headers_members_and_missing_rows() {
    let app = three_thousand_app();

    let window = member_window(&app, GUILD, 1190..1210).expect("a window");
    assert_eq!(window.total_rows, 3000);
    assert_eq!(window.first, 1190);
    let expected: Vec<String> = std::iter::repeat_n("_".to_owned(), 10)
        .chain((1200..1210).map(|row: u64| row.to_string()))
        .collect();
    assert_eq!(shape(&window), expected);
    assert_eq!(
        window
            .groups
            .iter()
            .map(|group| (group.kind, group.count))
            .collect::<Vec<_>>(),
        [
            (MemberGroupKind::Role, 1),
            (MemberGroupKind::Online, 1498),
            (MemberGroupKind::Offline, 1498),
        ]
    );
    assert_eq!(
        window.groups[0].role.as_ref().map(|role| role.id),
        Some(MODERATORS)
    );

    // A header is known from the groups, held or not: row 1501 was never received.
    let window = member_window(&app, GUILD, 1499..1503).expect("a window");
    assert_eq!(shape(&window), ["_", "_", "H2", "_"]);
    // Rows 0–3: held, the headers too.
    let window = member_window(&app, GUILD, 0..4).expect("a window");
    assert_eq!(
        window.rows[..3]
            .iter()
            .map(|row| match row {
                WindowRow::Header(group) => format!("H{group}"),
                WindowRow::Member(member) => format!("{:?}", member.status),
                WindowRow::Missing => "_".to_owned(),
            })
            .collect::<Vec<_>>(),
        ["H0", "Online", "H1"]
    );
    assert_eq!(shape(&window)[3], "3");
}

#[test]
fn a_window_is_cut_to_the_list() {
    let app = three_thousand_app();

    let window = member_window(&app, GUILD, 2990..5000).expect("a window");
    assert_eq!(window.first, 2990);
    assert_eq!(window.rows.len(), 10);
    assert!(window.rows.iter().all(|row| *row == WindowRow::Missing));

    let window = member_window(&app, GUILD, 5000..6000).expect("a window");
    assert_eq!(window.first, 3000);
    assert!(window.rows.is_empty());
    assert_eq!(window.total_rows, 3000);

    let window = member_window(&app, GUILD, 0..u64::MAX).expect("a window");
    assert_eq!(window.rows.len(), 3000);
}

#[test]
fn an_empty_range_is_empty() {
    let app = three_thousand_app();
    for rows in [10..10, 0..0, 3000..3000] {
        let window = member_window(&app, GUILD, rows).expect("a window");
        assert!(window.rows.is_empty());
        assert_eq!(window.groups.len(), 3, "the groups come with any window");
    }
    #[allow(clippy::reversed_empty_ranges)]
    let window = member_window(&app, GUILD, 20..10).expect("a window");
    assert!(
        window.rows.is_empty(),
        "a reversed range is empty, not a panic"
    );
    assert_eq!(window.first, 20);

    assert_eq!(
        member_window(&app, Snowflake(42), 0..10),
        None,
        "an unknown guild"
    );
}

/// A list of 100,000 rows ("Online": its header then 99,999 members) holding 1,000 of them
/// (rows 0–99 and the nine pages around row 50,000): the window of 50 rows is 50 rows, and
/// is built from those rows only. The selector reads the layout by binary search and the held
/// rows by `MemberList::rows_in`, never `sections()` (see `member_window`).
#[test]
fn window_touches_only_its_rows() {
    let mut app = app_with(true);
    let groups = vec![group("online", 99_999)];
    let row = |row: u64| {
        if row == 0 {
            json!({"group": group("online", 99_999)})
        } else {
            generated(row)
        }
    };
    apply_settled(
        &mut app,
        update(&groups, json!([sync(0, 99, (0..=99).map(row).collect())])),
    );
    // 700 rows shown (the most the core takes) and 100 either side: pages 496–504.
    hold(&mut app, &groups, (49_700, 50_399, 100), &row);
    let held = app.member_lists.get(GUILD).expect("a list").rows.len();
    assert_eq!(held, 1000);

    let window = member_window(&app, GUILD, 50_000..50_050).expect("a window");
    assert_eq!(window.total_rows, 100_000);
    assert_eq!(window.rows.len(), 50);
    assert_eq!(
        shape(&window),
        (50_000..50_050)
            .map(|row: u64| row.to_string())
            .collect::<Vec<_>>()
    );
    // Row 99,999 is past every range held: missing, not a panic.
    let window = member_window(&app, GUILD, 99_990..100_010).expect("a window");
    assert_eq!(window.rows.len(), 10);
    assert!(window.rows.iter().all(|row| *row == WindowRow::Missing));
}

/// A list whose counts would run past row 100,000 stops there (D11).
#[test]
fn a_window_stops_at_row_100_000() {
    let mut app = app_with(true);
    let groups = vec![
        group("online", u64::MAX / 2),
        group("offline", u64::MAX / 2),
    ];
    apply_settled(
        &mut app,
        update(
            &groups,
            json!([sync(
                0,
                0,
                vec![json!({"group": group("online", u64::MAX / 2)})]
            )]),
        ),
    );
    let window = member_window(&app, GUILD, 99_999..u64::MAX).expect("a window");
    assert_eq!(window.total_rows, 100_001);
    assert_eq!(window.rows, [WindowRow::Missing, WindowRow::Missing]);
}

#[test]
fn the_fallback_list_has_no_missing_row() {
    // `READY` with its members (charlie, ada, relay); no server list.
    let app = app_with(false);
    assert!(app.member_lists.get(GUILD).is_none());

    let groups = member_list(&app, GUILD);
    let window = member_window(&app, GUILD, 0..100).expect("a window");
    let total: u64 = groups.iter().map(|group| group.count + 1).sum();
    assert_eq!(window.total_rows, total);
    assert_eq!(window.rows.len() as u64, total);
    assert!(!window.rows.contains(&WindowRow::Missing));
    assert_eq!(
        window
            .groups
            .iter()
            .map(|g| (g.kind, g.count))
            .collect::<Vec<_>>(),
        groups.iter().map(|g| (g.kind, g.count)).collect::<Vec<_>>()
    );
    // The same rows, in the same order, with the same statuses as the groups'.
    let expected: Vec<(Snowflake, UserStatus)> = groups
        .iter()
        .flat_map(|group| group.members.iter())
        .map(|(member, status)| (member.user.id(), status.clone()))
        .collect();
    let members: Vec<(Snowflake, UserStatus)> = window
        .rows
        .iter()
        .filter_map(|row| match row {
            WindowRow::Member(member) => Some((member.member.user.id(), member.status.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(members, expected);
    assert!(members.iter().any(|(user, _)| *user == ADA));

    // A window inside the fallback list: from its second row.
    let window = member_window(&app, GUILD, 1..3).expect("a window");
    assert_eq!(window.first, 1);
    assert_eq!(window.rows.len(), 2);
    assert!(matches!(window.rows[0], WindowRow::Member(_)));
}

/// #1537: a row shows the presence its own entry carried, held to its group's side, never
/// the account-wide store's (ada is idle there).
#[test]
fn rows_keep_their_own_presence() {
    let mut app = app_with(true);
    let groups = vec![group("online", 1), group("offline", 1)];
    apply_settled(
        &mut app,
        update(
            &groups,
            json!([sync(
                0,
                99,
                vec![
                    json!({"group": group("online", 1)}),
                    member(RELAY, presence(RELAY, "dnd", Some("Chess"))),
                    json!({"group": group("offline", 1)}),
                    // An "Offline" row whose entry says online: drawn offline, no lines.
                    member(ADA, presence(ADA, "online", Some("Go"))),
                ]
            )]),
        ),
    );
    let window = member_window(&app, GUILD, 0..4).expect("a window");
    let WindowRow::Member(relay) = &window.rows[1] else {
        panic!("row 1 is relay's");
    };
    assert_eq!(relay.member.user.id(), RELAY);
    assert_eq!(relay.status, UserStatus::Dnd);
    assert_eq!(
        relay.lines.activity.as_ref().map(|game| game.name.as_str()),
        Some("Chess")
    );
    let WindowRow::Member(ada) = &window.rows[3] else {
        panic!("row 3 is ada's");
    };
    assert_eq!(ada.member.user.id(), ADA);
    assert_eq!(ada.status, UserStatus::Offline);
    assert_eq!(ada.lines, Default::default());
}

/// A list of 500 rows ("Online": its header then 499 members; charlie at row 5) holding
/// rows 0–99 and 400–499: a player at row 40 and one at row 400.
fn players_app() -> App {
    let mut app = app_with(true);
    let groups = vec![group("online", 499)];
    let row = |row: u64| match row {
        0 => json!({"group": group("online", 499)}),
        5 => member(CHARLIE, presence(CHARLIE, "online", Some("Chess"))),
        40 | 400 => {
            let user = Snowflake(GENERATED + row);
            member(user, presence(user, "online", Some("Go")))
        }
        _ => generated(row),
    };
    apply_settled(
        &mut app,
        update(&groups, json!([sync(0, 99, (0..=99).map(row).collect())])),
    );
    hold(&mut app, &groups, (400, 499, 0), &row);
    assert!(
        member_window(&app, GUILD, 400..401)
            .is_some_and(|window| matches!(window.rows[0], WindowRow::Member(_))),
        "row 400 is held"
    );
    app
}

#[test]
fn resident_players_are_those_of_rows_0_to_99() {
    let app = players_app();
    let players: Vec<Snowflake> = resident_players(&app, GUILD)
        .iter()
        .map(|player| player.member.user.id())
        .collect();
    // Not row 400's; not the user's own (the UI reads the own broadcast).
    assert_eq!(players, [Snowflake(GENERATED + 40)]);
    assert!(resident_players(&app, Snowflake(42)).is_empty());
}

#[test]
fn resident_has_is_about_the_first_hundred_rows() {
    let app = players_app();
    assert!(resident_has(&app, GUILD, CHARLIE));
    assert!(resident_has(&app, GUILD, Snowflake(GENERATED + 99)));
    assert!(
        !resident_has(&app, GUILD, Snowflake(GENERATED + 400)),
        "held, not resident"
    );
    assert!(!resident_has(&app, GUILD, RELAY));
    assert!(!resident_has(&app, Snowflake(42), CHARLIE));

    // Without a server list: the members the client has.
    let app = app_with(false);
    assert!(resident_has(&app, GUILD, ADA));
    assert!(!resident_has(&app, GUILD, Snowflake(GENERATED + 1)));
}
