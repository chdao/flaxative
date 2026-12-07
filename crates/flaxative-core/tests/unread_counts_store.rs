//! The unread count store (unread counts plan, Task 11; spec §7.1–§7.3): a count is trusted
//! only for the read marker it was made for and only up to its horizon; a live message from
//! someone else adds one, a delete takes one, reading zeroes, and the route's answer is
//! merged by the marker rule with the messages seen while it was on its way.
//!
//! Every instance here is the devserver's first world (`127.0.0.1:4567`); `flaxative-core`
//! sends nothing itself, and no effect of these tests is carried out.

use std::collections::BTreeSet;

use flaxative_core::{
    ApiRequest, ApiResult, App, ChannelUnread, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    GatewayState, UserAction, has_unread_messages, unread_count,
};
use fluxer_proto::models::UnreadCountsResponse;
use fluxer_proto::{GatewayEvent, LoginResponse, Message, Snowflake, WellKnown};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
/// A READY with one community: `#general`, `#news` (announcements) and `#staff`.
const READY_COUNTS: &str = include_str!("../../../fixtures/dailyuse/ready_unread_counts.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
const CHANNELS: [Snowflake; 3] = [GENERAL, NEWS, STAFF];

/// The user of the fixtures, and someone else.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

/// Message `n` (ids grow with `n`).
fn id(n: u64) -> Snowflake {
    Snowflake(1_554_250_000_000_000_000 + n)
}

fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn well_known() -> WellKnown {
    let base = first().as_str().trim_end_matches('/').to_owned();
    let ws = base.replacen("http", "ws", 1);
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", &ws)
        .replace("https://fluxer.forked.io", &base);
    serde_json::from_str(&text).expect("well_known fixture")
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// One channel as READY gives it: its newest message and its read state.
#[derive(Clone, Copy, Debug)]
struct Row {
    channel: Snowflake,
    /// The read marker; `None`: no read state.
    marker: Option<u64>,
    /// The channel's newest message.
    last: Option<u64>,
    /// `unread_count` and `unread_through` of the read state.
    count: Option<(u32, Option<u64>)>,
}

fn row(channel: Snowflake, marker: u64, last: u64, count: Option<(u32, u64)>) -> Row {
    Row {
        channel,
        marker: Some(marker),
        last: Some(last),
        count: count.map(|(count, through)| (count, Some(through))),
    }
}

/// The fixture's READY with `rows` for its three channels (a channel without a row has no
/// message and no read state).
fn ready_payload(session: &str, rows: &[Row]) -> Value {
    let frame: Value = serde_json::from_str(READY_COUNTS).expect("fixture frame");
    let mut d = frame["d"].clone();
    d["session_id"] = json!(session);
    d["gateway_features"] = json!(["unread_counts"]);
    for channel in d["guilds"][0]["channels"]
        .as_array_mut()
        .expect("the guild's channels")
    {
        let channel_id: u64 = channel["id"]
            .as_str()
            .and_then(|id| id.parse().ok())
            .expect("a channel id");
        let last = rows
            .iter()
            .find(|row| row.channel.0 == channel_id)
            .and_then(|row| row.last);
        channel["last_message_id"] = last.map_or(Value::Null, |n| json!(id(n).to_string()));
    }
    let states: Vec<Value> = rows
        .iter()
        .filter_map(|row| {
            let marker = row.marker?;
            let mut state = json!({
                "id": row.channel.to_string(),
                "mention_count": 0,
                "last_message_id": id(marker).to_string(),
                "last_pin_timestamp": null,
            });
            if let Some((count, through)) = row.count {
                state["unread_count"] = json!(count);
                state["unread_through"] = through.map_or(Value::Null, |n| json!(id(n).to_string()));
            }
            Some(state)
        })
        .collect();
    d["read_states"] = json!(states);
    d
}

/// A live READY of connection `session` with `rows`.
fn ready(app: &mut App, session: &str, rows: &[Row]) {
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: session.to_owned(),
    }));
    app.apply(dispatch("READY", ready_payload(session, rows)));
    assert!(app.unread_counts_supported(), "the READY grants it");
}

/// Logged in on the first world, with a first READY of `rows`. The planner is paused: these
/// tests ask with [`request`] when they choose (the planner's tests are
/// `tests/unread_counts_planner.rs`).
fn app(rows: &[Row]) -> App {
    let mut app = App::new(CoreConfig::new(first()));
    app.pause_unread_count_planner();
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    ready(&mut app, "s1", rows);
    assert_eq!(app.session.user().map(|user| user.id), Some(ME));
    app
}

fn message(channel: Snowflake, n: u64, author: Snowflake) -> Message {
    let frame: Value = serde_json::from_str(MESSAGE_CREATE).expect("fixture frame");
    let mut d = frame["d"].clone();
    d["id"] = json!(id(n).to_string());
    d["channel_id"] = json!(channel.to_string());
    d["author"]["id"] = json!(author.to_string());
    d["nonce"] = Value::Null;
    serde_json::from_value(d).expect("a message")
}

fn create(app: &mut App, channel: Snowflake, n: u64, author: Snowflake) {
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message(channel, n, author),
    ))));
}

fn delete(app: &mut App, channel: Snowflake, n: u64) {
    app.apply(dispatch(
        "MESSAGE_DELETE",
        json!({"id": id(n).to_string(), "channel_id": channel.to_string(), "guild_id": GUILD.to_string()}),
    ));
}

fn bulk_delete(app: &mut App, channel: Snowflake, ns: &[u64]) {
    let ids: Vec<String> = ns.iter().map(|n| id(*n).to_string()).collect();
    app.apply(dispatch(
        "MESSAGE_DELETE_BULK",
        json!({"ids": ids, "channel_id": channel.to_string(), "guild_id": GUILD.to_string()}),
    ));
}

fn ack(app: &mut App, channel: Snowflake, n: u64) {
    app.apply(dispatch(
        "MESSAGE_ACK",
        json!({"channel_id": channel.to_string(), "message_id": id(n).to_string(), "mention_count": 0}),
    ));
}

/// Starts a request for `channels` and returns its effect id.
fn request(app: &mut App, channels: &[Snowflake]) -> EffectId {
    let effects = app.request_unread_counts(channels);
    let requests: Vec<(EffectId, Vec<Snowflake>)> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::UnreadCounts(request),
            } => Some((*id, request.channel_ids.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(requests.len(), 1, "{effects:?}");
    assert_eq!(requests[0].1, channels);
    requests[0].0
}

/// One entry of an answer: `(channel, marker, count, through)`.
type Answer = (Snowflake, Option<u64>, u32, Option<u64>);

fn answer(app: &mut App, entries: &[Answer]) {
    let rows: Vec<Value> = entries
        .iter()
        .map(|(channel, marker, count, through)| {
            json!({
                "channel_id": channel.to_string(),
                "last_message_id": marker.map(|n| id(n).to_string()),
                "unread_count": count,
                "unread_through": through.map(|n| id(n).to_string()),
            })
        })
        .collect();
    let response: UnreadCountsResponse =
        serde_json::from_value(json!({ "unread_counts": rows })).expect("an answer");
    app.apply(CoreEvent::Api(ApiResult::UnreadCounts(response)));
}

#[test]
fn ready_rows_become_entries() {
    let app = app(&[
        // Seven unread up to the newest message.
        row(GENERAL, 1, 9, Some((7, 9))),
        // A count at the cap.
        row(NEWS, 2, 120, Some((100, 120))),
        // Counted, but the channel has a message past the horizon.
        row(STAFF, 4, 10, Some((3, 8))),
    ]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(7));
    assert_eq!(unread_count(&app, NEWS), ChannelUnread::Known(100));
    assert_eq!(unread_count(&app, STAFF), ChannelUnread::Unknown);

    // A row without a count, a read channel, a channel that was never read.
    let app2 = self::app(&[
        row(GENERAL, 1, 9, None),
        row(NEWS, 9, 9, Some((0, 9))),
        Row {
            channel: STAFF,
            marker: None,
            last: Some(5),
            count: None,
        },
    ]);
    assert_eq!(unread_count(&app2, GENERAL), ChannelUnread::Unknown);
    assert_eq!(unread_count(&app2, NEWS), ChannelUnread::Read);
    assert_eq!(unread_count(&app2, STAFF), ChannelUnread::Unknown);
}

#[test]
fn a_new_ready_drops_the_old_entries() {
    let mut app = app(&[row(GENERAL, 1, 9, Some((7, 9)))]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(7));
    ready(&mut app, "s2", &[row(GENERAL, 1, 9, None)]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Unknown);
}

#[test]
fn a_message_in_a_read_channel_makes_one() {
    let mut app = app(&[row(GENERAL, 9, 9, None)]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Read);
    create(&mut app, GENERAL, 10, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(1));
    create(&mut app, GENERAL, 11, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(2));

    // A channel with no message and no read state: the first message is one.
    create(&mut app, STAFF, 12, ADA);
    assert_eq!(unread_count(&app, STAFF), ChannelUnread::Known(1));
}

#[test]
fn a_message_adds_one_up_to_the_cap() {
    let mut app = app(&[row(GENERAL, 1, 99, Some((98, 99)))]);
    create(&mut app, GENERAL, 100, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(99));
    create(&mut app, GENERAL, 101, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(100));
    create(&mut app, GENERAL, 102, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(100));
}

/// Review Focus 3: READY's count holds every message up to its horizon, so a live message
/// the server counted already (its `MESSAGE_CREATE` arrives after READY) is not added again.
#[test]
fn a_message_inside_the_horizon_is_not_counted_twice() {
    let mut app = app(&[row(GENERAL, 9, 10, Some((3, 12)))]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(3));
    create(&mut app, GENERAL, 11, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(3));
    create(&mut app, GENERAL, 12, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(3));
    create(&mut app, GENERAL, 13, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(4));
}

#[test]
fn my_own_message_reads_the_channel() {
    let mut app = app(&[row(GENERAL, 1, 9, Some((7, 9)))]);
    create(&mut app, GENERAL, 20, ME);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Read);
    create(&mut app, GENERAL, 21, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(1));
}

#[test]
fn a_delete_after_the_marker_takes_one() {
    let mut app = app(&[row(GENERAL, 1, 9, Some((7, 9)))]);
    delete(&mut app, GENERAL, 5);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(6));
}

#[test]
fn a_delete_before_the_marker_changes_nothing() {
    let mut app = app(&[row(GENERAL, 3, 9, Some((6, 9)))]);
    delete(&mut app, GENERAL, 3);
    delete(&mut app, GENERAL, 2);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(6));
}

#[test]
fn a_bulk_delete_takes_each() {
    let mut app = app(&[row(GENERAL, 2, 9, Some((7, 9)))]);
    bulk_delete(&mut app, GENERAL, &[3, 4, 5]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(4));
    // The ones at or before the marker are not taken.
    bulk_delete(&mut app, GENERAL, &[1, 2, 6]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(3));
}

#[test]
fn a_delete_at_the_cap_makes_it_unknown() {
    let mut app = app(&[row(GENERAL, 1, 150, Some((100, 150)))]);
    delete(&mut app, GENERAL, 140);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Unknown);
}

#[test]
fn deleting_the_last_unread_message_leaves_zero() {
    let mut app = app(&[row(GENERAL, 8, 9, Some((1, 9)))]);
    delete(&mut app, GENERAL, 9);
    // Still unread by its newest message id: the rail shows the plain pill.
    assert!(has_unread_messages(&app, GENERAL));
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(0));
}

#[test]
fn reading_here_makes_it_read() {
    let mut app = app(&[
        row(GENERAL, 1, 9, Some((7, 9))),
        row(NEWS, 1, 9, Some((7, 9))),
    ]);
    app.apply(CoreEvent::User(UserAction::MarkRead(GENERAL)));
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Read);
    app.apply(CoreEvent::User(UserAction::MarkGuildRead(GUILD)));
    assert_eq!(unread_count(&app, NEWS), ChannelUnread::Read);
    // A new message starts again from one.
    create(&mut app, GENERAL, 10, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(1));
}

#[test]
fn a_remote_ack_at_the_newest_makes_it_read() {
    let mut app = app(&[row(GENERAL, 1, 9, Some((7, 9)))]);
    ack(&mut app, GENERAL, 9);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Read);
}

/// Review Focus 3: a count belongs to its read marker.
#[test]
fn a_moved_marker_forgets_the_count() {
    // A "Mark as unread" on another device: the marker moves back.
    let mut app = app(&[row(GENERAL, 5, 9, Some((4, 9)))]);
    ack(&mut app, GENERAL, 3);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Unknown);
    // Forward, but not to the newest: unknown too.
    let mut app = self::app(&[row(GENERAL, 1, 9, Some((8, 9)))]);
    ack(&mut app, GENERAL, 6);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Unknown);

    // A "Mark as unread" here, on a message of the loaded history.
    let mut app = self::app(&[row(GENERAL, 12, 12, None)]);
    for n in 13..=15 {
        create(&mut app, GENERAL, n, ADA);
    }
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(3));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    let items: Vec<Message> = (6..=15).rev().map(|n| message(GENERAL, n, ADA)).collect();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items,
    }));
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(3));
    app.apply(CoreEvent::User(UserAction::MarkUnread {
        channel_id: GENERAL,
        message_id: id(9),
    }));
    assert_eq!(
        app.read_state.by_channel[&GENERAL].last_message_id,
        Some(id(8))
    );
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Unknown);
}

#[test]
fn an_answer_for_another_marker_is_ignored() {
    let mut app = app(&[row(GENERAL, 1, 9, None)]);
    request(&mut app, &[GENERAL]);
    answer(&mut app, &[(GENERAL, Some(2), 7, Some(9))]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Unknown);

    request(&mut app, &[GENERAL]);
    answer(&mut app, &[(GENERAL, Some(1), 8, Some(9))]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(8));
}

#[test]
fn an_answer_adds_the_messages_seen_meanwhile() {
    let mut app = app(&[row(GENERAL, 1, 9, None)]);
    request(&mut app, &[GENERAL]);
    // Two messages while the request is on its way; the server counted the first.
    create(&mut app, GENERAL, 10, ADA);
    create(&mut app, GENERAL, 11, ADA);
    answer(&mut app, &[(GENERAL, Some(1), 9, Some(10))]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(10));
    // The horizon moved to the newest one seen: the next message adds one.
    create(&mut app, GENERAL, 12, ADA);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(11));
}

#[test]
fn a_delete_during_the_request_drops_the_answer() {
    let mut app = app(&[row(GENERAL, 1, 9, None)]);
    request(&mut app, &[GENERAL]);
    delete(&mut app, GENERAL, 5);
    answer(&mut app, &[(GENERAL, Some(1), 7, Some(9))]);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Unknown);
}

/// Found by `count_and_pill_agree`: a passive update during the request tells of messages
/// that never arrive live, so the answer plus the live ones would miss them.
#[test]
fn a_passive_update_during_the_request_drops_the_answer() {
    let mut app = app(&[Row {
        channel: NEWS,
        marker: None,
        last: None,
        count: None,
    }]);
    create(&mut app, NEWS, 1, ADA);
    app.apply(CoreEvent::User(UserAction::MarkRead(NEWS)));
    request(&mut app, &[NEWS]);
    app.apply(dispatch(
        "PASSIVE_UPDATES",
        json!({"guild_id": GUILD.to_string(), "channels": {NEWS.to_string(): id(2).to_string()}, "voice_states": []}),
    ));
    create(&mut app, NEWS, 3, ADA);
    // Counted when asked: nothing after the marker.
    answer(&mut app, &[(NEWS, Some(1), 0, Some(1))]);
    assert_eq!(unread_count(&app, NEWS), ChannelUnread::Unknown);
}

#[test]
fn an_answer_for_a_channel_not_asked_is_ignored() {
    let mut app = app(&[row(GENERAL, 1, 9, None), row(NEWS, 1, 9, None)]);
    request(&mut app, &[GENERAL]);
    answer(
        &mut app,
        &[(NEWS, Some(1), 8, Some(9)), (GENERAL, Some(1), 8, Some(9))],
    );
    assert_eq!(unread_count(&app, NEWS), ChannelUnread::Unknown);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(8));

    // An answer when nothing is under way, or after the request failed.
    answer(&mut app, &[(NEWS, Some(1), 8, Some(9))]);
    assert_eq!(unread_count(&app, NEWS), ChannelUnread::Unknown);
    let failed = request(&mut app, &[NEWS]);
    app.apply(CoreEvent::EffectFailed {
        id: failed,
        error: CoreError::Network("refused".to_owned()),
    });
    answer(&mut app, &[(NEWS, Some(1), 8, Some(9))]);
    assert_eq!(unread_count(&app, NEWS), ChannelUnread::Unknown);
}

#[test]
fn a_passive_update_past_the_horizon_makes_it_unknown() {
    let mut app = app(&[row(GENERAL, 1, 9, Some((8, 9)))]);
    app.apply(dispatch(
        "PASSIVE_UPDATES",
        json!({"guild_id": GUILD.to_string(), "channels": {GENERAL.to_string(): id(9).to_string()}, "voice_states": []}),
    ));
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(8));
    app.apply(dispatch(
        "PASSIVE_UPDATES",
        json!({"guild_id": GUILD.to_string(), "channels": {GENERAL.to_string(): id(14).to_string()}, "voice_states": []}),
    ));
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Unknown);
}

#[test]
fn a_read_state_update_brings_its_count_or_drops_it() {
    let mut app = app(&[row(GENERAL, 1, 9, Some((8, 9)))]);
    app.apply(dispatch(
        "READ_STATE_UPDATE",
        json!({"id": GENERAL.to_string(), "mention_count": 0, "last_message_id": id(4).to_string(),
               "unread_count": 5, "unread_through": id(9).to_string()}),
    ));
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(5));
    app.apply(dispatch(
        "READ_STATE_UPDATE",
        json!({"id": GENERAL.to_string(), "mention_count": 0, "last_message_id": id(4).to_string()}),
    ));
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Unknown);
}

#[test]
fn a_deleted_channel_forgets_its_count() {
    let mut app = app(&[row(GENERAL, 1, 9, Some((8, 9)))]);
    app.apply(dispatch(
        "CHANNEL_DELETE",
        json!({"id": GENERAL.to_string(), "type": 0, "guild_id": GUILD.to_string()}),
    ));
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Read);
    assert!(!app.channels.by_id.contains_key(&GENERAL));
}

/// The numbers are drawn from `Session::unread_counts`, which a disconnect keeps, so the
/// rail does not flicker; a request is only sent while the gateway is live.
#[test]
fn kept_across_a_disconnect_without_requests() {
    let mut app = app(&[row(GENERAL, 1, 9, Some((8, 9))), row(NEWS, 1, 9, None)]);
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    assert!(!app.unread_counts_supported());
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Known(8));
    assert!(app.request_unread_counts(&[NEWS]).is_empty());
    // Reading meanwhile still reads.
    app.apply(CoreEvent::User(UserAction::MarkRead(GENERAL)));
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Read);
}

#[test]
fn a_ready_without_the_capability_forgets_the_counts() {
    let mut app = app(&[row(GENERAL, 1, 9, Some((8, 9)))]);
    let mut payload = ready_payload("s2", &[row(GENERAL, 1, 9, Some((8, 9)))]);
    payload["gateway_features"] = json!([]);
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s2".to_owned(),
    }));
    app.apply(dispatch("READY", payload));
    assert!(!app.session.unread_counts);
    assert_eq!(unread_count(&app, GENERAL), ChannelUnread::Unknown);
}

// --- count_and_pill_agree -------------------------------------------------------------

/// One step of the property test, over the three channels (`ch` indexes [`CHANNELS`]).
#[derive(Clone, Debug)]
enum Op {
    /// A message; `own`: the user's.
    Create { ch: usize, own: bool },
    /// Several messages from someone else.
    Burst { ch: usize, n: u64 },
    /// `MESSAGE_DELETE` of the `pick`th message left.
    Delete { ch: usize, pick: usize },
    /// `MESSAGE_DELETE_BULK` of some messages left.
    Bulk { ch: usize, picks: Vec<usize> },
    /// `MESSAGE_ACK` at the `pick`th message left, or at the newest id when `None`.
    Ack { ch: usize, pick: Option<usize> },
    /// "Mark as read" here.
    MarkRead { ch: usize },
    /// A new READY; `counted[ch]`: its row carries a count.
    Ready { counted: [bool; 3] },
    /// `PASSIVE_UPDATES`: `n` messages arrived that the session was not sent.
    Passive { ch: usize, n: u64 },
    /// A request for the channels of `mask`.
    Request { mask: u8 },
    /// Its answer; `late`: the server counted when it answered, else when asked; `leave`:
    /// channels it leaves out.
    Answer { late: bool, leave: u8 },
    /// The request failed.
    Fail,
}

fn op() -> impl Strategy<Value = Op> {
    let ch = 0..3usize;
    prop_oneof![
        4 => (ch.clone(), prop::bool::weighted(0.15)).prop_map(|(ch, own)| Op::Create { ch, own }),
        1 => (ch.clone(), 1..60u64).prop_map(|(ch, n)| Op::Burst { ch, n }),
        2 => (ch.clone(), any::<usize>()).prop_map(|(ch, pick)| Op::Delete { ch, pick }),
        1 => (ch.clone(), prop::collection::vec(any::<usize>(), 1..5))
            .prop_map(|(ch, picks)| Op::Bulk { ch, picks }),
        1 => (ch.clone(), prop::option::of(any::<usize>())).prop_map(|(ch, pick)| Op::Ack { ch, pick }),
        1 => ch.clone().prop_map(|ch| Op::MarkRead { ch }),
        1 => any::<[bool; 3]>().prop_map(|counted| Op::Ready { counted }),
        1 => (ch, 1..4u64).prop_map(|(ch, n)| Op::Passive { ch, n }),
        2 => (1..8u8).prop_map(|mask| Op::Request { mask }),
        2 => (any::<bool>(), 0..8u8).prop_map(|(late, leave)| Op::Answer { late, leave }),
        1 => Just(Op::Fail),
    ]
}

/// The server's side of one channel: every message, the read marker.
#[derive(Clone, Debug, Default)]
struct Model {
    messages: BTreeSet<u64>,
    marker: Option<u64>,
    /// The client's newest message id (never goes down, but by a READY).
    last: Option<u64>,
}

impl Model {
    /// What the server counts: messages newer than the marker, capped at 100.
    fn count(&self) -> u32 {
        let newer = self
            .messages
            .iter()
            .filter(|n| Some(**n) > self.marker)
            .count();
        u32::try_from(newer.min(100)).expect("small")
    }

    fn newest(&self) -> Option<u64> {
        self.messages.last().copied()
    }

    fn pick(&self, pick: usize) -> Option<u64> {
        if self.messages.is_empty() {
            return None;
        }
        self.messages
            .iter()
            .nth(pick % self.messages.len())
            .copied()
    }

    /// The route's answer for this channel.
    fn answer(&self, ch: usize) -> Answer {
        (CHANNELS[ch], self.marker, self.count(), self.newest())
    }
}

fn ready_rows(models: &[Model; 3], counted: [bool; 3]) -> Vec<Row> {
    (0..3)
        .map(|ch| {
            let model = &models[ch];
            Row {
                channel: CHANNELS[ch],
                marker: model.marker,
                last: model.newest(),
                count: counted[ch].then(|| (model.count(), model.newest().max(model.marker))),
            }
        })
        .collect()
}

/// Checks the store against the model: a known count is the server's count, and `Read`
/// is exactly "not unread".
fn check(app: &App, models: &[Model; 3], step: &Op) -> Result<(), TestCaseError> {
    for (ch, model) in models.iter().enumerate() {
        let channel = CHANNELS[ch];
        prop_assert_eq!(
            app.read_state
                .by_channel
                .get(&channel)
                .and_then(|state| state.last_message_id),
            model.marker.map(id),
            "the model follows the marker of channel {} after {:?}",
            ch,
            step
        );
        let answer = unread_count(app, channel);
        prop_assert_eq!(
            answer == ChannelUnread::Read,
            !has_unread_messages(app, channel),
            "channel {} after {:?}",
            ch,
            step
        );
        if let ChannelUnread::Known(n) = answer {
            prop_assert_eq!(
                n,
                model.count(),
                "channel {} after {:?}: {:?}",
                ch,
                step,
                model
            );
        }
    }
    Ok(())
}

fn run(ops: &[Op], initial: &[(u64, Option<usize>); 3]) -> Result<(), TestCaseError> {
    let mut next = 1u64;
    let mut models: [Model; 3] = Default::default();
    for (ch, (count, marker)) in initial.iter().enumerate() {
        for _ in 0..*count {
            models[ch].messages.insert(next);
            next += 1;
        }
        models[ch].marker = marker.and_then(|pick| models[ch].pick(pick));
        models[ch].last = models[ch].newest();
    }
    let mut app = app(&ready_rows(&models, [true, false, true]));
    let mut session = 1u32;
    // The request under way: its id, its channels, the answer as counted when it was sent.
    let mut flight: Option<(EffectId, Vec<usize>, Vec<Answer>)> = None;
    check(&app, &models, &Op::Fail)?;
    for step in ops {
        match step.clone() {
            Op::Create { ch, own } => {
                let n = next;
                next += 1;
                models[ch].messages.insert(n);
                models[ch].last = Some(n);
                if own {
                    models[ch].marker = Some(n);
                }
                create(&mut app, CHANNELS[ch], n, if own { ME } else { ADA });
            }
            Op::Burst { ch, n } => {
                for _ in 0..n {
                    let m = next;
                    next += 1;
                    models[ch].messages.insert(m);
                    models[ch].last = Some(m);
                    create(&mut app, CHANNELS[ch], m, ADA);
                }
            }
            Op::Delete { ch, pick } => {
                if let Some(n) = models[ch].pick(pick) {
                    models[ch].messages.remove(&n);
                    delete(&mut app, CHANNELS[ch], n);
                }
            }
            Op::Bulk { ch, picks } => {
                let ids: BTreeSet<u64> = picks
                    .iter()
                    .filter_map(|pick| models[ch].pick(*pick))
                    .collect();
                if !ids.is_empty() {
                    for n in &ids {
                        models[ch].messages.remove(n);
                    }
                    let ids: Vec<u64> = ids.into_iter().collect();
                    bulk_delete(&mut app, CHANNELS[ch], &ids);
                }
            }
            Op::Ack { ch, pick } => {
                let at = match pick {
                    Some(pick) => models[ch].pick(pick),
                    None => models[ch].last,
                };
                if let Some(n) = at {
                    models[ch].marker = Some(n);
                    ack(&mut app, CHANNELS[ch], n);
                }
            }
            Op::MarkRead { ch } => {
                if let Some(last) = models[ch].last
                    && models[ch].marker < Some(last)
                {
                    models[ch].marker = Some(last);
                }
                app.apply(CoreEvent::User(UserAction::MarkRead(CHANNELS[ch])));
            }
            Op::Ready { counted } => {
                session += 1;
                for model in &mut models {
                    model.last = model.newest();
                }
                ready(
                    &mut app,
                    &format!("s{session}"),
                    &ready_rows(&models, counted),
                );
                flight = None;
            }
            Op::Passive { ch, n } => {
                for _ in 0..n {
                    models[ch].messages.insert(next);
                    next += 1;
                }
                let newest = next - 1;
                models[ch].last = Some(newest);
                app.apply(dispatch(
                    "PASSIVE_UPDATES",
                    json!({"guild_id": GUILD.to_string(),
                           "channels": {CHANNELS[ch].to_string(): id(newest).to_string()},
                           "voice_states": []}),
                ));
            }
            Op::Request { mask } => {
                if flight.is_none() {
                    let chs: Vec<usize> = (0..3).filter(|ch| mask & (1 << ch) != 0).collect();
                    let channels: Vec<Snowflake> = chs.iter().map(|ch| CHANNELS[*ch]).collect();
                    let effect = request(&mut app, &channels);
                    let counted = chs.iter().map(|ch| models[*ch].answer(*ch)).collect();
                    flight = Some((effect, chs, counted));
                }
            }
            Op::Answer { late, leave } => {
                if let Some((_, chs, counted)) = flight.take() {
                    let entries: Vec<Answer> = chs
                        .iter()
                        .zip(counted)
                        .filter(|(ch, _)| leave & (1 << **ch) == 0)
                        .map(|(ch, early)| if late { models[*ch].answer(*ch) } else { early })
                        .collect();
                    answer(&mut app, &entries);
                }
            }
            Op::Fail => {
                if let Some((effect, ..)) = flight.take() {
                    app.apply(CoreEvent::EffectFailed {
                        id: effect,
                        error: CoreError::Network("refused".to_owned()),
                    });
                }
            }
        }
        check(&app, &models, step)?;
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

    /// Review Focus 3: whenever a channel's count is known it is the server's count for the
    /// marker now, whatever came in between; `Read` is exactly "not unread".
    #[test]
    fn count_and_pill_agree(
        initial in prop::array::uniform3((0..130u64, prop::option::of(any::<usize>()))),
        ops in prop::collection::vec(op(), 1..40),
    ) {
        run(&ops, &initial)?;
    }
}
