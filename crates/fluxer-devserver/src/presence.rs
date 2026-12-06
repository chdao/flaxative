//! What other people's clients see of the signed-in user, and what the user's sessions see of
//! the large guilds they are not looking at.
//!
//! - Presence: every op 3 is recorded; the presence the user shows (op 3's status, `afk`,
//!   `mobile` and custom status, and the settings' `status` and `custom_status`) is published
//!   as a `PRESENCE_UPDATE` to a *watcher* (a friend's session, which the devserver does not
//!   run) when it changes, never twice the same (`presence_broadcast.erl`
//!   `publish_global_presence`); invisible shows as `offline` without a custom status
//!   (`presence_payload.erl`). The user's own sessions get no `PRESENCE_UPDATE` of their own.
//!   With personas, every persona's presence also goes to the sessions of the other personas,
//!   once per guild they share ([`World::start_presence_relay`], [`World::persona_presence`];
//!   #1512): another persona's op 3 is its own, not the user's.
//! - Game activity, with the scenario's `[activity] presence_activities` on (game activity
//!   plan, Task 10; the server branch as *spikes §1.4* reads it): the `activities` of
//!   Identify's `presence` and of op 3 are held **per session** (omitted keeps, `null` and `[]`
//!   clear, anything invalid clears: [`accept`]), and the user's published `activities` are
//!   those of the session that set its activities most recently among the sessions whose own
//!   status is online, idle or dnd (`presence_activities.erl` 85-104); `[]` while the user
//!   shows as offline. A session's activities go with it. The sixth op 3 within 20 s of one
//!   connection is dropped ([`Op3Limit`]). Other sessions of the user (a phone) are played by
//!   the scenario's `[[activity.step]]`s. Off, the key is ignored and never published, and
//!   op 3 has no rate limit, so every existing scenario is served as before.
//! - Passive guilds: a guild of more than 250 members (`guild_passive_sync.erl`
//!   `LARGE_GUILD_MEMBER_COUNT`) is passive for a session until an op 14 makes it `active`
//!   (`session_passive.erl`). A passive session gets none of the guild's messages or typing,
//!   but every [`DailyUse`](crate::scenario::DailyUseConfig) `passive_interval_ms` a
//!   `PASSIVE_UPDATES` with the channels whose last message changed since its previous one
//!   (the first names them all). Each tick, a member of the guild posts first, so there is
//!   always something new.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fluxer_proto::Snowflake;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::broadcast;
use tokio::time::Instant;

use crate::Error;
use crate::chat::snowflake;
use crate::personas::PersonaId;
use crate::scenario::{Broadcast, World, read_json};

/// A guild is large, and passive until a session makes it active, above this many members.
pub(crate) const LARGE_GUILD_MEMBER_COUNT: u64 = 250;
/// The dispatch name of the internal broadcast that makes every session compare its passive
/// guilds; it is never sent.
pub(crate) const PASSIVE_SYNC: &str = "\u{0}PASSIVE_SYNC";
/// Presences waiting for a slow watcher.
const WATCH_BACKLOG: usize = 64;
/// The discovery feature and the READY `gateway_features` entry of game activity
/// (`InstanceSchemas.ts` 219, `session_ready_dispatch.erl` 159-161).
pub(crate) const PRESENCE_ACTIVITIES: &str = "presence_activities";
/// At most this many activities per session; more is invalid (`presence_activities.erl` 46).
const MAX_ACTIVITIES: usize = 1;
/// A name is 1 to this many UTF-16 code units once normalised (`PresenceActivitySchemas.ts`
/// 22, 42).
const NAME_LIMIT: usize = 128;
const DAY_MS: u64 = 86_400_000;
/// A start up to this far after the clock is clamped to it; further is invalid
/// (`PresenceActivitySchemas.ts` 27-36).
const AHEAD_MS: u64 = DAY_MS;
/// A start older than this is invalid.
const MAX_AGE_MS: u64 = 365 * DAY_MS;
/// Op 3s one connection may send per [`OP3_WINDOW`] (`limits-and-rate-limits.md` 32).
const OP3_LIMIT: usize = 5;
const OP3_WINDOW: Duration = Duration::from_secs(20);

/// `[activity]` of a scenario.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ActivityConfig {
    /// The server takes and publishes `activities` and says so in discovery and READY.
    #[serde(default)]
    pub(crate) presence_activities: bool,
    /// The server also has game icons (`game_icons.rs`): it says so in discovery and READY,
    /// takes an activity's `steam_app_id` and publishes the fixture icon of a known id. Only
    /// with `presence_activities`.
    #[serde(default)]
    pub(crate) game_icons: bool,
    /// Other sessions of the user (`[[activity.step]]`).
    #[serde(default, rename = "step")]
    pub(crate) steps: Vec<ActivityStepConfig>,
}

/// `[[activity.step]]`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ActivityStepConfig {
    /// Tests trigger it by name.
    #[serde(default)]
    name: Option<String>,
    /// Played that long after the server's first READY.
    #[serde(default)]
    after_ms: Option<u64>,
    kind: ActivityStepKind,
    /// The other session's name.
    session: String,
    /// `other_session_presence`: the op 3 `d`, inline ...
    #[serde(default)]
    presence: Option<Value>,
    /// ... or the `d` of a file in `fixtures/gateway`.
    #[serde(default)]
    fixture: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ActivityStepKind {
    OtherSessionPresence,
    EndSession,
}

/// What another session of the signed-in user does (a second device): only a watcher of the
/// user's presence sees it (see [`DevServer::presence`](crate::DevServer::presence)).
#[derive(Clone, Debug, PartialEq)]
pub enum ActivityStep {
    /// The session `session` (started if it is not running) sends this op 3 `d`.
    OtherSessionPresence {
        /// The other session's name.
        session: String,
        /// The op 3 `d` it sends.
        presence: Value,
    },
    /// The session `session` ends; its activities go with it.
    EndSession {
        /// The other session's name.
        session: String,
    },
}

/// Why a game activity step could not be played.
#[derive(Debug, thiserror::Error)]
pub enum ActivityScriptError {
    /// No step of the scenario has this name.
    #[error("the scenario has no activity step named {0:?}")]
    UnknownStep(String),
}

/// A step of the scenario.
#[derive(Clone, Debug)]
struct NamedStep {
    name: Option<String>,
    after: Option<Duration>,
    step: ActivityStep,
}

/// Reads the scenario's `[[activity.step]]`s.
fn load_steps(
    fixtures_dir: &Path,
    scenario_path: &Path,
    config: &ActivityConfig,
) -> Result<Vec<NamedStep>, Error> {
    let mut steps = Vec::with_capacity(config.steps.len());
    for step in &config.steps {
        let fail = |reason: &str| Error::Fixture {
            path: scenario_path.to_owned(),
            reason: format!("activity step {:?}: {reason}", step.session),
        };
        let session = step.session.clone();
        let loaded = match (step.kind, &step.presence, &step.fixture) {
            (ActivityStepKind::OtherSessionPresence, Some(presence), None) => {
                ActivityStep::OtherSessionPresence {
                    session,
                    presence: presence.clone(),
                }
            }
            (ActivityStepKind::OtherSessionPresence, None, Some(fixture)) => {
                let mut file = read_json(&fixtures_dir.join("gateway").join(fixture))?;
                let presence = match file.get_mut("d") {
                    Some(d) => d.take(),
                    None => file,
                };
                ActivityStep::OtherSessionPresence { session, presence }
            }
            (ActivityStepKind::OtherSessionPresence, _, _) => {
                return Err(fail("needs exactly one of `presence` and `fixture`"));
            }
            (ActivityStepKind::EndSession, None, None) => ActivityStep::EndSession { session },
            (ActivityStepKind::EndSession, _, _) => {
                return Err(fail("`end_session` takes no presence"));
            }
        };
        steps.push(NamedStep {
            name: step.name.clone(),
            after: step.after_ms.map(Duration::from_millis),
            step: loaded,
        });
    }
    Ok(steps)
}

/// One session of the user, as the server holds it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SessionKey {
    /// A gateway session of this server.
    Gateway(u64),
    /// Another session, played by an [`ActivityStep`].
    Scripted(String),
}

/// What one session holds of the user's presence.
#[derive(Debug)]
struct SessionPresence {
    /// Its own status.
    status: String,
    /// Its last `activities` input, as sent: the same again changes nothing.
    input: Option<Value>,
    /// What was accepted of it.
    activities: Vec<Value>,
    /// When it last set its activities, in the user's order of changes (0: never).
    set: u64,
}

impl SessionPresence {
    fn new() -> Self {
        Self {
            status: "online".to_owned(),
            input: None,
            activities: Vec::new(),
            set: 0,
        }
    }
}

/// The signed-in user's presence.
#[derive(Debug)]
pub(crate) struct Presence {
    user: Value,
    /// `[activity] presence_activities` of the scenario.
    activities: bool,
    /// `[activity] game_icons` of the scenario.
    game_icons: bool,
    steps: Vec<NamedStep>,
    timeline_started: AtomicBool,
    state: Mutex<PresenceState>,
    published: broadcast::Sender<Value>,
    /// What each persona other than the first last showed the others (#1512).
    personas: Mutex<HashMap<PersonaId, Value>>,
}

#[derive(Debug)]
struct PresenceState {
    /// `d` of every op 3, in order.
    ops: Vec<Value>,
    /// When each of `ops` was taken, in order.
    taken_at: Vec<Instant>,
    /// The op 3s past the rate limit, dropped.
    dropped: usize,
    /// The `presence` of every IDENTIFY that had one, in order.
    identified: Vec<Value>,
    /// Every `PRESENCE_UPDATE` a watcher got, in order.
    published: Vec<Value>,
    status: String,
    afk: bool,
    mobile: bool,
    custom_status: Value,
    /// The status, `afk`, `mobile`, custom status (and activities) last published.
    last: Option<Value>,
    /// The user's sessions (only with activities on).
    sessions: HashMap<SessionKey, SessionPresence>,
    /// Bumped on every change of a session's activities.
    changes: u64,
    /// The scenario clock in Unix milliseconds; `None` is the system clock.
    clock_ms: Option<u64>,
}

impl Presence {
    /// The user (a partial user, as presences carry it), `READY`'s settings and the
    /// scenario's `[activity]`.
    pub(crate) fn new(
        user: Value,
        settings: &Value,
        fixtures_dir: &Path,
        scenario_path: &Path,
        config: &ActivityConfig,
    ) -> Result<Self, Error> {
        let status = settings["status"].as_str().unwrap_or("online").to_owned();
        Ok(Self {
            user,
            activities: config.presence_activities,
            game_icons: config.presence_activities && config.game_icons,
            steps: load_steps(fixtures_dir, scenario_path, config)?,
            timeline_started: AtomicBool::new(false),
            state: Mutex::new(PresenceState {
                ops: Vec::new(),
                taken_at: Vec::new(),
                dropped: 0,
                identified: Vec::new(),
                published: Vec::new(),
                status,
                afk: false,
                mobile: false,
                custom_status: settings["custom_status"].clone(),
                last: None,
                sessions: HashMap::new(),
                changes: 0,
                clock_ms: None,
            }),
            published: broadcast::channel(WATCH_BACKLOG).0,
            personas: Mutex::new(HashMap::new()),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PresenceState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the server takes and publishes `activities`.
    pub(crate) fn activities(&self) -> bool {
        self.activities
    }

    /// An op 3 from a session. One whose status is not a string is recorded and ignored.
    pub(crate) fn op3(&self, session: u64, d: Value) {
        let mut state = self.lock();
        state.ops.push(d.clone());
        state.taken_at.push(Instant::now());
        self.session_presence(&mut state, SessionKey::Gateway(session), &d);
        self.apply(&mut state, &d);
    }

    /// An IDENTIFY: a new session, which starts from its `presence` (applied like an op 3,
    /// not recorded as one) when it has one.
    pub(crate) fn identify(&self, session: u64, presence: Option<&Value>) {
        let mut state = self.lock();
        if self.activities {
            state
                .sessions
                .insert(SessionKey::Gateway(session), SessionPresence::new());
        }
        if let Some(d) = presence {
            state.identified.push(d.clone());
            self.session_presence(&mut state, SessionKey::Gateway(session), d);
            self.apply(&mut state, d);
        }
    }

    /// A session ended: its activities go with it.
    pub(crate) fn end_session(&self, session: &SessionKey) {
        if !self.activities {
            return;
        }
        let mut state = self.lock();
        if state.sessions.remove(session).is_some() {
            self.publish(&mut state);
        }
    }

    /// Plays a step of another session of the user.
    pub(crate) fn run(&self, step: &ActivityStep) {
        match step {
            ActivityStep::OtherSessionPresence { session, presence } => {
                let mut state = self.lock();
                self.session_presence(&mut state, SessionKey::Scripted(session.clone()), presence);
                self.apply(&mut state, presence);
            }
            ActivityStep::EndSession { session } => {
                self.end_session(&SessionKey::Scripted(session.clone()));
            }
        }
    }

    /// The scenario's step called `name`.
    pub(crate) fn step(&self, name: &str) -> Option<ActivityStep> {
        self.steps
            .iter()
            .find(|step| step.name.as_deref() == Some(name))
            .map(|step| step.step.clone())
    }

    /// The names of the scenario's steps, in file order.
    pub(crate) fn step_names(&self) -> Vec<String> {
        self.steps
            .iter()
            .filter_map(|step| step.name.clone())
            .collect()
    }

    /// Pins the scenario clock (`None`: the system clock).
    pub(crate) fn set_clock_ms(&self, clock_ms: Option<u64>) {
        self.lock().clock_ms = clock_ms;
    }

    /// Takes in a session's status and `activities` (with activities on). The same
    /// `activities` as its last ones, or none, change nothing.
    fn session_presence(&self, state: &mut PresenceState, key: SessionKey, d: &Value) {
        if !self.activities {
            return;
        }
        let Some(status) = d["status"].as_str() else {
            return;
        };
        let now = state.clock_ms.unwrap_or_else(system_ms);
        let PresenceState {
            sessions, changes, ..
        } = state;
        let session = sessions.entry(key).or_insert_with(SessionPresence::new);
        status.clone_into(&mut session.status);
        let Some(input) = d.get("activities") else {
            return;
        };
        if session.input.as_ref() == Some(input) {
            return;
        }
        session.input = Some(input.clone());
        session.activities = accept(input, now, self.game_icons);
        *changes += 1;
        session.set = *changes;
    }

    fn apply(&self, state: &mut PresenceState, d: &Value) {
        let Some(status) = d["status"].as_str() else {
            return;
        };
        state.status = status.to_owned();
        state.afk = d["afk"].as_bool().unwrap_or(false);
        state.mobile = d["mobile"].as_bool().unwrap_or(false);
        if let Some(custom_status) = d.get("custom_status") {
            state.custom_status = custom_status.clone();
        }
        self.publish(state);
    }

    /// The fields a `PATCH /users/@me/settings` changed.
    pub(crate) fn settings_changed(&self, changes: &Map<String, Value>) {
        if !changes.contains_key("status") && !changes.contains_key("custom_status") {
            return;
        }
        let mut state = self.lock();
        if let Some(status) = changes.get("status").and_then(Value::as_str) {
            state.status = status.to_owned();
        }
        if let Some(custom_status) = changes.get("custom_status") {
            state.custom_status = custom_status.clone();
        }
        self.publish(&mut state);
    }

    /// Publishes the presence if it differs from the last one published.
    fn publish(&self, state: &mut PresenceState) {
        let status = match state.status.as_str() {
            "online" | "idle" | "dnd" => state.status.as_str(),
            _ => "offline",
        };
        let custom_status = if status == "offline" {
            Value::Null
        } else {
            state.custom_status.clone()
        };
        let mut current = json!({
            "status": status,
            "mobile": state.mobile,
            "afk": state.afk,
            "custom_status": custom_status,
        });
        if self.activities {
            current["activities"] = if status == "offline" {
                json!([])
            } else {
                json!(flatten(&state.sessions))
            };
        }
        if state.last.as_ref() == Some(&current) {
            return;
        }
        let mut payload = current.clone();
        payload["user"] = self.user.clone();
        state.last = Some(current);
        state.published.push(payload.clone());
        // No receiver just means nobody watches.
        let _ = self.published.send(payload);
    }

    pub(crate) fn ops(&self) -> Vec<Value> {
        self.lock().ops.clone()
    }

    pub(crate) fn identified(&self) -> Vec<Value> {
        self.lock().identified.clone()
    }

    /// An op 3 past the rate limit was dropped.
    pub(crate) fn op3_dropped(&self) {
        self.lock().dropped += 1;
    }

    /// How many op 3s were dropped past the rate limit.
    pub(crate) fn dropped(&self) -> usize {
        self.lock().dropped
    }

    /// How many more op 3s the rate limit takes now on any one connection: the limit less
    /// those taken within the window, on any connection.
    pub(crate) fn op3_room(&self) -> usize {
        let now = Instant::now();
        let recent = self
            .lock()
            .taken_at
            .iter()
            .filter(|at| now.saturating_duration_since(**at) < OP3_WINDOW)
            .count();
        OP3_LIMIT.saturating_sub(recent)
    }

    pub(crate) fn published(&self) -> Vec<Value> {
        self.lock().published.clone()
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.published.subscribe()
    }
}

impl World {
    /// Plays the activity steps with an `after_ms`, once, from the first `READY`.
    pub(crate) fn start_activity_timeline(world: &Arc<World>) {
        if world.presence.timeline_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let started = Instant::now();
        for step in &world.presence.steps {
            let Some(after) = step.after else {
                continue;
            };
            let step = step.step.clone();
            let world = Arc::clone(world);
            let mut shutdown = world.shutdown.clone();
            tokio::spawn(async move {
                tokio::select! {
                    () = tokio::time::sleep_until(started + after) => world.presence.run(&step),
                    _ = shutdown.changed() => {}
                }
            });
        }
    }
}

impl World {
    /// Relays every presence the first persona publishes to the sessions of the other
    /// personas who share a guild with it, as the real gateway sends a member's presence to
    /// the guild (#1512). Started with the server, before any session, so nothing published
    /// is missed; a world without other personas has nobody to tell.
    pub(crate) fn start_presence_relay(world: &Arc<World>) {
        if !world.has_personas() {
            return;
        }
        let mut published = world.presence.subscribe();
        let mut shutdown = world.shutdown.clone();
        let world = Arc::clone(world);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    got = published.recv() => match got {
                        Ok(payload) => world.relay_presence(PersonaId::FIRST, &payload),
                        Err(broadcast::error::RecvError::Lagged(missed)) => {
                            tracing::warn!(missed, "presences of the first persona were not relayed");
                        }
                        Err(broadcast::error::RecvError::Closed) => return,
                    },
                    _ = shutdown.changed() => return,
                }
            }
        });
    }

    /// A session of `persona`, not the first, showed `d` (an op 3, or its IDENTIFY's
    /// `presence`): the other personas who share a guild with it are sent the presence when
    /// it changed (#1512), shaped as the first persona's ([`Presence`]): invisible is
    /// `offline` without a custom status, an omitted custom status or `activities` keeps the
    /// last one, `activities` only with game activity on. One whose status is not a string
    /// changes nothing.
    pub(crate) fn persona_presence(&self, persona: PersonaId, d: &Value) {
        let Some(status) = d["status"].as_str() else {
            return;
        };
        let status = match status {
            "online" | "idle" | "dnd" => status,
            _ => "offline",
        };
        let mut personas = self
            .presence
            .personas
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let last = personas.get(&persona);
        let kept = |key: &str| {
            d.get(key)
                .cloned()
                .or_else(|| last.and_then(|last| last.get(key).cloned()))
        };
        let custom_status = if status == "offline" {
            Value::Null
        } else {
            kept("custom_status").unwrap_or(Value::Null)
        };
        let mut current = json!({
            "status": status,
            "mobile": d["mobile"].as_bool().unwrap_or(false),
            "afk": d["afk"].as_bool().unwrap_or(false),
            "custom_status": custom_status,
        });
        if self.presence.activities {
            let now = self.presence.lock().clock_ms.unwrap_or_else(system_ms);
            current["activities"] = match d.get("activities") {
                _ if status == "offline" => json!([]),
                Some(input) => json!(accept(input, now, self.presence.game_icons)),
                None => kept("activities").unwrap_or_else(|| json!([])),
            };
        }
        let mut payload = current.clone();
        if let Some(own) = &self.persona(persona).own {
            payload["user"] = own.author.clone();
        }
        let unchanged = last.is_some_and(|last| {
            let mut last = last.clone();
            if let Some(fields) = last.as_object_mut() {
                fields.remove("user");
            }
            last == current
        });
        if unchanged {
            return;
        }
        personas.insert(persona, payload.clone());
        drop(personas);
        self.relay_presence(persona, &payload);
    }

    /// The guilds of `persona`: its own `READY`'s, every guild of the world for the first.
    fn guilds_of(&self, persona: PersonaId) -> Vec<Snowflake> {
        match &self.persona(persona).own {
            Some(own) => {
                let mut guilds: Vec<Snowflake> = own.guilds.iter().copied().collect();
                guilds.sort_unstable();
                guilds
            }
            None => self.members.guild_ids(),
        }
    }

    /// The guilds both personas are in, in id order.
    fn shared_guilds(&self, one: PersonaId, other: PersonaId) -> Vec<Snowflake> {
        let theirs = self.guilds_of(other);
        self.guilds_of(one)
            .into_iter()
            .filter(|guild| theirs.contains(guild))
            .collect()
    }

    /// Sends `persona`'s presence `payload` to the sessions of every other persona, once per
    /// guild they share (with its `guild_id`).
    fn relay_presence(&self, persona: PersonaId, payload: &Value) {
        let user = self.persona(persona).user_id;
        for (index, other) in self.personas().iter().enumerate() {
            if other.user_id == user {
                continue;
            }
            for guild in self.shared_guilds(persona, PersonaId(index)) {
                let mut d = payload.clone();
                d["guild_id"] = json!(guild.to_string());
                self.dispatch_to(PersonaId(index), "PRESENCE_UPDATE", d);
            }
        }
    }
}

/// The user's published activities: those of the session that set its activities most
/// recently among the sessions whose own status is online, idle or dnd
/// (`presence_activities.erl` 85-104). An invisible session keeps its own but contributes
/// none.
fn flatten(sessions: &HashMap<SessionKey, SessionPresence>) -> Vec<Value> {
    sessions
        .values()
        .filter(|session| matches!(session.status.as_str(), "online" | "idle" | "dnd"))
        .max_by_key(|session| session.set)
        .map(|session| session.activities.clone())
        .unwrap_or_default()
}

/// What the server stores of an `activities` input: `null` and `[]` are none, anything
/// invalid is none too (a refusal clears, W3), entries of another type are dropped, and an
/// accepted entry is `{type, name, started_at?}` with the name normalised and a start up to
/// a day ahead clamped to `now_ms` (`presence_activities.erl` 43-83,
/// `PresenceActivitySchemas.ts` 22-84). With `game_icons`, an entry's valid `steam_app_id`
/// gives it the table's `icon` (`game_icons.rs`); the id itself, a bad id and a client's
/// `icon` are never kept.
pub(crate) fn accept(input: &Value, now_ms: u64, game_icons: bool) -> Vec<Value> {
    validate(input, now_ms, game_icons).unwrap_or_default()
}

fn validate(input: &Value, now_ms: u64, game_icons: bool) -> Option<Vec<Value>> {
    let entries = match input {
        Value::Null => return Some(Vec::new()),
        Value::Array(entries) => entries,
        _ => return None,
    };
    if entries.len() > MAX_ACTIVITIES {
        return None;
    }
    let mut kept = Vec::new();
    for entry in entries {
        let entry = entry.as_object()?;
        let kind = entry.get("type")?.as_u64()?;
        let name = normalise_name(entry.get("name")?.as_str()?);
        let units = name.encode_utf16().count();
        if units == 0 || units > NAME_LIMIT {
            return None;
        }
        let started_at = match entry.get("started_at") {
            None | Some(Value::Null) => None,
            Some(at) => {
                let at = at.as_u64()?;
                if at > now_ms.saturating_add(AHEAD_MS) || at < now_ms.saturating_sub(MAX_AGE_MS) {
                    return None;
                }
                Some(at.min(now_ms))
            }
        };
        if kind != 0 {
            continue;
        }
        let mut stored = json!({"type": 0, "name": name});
        if let Some(at) = started_at {
            stored["started_at"] = json!(at);
        }
        if game_icons
            && let Some(icon) = entry
                .get("steam_app_id")
                .and_then(crate::game_icons::valid_app_id)
                .and_then(crate::game_icons::published_icon)
        {
            stored["icon"] = icon;
        }
        kept.push(stored);
    }
    Some(kept)
}

/// As a custom status text: U+202E and form feeds removed, then trimmed.
fn normalise_name(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '\u{202e}' | '\u{c}'))
        .collect::<String>()
        .trim()
        .to_owned()
}

fn system_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|now| u64::try_from(now.as_millis()).ok())
        .unwrap_or(0)
}

/// A presence object of the fixtures as this server publishes it: with activities on,
/// `activities` always an array, `[]` when the user shows as offline (`presence_payload.erl`
/// 13-30, `presence_activities.erl` 108-121); off, without the key.
pub(crate) fn serve_fixture_presence(presence: &mut Value, activities: bool) {
    let Some(object) = presence.as_object_mut() else {
        return;
    };
    if !activities {
        object.remove("activities");
        return;
    }
    let shown = matches!(
        object.get("status").and_then(Value::as_str),
        Some("online" | "idle" | "dnd")
    );
    if !shown || !object.get("activities").is_some_and(Value::is_array) {
        object.insert("activities".to_owned(), json!([]));
    }
}

/// The op 3 rate limit of one connection: 5 per rolling 20 s, the rest dropped.
#[derive(Debug, Default)]
pub(crate) struct Op3Limit {
    accepted: VecDeque<Instant>,
}

impl Op3Limit {
    /// Whether an op 3 received at `now` is taken.
    pub(crate) fn allow(&mut self, now: Instant) -> bool {
        while self
            .accepted
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= OP3_WINDOW)
        {
            self.accepted.pop_front();
        }
        if self.accepted.len() >= OP3_LIMIT {
            return false;
        }
        self.accepted.push_back(now);
        true
    }
}

/// A large guild: its text channels, the members who post in it, and the last message id of
/// each channel in `READY`.
#[derive(Clone, Debug)]
pub(crate) struct LargeGuild {
    pub(crate) id: Snowflake,
    pub(crate) channels: Vec<(Snowflake, Option<Snowflake>)>,
    pub(crate) authors: Vec<Value>,
}

/// The large guilds of the scenario and the passive-sync clock.
#[derive(Debug)]
pub(crate) struct Passive {
    pub(crate) guilds: Vec<LargeGuild>,
    pub(crate) interval: Duration,
    started: AtomicBool,
    turn: AtomicU64,
}

impl Passive {
    pub(crate) fn new(guilds: Vec<LargeGuild>, interval: Duration) -> Self {
        Self {
            guilds,
            interval,
            started: AtomicBool::new(false),
            turn: AtomicU64::new(0),
        }
    }

    pub(crate) fn is_large(&self, guild: Snowflake) -> bool {
        self.guilds.iter().any(|large| large.id == guild)
    }
}

/// What one gateway session knows about the large guilds.
#[derive(Debug, Default)]
pub(crate) struct SessionPassive {
    /// Guilds an op 14 made active.
    active: HashSet<Snowflake>,
    /// Per passive guild, the last message ids its previous `PASSIVE_UPDATES` named.
    seen: HashMap<Snowflake, BTreeMap<Snowflake, Snowflake>>,
}

impl SessionPassive {
    /// Op 14's `active` flags.
    pub(crate) fn lazy_request(&mut self, request: &Value) {
        let Some(subscriptions) = request["subscriptions"].as_object() else {
            return;
        };
        for (guild, subscription) in subscriptions {
            let Ok(guild) = guild.parse::<Snowflake>() else {
                continue;
            };
            match subscription["active"].as_bool() {
                Some(true) => {
                    self.active.insert(guild);
                }
                Some(false) => {
                    self.active.remove(&guild);
                }
                None => {}
            }
        }
    }

    /// Whether a broadcast is held back from this session: a large passive guild's messages
    /// and typing, unless the message mentions the user.
    pub(crate) fn holds_back(&self, world: &World, broadcast: &Broadcast) -> bool {
        if !matches!(broadcast.t.as_str(), "MESSAGE_CREATE" | "TYPING_START") {
            return false;
        }
        let Some(guild) = snowflake(&broadcast.d["guild_id"]) else {
            return false;
        };
        if !world.passive.is_large(guild) || self.active.contains(&guild) {
            return false;
        }
        let me = world.me_id.to_string();
        let mentioned = broadcast.d["mentions"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|user| user["id"].as_str() == Some(me.as_str()));
        !mentioned
    }

    /// The `PASSIVE_UPDATES` of a sync for this session, one per passive guild with news.
    pub(crate) fn sync(&mut self, world: &World) -> Vec<Value> {
        let mut updates = Vec::new();
        for guild in &world.passive.guilds {
            if self.active.contains(&guild.id) {
                continue;
            }
            let current = world.last_message_ids(guild);
            let seen = self.seen.entry(guild.id).or_default();
            let delta: BTreeMap<Snowflake, Snowflake> = current
                .iter()
                .filter(|(channel, last)| seen.get(channel) != Some(last))
                .map(|(channel, last)| (*channel, *last))
                .collect();
            if delta.is_empty() {
                continue;
            }
            seen.extend(delta.iter().map(|(channel, last)| (*channel, *last)));
            let channels: Map<String, Value> = delta
                .iter()
                .map(|(channel, last)| (channel.to_string(), json!(last.to_string())))
                .collect();
            updates.push(json!({"guild_id": guild.id, "channels": channels}));
        }
        updates
    }
}

impl World {
    /// The last message id of each text channel of a large guild that has one.
    fn last_message_ids(&self, guild: &LargeGuild) -> BTreeMap<Snowflake, Snowflake> {
        let mutable = self.lock();
        guild
            .channels
            .iter()
            .filter_map(|(channel, ready_last)| {
                let last = mutable
                    .history
                    .get(channel)
                    .and_then(|messages| messages.last())
                    .map(|(id, _)| *id)
                    .or(*ready_last)?;
                Some((*channel, last))
            })
            .collect()
    }

    /// One passive-sync tick: a member of each large guild posts in its next channel, then
    /// every session compares its passive guilds.
    pub(crate) fn passive_tick(&self) {
        let turn = self.passive.turn.fetch_add(1, Ordering::Relaxed);
        for guild in &self.passive.guilds {
            let (Some((channel, _)), Some(author)) = (
                pick(&guild.channels, turn),
                pick(&guild.authors, turn.wrapping_mul(7)),
            ) else {
                continue;
            };
            let message = {
                let mut mutable = self.lock();
                let id = World::new_id(&mut mutable);
                let mut message = crate::scenario::message_json(
                    id,
                    *channel,
                    author,
                    &format!("Busy in here today ({})", turn + 1),
                );
                message["guild_id"] = json!(guild.id);
                mutable
                    .history
                    .entry(*channel)
                    .or_default()
                    .push((id, message.clone()));
                message
            };
            self.dispatch("MESSAGE_CREATE", message);
        }
        self.dispatch(PASSIVE_SYNC, Value::Null);
    }

    /// Starts the passive-sync clock once, at the first `READY`, if the scenario has a large
    /// guild.
    pub(crate) fn start_passive_clock(world: &Arc<World>) {
        if world.passive.guilds.is_empty() || world.passive.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let world = Arc::clone(world);
        let mut shutdown = world.shutdown.clone();
        let interval = world.passive.interval.max(Duration::from_millis(100));
        tokio::spawn(async move {
            let ticks = async {
                let mut clock =
                    tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
                loop {
                    clock.tick().await;
                    world.passive_tick();
                }
            };
            tokio::select! {
                () = ticks => {}
                _ = shutdown.changed() => {}
            }
        });
    }
}

/// `items[index mod len]`, `None` only for an empty slice.
fn pick<T>(items: &[T], index: u64) -> Option<&T> {
    let len = u64::try_from(items.len()).ok()?;
    let at = usize::try_from(index.checked_rem(len)?).ok()?;
    items.get(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presence() -> Presence {
        Presence::new(
            json!({"id": "1"}),
            &json!({"status": "online", "custom_status": null}),
            Path::new("."),
            Path::new("scenario.toml"),
            &ActivityConfig::default(),
        )
        .unwrap()
    }

    #[test]
    fn the_same_presence_is_published_once() {
        let presence = presence();
        let op3 = json!({"status": "dnd", "afk": false, "mobile": false, "custom_status": null});
        presence.op3(1, op3.clone());
        presence.op3(1, op3);
        assert_eq!(presence.ops().len(), 2);
        assert_eq!(presence.published().len(), 1);
        assert_eq!(presence.published()[0]["user"]["id"], "1");
    }

    #[test]
    fn invisible_is_offline_without_custom_status() {
        let presence = presence();
        let mut changes = Map::new();
        changes.insert("custom_status".to_owned(), json!({"text": "hi"}));
        presence.settings_changed(&changes);
        assert_eq!(presence.published()[0]["custom_status"]["text"], "hi");
        presence.op3(
            1,
            json!({"status": "invisible", "afk": false, "mobile": false}),
        );
        let last = presence.published().pop().unwrap();
        assert_eq!(last["status"], "offline");
        assert_eq!(last["custom_status"], Value::Null);
        // Unrelated settings publish nothing.
        let mut theme = Map::new();
        theme.insert("theme".to_owned(), json!("light"));
        presence.settings_changed(&theme);
        assert_eq!(presence.published().len(), 2);
    }

    const NOW: u64 = 1_795_289_400_000;

    #[test]
    fn accept_table() {
        let quest = json!([{"type": 0, "name": "Example Quest"}]);
        assert_eq!(accept(&Value::Null, NOW, false), Vec::<Value>::new());
        assert_eq!(accept(&json!([]), NOW, false), Vec::<Value>::new());
        assert_eq!(
            accept(&quest, NOW, false),
            quest.as_array().unwrap().clone()
        );
        // Normalised name, unknown members dropped, a near-future start clamped.
        let input = json!([{"type": 0, "name": "\u{202e} Example Quest\u{c} ", "started_at": NOW + 5, "x": 1}]);
        assert_eq!(
            accept(&input, NOW, false),
            vec![json!({"type": 0, "name": "Example Quest", "started_at": NOW})]
        );
        for invalid in [
            json!({}),
            json!([1]),
            json!([{"type": 0, "name": "a"}, {"type": 0, "name": "b"}]),
            json!([{"type": 0, "name": "x".repeat(129)}]),
            json!([{"type": 0, "name": "a", "started_at": NOW + DAY_MS + 1}]),
            json!([{"type": 0, "name": "a", "started_at": NOW - MAX_AGE_MS - 1}]),
        ] {
            assert!(validate(&invalid, NOW, false).is_none(), "{invalid}");
        }
        assert_eq!(
            accept(&json!([{"type": 3, "name": "a"}]), NOW, false),
            Vec::<Value>::new()
        );
        // 128 code units pass even as 64 characters of two units.
        let wide = "🎮".repeat(64);
        assert_eq!(
            accept(&json!([{"type": 0, "name": wide}]), NOW, false).len(),
            1
        );
        // A clock near zero does not underflow.
        assert_eq!(
            accept(
                &json!([{"type": 0, "name": "a", "started_at": 0}]),
                0,
                false
            )
            .len(),
            1
        );
    }

    #[test]
    fn fixture_presences_as_served() {
        let mut presence = json!({"status": "offline", "activities": [{"type": 0, "name": "a"}]});
        serve_fixture_presence(&mut presence, true);
        assert_eq!(presence["activities"], json!([]));
        let mut presence = json!({"status": "online"});
        serve_fixture_presence(&mut presence, true);
        assert_eq!(presence["activities"], json!([]));
        let mut presence = json!({"status": "idle", "activities": [{"type": 0, "name": "a"}]});
        serve_fixture_presence(&mut presence, false);
        assert!(presence.get("activities").is_none());
    }

    #[test]
    fn op3_limit_is_five_per_twenty_seconds() {
        let mut limit = Op3Limit::default();
        let start = Instant::now();
        for _ in 0..5 {
            assert!(limit.allow(start));
        }
        assert!(!limit.allow(start + Duration::from_secs(19)));
        assert!(limit.allow(start + OP3_WINDOW));
    }

    #[test]
    fn op14_active_flags() {
        let mut session = SessionPassive::default();
        session.lazy_request(
            &json!({"subscriptions": {"5": {"active": true}, "x": {"active": true}}}),
        );
        assert!(session.active.contains(&Snowflake(5)));
        session.lazy_request(&json!({"subscriptions": {"5": {"sync": true}}}));
        assert!(session.active.contains(&Snowflake(5)));
        session.lazy_request(&json!({"subscriptions": {"5": {"active": false}}}));
        assert!(session.active.is_empty());
    }
}
