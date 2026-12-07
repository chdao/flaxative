//! Unread counts (unread counts plan, Task 9; spec §5, §10): a server of Charles's fork that
//! counts unread messages and says so (`features.unread_counts`, `unread_counts` in READY's
//! `gateway_features`), the two keys on READY's read states and `POST
//! /read-states/unread-counts`.
//!
//! Counts are never written in a scenario: they come from the devserver's own message store by
//! the server's rule (`MessageDataRepository.countMessagesAfter`): every message of the channel
//! newer than the user's read marker, whoever wrote it, capped at [`UNREAD_COUNT_CAP`];
//! `unread_through` is the newer of the channel's newest message and its `last_message_id` as
//! READY's guild gave it, which a delete does not lower, as the fork's `channel_state` (`null`
//! for a channel without messages, such as a forum, whose posts are threads). The read marker is the acknowledged read state if any, else `READY`'s row, else
//! none (every message counts).
//!
//! Who gets a count (`UnreadCountService.authorise`): a channel of a `READY` guild the user has
//! not left, neither a category nor a thread (DMs and threads are not in the guilds' channel
//! lists), and not refused by the scenario. Anything else is left out without a reason.
//!
//! - READY: only for a session whose `IDENTIFY` carries [`IDENTIFY_FLAG_UNREAD_COUNTS`], and
//!   only on the rows whose channel has a message newer than the row's marker, at most
//!   [`UnreadCountsRequest::MAX_CHANNELS`] (the newest activity first). Unlike the fork, muted
//!   rows are kept, so that the client's own rule is what its tests exercise.
//! - The route: 1 to 100 ids, else 400; answers in request order, each channel once; 10 calls
//!   per 10 s, then 429; `route_failures` first calls answer 503. Another persona than the first
//!   gets an empty answer (the devserver keeps no read markers of its own for it).
//!
//! The timeline's `MESSAGE_DELETE` and `MESSAGE_ACK` change the store as its `MESSAGE_CREATE`
//! does, so that a later count or `READY` agrees with what the gateway said.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use fluxer_proto::gateway::{GATEWAY_FEATURE_UNREAD_COUNTS, IDENTIFY_FLAG_UNREAD_COUNTS};
use fluxer_proto::models::{UNREAD_COUNT_CAP, UnreadCountsRequest};
use fluxer_proto::{ChannelType, Snowflake};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;
use crate::chat::{Refused, snowflake};
use crate::http::{authorize_persona, refused};
use crate::personas::PersonaId;
use crate::scenario::World;

/// Calls of the route per user in [`RATE_WINDOW`] (`READ_STATE_UNREAD_COUNTS`).
const RATE_LIMIT: usize = 10;
/// The rate limit's window.
const RATE_WINDOW: Duration = Duration::from_secs(10);

/// `[unread_counts]` of a scenario.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UnreadCountsConfig {
    /// The server has unread counts and says so; `false` is an upstream server: no feature,
    /// no keys, the route a 404 (the same data otherwise).
    #[serde(default = "yes")]
    advertised: bool,
    /// READY's read states carry counts; `false` leaves them out and the route answers.
    #[serde(default = "yes")]
    ready_counts: bool,
    /// The first this many calls of the route answer 503.
    #[serde(default)]
    route_failures: u64,
    /// Channels (by name, or by id) the user may not view: left out of READY and of the
    /// route's answers.
    #[serde(default)]
    refuse: Vec<String>,
}

fn yes() -> bool {
    true
}

/// The unread counts of a world (see the module).
#[derive(Debug)]
pub(crate) struct UnreadCounts {
    advertised: bool,
    ready_counts: bool,
    route_failures: AtomicU64,
    refused: HashSet<Snowflake>,
    /// The channels of `READY`'s guilds that may be counted, and their guild.
    countable: HashMap<Snowflake, Snowflake>,
    /// The `last_message_id` of `READY`'s guild channels: the horizon never goes below it
    /// (Task 15: a delete of the newest message does not move it back, as on the fork).
    stored_last: HashMap<Snowflake, Snowflake>,
    /// The route's recent calls, per user.
    calls: Mutex<HashMap<Snowflake, VecDeque<Instant>>>,
}

/// Reads `[unread_counts]` against `READY` (`ready`, with the scenario's guilds added).
pub(crate) fn load(
    scenario_path: &Path,
    config: Option<&UnreadCountsConfig>,
    ready: &Value,
) -> Result<Option<Arc<UnreadCounts>>, Error> {
    let Some(config) = config else {
        return Ok(None);
    };
    let mut countable = HashMap::new();
    let mut stored_last = HashMap::new();
    let mut names: HashMap<&str, Vec<Snowflake>> = HashMap::new();
    for guild in ready["guilds"].as_array().into_iter().flatten() {
        let Some(guild_id) = snowflake(&guild["id"]) else {
            continue;
        };
        for channel in guild["channels"].as_array().into_iter().flatten() {
            let Some(id) = snowflake(&channel["id"]) else {
                continue;
            };
            if let Some(name) = channel["name"].as_str() {
                names.entry(name).or_default().push(id);
            }
            if let Some(last) = snowflake(&channel["last_message_id"]) {
                stored_last.insert(id, last);
            }
            let kind = channel["type"]
                .as_u64()
                .and_then(|kind| u16::try_from(kind).ok())
                .map(ChannelType::from);
            let counted = kind.is_some_and(|kind| {
                !matches!(
                    kind,
                    ChannelType::GuildCategory
                        | ChannelType::PublicThread
                        | ChannelType::PrivateThread
                        | ChannelType::AnnouncementThread
                )
            });
            if counted {
                countable.insert(id, guild_id);
            }
        }
    }
    let mut refused = HashSet::new();
    for entry in &config.refuse {
        if let Ok(id) = entry.parse::<Snowflake>() {
            refused.insert(id);
            continue;
        }
        match names.get(entry.as_str()).map(Vec::as_slice) {
            Some([id]) => {
                refused.insert(*id);
            }
            found => {
                return Err(Error::Fixture {
                    path: scenario_path.to_owned(),
                    reason: format!(
                        "[unread_counts] refuse: {} channel named {entry:?} in READY",
                        if found.is_some() {
                            "more than one"
                        } else {
                            "no"
                        }
                    ),
                });
            }
        }
    }
    Ok(Some(Arc::new(UnreadCounts {
        advertised: config.advertised,
        ready_counts: config.ready_counts,
        route_failures: AtomicU64::new(config.route_failures),
        refused,
        countable,
        stored_last,
        calls: Mutex::new(HashMap::new()),
    })))
}

/// `features.unread_counts` and `unread_counts` in READY's `gateway_features`, when advertised.
pub(crate) fn announce(counts: &UnreadCounts, well_known: &mut Value, ready: &mut Value) {
    if counts.advertised {
        well_known["features"][GATEWAY_FEATURE_UNREAD_COUNTS] = json!(true);
    }
    announce_in_ready(counts, ready);
}

/// The READY half of [`announce`].
pub(crate) fn announce_in_ready(counts: &UnreadCounts, ready: &mut Value) {
    let Some(ready) = ready.as_object_mut() else {
        return;
    };
    let mut features: Vec<Value> = ready
        .get("gateway_features")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    features.retain(|known| known != GATEWAY_FEATURE_UNREAD_COUNTS);
    if counts.advertised {
        features.push(json!(GATEWAY_FEATURE_UNREAD_COUNTS));
    }
    ready.insert("gateway_features".to_owned(), Value::Array(features));
}

/// The count after `after` in a channel's messages (oldest first), capped, and the horizon.
pub(crate) fn count_after(
    messages: &[(Snowflake, Value)],
    after: Option<Snowflake>,
) -> (u32, Option<Snowflake>) {
    let Some((newest, _)) = messages.last() else {
        return (0, None);
    };
    let first_unread = after.map_or(0, |after| {
        messages.partition_point(|(id, _)| id.0 <= after.0)
    });
    let unread = messages.len() - first_unread;
    let count = u32::try_from(unread)
        .unwrap_or(UNREAD_COUNT_CAP)
        .min(UNREAD_COUNT_CAP);
    (count, Some(*newest))
}

impl UnreadCounts {
    /// Whether the server says it counts (and serves the route).
    pub(crate) fn advertised(&self) -> bool {
        self.advertised
    }

    /// Whether the user may get a count for `channel`: a countable channel of a guild they
    /// have not left, not refused.
    fn allowed(&self, world: &World, channel: Snowflake) -> bool {
        let Some(guild) = self.countable.get(&channel) else {
            return false;
        };
        !self.refused.contains(&channel) && !world.lock().membership.has_left(*guild)
    }

    /// Counts the call against the rate limit, or the wait until it allows one.
    fn take_call(&self, user: Snowflake) -> Result<(), Duration> {
        let now = Instant::now();
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        let recent = calls.entry(user).or_default();
        while recent
            .front()
            .is_some_and(|at| now.duration_since(*at) >= RATE_WINDOW)
        {
            recent.pop_front();
        }
        if recent.len() >= RATE_LIMIT {
            let oldest = recent.front().copied().unwrap_or(now);
            return Err(RATE_WINDOW.saturating_sub(now.duration_since(oldest)));
        }
        recent.push_back(now);
        Ok(())
    }

    /// Whether this call is one of the first `route_failures`.
    fn fails(&self) -> bool {
        self.route_failures
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .is_ok()
    }
}

impl World {
    /// The read marker of `channel`: the acknowledged one, else `READY`'s row; `None` without a
    /// read state (or with one without a marker).
    fn read_marker(&self, channel: Snowflake) -> Option<Snowflake> {
        if let Some(state) = self.lock().social.read_states.get(&channel) {
            return snowflake(&state["last_message_id"]);
        }
        self.ready_read_state(channel)
            .and_then(|state| snowflake(&state["last_message_id"]))
    }

    /// The count of `channel` after `after`, from the message store, and its horizon (never
    /// below the channel's `last_message_id` in `READY`).
    fn unread_count(
        &self,
        counts: &UnreadCounts,
        channel: Snowflake,
        after: Option<Snowflake>,
    ) -> (u32, Option<Snowflake>) {
        let mutable = self.lock();
        let messages = mutable.history.get(&channel).map_or(&[][..], Vec::as_slice);
        let (count, through) = count_after(messages, after);
        let stored = counts.stored_last.get(&channel).copied();
        (
            count,
            through.map(|through| through.max(stored.unwrap_or(through))),
        )
    }

    /// Puts `unread_count` and `unread_through` on `ready`'s read states for a session of
    /// `persona` that identified with `flags` (see the module).
    pub(crate) fn count_unread_in_ready(&self, persona: PersonaId, flags: u64, ready: &mut Value) {
        let Some(counts) = &self.unread_counts else {
            return;
        };
        let capable = flags & u64::from(IDENTIFY_FLAG_UNREAD_COUNTS) != 0;
        if !counts.advertised || !counts.ready_counts || !capable || persona != PersonaId::FIRST {
            return;
        }
        let Some(rows) = ready["read_states"].as_array_mut() else {
            return;
        };
        // (row, count, horizon) of the rows with something newer than their marker.
        let mut unread: Vec<(usize, u32, Snowflake)> = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let Some(channel) = snowflake(&row["id"]) else {
                continue;
            };
            if !counts.allowed(self, channel) {
                continue;
            }
            let marker = snowflake(&row["last_message_id"]);
            if let (count @ 1.., Some(through)) = self.unread_count(counts, channel, marker) {
                unread.push((index, count, through));
            }
        }
        unread.sort_by_key(|entry| std::cmp::Reverse(entry.2.0));
        unread.truncate(UnreadCountsRequest::MAX_CHANNELS);
        for (index, count, through) in unread {
            if let Some(row) = rows.get_mut(index).and_then(Value::as_object_mut) {
                row.insert("unread_count".to_owned(), json!(count));
                row.insert("unread_through".to_owned(), json!(through.to_string()));
            }
        }
    }

    /// The store's side of a timeline dispatch (`MESSAGE_DELETE`, `MESSAGE_ACK`) on a server
    /// with unread counts, as [`World::remember`] is of `MESSAGE_CREATE`. Playing it again
    /// changes nothing.
    pub(crate) fn remember_for_unread_counts(&self, t: &str, d: &Value) {
        if self.unread_counts.is_none() {
            return;
        }
        let Some(channel) = snowflake(&d["channel_id"]) else {
            return;
        };
        match t {
            "MESSAGE_DELETE" => {
                if let Some(id) = snowflake(&d["id"])
                    && let Some(messages) = self.lock().history.get_mut(&channel)
                {
                    messages.retain(|(known, _)| *known != id);
                }
            }
            "MESSAGE_ACK" => {
                let Some(message) = snowflake(&d["message_id"]) else {
                    return;
                };
                let state = json!({
                    "id": channel.to_string(),
                    "mention_count": d["mention_count"].as_u64().unwrap_or(0),
                    "last_message_id": message.to_string(),
                    "last_pin_timestamp": null,
                    "version": d["version"].clone(),
                });
                self.lock().social.read_states.insert(channel, state);
            }
            _ => {}
        }
    }

    /// The route's answer for `channel_ids` (deduplicated, in request order).
    fn unread_counts_answer(&self, counts: &UnreadCounts, channel_ids: &[Snowflake]) -> Value {
        let mut seen = HashSet::new();
        let entries: Vec<Value> = channel_ids
            .iter()
            .filter(|channel| seen.insert(**channel))
            .filter(|channel| counts.allowed(self, **channel))
            .map(|channel| {
                let marker = self.read_marker(*channel);
                let (count, through) = self.unread_count(counts, *channel, marker);
                json!({
                    "channel_id": channel.to_string(),
                    "last_message_id": marker.map(|id| id.to_string()),
                    "unread_count": count,
                    "unread_through": through.map(|id| id.to_string()),
                })
            })
            .collect();
        json!({ "unread_counts": entries })
    }
}

/// The route, on a server that advertises unread counts.
pub(crate) fn routes() -> Router<Arc<World>> {
    Router::new().route(
        "/api/v1/read-states/unread-counts",
        post(unread_counts_route),
    )
}

/// The request's ids, or the 400 the server answers.
fn channel_ids(bytes: &[u8]) -> Result<Vec<Snowflake>, Refused> {
    let body: Value = serde_json::from_slice(bytes)
        .map_err(|_| Refused::new(400, "INVALID_FORM_BODY", "Invalid Form Body"))?;
    let ids = body["channel_ids"]
        .as_array()
        .filter(|ids| (1..=UnreadCountsRequest::MAX_CHANNELS).contains(&ids.len()))
        .ok_or_else(|| Refused::form("channel_ids", "BASE_TYPE_BAD_LENGTH"))?;
    ids.iter()
        .map(|id| match id {
            Value::String(text) => text.parse().ok(),
            Value::Number(number) => number.as_u64().map(Snowflake),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| Refused::form("channel_ids", "INVALID_SNOWFLAKE"))
}

/// 429 `RATE_LIMITED`, the wait in seconds as the server words it.
fn rate_limited(wait: Duration) -> Response {
    let seconds = wait.as_secs_f64();
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(RETRY_AFTER, format!("{seconds:.3}"))],
        Json(json!({
            "code": "RATE_LIMITED",
            "message": "You are being rate limited.",
            "retry_after": seconds,
            "global": false,
        })),
    )
        .into_response()
}

async fn unread_counts_route(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let persona = match authorize_persona(&world, &headers) {
        Ok(persona) => persona,
        Err(response) => return response,
    };
    let Some(counts) = world.unread_counts.clone() else {
        return crate::http::unknown_route().await;
    };
    let user = world.persona(persona).user_id;
    if let Err(wait) = counts.take_call(user) {
        return rate_limited(wait);
    }
    if counts.fails() {
        return refused(Refused::new(
            503,
            "SERVICE_UNAVAILABLE",
            "Service unavailable.",
        ));
    }
    let ids = match channel_ids(&bytes) {
        Ok(ids) => ids,
        Err(refusal) => return refused(refusal),
    };
    if persona != PersonaId::FIRST {
        return Json(json!({"unread_counts": []})).into_response();
    }
    Json(world.unread_counts_answer(&counts, &ids)).into_response()
}
