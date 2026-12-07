//! Member list ranges (#195): the range maths of `member_list::ranges` against the original
//! web client (`fixtures/member_list/ranges/`, written by `tools/member-list/range-fixtures.mjs`)
//! and against the server's limits; the windowed subscription the viewport action drives
//! (Task 2 of the plan); hydration and the recovery of ranges that do not arrive (Task 3).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use flaxative_core::ids::TimerId;
use flaxative_core::member_list::ranges::{
    MAX_BUFFER_ROWS, MAX_VISIBLE_SPAN, RESIDENT, contains, normalize, window, without,
};
use flaxative_core::member_list::{MAX_RECOVERIES, SETTLE_AFTER, STALL_AFTER};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, GatewayState, REFRESH_AFTER, UserAction,
};
use fluxer_proto::gateway::{
    LazyRequest, MEMBER_LIST_MAX_RANGES, MEMBER_LIST_RANGE_MAX_END, MEMBER_LIST_RANGE_ROWS,
    MemberListRange,
};
use fluxer_proto::{GatewayEvent, Opcode, Snowflake};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

fn fixtures() -> Vec<(String, Value)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/member_list/ranges");
    let mut out: Vec<(String, Value)> = std::fs::read_dir(&dir)
        .expect("fixtures/member_list/ranges")
        .map(|entry| {
            let path = entry.expect("a fixture").path();
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .expect("a file name")
                .to_owned();
            let text = std::fs::read_to_string(&path).expect("a readable fixture");
            (name, serde_json::from_str(&text).expect("a JSON fixture"))
        })
        .collect();
    out.sort_by(|(left, _), (right, _)| left.cmp(right));
    out
}

fn ranges_of(value: &Value) -> Vec<MemberListRange> {
    value
        .as_array()
        .expect("an array of ranges")
        .iter()
        .map(|range| {
            let pair = range.as_array().expect("a range");
            MemberListRange(
                pair[0].as_u64().expect("a start"),
                pair[1].as_u64().expect("an end"),
            )
        })
        .collect()
}

#[test]
fn ranges_match_the_original() {
    let cases: Vec<_> = fixtures()
        .into_iter()
        .filter(|(name, _)| name.starts_with("window_"))
        .collect();
    assert!(cases.len() >= 15, "the window fixtures are there");
    for (name, case) in cases {
        let first = case["first"].as_u64().expect("first");
        let last = case["last"].as_u64().expect("last");
        let buffer = u16::try_from(case["buffer"].as_u64().expect("buffer")).expect("a u16");
        let total = case["total"].as_u64();
        assert_eq!(
            window(first, last, buffer, total),
            ranges_of(&case["ranges"]),
            "{name}"
        );
    }
}

#[test]
fn normalize_matches_the_original() {
    let cases: Vec<_> = fixtures()
        .into_iter()
        .filter(|(name, _)| name.starts_with("normalize_"))
        .collect();
    assert!(cases.len() >= 7, "the normalize fixtures are there");
    for (name, case) in cases {
        assert_eq!(
            normalize(&ranges_of(&case["input"])),
            ranges_of(&case["output"]),
            "{name}"
        );
    }
}

/// What the server accepts and the original sends: at most 10 ranges, each at most 100 rows,
/// none past row 100,000, sorted and disjoint.
fn assert_valid_for_the_server(ranges: &[MemberListRange]) {
    assert!(ranges.len() <= MEMBER_LIST_MAX_RANGES, "{ranges:?}");
    for MemberListRange(start, end) in ranges {
        assert!(start <= end, "{ranges:?}");
        assert!(end - start < MEMBER_LIST_RANGE_ROWS, "{ranges:?}");
        assert!(*end <= MEMBER_LIST_RANGE_MAX_END, "{ranges:?}");
    }
    for pair in ranges.windows(2) {
        assert!(pair[0].1 < pair[1].0, "sorted and disjoint: {ranges:?}");
    }
}

fn any_total() -> impl Strategy<Value = Option<u64>> {
    prop_oneof![
        Just(None),
        Just(Some(0)),
        (1u64..5_000).prop_map(Some),
        (1u64..200_000).prop_map(Some),
        any::<u64>().prop_map(Some),
    ]
}

fn any_row() -> impl Strategy<Value = u64> {
    prop_oneof![0u64..5_000, 0u64..200_000, any::<u64>()]
}

/// Rows `from..=to` as a set.
fn row_set(ranges: &[MemberListRange]) -> BTreeSet<u64> {
    ranges
        .iter()
        .flat_map(|MemberListRange(start, end)| *start..=*end)
        .collect()
}

fn small_ranges() -> impl Strategy<Value = Vec<MemberListRange>> {
    prop::collection::vec(
        (0u64..3_000, 0u64..250).prop_map(|(start, length)| MemberListRange(start, start + length)),
        0..14,
    )
}

proptest! {
    #[test]
    fn window_is_always_valid_for_the_server(
        first in any_row(),
        last in any_row(),
        buffer in any::<u16>(),
        total in any_total(),
    ) {
        assert_valid_for_the_server(&window(first, last, buffer, total));
    }

    #[test]
    fn resident_is_always_first(
        first in any_row(),
        last in any_row(),
        buffer in any::<u16>(),
        total in any_total(),
    ) {
        let ranges = window(first, last, buffer, total);
        prop_assert_eq!(ranges.first(), Some(&RESIDENT));
    }

    /// Every row wanted (the viewport and its buffer, cut to the list) is in a range, when the
    /// pages it touches and the resident range fit in 10 ranges (past that the original drops
    /// the furthest pages too).
    #[test]
    fn the_wanted_rows_are_covered(
        first in 0u64..120_000,
        span in 0u64..MAX_VISIBLE_SPAN,
        buffer in 0..=MAX_BUFFER_ROWS,
        total in 1u64..120_000,
    ) {
        let last = first + span;
        let ranges = window(first, last, buffer, Some(total));
        let from = first.saturating_sub(u64::from(buffer));
        let to = (last + u64::from(buffer)).min(total - 1).min(MEMBER_LIST_RANGE_MAX_END);
        prop_assume!(from <= to);
        let first_page = from / MEMBER_LIST_RANGE_ROWS;
        let pages = to / MEMBER_LIST_RANGE_ROWS - first_page + 1 + u64::from(first_page > 0);
        prop_assume!(pages <= MEMBER_LIST_MAX_RANGES as u64);
        for row in from..=to {
            prop_assert!(contains(&ranges, row), "row {} not in {:?}", row, ranges);
        }
    }

    #[test]
    fn normalize_is_valid_for_the_server_and_idempotent(ranges in small_ranges()) {
        let once = normalize(&ranges);
        assert_valid_for_the_server(&once);
        prop_assert_eq!(normalize(&once), once);
    }

    /// `without` takes exactly the rows of `b` out of `a`; put back, they give `a` again.
    #[test]
    fn without_then_union_is_the_original(a in small_ranges(), b in small_ranges()) {
        let a = normalize(&a);
        let rest = without(&a, &b);
        let rest_rows = row_set(&rest);
        let a_rows = row_set(&a);
        let b_rows = row_set(&b);
        prop_assert_eq!(
            &rest_rows,
            &a_rows.difference(&b_rows).copied().collect::<BTreeSet<_>>()
        );
        // The ranges of `a` that `b` names (as the recovery takes out missing ranges of
        // `desired`): put back, `a` again.
        let taken: Vec<MemberListRange> =
            a.iter().copied().filter(|range| b.contains(range)).collect();
        let mut union = without(&a, &taken);
        union.extend(taken.iter().copied());
        prop_assert_eq!(normalize(&union), a.clone());
        for range in &rest {
            prop_assert!(range.0 <= range.1);
        }
    }
}

#[test]
fn the_action_is_clamped_by_window() {
    let huge = window(5_000, 1_000_000, u16::MAX, Some(u64::MAX));
    assert_valid_for_the_server(&huge);
    let clamped = window(
        5_000,
        5_000 + MAX_VISIBLE_SPAN - 1,
        MAX_BUFFER_ROWS,
        Some(u64::MAX),
    );
    assert_eq!(huge, clamped);
    assert_eq!(
        window(5_000, 10, 0, Some(10_000)),
        vec![RESIDENT, MemberListRange(5_000, 5_099)],
        "a last row above the first is the first"
    );
    assert_eq!(
        window(u64::MAX, u64::MAX, u16::MAX, Some(u64::MAX)),
        vec![RESIDENT],
        "rows past 100,000 are never asked for"
    );
}

#[test]
fn without_cuts_inside_ranges() {
    let a = [MemberListRange(0, 99), MemberListRange(1200, 1299)];
    assert_eq!(without(&a, &[MemberListRange(1200, 1299)]), vec![a[0]]);
    assert_eq!(without(&a, &[]), a.to_vec());
    assert_eq!(without(&a, &a), Vec::new());
    assert_eq!(
        without(&a, &[MemberListRange(10, 19), MemberListRange(1250, 2000)]),
        vec![
            MemberListRange(0, 9),
            MemberListRange(20, 99),
            MemberListRange(1200, 1249)
        ]
    );
}

#[test]
fn contains_is_inclusive() {
    let ranges = [MemberListRange(0, 99), MemberListRange(1200, 1299)];
    assert!(contains(&ranges, 0));
    assert!(contains(&ranges, 99));
    assert!(!contains(&ranges, 100));
    assert!(contains(&ranges, 1299));
    assert!(!contains(&ranges, 1300));
    assert!(!contains(&[], 0));
}

// --- The viewport action ---------------------------------------------------------------------

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);

fn frame_event(frame: &str) -> CoreEvent {
    let frame: Value = serde_json::from_str(frame).expect("a fixture frame");
    let name = frame["t"].as_str().expect("a dispatch name").to_owned();
    CoreEvent::Gateway(
        GatewayEvent::from_dispatch(&name, frame["d"].clone()).expect("a typed dispatch"),
    )
}

// --- The windowed subscription (Task 2) ------------------------------------------------------

const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
const OTHER_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_999);
/// A page further down the list than the first.
const FAR: MemberListRange = MemberListRange(1_200, 1_299);

/// Logged in, `READY`, the guild and #general shown with their member list; no answer yet.
fn shown_app() -> App {
    shown_app_with_effects().0
}

/// [`shown_app`], and the effects of showing #general (its first subscription).
fn shown_app_with_effects() -> (App, Vec<Effect>) {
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
    app.apply(frame_event(READY));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    let effects = app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    (app, effects)
}

/// The member row `row` of a long list: a made-up member with a made-up id.
fn member_item(row: u64) -> Value {
    json!({"member": {
        "user": {
            "id": (1_554_250_000_000_000_000u64 + row).to_string(),
            "username": format!("member{row}"),
            "discriminator": "0000",
        },
        "roles": [],
        "joined_at": "2026-10-05T09:30:00.000Z",
        "presence": {"status": "online", "mobile": false, "afk": false},
    }})
}

/// A `GUILD_MEMBER_LIST_UPDATE` of #general: one "online" group of `members` (so `members + 1`
/// rows), and a `SYNC` of `range` holding what the list has there.
fn long_list(members: u64, range: MemberListRange) -> CoreEvent {
    let MemberListRange(start, end) = range;
    let items: Vec<Value> = (start..=end.min(members))
        .map(|row| {
            if row == 0 {
                json!({"group": {"id": "online", "count": members}})
            } else {
                member_item(row)
            }
        })
        .collect();
    let d = json!({
        "guild_id": GUILD.to_string(),
        "id": GENERAL.to_string(),
        "channel_id": GENERAL.to_string(),
        "member_count": members,
        "online_count": members,
        "groups": [{"id": "online", "count": members}],
        "ops": [{"op": "SYNC", "range": [start, end], "items": items}],
    });
    CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_MEMBER_LIST_UPDATE", d).expect("a typed dispatch"),
    )
}

/// [`shown_app`] with the first page of a list of 2,999 members (3,000 rows).
fn long_app() -> App {
    let mut app = shown_app();
    app.apply(long_list(2_999, RESIDENT));
    assert_eq!(app.member_lists.by_guild[&GUILD].total_rows(), 3_000);
    app
}

fn viewport(app: &mut App, first: u64, last: u64, buffer: u16) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::MemberListViewport {
        guild_id: GUILD,
        channel_id: GENERAL,
        first,
        last,
        buffer,
    }))
}

/// The member list subscriptions among `effects`: channel and ranges, in order.
fn list_requests(effects: &[Effect]) -> Vec<(Snowflake, Vec<MemberListRange>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(frame) if frame.op == Opcode::LazyRequest => {
                let request: LazyRequest =
                    serde_json::from_value(frame.d.clone().expect("d")).expect("a lazy request");
                Some(request)
            }
            _ => None,
        })
        .flat_map(|request| {
            request
                .subscriptions
                .into_values()
                .filter_map(|subscription| subscription.member_list_channels)
                .flat_map(BTreeMap::into_iter)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The settle timer among `effects`, if one was asked for.
fn settle_timer(effects: &[Effect]) -> Option<TimerId> {
    let timers: Vec<TimerId> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == SETTLE_AFTER => Some(*id),
            _ => None,
        })
        .collect();
    assert!(timers.len() <= 1, "one settle timer at most: {effects:?}");
    timers.first().copied()
}

fn fire(app: &mut App, timer: TimerId) -> Vec<Effect> {
    app.apply(CoreEvent::Timer(timer))
}

/// The rows the client holds of #general's list.
fn held(app: &App) -> Vec<u64> {
    app.member_lists
        .by_guild
        .get(&GUILD)
        .map(|list| list.rows.keys().copied().collect())
        .unwrap_or_default()
}

/// A viewport at row 1,220 committed: `[[0, 99], [1200, 1299]]` desired and sent. Returns the
/// stall timer the send armed.
fn commit_far(app: &mut App) -> TimerId {
    let effects = viewport(app, 1_220, 1_240, 12);
    let timer = settle_timer(&effects).expect("a settle timer");
    let effects = fire(app, timer);
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT, FAR])]);
    assert_eq!(app.member_lists.desired(GUILD), [RESIDENT, FAR]);
    one_second_timer(&effects).expect("the stall timer")
}

#[test]
fn a_new_list_is_subscribed_at_once_with_the_resident_range() {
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
    app.apply(frame_event(READY));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    let effects = app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT])]);
    assert_eq!(
        settle_timer(&effects),
        None,
        "the first request does not wait"
    );
    assert_eq!(app.member_lists.desired(GUILD), [RESIDENT]);
    assert_eq!(
        app.member_lists.desired(OTHER_GUILD),
        [RESIDENT],
        "a guild without a shown list"
    );
}

#[test]
fn a_viewport_inside_the_first_page_sends_nothing() {
    let mut app = long_app();
    for (first, last, buffer) in [(0, 20, 12), (60, 80, 12), (0, 0, 1)] {
        let effects = viewport(&mut app, first, last, buffer);
        assert!(effects.is_empty(), "{effects:?}");
    }
    assert_eq!(app.member_lists.desired(GUILD), [RESIDENT]);
}

#[test]
fn a_viewport_further_down_waits_50_ms_then_sends() {
    let mut app = long_app();
    let effects = viewport(&mut app, 1_220, 1_240, 12);
    assert!(
        list_requests(&effects).is_empty(),
        "nothing before the timer"
    );
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Schedule { .. }))
            .count(),
        1
    );
    let timer = settle_timer(&effects).expect("a 50 ms timer");
    assert_eq!(
        app.member_lists.desired(GUILD),
        [RESIDENT],
        "not desired before it fires"
    );
    assert_eq!(
        list_requests(&fire(&mut app, timer)),
        [(GENERAL, vec![RESIDENT, FAR])]
    );
    assert_eq!(app.member_lists.desired(GUILD), [RESIDENT, FAR]);
    // Firing again (a stale timer) changes nothing.
    assert!(fire(&mut app, timer).is_empty());
}

#[test]
fn a_newer_viewport_replaces_the_pending_one() {
    let mut app = long_app();
    let first = settle_timer(&viewport(&mut app, 1_220, 1_240, 12)).expect("a timer");
    let second = settle_timer(&viewport(&mut app, 2_020, 2_040, 12)).expect("a new timer");
    assert_ne!(first, second);
    assert!(list_requests(&fire(&mut app, first)).is_empty());
    assert_eq!(app.member_lists.desired(GUILD), [RESIDENT]);
    assert_eq!(
        list_requests(&fire(&mut app, second)),
        [(GENERAL, vec![RESIDENT, MemberListRange(2_000, 2_099)])]
    );
}

#[test]
fn back_to_the_desired_ranges_drops_the_pending_change() {
    let mut app = long_app();
    let timer = settle_timer(&viewport(&mut app, 1_220, 1_240, 12)).expect("a timer");
    let effects = viewport(&mut app, 0, 20, 12);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(fire(&mut app, timer).is_empty());
    assert_eq!(app.member_lists.desired(GUILD), [RESIDENT]);
}

#[test]
fn prune_on_commit() {
    let mut app = long_app();
    commit_far(&mut app);
    app.apply(long_list(2_999, FAR));
    let rows = held(&app);
    assert!(rows.contains(&0) && rows.contains(&99));
    assert!(rows.contains(&1_200) && rows.contains(&1_299));
    assert_eq!(rows.len(), 200);

    let timer = settle_timer(&viewport(&mut app, 2_020, 2_040, 12)).expect("a timer");
    assert!(
        held(&app).contains(&1_250),
        "kept until the change is committed"
    );
    fire(&mut app, timer);
    assert_eq!(
        held(&app),
        (0..100).collect::<Vec<u64>>(),
        "only the resident rows are left"
    );
}

#[test]
fn rows_outside_the_ranges_are_never_kept() {
    let mut app = long_app();
    app.apply(long_list(3_999, MemberListRange(500, 599)));
    assert!(held(&app).iter().all(|row| *row <= 99), "{:?}", held(&app));
    let list = &app.member_lists.by_guild[&GUILD];
    assert_eq!(list.member_count, 3_999, "the counts are taken");
    assert_eq!(list.groups[0].count, 3_999, "the groups are taken");
    assert_eq!(list.total_rows(), 4_000);
}

#[test]
fn the_total_changing_recomputes_the_ranges_without_the_ui() {
    let mut app = long_app();
    let timer = settle_timer(&viewport(&mut app, 2_950, 2_970, 12)).expect("a timer");
    assert_eq!(
        list_requests(&fire(&mut app, timer)),
        [(GENERAL, vec![RESIDENT, MemberListRange(2_900, 2_999)])]
    );

    // The list shrinks to 1,000 rows: its last page is now 900-999.
    let effects = app.apply(long_list(999, RESIDENT));
    assert!(
        list_requests(&effects).is_empty(),
        "the change settles first"
    );
    let timer = settle_timer(&effects).expect("a settle timer");
    assert_eq!(
        list_requests(&fire(&mut app, timer)),
        [(GENERAL, vec![RESIDENT, MemberListRange(900, 999)])]
    );
    // An update that changes nothing asks for nothing.
    let effects = app.apply(long_list(999, RESIDENT));
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn a_channel_change_abandons_the_pending_ranges() {
    let mut app = long_app();
    let timer = settle_timer(&viewport(&mut app, 1_220, 1_240, 12)).expect("a timer");
    let effects = app.apply(CoreEvent::User(UserAction::SelectChannel(STAFF)));
    assert_eq!(list_requests(&effects), [(STAFF, vec![RESIDENT])]);
    assert!(fire(&mut app, timer).is_empty());
    assert_eq!(app.member_lists.desired(GUILD), [RESIDENT]);
}

#[test]
fn closing_the_member_list_forgets_the_viewport() {
    let mut app = long_app();
    commit_far(&mut app);
    app.apply(long_list(2_999, FAR));
    let effects = app.apply(CoreEvent::User(UserAction::ToggleMemberList));
    assert!(list_requests(&effects).is_empty());
    assert_eq!(app.member_lists.desired(GUILD), [RESIDENT]);
    assert!(held(&app).iter().all(|row| *row <= 99));

    let effects = app.apply(CoreEvent::User(UserAction::ToggleMemberList));
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT])]);
    // The viewport is forgotten: an update does not bring the far page back.
    let effects = app.apply(long_list(2_999, RESIDENT));
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn a_viewport_for_another_channel_is_ignored() {
    let mut app = long_app();
    for (guild_id, channel_id) in [(GUILD, STAFF), (OTHER_GUILD, GENERAL)] {
        let effects = app.apply(CoreEvent::User(UserAction::MemberListViewport {
            guild_id,
            channel_id,
            first: 1_220,
            last: 1_240,
            buffer: 12,
        }));
        assert!(effects.is_empty(), "{effects:?}");
    }
    assert_eq!(app.member_lists.desired(GUILD), [RESIDENT]);
    // Nor is it remembered for when the list changes.
    assert!(app.apply(long_list(3_999, RESIDENT)).is_empty());
}

#[test]
fn a_reconnect_sends_the_desired_ranges() {
    let mut app = long_app();
    commit_far(&mut app);
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    app.apply(CoreEvent::GatewayState(GatewayState::Identifying));
    let effects = app.apply(frame_event(READY));
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT, FAR])]);
    // The answer to the first range of the new session keeps the ranges.
    let effects = app.apply(long_list(2_999, RESIDENT));
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn a_resume_refresh_subscribes_the_desired_ranges() {
    let mut app = long_app();
    commit_far(&mut app);
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    app.apply(CoreEvent::GatewayState(GatewayState::Resuming));
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    assert_eq!(list_requests(&effects), [(GENERAL, Vec::new())]);
    let refresh = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == REFRESH_AFTER => Some(*id),
            _ => None,
        })
        .expect("the refresh timer");
    assert_eq!(
        list_requests(&fire(&mut app, refresh)),
        [(GENERAL, vec![RESIDENT, FAR])]
    );
}

#[test]
fn a_disconnect_drops_the_pending_ranges() {
    let mut app = long_app();
    let timer = settle_timer(&viewport(&mut app, 1_220, 1_240, 12)).expect("a timer");
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    assert!(fire(&mut app, timer).is_empty());
    assert_eq!(app.member_lists.desired(GUILD), [RESIDENT]);
}

#[test]
fn the_action_is_clamped() {
    let mut app = shown_app();
    app.apply(long_list(99_999, RESIDENT));
    for (first, last, buffer) in [
        (5_000, 1_000_000, u16::MAX),
        (5_000, 10, u16::MAX),
        (u64::MAX, u64::MAX, u16::MAX),
        (99_950, u64::MAX, 300),
    ] {
        let effects = viewport(&mut app, first, last, buffer);
        if let Some(timer) = settle_timer(&effects) {
            for (_, ranges) in list_requests(&fire(&mut app, timer)) {
                assert_valid_for_the_server(&ranges);
                assert_eq!(ranges[0], RESIDENT);
            }
        }
        assert_valid_for_the_server(app.member_lists.desired(GUILD));
    }
}

#[derive(Clone, Debug)]
enum Step {
    Viewport { first: u64, span: u64, buffer: u16 },
    Fire(usize),
    Update { members: u64, page: u64 },
}

fn any_step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0u64..6_000, 0u64..60, 0u16..300).prop_map(|(first, span, buffer)| Step::Viewport {
            first,
            span,
            buffer
        }),
        any::<usize>().prop_map(Step::Fire),
        (0u64..5_000, 0u64..60).prop_map(|(members, page)| Step::Update { members, page }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn held_rows_are_inside_desired(steps in prop::collection::vec(any_step(), 1..24)) {
        let mut app = shown_app();
        let mut timers: Vec<TimerId> = Vec::new();
        for step in steps {
            let effects = match step {
                Step::Viewport { first, span, buffer } => {
                    viewport(&mut app, first, first + span, buffer)
                }
                Step::Fire(index) if !timers.is_empty() => {
                    let timer = timers[index % timers.len()];
                    fire(&mut app, timer)
                }
                Step::Fire(_) => Vec::new(),
                Step::Update { members, page } => app.apply(long_list(
                    members,
                    MemberListRange(page * 100, page * 100 + 99),
                )),
            };
            timers.extend(effects.iter().filter_map(|effect| match effect {
                Effect::Schedule { id, .. } => Some(*id),
                _ => None,
            }));
            for (_, ranges) in list_requests(&effects) {
                assert_valid_for_the_server(&ranges);
            }
            let desired = app.member_lists.desired(GUILD).to_vec();
            assert_valid_for_the_server(&desired);
            if let Some(list) = app.member_lists.by_guild.get(&GUILD) {
                for row in list.rows.keys() {
                    prop_assert!(contains(&desired, *row), "row {} outside {:?}", row, desired);
                    prop_assert!(*row < list.total_rows(), "row {} past the list", row);
                }
            }
        }
    }
}

// --- Hydration and the recovery (Task 3) -----------------------------------------------------

/// The one timer of [`STALL_AFTER`] (the stall timer, or a recovery's `regain` timer, which
/// waits as long) among `effects`, if one was asked for.
fn one_second_timer(effects: &[Effect]) -> Option<TimerId> {
    assert_eq!(
        STALL_AFTER, REFRESH_AFTER,
        "the two halves of a recovery are 1 s apart"
    );
    let timers: Vec<TimerId> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == STALL_AFTER => Some(*id),
            _ => None,
        })
        .collect();
    assert!(timers.len() <= 1, "one 1 s timer at most: {effects:?}");
    timers.first().copied()
}

/// A `GUILD_MEMBER_LIST_UPDATE` of #general with `groups` (id, count) and one `SYNC` of `range`
/// holding `items`.
fn list_update(groups: &[(&str, u64)], range: MemberListRange, items: Vec<Value>) -> CoreEvent {
    let members: u64 = groups.iter().map(|(_, count)| count).sum();
    let groups: Vec<Value> = groups
        .iter()
        .map(|(id, count)| json!({"id": id, "count": count}))
        .collect();
    let d = json!({
        "guild_id": GUILD.to_string(),
        "id": GENERAL.to_string(),
        "channel_id": GENERAL.to_string(),
        "member_count": members,
        "online_count": members,
        "groups": groups,
        "ops": [{"op": "SYNC", "range": [range.0, range.1], "items": items}],
    });
    CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_MEMBER_LIST_UPDATE", d).expect("a typed dispatch"),
    )
}

/// Fires the stall timer `stall` with the ranges not hydrated: the recovery sends `rest`, then,
/// when its second timer fires, `full` again. Returns the next stall timer.
fn recover(
    app: &mut App,
    stall: TimerId,
    rest: &[MemberListRange],
    full: &[MemberListRange],
) -> TimerId {
    let effects = fire(app, stall);
    assert_eq!(list_requests(&effects), [(GENERAL, rest.to_vec())]);
    let regain = one_second_timer(&effects).expect("the second half waits 1 s");
    let effects = fire(app, regain);
    assert_eq!(list_requests(&effects), [(GENERAL, full.to_vec())]);
    one_second_timer(&effects).expect("the send arms the stall timer")
}

#[test]
fn hydrated_counts_headers_and_rows_past_the_end() {
    // Online 50 (header row 0, rows 1-50), offline 49 (header row 51, rows 52-100): 101 rows.
    // Only rows 1-50 arrive, without either header.
    let mut app = shown_app();
    app.apply(list_update(
        &[("online", 50), ("offline", 49)],
        MemberListRange(1, 50),
        (1..=50).map(member_item).collect(),
    ));
    let list = &app.member_lists.by_guild[&GUILD];
    assert_eq!(list.total_rows(), 101);
    assert!(
        list.hydrated(&[MemberListRange(0, 50)]),
        "a header row counts"
    );
    assert!(
        list.hydrated(&[MemberListRange(0, 51)]),
        "the second header too"
    );
    assert!(
        !list.hydrated(&[MemberListRange(0, 52)]),
        "row 52 is not held"
    );
    assert!(!list.hydrated(&[RESIDENT]));
    assert_eq!(
        list.missing(&[MemberListRange(0, 51), MemberListRange(52, 60), FAR]),
        [MemberListRange(52, 60)],
        "a range wholly past the end is not missing"
    );

    // 51 rows, all held: a range half past the end and one wholly past it are hydrated.
    app.apply(long_list(50, RESIDENT));
    let list = &app.member_lists.by_guild[&GUILD];
    assert_eq!(list.total_rows(), 51);
    assert!(list.hydrated(&[RESIDENT]));
    assert!(list.hydrated(&[MemberListRange(40, 139)]));
    assert!(list.hydrated(&[MemberListRange(200, 299)]));
    assert!(list.hydrated(&[]));
    assert!(list.missing(&[RESIDENT, FAR]).is_empty());

    // No payload yet: there is no list to be hydrated (the stall timer then recovers it,
    // `a_stalled_resident_range_unsubscribes_first`).
    assert!(!shown_app().member_lists.by_guild.contains_key(&GUILD));
}

#[test]
fn a_send_arms_the_stall_timer() {
    let (mut app, effects) = shown_app_with_effects();
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT])]);
    assert!(one_second_timer(&effects).is_some(), "{effects:?}");
    app.apply(long_list(2_999, RESIDENT));
    // A send of new ranges arms it again (`commit_far` checks it).
    commit_far(&mut app);
}

#[test]
fn an_answer_before_the_timer_settles_it() {
    let (mut app, effects) = shown_app_with_effects();
    let stall = one_second_timer(&effects).expect("the stall timer");
    app.apply(long_list(2_999, RESIDENT));
    let effects = fire(&mut app, stall);
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn a_stalled_range_is_dropped_and_asked_again() {
    let mut app = long_app();
    let stall = commit_far(&mut app);
    // Only `[0, 99]` is answered: `[1200, 1299]` never arrives.
    app.apply(long_list(2_999, RESIDENT));
    let effects = fire(&mut app, stall);
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT])]);
    let regain = one_second_timer(&effects).expect("the second half waits 1 s");
    assert_eq!(
        app.member_lists.desired(GUILD),
        [RESIDENT, FAR],
        "the desired ranges stay"
    );
    let effects = fire(&mut app, regain);
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT, FAR])]);
    assert!(
        one_second_timer(&effects).is_some(),
        "the stall timer again"
    );
    // The answer comes this time.
    app.apply(long_list(2_999, FAR));
    assert!(app.member_lists.by_guild[&GUILD].hydrated(&[RESIDENT, FAR]));
}

#[test]
fn a_stalled_resident_range_unsubscribes_first() {
    let (mut app, effects) = shown_app_with_effects();
    let stall = one_second_timer(&effects).expect("the stall timer");
    recover(&mut app, stall, &[], &[RESIDENT]);
}

#[test]
fn three_recoveries_then_quiet() {
    let (mut app, effects) = shown_app_with_effects();
    let mut stall = one_second_timer(&effects).expect("the stall timer");
    for _ in 0..MAX_RECOVERIES {
        stall = recover(&mut app, stall, &[], &[RESIDENT]);
    }
    let effects = fire(&mut app, stall);
    assert!(effects.is_empty(), "{effects:?}");
    // Nor does a viewport that keeps the ranges ask again.
    let effects = viewport(&mut app, 0, 20, 12);
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn new_ranges_reset_the_count_and_abandon_a_recovery() {
    let mut app = long_app();
    let mut stall = commit_far(&mut app);
    for _ in 1..MAX_RECOVERIES {
        stall = recover(&mut app, stall, &[RESIDENT], &[RESIDENT, FAR]);
    }
    // The last recovery allowed: its first half is out.
    let effects = fire(&mut app, stall);
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT])]);
    let regain = one_second_timer(&effects).expect("the second half waits 1 s");

    // The user scrolls on before the second half: the new ranges are sent at once.
    let next = MemberListRange(2_000, 2_099);
    let settle = settle_timer(&viewport(&mut app, 2_020, 2_040, 12)).expect("a settle timer");
    let effects = fire(&mut app, settle);
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT, next])]);
    let mut stall = one_second_timer(&effects).expect("the stall timer");
    let effects = fire(&mut app, regain);
    assert!(effects.is_empty(), "the recovery is abandoned: {effects:?}");

    // The count started again: three recoveries of the new ranges.
    for _ in 0..MAX_RECOVERIES {
        stall = recover(&mut app, stall, &[RESIDENT], &[RESIDENT, next]);
    }
    assert!(fire(&mut app, stall).is_empty());
}

#[test]
fn an_unchanged_viewport_checks_again() {
    let (mut app, effects) = shown_app_with_effects();
    let mut stall = one_second_timer(&effects).expect("the stall timer");
    for _ in 0..MAX_RECOVERIES {
        stall = recover(&mut app, stall, &[], &[RESIDENT]);
    }
    // A list of 51 rows arrives whole: hydrated, the count goes back to 0.
    app.apply(long_list(50, RESIDENT));
    assert!(fire(&mut app, stall).is_empty(), "a stale stall timer");
    let effects = viewport(&mut app, 0, 20, 12);
    assert!(effects.is_empty(), "hydrated: {effects:?}");

    // The list grows; the update brings rows 0-49 only, so rows 51-99 are missing.
    app.apply(long_list(2_999, MemberListRange(0, 49)));
    assert!(!app.member_lists.by_guild[&GUILD].hydrated(&[RESIDENT]));
    let effects = viewport(&mut app, 0, 20, 12);
    assert!(list_requests(&effects).is_empty());
    let stall = one_second_timer(&effects).expect("the viewport arms the stall timer");
    let effects = viewport(&mut app, 0, 21, 12);
    assert!(effects.is_empty(), "armed once: {effects:?}");
    // The count was reset, so it recovers.
    recover(&mut app, stall, &[], &[RESIDENT]);
}

#[test]
fn a_disconnect_abandons_the_recovery() {
    let mut app = long_app();
    let stall = commit_far(&mut app);
    let effects = fire(&mut app, stall);
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT])]);
    let regain = one_second_timer(&effects).expect("the second half waits 1 s");
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    assert!(fire(&mut app, regain).is_empty());
    app.apply(CoreEvent::GatewayState(GatewayState::Identifying));
    let effects = app.apply(frame_event(READY));
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT, FAR])]);
    assert!(one_second_timer(&effects).is_some(), "a new stall timer");
    assert!(fire(&mut app, regain).is_empty());
    assert!(fire(&mut app, stall).is_empty());
}

#[test]
fn a_resume_mid_recovery_runs_the_refresh_only() {
    let mut app = long_app();
    let stall = commit_far(&mut app);
    let regain = one_second_timer(&fire(&mut app, stall)).expect("the second half waits 1 s");
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    app.apply(CoreEvent::GatewayState(GatewayState::Resuming));
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    assert_eq!(list_requests(&effects), [(GENERAL, Vec::new())]);
    let refresh = one_second_timer(&effects).expect("the refresh timer");
    assert!(
        fire(&mut app, regain).is_empty(),
        "the recovery is abandoned"
    );
    let effects = fire(&mut app, refresh);
    assert_eq!(list_requests(&effects), [(GENERAL, vec![RESIDENT, FAR])]);
    assert!(one_second_timer(&effects).is_some(), "a new stall timer");
    assert!(fire(&mut app, regain).is_empty());
    assert!(fire(&mut app, refresh).is_empty());
}

/// Every order of `timers`.
fn orders(timers: &[TimerId]) -> Vec<Vec<TimerId>> {
    if timers.len() <= 1 {
        return vec![timers.to_vec()];
    }
    let mut out = Vec::new();
    for (index, timer) in timers.iter().enumerate() {
        let mut rest = timers.to_vec();
        rest.remove(index);
        for mut order in orders(&rest) {
            order.insert(0, *timer);
            out.push(order);
        }
    }
    out
}

#[test]
fn every_timer_is_told_apart() {
    // A settle timer (fired), a stall timer (fired: it started a recovery), the recovery's
    // `regain` timer (abandoned by the resume) and the resume's refresh timer: whatever the
    // order, only the refresh sends, once.
    let mut app = long_app();
    let settle = settle_timer(&viewport(&mut app, 1_220, 1_240, 12)).expect("a settle timer");
    let effects = fire(&mut app, settle);
    let stall = one_second_timer(&effects).expect("the stall timer");
    let regain = one_second_timer(&fire(&mut app, stall)).expect("the second half");
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    app.apply(CoreEvent::GatewayState(GatewayState::Resuming));
    let refresh = one_second_timer(&app.apply(CoreEvent::Gateway(GatewayEvent::Resumed)))
        .expect("the refresh timer");
    for order in orders(&[settle, stall, regain, refresh]) {
        let mut app = app.clone();
        let mut sent = Vec::new();
        for timer in &order {
            sent.extend(list_requests(&fire(&mut app, *timer)));
        }
        for timer in &order {
            sent.extend(list_requests(&fire(&mut app, *timer)));
        }
        assert_eq!(sent, [(GENERAL, vec![RESIDENT, FAR])], "{order:?}");
    }

    // A recovery waiting for its second half and a viewport waiting to settle: whatever the
    // order, the new ranges are sent last and no request goes out twice.
    let mut app = long_app();
    let stall = commit_far(&mut app);
    let regain = one_second_timer(&fire(&mut app, stall)).expect("the second half");
    let settle = settle_timer(&viewport(&mut app, 2_020, 2_040, 12)).expect("a settle timer");
    let next = vec![RESIDENT, MemberListRange(2_000, 2_099)];
    let table: [(&[TimerId], &[Vec<MemberListRange>]); 2] = [
        (&[regain, settle], &[vec![RESIDENT, FAR], next.clone()]),
        (&[settle, regain], std::slice::from_ref(&next)),
    ];
    for (order, expected) in table {
        let mut app = app.clone();
        let mut sent = Vec::new();
        for timer in order.iter().chain(order) {
            sent.extend(
                list_requests(&fire(&mut app, *timer))
                    .into_iter()
                    .map(|(_, ranges)| ranges),
            );
        }
        assert_eq!(sent, expected, "{order:?}");
    }
}
