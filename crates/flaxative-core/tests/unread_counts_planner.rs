//! The unread count planner and a community's number (unread counts plan, Task 12; spec
//! §7.4, §7.5): the counts that are not known are asked for, one request at a time, at most
//! 100 channels, 2 s apart, retried twice, never for a channel that does not make a pill;
//! and a community's number is the sum over exactly its pill's channels, or nothing while
//! one of them is unknown.
//!
//! Time is a simulated clock over the store's own timers ([`Sim::advance`]): `flaxative-core`
//! has none. Every instance here is the devserver's first world (`127.0.0.1:4567`);
//! `flaxative-core` sends nothing itself, and no effect of these tests is carried out.

use std::collections::HashSet;
use std::time::Duration;

use flaxative_core::unread_counts::{PASSIVE_REFRESH, REQUEST_GAP, RETRY_AFTER, UNUSABLE_ANSWERS};
use flaxative_core::{
    ApiRequest, ApiResult, App, ChannelUnread, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    GatewayState, TimerId, UserAction, guild_unread_count, unread_count,
};
use fluxer_proto::models::{ReadStateAckEntry, UnreadCountsResponse};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
/// A READY with one community, used as the template of every community here.
const READY_COUNTS: &str = include_str!("../../../fixtures/dailyuse/ready_unread_counts.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");

/// The user of the fixtures, and someone else (who owns every community here, so the
/// user's permissions apply).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

/// Message `n` (ids grow with `n`).
fn id(n: u64) -> Snowflake {
    Snowflake(1_554_250_000_000_000_000 + n)
}

/// Community `g`.
fn guild(g: u64) -> Snowflake {
    Snowflake(1_600_000_000_000_000_000 + g * 1_000_000)
}

/// Channel `k` of community `g`.
fn channel(g: u64, k: u64) -> Snowflake {
    Snowflake(guild(g).0 + 1 + k)
}

// --- the world ----------------------------------------------------------------------------

/// One channel as READY gives it.
#[derive(Clone, Debug)]
struct Chan {
    guild: u64,
    k: u64,
    /// The channel type (0 text, 4 category).
    kind: u8,
    /// Its category (`k` in the same community).
    parent: Option<u64>,
    /// Its newest message.
    last: Option<u64>,
    /// The read marker; `None`: no read state.
    marker: Option<u64>,
    /// `unread_count` and `unread_through` of the read state.
    count: Option<(u32, u64)>,
    /// `@everyone` may not view it.
    hidden: bool,
}

impl Chan {
    fn id(&self) -> Snowflake {
        channel(self.guild, self.k)
    }

    fn under(mut self, category: u64) -> Self {
        self.parent = Some(category);
        self
    }

    fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }
}

/// A text channel read up to `marker`, whose newest message is `last`.
fn text(g: u64, k: u64, marker: Option<u64>, last: u64, count: Option<(u32, u64)>) -> Chan {
    Chan {
        guild: g,
        k,
        kind: 0,
        parent: None,
        last: Some(last),
        marker,
        count,
        hidden: false,
    }
}

/// Unread, not counted: unknown.
fn unknown(g: u64, k: u64) -> Chan {
    text(g, k, Some(1), 9, None)
}

/// Unread, `n` counted up to the newest message.
fn known(g: u64, k: u64, n: u32) -> Chan {
    text(g, k, Some(1), 9, Some((n, 9)))
}

/// Read.
fn read(g: u64, k: u64) -> Chan {
    text(g, k, Some(9), 9, None)
}

fn category(g: u64, k: u64) -> Chan {
    Chan {
        guild: g,
        k,
        kind: 4,
        parent: None,
        last: None,
        marker: None,
        count: None,
        hidden: false,
    }
}

#[derive(Clone, Debug, Default)]
struct World {
    chans: Vec<Chan>,
    /// Communities muted whole.
    muted_guilds: Vec<u64>,
    /// Channels and categories muted by their own override.
    muted: Vec<Snowflake>,
}

impl World {
    fn of(chans: Vec<Chan>) -> Self {
        Self {
            chans,
            ..Self::default()
        }
    }

    fn guilds(&self) -> Vec<u64> {
        let mut guilds: Vec<u64> = self.chans.iter().map(|chan| chan.guild).collect();
        guilds.sort_unstable();
        guilds.dedup();
        guilds
    }
}

/// One community's notification settings.
fn guild_settings(g: u64, muted: bool, overrides: &[Snowflake]) -> Value {
    let overrides: serde_json::Map<String, Value> = overrides
        .iter()
        .map(|id| (id.to_string(), json!({"muted": true, "mute_config": null})))
        .collect();
    json!({
        "guild_id": guild(g).to_string(),
        "message_notifications": 0,
        "muted": muted,
        "mute_config": null,
        "channel_overrides": if overrides.is_empty() { Value::Null } else { Value::Object(overrides) },
    })
}

fn ready_payload(world: &World, session: &str, advertised: bool) -> Value {
    let frame: Value = serde_json::from_str(READY_COUNTS).expect("fixture frame");
    let mut d = frame["d"].clone();
    d["session_id"] = json!(session);
    d["gateway_features"] = if advertised {
        json!(["unread_counts"])
    } else {
        json!([])
    };
    let template = d["guilds"][0].clone();
    let guilds: Vec<Value> = world
        .guilds()
        .into_iter()
        .map(|g| {
            let gid = guild(g).to_string();
            let mut entry = template.clone();
            entry["id"] = json!(gid);
            entry["properties"]["id"] = json!(gid);
            entry["properties"]["name"] = json!(format!("Community {g}"));
            entry["properties"]["owner_id"] = json!(ADA.to_string());
            entry["properties"]["system_channel_id"] = Value::Null;
            let mut everyone = template["roles"][0].clone();
            everyone["id"] = json!(gid);
            entry["roles"] = json!([everyone]);
            for member in entry["members"].as_array_mut().expect("members") {
                member["roles"] = json!([]);
            }
            entry["threads"] = json!([]);
            entry["voice_states"] = json!([]);
            entry["channels"] = world
                .chans
                .iter()
                .filter(|chan| chan.guild == g)
                .map(|chan| {
                    json!({
                        "id": chan.id().to_string(),
                        "guild_id": gid,
                        "name": format!("c{}", chan.k),
                        "topic": null,
                        "type": chan.kind,
                        "position": chan.k,
                        "parent_id": chan.parent.map(|k| channel(g, k).to_string()),
                        "last_message_id": chan.last.map(|n| id(n).to_string()),
                        "last_pin_timestamp": null,
                        "permission_overwrites": if chan.hidden {
                            json!([{"id": gid, "type": 0, "allow": "0", "deny": "1024"}])
                        } else {
                            json!([])
                        },
                        "nsfw": false,
                        "rate_limit_per_user": 0,
                    })
                })
                .collect();
            entry
        })
        .collect();
    d["guilds"] = json!(guilds);
    let states: Vec<Value> = world
        .chans
        .iter()
        .filter_map(|chan| {
            let marker = chan.marker?;
            let mut state = json!({
                "id": chan.id().to_string(),
                "mention_count": 0,
                "last_message_id": id(marker).to_string(),
                "last_pin_timestamp": null,
            });
            if let Some((count, through)) = chan.count {
                state["unread_count"] = json!(count);
                state["unread_through"] = json!(id(through).to_string());
            }
            Some(state)
        })
        .collect();
    d["read_states"] = json!(states);
    let settings: Vec<Value> = world
        .guilds()
        .into_iter()
        .filter_map(|g| {
            let overrides: Vec<Snowflake> = world
                .muted
                .iter()
                .copied()
                .filter(|id| world.chans.iter().any(|c| c.guild == g && c.id() == *id))
                .collect();
            let muted = world.muted_guilds.contains(&g);
            (muted || !overrides.is_empty()).then(|| guild_settings(g, muted, &overrides))
        })
        .collect();
    d["user_guild_settings"] = json!(settings);
    d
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

// --- the simulation -----------------------------------------------------------------------

/// One request the store sent.
#[derive(Clone, Debug)]
struct Sent {
    id: EffectId,
    channels: Vec<Snowflake>,
    at: Duration,
}

/// The store, a clock and the effects it asked for.
struct Sim {
    app: App,
    now: Duration,
    /// Timers not fired yet: when, which.
    timers: Vec<(Duration, TimerId)>,
    sent: Vec<Sent>,
    /// The "Mark as unread" acknowledgements sent.
    acks: Vec<EffectId>,
}

impl Sim {
    /// Logged in on the first world, with a first live READY of `world`.
    fn new(world: &World) -> Self {
        let mut sim = Self {
            app: App::new(CoreConfig::new(first())),
            now: Duration::ZERO,
            timers: Vec::new(),
            sent: Vec::new(),
            acks: Vec::new(),
        };
        sim.apply(CoreEvent::User(UserAction::SubmitLogin {
            login: "charles@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }));
        sim.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
        let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
        sim.apply(CoreEvent::Api(ApiResult::Login(login)));
        sim.ready(world, "s1");
        assert_eq!(sim.app.session.user().map(|user| user.id), Some(ME));
        sim
    }

    /// A live READY of connection `session`.
    fn ready(&mut self, world: &World, session: &str) {
        self.ready_with(world, session, true);
        assert!(self.app.unread_counts_supported(), "the READY grants it");
    }

    fn ready_with(&mut self, world: &World, session: &str, advertised: bool) {
        self.apply(CoreEvent::GatewayState(GatewayState::Ready {
            session_id: session.to_owned(),
        }));
        self.apply(dispatch("READY", ready_payload(world, session, advertised)));
    }

    fn apply(&mut self, event: CoreEvent) {
        let effects = self.app.apply(event);
        for effect in effects {
            match effect {
                Effect::Schedule { id, after } => self.timers.push((self.now + after, id)),
                Effect::Api {
                    id,
                    req: ApiRequest::UnreadCounts(request),
                } => self.sent.push(Sent {
                    id,
                    channels: request.channel_ids,
                    at: self.now,
                }),
                Effect::Api {
                    id,
                    req: ApiRequest::AckReadStates(_),
                } => self.acks.push(id),
                _ => {}
            }
        }
    }

    /// Lets `by` pass, firing the timers that fall due, in order.
    fn advance(&mut self, by: Duration) {
        let until = self.now + by;
        loop {
            let due = self
                .timers
                .iter()
                .enumerate()
                .filter(|(_, (at, _))| *at <= until)
                .min_by_key(|(_, (at, id))| (*at, id.0))
                .map(|(index, _)| index);
            let Some(index) = due else { break };
            let (at, timer) = self.timers.remove(index);
            self.now = at;
            self.apply(CoreEvent::Timer(timer));
        }
        self.now = until;
    }

    fn last(&self) -> &Sent {
        self.sent.last().expect("a request was sent")
    }

    /// Answers the last request: `n` for every channel asked but `leave`, by the store's
    /// markers now.
    fn answer_except(&mut self, n: u32, leave: &[Snowflake]) {
        let rows: Vec<Value> = self
            .last()
            .channels
            .iter()
            .filter(|channel| !leave.contains(channel))
            .map(|channel| {
                let marker = self
                    .app
                    .read_state
                    .by_channel
                    .get(channel)
                    .and_then(|state| state.last_message_id);
                let through = self
                    .app
                    .channels
                    .by_id
                    .get(channel)
                    .and_then(|channel| channel.last_message_id);
                json!({
                    "channel_id": channel.to_string(),
                    "last_message_id": marker.map(|id| id.to_string()),
                    "unread_count": n,
                    "unread_through": through.map(|id| id.to_string()),
                })
            })
            .collect();
        let response: UnreadCountsResponse =
            serde_json::from_value(json!({ "unread_counts": rows })).expect("an answer");
        self.apply(CoreEvent::Api(ApiResult::UnreadCounts(response)));
    }

    fn answer(&mut self, n: u32) {
        self.answer_except(n, &[]);
    }

    fn fail(&mut self, error: CoreError) {
        let id = self.last().id;
        self.apply(CoreEvent::EffectFailed { id, error });
    }

    fn passive(&mut self, g: u64, chan: Snowflake, newest: u64) {
        self.apply(dispatch(
            "PASSIVE_UPDATES",
            json!({"guild_id": guild(g).to_string(),
                   "channels": {chan.to_string(): id(newest).to_string()},
                   "voice_states": []}),
        ));
    }
}

fn unavailable() -> CoreError {
    CoreError::Http {
        status: 503,
        code: None,
        message: "Service Unavailable".to_owned(),
    }
}

fn as_set(channels: &[Snowflake]) -> HashSet<Snowflake> {
    channels.iter().copied().collect()
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn millis(n: u64) -> Duration {
    Duration::from_millis(n)
}

// --- the planner --------------------------------------------------------------------------

#[test]
fn after_ready_only_the_unknown_unread_channels_are_asked() {
    let mut world = World::of(vec![
        // Counted by READY: not asked.
        known(1, 1, 4),
        // Never read: asked.
        Chan {
            marker: None,
            ..unknown(1, 2)
        },
        // Read: not asked.
        read(1, 3),
        // Muted by its own override: not asked.
        unknown(1, 4),
        // In a muted category: not asked.
        category(1, 5),
        unknown(1, 6).under(5),
        // Not viewable: not asked.
        unknown(1, 7).hidden(),
        // Unknown: asked.
        unknown(1, 8),
        // A muted community: not asked.
        unknown(2, 1),
    ]);
    world.muted = vec![channel(1, 4), channel(1, 5)];
    world.muted_guilds = vec![2];
    let mut sim = Sim::new(&world);
    assert_eq!(sim.sent.len(), 1, "{:?}", sim.sent);
    assert_eq!(
        as_set(&sim.last().channels),
        as_set(&[channel(1, 2), channel(1, 8)])
    );
    // Nothing more, however long.
    sim.answer(2);
    sim.advance(secs(600));
    assert_eq!(sim.sent.len(), 1, "{:?}", sim.sent);
    assert_eq!(
        unread_count(&sim.app, channel(1, 8)),
        ChannelUnread::Known(2)
    );
}

/// Review Focus 4: one request at a time, at most 100 channels, 2 s apart.
#[test]
fn planner_sends_one_request_at_a_time_and_waits() {
    let world = World::of((0..250).map(|k| unknown(1, k)).collect());
    let mut sim = Sim::new(&world);
    assert_eq!(sim.sent.len(), 1);
    assert_eq!(sim.sent[0].channels.len(), 100);

    // Under way: nothing else, gap or not.
    sim.advance(secs(5));
    assert_eq!(sim.sent.len(), 1);
    // Answered after the gap: the next one at once.
    sim.answer(3);
    assert_eq!(sim.sent.len(), 2);
    assert_eq!(sim.sent[1].channels.len(), 100);
    assert_eq!(sim.sent[1].at, secs(5));

    // Answered before the gap: the next one waits for the gap's timer.
    sim.advance(millis(500));
    sim.answer(3);
    assert_eq!(sim.sent.len(), 2);
    sim.advance(millis(1_499));
    assert_eq!(sim.sent.len(), 2, "no request before the gap's timer");
    sim.advance(millis(1));
    assert_eq!(sim.sent.len(), 3);
    assert_eq!(sim.sent[2].channels.len(), 50);
    assert_eq!(sim.sent[2].at - sim.sent[1].at, REQUEST_GAP);

    sim.answer(3);
    sim.advance(secs(600));
    assert_eq!(sim.sent.len(), 3);
    let asked: Vec<Snowflake> = sim.sent.iter().flat_map(|s| s.channels.clone()).collect();
    assert_eq!(as_set(&asked).len(), 250, "each channel asked once");
    assert!((0..250).all(|k| unread_count(&sim.app, channel(1, k)) == ChannelUnread::Known(3)));
    assert_eq!(guild_unread_count(&sim.app, guild(1)), Some(100));
}

#[test]
fn the_selected_community_goes_first() {
    // Community 1 is busier (newer messages), community 2 is selected.
    let mut counted: Vec<Chan> = (0..120)
        .map(|k| text(1, k, Some(1), 500 + k, Some((1, 500 + k))))
        .collect();
    counted.extend((0..5).map(|k| text(2, k, Some(1), 9, Some((1, 9)))));
    let mut sim = Sim::new(&World::of(counted));
    assert!(sim.sent.is_empty());
    sim.apply(CoreEvent::User(UserAction::SelectGuild(Some(guild(2)))));
    assert_eq!(sim.app.ui.selected_guild, Some(guild(2)));

    let mut uncounted: Vec<Chan> = (0..120)
        .map(|k| text(1, k, Some(1), 500 + k, None))
        .collect();
    uncounted.extend((0..5).map(|k| text(2, k, Some(1), 9, None)));
    sim.ready(&World::of(uncounted), "s2");
    assert_eq!(sim.sent.len(), 1);
    let channels = &sim.last().channels;
    assert_eq!(channels.len(), 100);
    assert_eq!(
        as_set(&channels[..5]),
        as_set(&(0..5).map(|k| channel(2, k)).collect::<Vec<_>>())
    );
    // Then by newest activity.
    assert_eq!(channels[5], channel(1, 119));
    assert_eq!(channels[99], channel(1, 25));
}

/// Review Focus 4: a failing route is tried twice more, then left alone.
#[test]
fn a_failing_route_stops_after_two_retries() {
    let world = World::of(vec![unknown(1, 1), unknown(1, 2)]);
    let mut sim = Sim::new(&world);
    assert_eq!(sim.sent.len(), 1);
    sim.fail(unavailable());
    sim.advance(millis(4_999));
    assert_eq!(sim.sent.len(), 1);
    sim.advance(millis(1));
    assert_eq!(sim.sent.len(), 2);
    assert_eq!(sim.sent[1].at, RETRY_AFTER[0]);

    sim.fail(unavailable());
    sim.advance(millis(29_999));
    assert_eq!(sim.sent.len(), 2);
    sim.advance(millis(1));
    assert_eq!(sim.sent.len(), 3);
    assert_eq!(sim.sent[2].at, RETRY_AFTER[0] + RETRY_AFTER[1]);
    assert_eq!(sim.sent[2].at, secs(35));

    sim.fail(unavailable());
    sim.advance(secs(3_600));
    assert_eq!(sim.sent.len(), 3, "{:?}", sim.sent);
    // Events that leave the wanted set as it was change nothing.
    let message = message(channel(1, 1), 20, ADA);
    sim.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message,
    ))));
    sim.apply(CoreEvent::User(UserAction::SelectGuild(Some(guild(1)))));
    sim.advance(secs(60));
    assert_eq!(sim.sent.len(), 3, "{:?}", sim.sent);

    // A new READY asks again.
    sim.ready(&world, "s2");
    assert_eq!(sim.sent.len(), 4);
}

/// After the retries, a channel that turns unknown is a change to the wanted set: it is
/// asked for (spec §7.4 step 4), with the retries anew.
#[test]
fn a_stopped_planner_starts_again_when_a_channel_turns_unknown() {
    let world = World::of(vec![unknown(1, 1), known(1, 2, 3)]);
    let mut sim = Sim::new(&world);
    for wait in [secs(0), RETRY_AFTER[0], RETRY_AFTER[1]] {
        sim.advance(wait);
        sim.fail(unavailable());
    }
    assert_eq!(sim.sent.len(), 3);
    sim.advance(secs(600));
    assert_eq!(sim.sent.len(), 3);
    sim.passive(1, channel(1, 2), 30);
    assert_eq!(
        unread_count(&sim.app, channel(1, 2)),
        ChannelUnread::Unknown
    );
    assert_eq!(sim.sent.len(), 4);
    assert_eq!(
        as_set(&sim.last().channels),
        as_set(&[channel(1, 1), channel(1, 2)])
    );
}

#[test]
fn a_429_waits_what_it_says() {
    let mut sim = Sim::new(&World::of(vec![unknown(1, 1)]));
    sim.fail(CoreError::RateLimited {
        retry_after: secs(12),
    });
    sim.advance(millis(11_999));
    assert_eq!(sim.sent.len(), 1);
    sim.advance(millis(1));
    assert_eq!(sim.sent.len(), 2);
    // Not counted as a failure: three 429s are not the end.
    for _ in 0..3 {
        sim.fail(CoreError::RateLimited {
            retry_after: millis(100),
        });
        // Never sooner than the gap.
        sim.advance(millis(1_999));
        let before = sim.sent.len();
        sim.advance(millis(1));
        assert_eq!(sim.sent.len(), before + 1);
    }
    sim.answer(2);
    assert_eq!(
        unread_count(&sim.app, channel(1, 1)),
        ChannelUnread::Known(2)
    );
}

#[test]
fn a_404_stops_asking_for_the_session() {
    for status in [404, 405] {
        let world = World::of(vec![unknown(1, 1), known(1, 2, 3)]);
        let mut sim = Sim::new(&world);
        sim.fail(CoreError::Http {
            status,
            code: None,
            message: "Not Found".to_owned(),
        });
        sim.advance(secs(3_600));
        // Not even for a channel that turns unknown.
        sim.passive(1, channel(1, 2), 30);
        sim.advance(secs(60));
        assert_eq!(sim.sent.len(), 1, "{status}: {:?}", sim.sent);
        // The next session asks again.
        sim.ready(&world, "s2");
        assert_eq!(sim.sent.len(), 2, "{status}");
    }
}

#[test]
fn a_channel_left_out_of_the_answer_is_not_asked_again() {
    let world = World::of(vec![unknown(1, 1), unknown(1, 2)]);
    let mut sim = Sim::new(&world);
    sim.answer_except(4, &[channel(1, 2)]);
    assert_eq!(
        unread_count(&sim.app, channel(1, 1)),
        ChannelUnread::Known(4)
    );
    assert_eq!(
        unread_count(&sim.app, channel(1, 2)),
        ChannelUnread::Unknown
    );
    sim.advance(secs(60));
    sim.passive(1, channel(1, 2), 30);
    sim.apply(CoreEvent::User(UserAction::MarkRead(channel(1, 1))));
    sim.advance(secs(60));
    assert_eq!(sim.sent.len(), 1, "{:?}", sim.sent);
    // Until the next READY (whose world has both unread again).
    sim.ready(&world, "s2");
    assert_eq!(sim.sent.len(), 2);
    assert!(sim.last().channels.contains(&channel(1, 2)));
}

/// Unread counts Task 15 (found by the acceptance run): a forum or media channel's newest
/// "message" is a post, which the server does not count in the channel, so its answer is
/// `0` with no horizon (`unread_through: null`) while the channel stays unread. Such an
/// answer leaves the channel unknown; it is asked for at most [`UNUSABLE_ANSWERS`] times
/// for the marker, not every 2 s for ever.
#[test]
fn an_answer_short_of_the_newest_message_is_not_asked_for_ever() {
    let world = World::of(vec![unknown(1, 1)]);
    let mut sim = Sim::new(&world);
    let marker = sim
        .app
        .read_state
        .by_channel
        .get(&channel(1, 1))
        .and_then(|state| state.last_message_id);
    let short = |sim: &mut Sim| {
        let response: UnreadCountsResponse = serde_json::from_value(json!({
            "unread_counts": [{
                "channel_id": channel(1, 1).to_string(),
                "last_message_id": marker.map(|id| id.to_string()),
                "unread_count": 0,
                "unread_through": null,
            }]
        }))
        .expect("an answer");
        sim.apply(CoreEvent::Api(ApiResult::UnreadCounts(response)));
    };
    for asked in 1..=usize::from(UNUSABLE_ANSWERS) {
        assert_eq!(sim.sent.len(), asked, "{:?}", sim.sent);
        short(&mut sim);
        assert_eq!(
            unread_count(&sim.app, channel(1, 1)),
            ChannelUnread::Unknown
        );
        sim.advance(REQUEST_GAP + millis(1));
    }
    sim.advance(secs(120));
    assert_eq!(
        sim.sent.len(),
        usize::from(UNUSABLE_ANSWERS),
        "{:?}",
        sim.sent
    );
    assert_eq!(guild_unread_count(&sim.app, guild(1)), None);
    // A new READY asks again.
    sim.ready(&world, "s2");
    assert_eq!(sim.sent.len(), usize::from(UNUSABLE_ANSWERS) + 1);
}

fn message(chan: Snowflake, n: u64, author: Snowflake) -> Message {
    let frame: Value = serde_json::from_str(MESSAGE_CREATE).expect("fixture frame");
    let mut d = frame["d"].clone();
    d["id"] = json!(id(n).to_string());
    d["channel_id"] = json!(chan.to_string());
    d["author"]["id"] = json!(author.to_string());
    d["nonce"] = Value::Null;
    serde_json::from_value(d).expect("a message")
}

#[test]
fn mark_unread_asks_after_its_ack() {
    let chan = channel(1, 1);
    let mut sim = Sim::new(&World::of(vec![read(1, 1)]));
    for n in 10..=12 {
        sim.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
            message(chan, n, ADA),
        ))));
    }
    assert_eq!(unread_count(&sim.app, chan), ChannelUnread::Known(3));
    sim.apply(CoreEvent::User(UserAction::SelectChannel(chan)));
    let items: Vec<Message> = (5..=12).rev().map(|n| message(chan, n, ADA)).collect();
    sim.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: chan,
        before: None,
        items,
    }));
    assert!(sim.sent.is_empty());

    sim.apply(CoreEvent::User(UserAction::MarkUnread {
        channel_id: chan,
        message_id: id(7),
    }));
    assert_eq!(unread_count(&sim.app, chan), ChannelUnread::Unknown);
    assert_eq!(sim.acks.len(), 1, "the manual ack is on its way");
    sim.advance(secs(10));
    assert!(sim.sent.is_empty(), "no request before the ack's answer");

    sim.apply(CoreEvent::Api(ApiResult::ReadStatesAcked(vec![
        ReadStateAckEntry {
            channel_id: chan,
            message_id: id(6),
            mention_count: Some(0),
            manual: true,
        },
    ])));
    assert_eq!(sim.sent.len(), 1);
    assert_eq!(sim.last().channels, vec![chan]);
    sim.answer(6);
    assert_eq!(unread_count(&sim.app, chan), ChannelUnread::Known(6));

    // A failed ack lets it be asked too.
    sim.apply(CoreEvent::User(UserAction::MarkUnread {
        channel_id: chan,
        message_id: id(9),
    }));
    sim.advance(secs(10));
    assert_eq!(sim.sent.len(), 1);
    let ack = *sim.acks.last().expect("a second ack");
    sim.apply(CoreEvent::EffectFailed {
        id: ack,
        error: unavailable(),
    });
    assert_eq!(sim.sent.len(), 2);
}

#[test]
fn passive_updates_ask_at_most_every_30_s_per_channel() {
    let chan = channel(1, 1);
    let mut sim = Sim::new(&World::of(vec![known(1, 1, 8)]));
    assert!(sim.sent.is_empty());
    // t = 0: past the horizon; asked at once.
    sim.passive(1, chan, 14);
    assert_eq!(unread_count(&sim.app, chan), ChannelUnread::Unknown);
    assert_eq!(sim.sent.len(), 1);
    sim.answer(13);
    assert_eq!(unread_count(&sim.app, chan), ChannelUnread::Known(13));

    // t = 5: again; not before 30 s after the last request.
    sim.advance(secs(5));
    sim.passive(1, chan, 15);
    assert_eq!(unread_count(&sim.app, chan), ChannelUnread::Unknown);
    sim.advance(millis(24_999));
    assert_eq!(sim.sent.len(), 1);
    sim.advance(millis(1));
    assert_eq!(sim.sent.len(), 2);
    assert_eq!(sim.sent[1].at, PASSIVE_REFRESH);
    sim.answer(14);

    // t = 31: once more; the next at 60.
    sim.advance(secs(1));
    sim.passive(1, chan, 16);
    sim.advance(millis(28_999));
    assert_eq!(sim.sent.len(), 2);
    sim.advance(millis(1));
    assert_eq!(sim.sent.len(), 3);
    assert_eq!(sim.sent[2].at, PASSIVE_REFRESH * 2);
}

#[test]
fn unmuting_a_channel_asks_for_it() {
    let chan = channel(1, 1);
    let mut world = World::of(vec![unknown(1, 1), read(1, 2)]);
    world.muted = vec![chan];
    let mut sim = Sim::new(&world);
    assert!(sim.sent.is_empty());
    sim.apply(dispatch(
        "USER_GUILD_SETTINGS_UPDATE",
        guild_settings(1, false, &[]),
    ));
    assert_eq!(sim.sent.len(), 1);
    assert_eq!(sim.last().channels, vec![chan]);
}

#[test]
fn no_request_while_the_gateway_is_down() {
    let world = World::of(vec![unknown(1, 1)]);
    let mut sim = Sim::new(&world);
    sim.fail(unavailable());
    sim.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    sim.advance(secs(60));
    assert_eq!(sim.sent.len(), 1);
    // Back on the same connection: asked again.
    sim.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s1".to_owned(),
    }));
    assert!(sim.app.unread_counts_supported());
    assert_eq!(sim.sent.len(), 2);
}

// --- the community's number ---------------------------------------------------------------

#[test]
fn the_number_is_the_sum_over_the_pills_channels() {
    let mut world = World::of(vec![
        known(1, 1, 3),
        known(1, 2, 4),
        // Muted: its 5 do not make the pill, nor the number.
        known(1, 3, 5),
        read(1, 4),
    ]);
    world.muted = vec![channel(1, 3)];
    let sim = Sim::new(&world);
    assert_eq!(guild_unread_count(&sim.app, guild(1)), Some(7));
}

/// Review Focus 3: never a partial sum.
#[test]
fn one_unknown_channel_hides_the_number() {
    let world = World::of(vec![known(1, 1, 3), unknown(1, 2)]);
    let mut sim = Sim::new(&world);
    assert_eq!(guild_unread_count(&sim.app, guild(1)), None);
    sim.answer(4);
    assert_eq!(guild_unread_count(&sim.app, guild(1)), Some(7));
    // A channel the user may not view is not in the pill's set, unknown or not.
    let world = World::of(vec![known(1, 1, 3), unknown(1, 2).hidden()]);
    let sim = Sim::new(&world);
    assert_eq!(guild_unread_count(&sim.app, guild(1)), Some(3));
}

#[test]
fn zero_is_none() {
    // Nothing unread.
    let sim = Sim::new(&World::of(vec![read(1, 1)]));
    assert_eq!(guild_unread_count(&sim.app, guild(1)), None);
    // Unread by its newest id, but the unread messages were deleted.
    let mut sim = Sim::new(&World::of(vec![text(1, 1, Some(8), 9, Some((1, 9)))]));
    assert_eq!(guild_unread_count(&sim.app, guild(1)), Some(1));
    sim.apply(dispatch(
        "MESSAGE_DELETE",
        json!({"id": id(9).to_string(), "channel_id": channel(1, 1).to_string(),
               "guild_id": guild(1).to_string()}),
    ));
    assert_eq!(
        unread_count(&sim.app, channel(1, 1)),
        ChannelUnread::Known(0)
    );
    assert_eq!(guild_unread_count(&sim.app, guild(1)), None);
}

#[test]
fn the_sum_saturates_and_100_is_100() {
    let sim = Sim::new(&World::of(vec![known(1, 1, 60), known(1, 2, 50)]));
    assert_eq!(guild_unread_count(&sim.app, guild(1)), Some(100));
    let sim = Sim::new(&World::of(vec![known(1, 1, 100)]));
    assert_eq!(guild_unread_count(&sim.app, guild(1)), Some(100));
    let sim = Sim::new(&World::of(vec![known(1, 1, 99)]));
    assert_eq!(guild_unread_count(&sim.app, guild(1)), Some(99));
    let many: Vec<Chan> = (0..300).map(|k| known(1, k, 100)).collect();
    let sim = Sim::new(&World::of(many));
    assert_eq!(guild_unread_count(&sim.app, guild(1)), Some(100));
}

#[test]
fn without_the_capability_none() {
    let world = World::of(vec![known(1, 1, 3), unknown(1, 2)]);
    let mut sim = Sim::new(&world);
    let mut payload = ready_payload(&world, "s2", false);
    payload["read_states"][1]["unread_count"] = json!(4);
    payload["read_states"][1]["unread_through"] = json!(id(9).to_string());
    sim.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s2".to_owned(),
    }));
    let sent = sim.sent.len();
    sim.apply(dispatch("READY", payload));
    assert!(!sim.app.session.unread_counts);
    assert_eq!(guild_unread_count(&sim.app, guild(1)), None);
    sim.advance(secs(600));
    assert_eq!(sim.sent.len(), sent, "no request without the capability");
}
