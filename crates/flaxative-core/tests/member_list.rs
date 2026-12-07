//! The member list subscription (op 14) and `GUILD_MEMBER_LIST_UPDATE`, against a `READY` in
//! the shape the real server sends (each guild's only member is the logged-in user, no guild
//! presences) and `fixtures/gateway/guild_member_list_update.json`.

use flaxative_core::ids::TimerId;
use flaxative_core::member_list::SETTLE_AFTER;
use flaxative_core::selectors::members::{MemberGroupKind, display_name, member_list, status_of};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, GatewayState, REFRESH_AFTER, UserAction,
};
use fluxer_proto::gateway::{GuildSubscription, LazyRequest, MemberListRange};
use fluxer_proto::{GatewayEvent, Opcode, Snowflake, UserStatus};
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
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);

fn frame_d(frame: &str) -> Value {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    frame["d"].clone()
}

fn event(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("typed dispatch"))
}

/// `READY` as the real server sends it: the members of a guild are the logged-in user's own
/// only, and the guilds carry no presences. The full users of `READY.users` stay (the server
/// keeps every user READY refers to; here they are also the DM recipients and friends).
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

fn list() -> Value {
    frame_d(LIST)
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

/// Logged in, `READY` (real shape) received, nothing selected.
fn ready_app() -> App {
    let mut app = new_app();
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
    app
}

/// The op 14 frames among `effects`, as requests.
/// The op 14 frames among `effects`, without the thread subscriptions (Text chat 38,
/// `chat_channel_kinds.rs`), which are frames of their own.
fn lazy_requests(effects: &[Effect]) -> Vec<LazyRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(frame) if frame.op == Opcode::LazyRequest => {
                Some(serde_json::from_value(frame.d.clone().expect("d")).expect("a lazy request"))
            }
            _ => None,
        })
        .filter(|request: &LazyRequest| {
            !request.subscriptions.values().all(|subscription| {
                subscription.threads.is_some() || subscription.thread_member_lists.is_some()
            })
        })
        .collect()
}

fn select(app: &mut App, channel: Snowflake) -> Vec<LazyRequest> {
    let mut sent = lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD)))));
    sent.extend(lazy_requests(
        &app.apply(CoreEvent::User(UserAction::SelectChannel(channel))),
    ));
    sent
}

fn subscribe_list(channel: Snowflake, ranges: Vec<MemberListRange>) -> GuildSubscription {
    GuildSubscription {
        active: Some(true),
        member_list_channels: Some([(channel, ranges)].into()),
        ..GuildSubscription::default()
    }
}

fn first_window() -> Vec<MemberListRange> {
    vec![MemberListRange(0, 99)]
}

/// The member list as (label, count, [(user, status)]).
/// A group as (label, count, [(user, status)]).
type Group = (String, u64, Vec<(Snowflake, UserStatus)>);

fn summary(app: &App) -> Vec<Group> {
    member_list(app, GUILD)
        .into_iter()
        .map(|group| {
            let label = match (group.kind, &group.role) {
                (MemberGroupKind::Role, Some(role)) => role.name.clone(),
                (MemberGroupKind::Offline, _) => "Offline".to_owned(),
                _ => "Online".to_owned(),
            };
            let members = group
                .members
                .into_iter()
                .map(|(member, status)| (member.user.id(), status))
                .collect();
            (label, group.count, members)
        })
        .collect()
}

#[test]
fn selecting_a_guild_channel_subscribes_like_the_web_app() {
    let mut app = ready_app();
    let sent = lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD)))));
    assert_eq!(
        sent,
        [LazyRequest::guild(
            GUILD,
            GuildSubscription {
                active: Some(true),
                sync: Some(true),
                ..GuildSubscription::default()
            }
        )],
        "a selected guild is made active and synced once per session"
    );
    let sent = lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL))));
    assert_eq!(
        sent,
        [LazyRequest::guild(
            GUILD,
            subscribe_list(GENERAL, first_window())
        )]
    );
    // Nothing changed: nothing is sent again.
    assert!(
        lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)))).is_empty()
    );
}

#[test]
fn before_the_answer_the_list_is_what_ready_had() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    assert_eq!(
        summary(&app),
        [(
            "Moderators".to_owned(),
            1,
            vec![(CHARLIE, UserStatus::Online)]
        )],
        "only the logged-in user, as READY carries"
    );
}

#[test]
fn the_answer_fills_the_list_users_and_presences() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", list()));

    assert_eq!(
        summary(&app),
        [
            (
                "Moderators".to_owned(),
                1,
                vec![(CHARLIE, UserStatus::Online)]
            ),
            ("Online".to_owned(), 1, vec![(ADA, UserStatus::Idle)]),
            ("Offline".to_owned(), 1, vec![(RELAY, UserStatus::Offline)]),
        ]
    );
    assert_eq!(status_of(&app, ADA), UserStatus::Idle);
    assert_eq!(
        app.users.get(RELAY).map(|user| user.username.as_str()),
        Some("relay")
    );
    assert_eq!(
        display_name(&app, ADA, Some(GUILD)),
        "ada",
        "the nickname of the row"
    );
    let record = &app.guilds.by_id[&GUILD];
    assert!(record.members.contains_key(&RELAY), "members are hydrated");
    assert_eq!(record.members[&ADA].nick.as_deref(), Some("ada"));

    // The list is complete (six rows): no further range is asked for.
    assert!(
        lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)))).is_empty()
    );
}

#[test]
fn every_update_replaces_its_ranges() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", list()));

    // relay comes online: the server resends the range with relay in "online".
    let mut d = list();
    d["online_count"] = json!(3);
    d["groups"] = json!([
        {"id": MODERATORS.to_string(), "count": 1},
        {"id": "online", "count": 2},
    ]);
    let items = d["ops"][0]["items"].as_array_mut().expect("items");
    let mut relay = items[5].clone();
    let relay_user = relay["member"]["user"].clone();
    relay["member"]["presence"] = json!({"user": relay_user, "status": "dnd", "mobile": false, "afk": false, "custom_status": null});
    items.truncate(4);
    items[2]["group"]["count"] = json!(2);
    items.push(relay);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", d));

    assert_eq!(
        summary(&app),
        [
            (
                "Moderators".to_owned(),
                1,
                vec![(CHARLIE, UserStatus::Online)]
            ),
            (
                "Online".to_owned(),
                2,
                vec![(ADA, UserStatus::Idle), (RELAY, UserStatus::Dnd)]
            ),
        ]
    );
}

#[test]
fn a_bad_row_costs_that_row_only() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    let mut d = list();
    d["ops"][0]["items"][3]["member"]["joined_at"] = json!("yesterday");
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", d));
    assert_eq!(
        summary(&app),
        [
            (
                "Moderators".to_owned(),
                1,
                vec![(CHARLIE, UserStatus::Online)]
            ),
            ("Online".to_owned(), 1, vec![]),
            ("Offline".to_owned(), 1, vec![(RELAY, UserStatus::Offline)]),
        ],
        "relay stays in the row the server put her in"
    );
}

#[test]
fn updates_for_another_list_are_ignored() {
    let mut app = ready_app();
    // Not subscribed at all yet.
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", list()));
    assert!(
        app.member_lists.get(GUILD).is_none(),
        "an update nobody asked for is not kept"
    );
    // Its members, users and presences still count: they are true whatever list they came in.
    assert_eq!(status_of(&app, ADA), UserStatus::Idle);
    assert!(app.guilds.by_id[&GUILD].members.contains_key(&RELAY));

    select(&mut app, GENERAL);
    let mut staff = list();
    staff["id"] = json!(STAFF.to_string());
    staff["channel_id"] = json!(STAFF.to_string());
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", staff));
    assert!(
        app.member_lists.get(GUILD).is_none(),
        "#staff's list is not #general's"
    );
}

#[test]
fn another_channel_moves_the_subscription_and_drops_late_updates() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", list()));

    let sent = lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectChannel(STAFF))));
    assert_eq!(
        sent,
        [LazyRequest::guild(
            GUILD,
            subscribe_list(STAFF, first_window())
        )]
    );
    // Until #staff's list arrives, #general's is shown.
    assert_eq!(summary(&app).len(), 3);

    let mut staff = list();
    staff["id"] = json!(STAFF.to_string());
    staff["channel_id"] = json!(STAFF.to_string());
    staff["member_count"] = json!(1);
    staff["online_count"] = json!(1);
    staff["groups"] = json!([{"id": MODERATORS.to_string(), "count": 1}]);
    staff["ops"][0]["items"]
        .as_array_mut()
        .expect("items")
        .truncate(2);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", staff));
    assert_eq!(
        summary(&app),
        [(
            "Moderators".to_owned(),
            1,
            vec![(CHARLIE, UserStatus::Online)]
        )]
    );

    // A late update of #general's list changes nothing.
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", list()));
    assert_eq!(summary(&app).len(), 1);

    // A category has no member list.
    assert!(
        lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectChannel(LOBBY)))).is_empty()
    );
}

/// #195: the ranges follow the viewport the UI reports, not the length of the list. Until one
/// is reported, the list is subscribed with its first page only, however long it is.
#[test]
fn a_long_list_asks_for_the_first_page_until_a_viewport_says_otherwise() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    let mut d = list();
    // 1 + 1 + 1 + 1 + 1 + 247 rows: 252.
    d["member_count"] = json!(249);
    d["groups"][2]["count"] = json!(247);
    let effects = app.apply(event("GUILD_MEMBER_LIST_UPDATE", d.clone()));
    assert!(lazy_requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        summary(&app)[2].1,
        247,
        "the header counts the rows not loaded yet"
    );

    d["member_count"] = json!(5000);
    d["groups"][2]["count"] = json!(4997);
    let effects = app.apply(event("GUILD_MEMBER_LIST_UPDATE", d));
    assert!(lazy_requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.member_lists.desired(GUILD), first_window());
}

#[test]
fn rows_of_a_later_range_join_the_first() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    let mut d = list();
    d["groups"][2]["count"] = json!(101);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", d.clone()));
    // The list is scrolled to its end: the second page is subscribed after the settle.
    let effects = app.apply(CoreEvent::User(UserAction::MemberListViewport {
        guild_id: GUILD,
        channel_id: GENERAL,
        first: 90,
        last: 105,
        buffer: 1,
    }));
    let settle = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == SETTLE_AFTER => Some(*id),
            _ => None,
        })
        .expect("a settle timer");
    assert_eq!(
        lazy_requests(&app.apply(CoreEvent::Timer(settle))),
        [LazyRequest::guild(
            GUILD,
            subscribe_list(
                GENERAL,
                vec![MemberListRange(0, 99), MemberListRange(100, 199)]
            )
        )]
    );

    // The second range: row 100 is someone offline, ada's twin.
    let twin = json!({"member": {
        "user": {"id": "1554240000000000009", "username": "twin", "discriminator": "0000"},
        "roles": [],
        "joined_at": "2026-10-05T09:30:00.000Z",
        "presence": {"status": "offline", "mobile": false, "afk": false},
    }});
    d["ops"] = json!([{"op": "SYNC", "range": [100, 199], "items": [twin]}]);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", d));
    let offline = &summary(&app)[2];
    assert_eq!(offline.1, 101);
    assert_eq!(
        offline.2,
        [
            (RELAY, UserStatus::Offline),
            (Snowflake(1_554_240_000_000_000_009), UserStatus::Offline)
        ]
    );
}

#[test]
fn nothing_is_sent_without_a_live_session_and_everything_again_after_a_reconnect() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", list()));

    // The connection drops: nothing can be sent, and the list stays on screen.
    assert!(
        lazy_requests(&app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting))).is_empty()
    );
    assert!(
        lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectChannel(STAFF)))).is_empty()
    );
    assert!(lazy_requests(&app.apply(CoreEvent::GatewayState(GatewayState::Resuming))).is_empty());
    assert_eq!(summary(&app).len(), 3);

    // Resumed: the guild is asked for again; the list held before the drop is dropped,
    // and the shown one subscribed once the timer has run (#706).
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    assert_eq!(
        lazy_requests(&effects),
        [
            LazyRequest::guild(
                GUILD,
                GuildSubscription {
                    member_list_channels: Some([(GENERAL, Vec::new())].into()),
                    ..GuildSubscription::default()
                }
            ),
            LazyRequest::guild(
                GUILD,
                GuildSubscription {
                    active: Some(true),
                    sync: Some(true),
                    ..GuildSubscription::default()
                }
            ),
        ]
    );
    let sent = lazy_requests(&app.apply(CoreEvent::Timer(refresh_timer(&effects))));
    assert_eq!(
        sent,
        [LazyRequest::guild(
            GUILD,
            subscribe_list(STAFF, first_window())
        )]
    );

    // A new session forgets the lists and subscribes again.
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    let sent = lazy_requests(&app.apply(event("READY", real_ready())));
    assert_eq!(sent.len(), 1);
    assert!(app.member_lists.by_guild.is_empty());
    assert_eq!(
        summary(&app).len(),
        1,
        "back to what READY has until the answer"
    );
}

/// The timer [`REFRESH_AFTER`] asked for among `effects`.
fn refresh_timer(effects: &[Effect]) -> TimerId {
    let timers: Vec<TimerId> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == REFRESH_AFTER => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(timers.len(), 1, "one refresh timer: {effects:?}");
    timers[0]
}

/// #706: the server does not replay member list updates on a resume and answers the same
/// ranges with nothing, so a resumed session drops its list and subscribes it again; the
/// answer replaces what was missed.
#[test]
fn a_resume_gets_the_member_list_afresh() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", list()));
    let before = summary(&app);
    assert_eq!(before.len(), 3);

    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    app.apply(CoreEvent::GatewayState(GatewayState::Connecting));
    app.apply(CoreEvent::GatewayState(GatewayState::Resuming));
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    let sent = lazy_requests(&effects);
    assert_eq!(
        sent[0],
        LazyRequest::guild(
            GUILD,
            GuildSubscription {
                member_list_channels: Some([(GENERAL, Vec::new())].into()),
                ..GuildSubscription::default()
            }
        ),
        "the held list is dropped first"
    );
    assert!(
        sent[1..]
            .iter()
            .all(|request| request.subscriptions[&GUILD].member_list_channels.is_none()),
        "and not subscribed in the same breath: {sent:?}"
    );
    assert_eq!(summary(&app), before, "the list stays on screen meanwhile");
    // Nothing the user does subscribes it before the timer.
    assert!(
        lazy_requests(&app.apply(CoreEvent::User(UserAction::ToggleMemberList)))
            .iter()
            .chain(&lazy_requests(
                &app.apply(CoreEvent::User(UserAction::ToggleMemberList))
            ))
            .all(|request| request.subscriptions[&GUILD].member_list_channels.is_none())
    );

    let sent = lazy_requests(&app.apply(CoreEvent::Timer(refresh_timer(&effects))));
    assert_eq!(
        sent,
        [LazyRequest::guild(
            GUILD,
            subscribe_list(GENERAL, first_window())
        )]
    );

    // The answer is current: relay came online while the connection was down.
    let mut d = list();
    let relay_row = d["ops"][0]["items"]
        .as_array()
        .expect("items")
        .iter()
        .position(|item| item["member"]["user"]["id"] == json!(RELAY.to_string()))
        .expect("relay's row");
    let mut items = d["ops"][0]["items"].as_array().expect("items").clone();
    let relay = items.remove(relay_row);
    items.retain(|item| item["group"]["id"] != json!("offline"));
    let online = items
        .iter()
        .position(|item| item["group"]["id"] == json!("online"))
        .expect("online group");
    let mut relay = relay;
    relay["member"]["presence"] = json!({
        "user": {"id": RELAY.to_string()},
        "status": "online",
        "mobile": false,
        "afk": false,
    });
    items.insert(online + 1, relay);
    items[online]["group"]["count"] = json!(2);
    d["ops"][0]["items"] = json!(items);
    d["groups"] = json!(
        items
            .iter()
            .filter_map(|item| item.get("group").cloned())
            .collect::<Vec<_>>()
    );
    d["online_count"] = json!(3);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", d));
    let after = summary(&app);
    assert_eq!(after.len(), 2, "{after:?}");
    assert_eq!(after[1].0, "Online");
    assert!(
        after[1].2.contains(&(RELAY, UserStatus::Online)),
        "{after:?}"
    );
}

/// A new session holds no list: nothing to drop, everything is asked for at once.
#[test]
fn a_new_session_subscribes_at_once() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", list()));
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    app.apply(CoreEvent::GatewayState(GatewayState::Identifying));
    let effects = app.apply(event("READY", real_ready()));
    assert_eq!(
        lazy_requests(&effects),
        [LazyRequest::guild(
            GUILD,
            GuildSubscription {
                sync: Some(true),
                ..subscribe_list(GENERAL, first_window())
            }
        )]
    );
    // No refresh round: the one timer of 1 s is the stall timer of the send (#195; it lasts as
    // long as `REFRESH_AFTER`, `member_list_ranges.rs` tests it).
    assert_eq!(
        effects
            .iter()
            .filter(
                |effect| matches!(effect, Effect::Schedule { after, .. } if *after == REFRESH_AFTER)
            )
            .count(),
        1
    );
}

#[test]
fn a_hidden_member_list_is_not_subscribed() {
    let mut app = ready_app();
    app.apply(CoreEvent::User(UserAction::ToggleMemberList));
    let sent = select(&mut app, GENERAL);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].subscriptions[&GUILD].member_list_channels, None);
    let sent = lazy_requests(&app.apply(CoreEvent::User(UserAction::ToggleMemberList)));
    assert_eq!(
        sent,
        [LazyRequest::guild(
            GUILD,
            subscribe_list(GENERAL, first_window())
        )]
    );
}

#[test]
fn guild_create_and_sync_keep_the_members_of_the_list() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", list()));

    // The guild restarts: its GUILD_CREATE carries only the user's own member.
    app.apply(event(
        "GUILD_DELETE",
        json!({"id": GUILD.to_string(), "unavailable": true}),
    ));
    let mut snapshot = real_ready()["guilds"][0].clone();
    let me = real_ready()["users"]
        .as_array()
        .expect("users")
        .iter()
        .find(|user| user["id"] == json!(CHARLIE.to_string()))
        .cloned()
        .expect("charlie");
    snapshot["members"][0]["user"] = me;
    app.apply(event("GUILD_CREATE", snapshot.clone()));
    assert!(app.guilds.by_id[&GUILD].members.contains_key(&RELAY));
    app.apply(event("GUILD_SYNC", snapshot));
    assert!(app.guilds.by_id[&GUILD].members.contains_key(&RELAY));
    assert_eq!(summary(&app).len(), 3);
}

#[test]
fn a_second_guild_gets_its_own_subscription() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    app.apply(event("GUILD_CREATE", frame_d(GUILD_CREATE)));
    let other: Snowflake = frame_d(GUILD_CREATE)["id"]
        .as_str()
        .expect("id")
        .parse()
        .expect("snowflake");
    let sent = lazy_requests(&app.apply(CoreEvent::User(UserAction::SelectGuild(Some(other)))));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].subscriptions[&other].sync, Some(true));
}

#[test]
fn logging_out_forgets_the_lists() {
    let mut app = ready_app();
    select(&mut app, GENERAL);
    app.apply(event("GUILD_MEMBER_LIST_UPDATE", list()));
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.member_lists.by_guild.is_empty());
}
