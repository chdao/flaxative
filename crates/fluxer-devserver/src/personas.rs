//! Per-token sessions (multi-instance plan, Task 2; spec §12): who a token signs in, on this
//! world and across the worlds of a [`DevWorlds`](crate::DevWorlds).
//!
//! A world has one or more personas. The first is the scenario's own user (`ready.json`, the
//! `[instance] login`, `demo` by default) and every handler answers as it, exactly as before
//! personas existed. The others (`[[persona]]`, `demo2` in `multi`) have their own login,
//! `READY` and user; only these handlers answer as them: login, TOTP login (the first persona's
//! second factor), logout, `GET /users/@me`, `/users/@me/settings`, `POST /users/@me/channels`,
//! channel messages (list, send), typing, acks and the gateway's `READY`. Any other handler
//! answers as the first persona, whichever persona's token it got. An account's own dispatches
//! (settings, read states, a new DM, …) reach only its persona's sessions, as the real server
//! sends them only to that user ([`first_persona_only`], [`World::reaches`]); every other
//! dispatch reaches every session of the world that sees its guild or DM.
//!
//! [`World::reaches`]: crate::scenario::World::reaches
//!
//! The [`TokenRegistry`] is shared by the worlds of one [`DevWorlds`](crate::DevWorlds): it
//! knows which world handed out a token, so a world's [`RequestLog`](crate::RequestLog) can say
//! that a token is another world's, and it numbers the tokens handed out while the servers run
//! so that no two worlds hand out the same one. Nothing here prints a token.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fluxer_proto::{ReadyPayload, Snowflake};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;
use crate::chat::snowflake;

/// The demo login of a world when its scenario does not name one.
fn default_login() -> String {
    crate::DEMO_LOGIN.to_owned()
}

fn default_login_ok() -> String {
    "rest/login_ok.json".to_owned()
}

fn default_well_known() -> String {
    "rest/well_known.json".to_owned()
}

/// `[instance]` of a scenario: who the server is. Paths are under `fixtures/`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InstanceConfig {
    /// The first persona's login (`demo`).
    #[serde(default = "default_login")]
    pub(crate) login: String,
    /// The first persona's login answer (`rest/login_ok.json`); its token is the first
    /// session's.
    #[serde(default = "default_login_ok")]
    pub(crate) login_ok: String,
    /// The discovery document (`rest/well_known.json`); its endpoints are pointed at this
    /// server.
    #[serde(default = "default_well_known")]
    pub(crate) well_known: String,
}

impl Default for InstanceConfig {
    fn default() -> Self {
        Self {
            login: default_login(),
            login_ok: default_login_ok(),
            well_known: default_well_known(),
        }
    }
}

/// `[[persona]]` of a scenario: another login on the same world. Paths are under `fixtures/`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PersonaConfig {
    /// The login, with the password `DEMO_PASSWORD`.
    pub(crate) login: String,
    /// The login answer; its token is the persona's first session, its user is replaced by
    /// `ready`'s.
    pub(crate) login_ok: String,
    /// The persona's `READY` (a frame or its `d`).
    pub(crate) ready: String,
}

/// `[worlds]` of a scenario: the worlds [`DevWorlds::spawn`](crate::DevWorlds::spawn) starts
/// beside this one.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorldsConfig {
    /// The scenario of the second world, served on `localhost`.
    pub(crate) second: String,
}

/// Which persona of a world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PersonaId(pub(crate) usize);

impl PersonaId {
    /// The scenario's own user: every handler that does not know personas answers as it.
    pub(crate) const FIRST: PersonaId = PersonaId(0);
}

/// One login of a world.
#[derive(Debug)]
pub(crate) struct Persona {
    /// What it signs in with.
    pub(crate) login: String,
    /// The user it signs in.
    pub(crate) user_id: Snowflake,
    /// What the persona has of its own; `None` for the first persona, which is the world's.
    pub(crate) own: Option<OwnData>,
}

/// What a persona other than the first has of its own.
#[derive(Debug)]
pub(crate) struct OwnData {
    /// The login answer, without its token.
    pub(crate) login_ok: Value,
    /// `d` of its `READY`, as the fixture has it.
    pub(crate) ready: Value,
    /// The private user (`GET /users/@me`).
    pub(crate) me: Value,
    /// The author of its messages, as a partial user.
    pub(crate) author: Value,
    /// The channels it sees: those of its guilds and its DMs.
    pub(crate) channels: HashSet<Snowflake>,
    /// Its guilds.
    pub(crate) guilds: HashSet<Snowflake>,
    /// Its DMs.
    pub(crate) dms: Vec<Value>,
}

/// A loaded `[[persona]]`, and the token its first session has.
pub(crate) struct LoadedPersona {
    pub(crate) persona: Persona,
    pub(crate) token: String,
}

impl Persona {
    /// The first persona: the world's own user.
    pub(crate) fn first(login: String, user_id: Snowflake) -> Self {
        Self {
            login,
            user_id,
            own: None,
        }
    }

    /// Loads a `[[persona]]` from `fixtures_dir`.
    pub(crate) fn load(
        fixtures_dir: &Path,
        config: &PersonaConfig,
    ) -> Result<LoadedPersona, Error> {
        let ready_path = fixtures_dir.join(&config.ready);
        let ready = crate::scenario::payload(crate::scenario::read_json(&ready_path)?);
        let mut typed: ReadyPayload = crate::scenario::typed(&ready_path, &ready)?;
        typed.resolve_users();
        let author = crate::scenario::to_value(&ready_path, &typed.user.partial())?;
        let login_ok_path = fixtures_dir.join(&config.login_ok);
        let mut login_ok = crate::scenario::read_json(&login_ok_path)?;
        let token = crate::scenario::string_field(&login_ok_path, &login_ok, "token")?;
        if let Some(fields) = login_ok.as_object_mut() {
            fields.remove("token");
        }
        login_ok["user_id"] = json!(typed.user.id);
        login_ok["user"] = author.clone();
        let mut channels: HashSet<Snowflake> = typed
            .guilds
            .iter()
            .flat_map(|guild| guild.channels.iter().chain(guild.threads.iter().flatten()))
            .map(|channel| channel.id)
            .collect();
        channels.extend(typed.private_channels.iter().map(|channel| channel.id));
        let guilds = typed.guilds.iter().map(|guild| guild.id).collect();
        let dms = ready["private_channels"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        Ok(LoadedPersona {
            persona: Self {
                login: config.login.clone(),
                user_id: typed.user.id,
                own: Some(OwnData {
                    login_ok,
                    me: ready["user"].clone(),
                    ready,
                    author,
                    channels,
                    guilds,
                    dms,
                }),
            },
            token,
        })
    }
}

impl OwnData {
    /// The DM with `recipient` among the persona's own.
    pub(crate) fn dm_with(&self, recipient: Snowflake) -> Option<Value> {
        self.dms
            .iter()
            .find(|channel| {
                channel["type"] == json!(1)
                    && channel["recipients"].as_array().is_some_and(|recipients| {
                        recipients.len() == 1 && snowflake(&recipients[0]["id"]) == Some(recipient)
                    })
            })
            .cloned()
    }

    /// The user settings of its `READY`.
    pub(crate) fn settings(&self) -> Value {
        self.ready["user_settings"].clone()
    }
}

/// A DM opened while the server runs by a persona other than the first, or with one: its
/// channel as its opener got it, and its two users.
#[derive(Clone, Debug)]
pub(crate) struct PairDm {
    pub(crate) channel: Value,
    pub(crate) id: Snowflake,
    pub(crate) users: [Snowflake; 2],
}

/// The dispatches that are an account's own (`USER_SETTINGS_UPDATE`, `MESSAGE_ACK`, a new DM,
/// …): sent by a handler that answers as the first persona, they reach only its sessions, as
/// the real server sends them only to the user's own.
pub(crate) fn first_persona_only(t: &str, d: &Value) -> bool {
    match t {
        "USER_UPDATE"
        | "USER_SETTINGS_UPDATE"
        | "USER_GUILD_SETTINGS_UPDATE"
        | "USER_PINNED_DMS_UPDATE"
        | "USER_NOTE_UPDATE"
        | "MESSAGE_ACK"
        | "SAVED_MESSAGE_CREATE"
        | "SAVED_MESSAGE_DELETE"
        | "RECENT_MENTION_DELETE"
        | "RELATIONSHIP_ADD"
        | "RELATIONSHIP_UPDATE"
        | "RELATIONSHIP_REMOVE"
        | "FAVORITE_MEME_CREATE"
        | "FAVORITE_MEME_DELETE"
        | "GUILD_CREATE" => true,
        // A DM or group DM of the first persona (a guild channel has its guild).
        "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "CHANNEL_DELETE" => d.get("guild_id").is_none(),
        _ => false,
    }
}

impl crate::scenario::World {
    /// Whether the world has personas other than the first. Without them every session is the
    /// first persona's and every dispatch reaches it, as before personas existed.
    pub(crate) fn has_personas(&self) -> bool {
        self.personas().len() > 1
    }

    /// The two users of a DM between personas, or opened by one, if `channel` is one.
    fn pair_dm_users(&self, channel: Snowflake) -> Option<[Snowflake; 2]> {
        for persona in self.personas() {
            let Some(own) = &persona.own else { continue };
            for dm in &own.dms {
                if snowflake(&dm["id"]) == Some(channel)
                    && let Some(recipient) = dm["recipients"]
                        .as_array()
                        .and_then(|recipients| recipients.first())
                        .and_then(|user| snowflake(&user["id"]))
                {
                    return Some([persona.user_id, recipient]);
                }
            }
        }
        self.lock()
            .persona_dms
            .iter()
            .find(|dm| dm.id == channel)
            .map(|dm| dm.users)
    }

    /// Whether `persona` sees `channel`: a DM of personas only when it is one of its two
    /// users; any other channel for the first persona, its own `READY`'s for another.
    pub(crate) fn persona_sees(&self, persona: PersonaId, channel: Snowflake) -> bool {
        if !self.has_personas() {
            return true;
        }
        let me = self.persona(persona);
        if let Some(users) = self.pair_dm_users(channel) {
            return users.contains(&me.user_id);
        }
        me.own
            .as_ref()
            .is_none_or(|own| own.channels.contains(&channel))
    }

    /// Whether a session of `persona` sends `broadcast`: an account's own dispatch only to
    /// that account's sessions; for a persona other than the first, a guild's only when it is
    /// in the guild and a DM's only when it sees the DM.
    pub(crate) fn reaches(
        &self,
        persona: PersonaId,
        broadcast: &crate::scenario::Broadcast,
    ) -> bool {
        if let Some(only) = broadcast.persona {
            return only == persona;
        }
        if !self.has_personas() {
            return true;
        }
        let d = &broadcast.d;
        if let Some(guild) = snowflake(&d["guild_id"]) {
            return self
                .persona(persona)
                .own
                .as_ref()
                .is_none_or(|own| own.guilds.contains(&guild));
        }
        snowflake(&d["channel_id"]).is_none_or(|channel| self.persona_sees(persona, channel))
    }

    /// A user as a DM's recipient.
    fn recipient_value(&self, user: Snowflake) -> Option<Value> {
        if user == self.me_id {
            return Some(self.author.clone());
        }
        self.users.get(&user).cloned()
    }

    /// `POST /users/@me/channels` with `{recipient_id}` as `persona`: its own DM with that
    /// user, the DM of two personas (the same channel on both sides), or one opened now,
    /// announced to the opener's sessions. The first persona's other DMs are
    /// [`World::open_dm`](crate::scenario::World::open_dm)'s, as before personas existed.
    /// `None` for a user the fixtures do not know.
    pub(crate) fn open_dm_as(&self, persona: PersonaId, recipient: Snowflake) -> Option<Value> {
        let me = self.persona(persona);
        if let Some(dm) = me.own.as_ref().and_then(|own| own.dm_with(recipient)) {
            return Some(dm);
        }
        // Another persona's DM with this one, seen from this side.
        for other in self.personas() {
            if other.user_id != recipient {
                continue;
            }
            if let Some(mut dm) = other.own.as_ref().and_then(|own| own.dm_with(me.user_id)) {
                dm["recipients"] = json!([self.recipient_value(recipient)?]);
                return Some(dm);
            }
        }
        let opened = |dm: &PairDm| dm.users.contains(&me.user_id) && dm.users.contains(&recipient);
        if let Some(dm) = self.lock().persona_dms.iter().find(|dm| opened(dm)) {
            let mut channel = dm.channel.clone();
            channel["recipients"] = json!([self.recipient_value(recipient)?]);
            return Some(channel);
        }
        let to_persona = self
            .personas()
            .iter()
            .any(|other| other.user_id == recipient);
        if persona == PersonaId::FIRST && !to_persona {
            return self.open_dm(recipient);
        }
        let user = self.recipient_value(recipient)?;
        let channel = {
            let mut mutable = self.lock();
            if let Some(dm) = mutable.persona_dms.iter().find(|dm| opened(dm)) {
                let mut channel = dm.channel.clone();
                channel["recipients"] = json!([user]);
                return Some(channel);
            }
            let id = Self::new_id(&mut mutable);
            let channel = json!({
                "id": id.to_string(),
                "type": 1,
                "last_message_id": null,
                "recipients": [user],
            });
            mutable.extra_channels.insert(id, None);
            mutable.persona_dms.push(PairDm {
                channel: channel.clone(),
                id,
                users: [me.user_id, recipient],
            });
            channel
        };
        self.dispatch_to(persona, "CHANNEL_CREATE", channel.clone());
        Some(channel)
    }
}

/// Which world handed out a token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WorldId(u64);

/// The tokens of the worlds of one [`DevWorlds`](crate::DevWorlds) (a lone
/// [`DevServer`](crate::DevServer) has its own).
#[derive(Clone, Default)]
pub(crate) struct TokenRegistry {
    inner: Arc<RegistryInner>,
}

#[derive(Default)]
struct RegistryInner {
    worlds: AtomicU64,
    issued: AtomicU64,
    owners: Mutex<HashMap<String, WorldId>>,
}

impl fmt::Debug for TokenRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Counts only: the keys are tokens.
        f.debug_struct("TokenRegistry")
            .field("worlds", &self.inner.worlds.load(Ordering::Relaxed))
            .field("tokens", &self.lock().len())
            .finish()
    }
}

impl TokenRegistry {
    /// A world joins.
    pub(crate) fn new_world(&self) -> WorldId {
        WorldId(self.inner.worlds.fetch_add(1, Ordering::Relaxed))
    }

    /// `world` handed out `token`.
    pub(crate) fn register(&self, world: WorldId, token: &str) {
        self.lock().insert(token.to_owned(), world);
    }

    /// The world that handed out `token`, if any did.
    pub(crate) fn owner(&self, token: &str) -> Option<WorldId> {
        self.lock().get(token).copied()
    }

    /// The number of the next token handed out while the servers run: 1, 2, … across every
    /// world of the registry.
    pub(crate) fn next_serial(&self) -> u64 {
        self.inner.issued.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, WorldId>> {
        self.inner
            .owners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// A session's token as the gateway keeps it: compared, never shown.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SessionToken(String);

impl SessionToken {
    pub(crate) fn new(token: &str) -> Self {
        Self(token.to_owned())
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionToken(..)")
    }
}

impl crate::scenario::World {
    /// `POST /read-states/ack` for a persona other than the first: the answer, without
    /// changing the first persona's read states, and a `MESSAGE_ACK` per channel to the
    /// persona's own sessions.
    pub(crate) fn persona_read_states_ack(&self, persona: PersonaId, body: &Value) -> Value {
        let states: Vec<Value> = body["read_states"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let channel = snowflake(&entry["channel_id"])?;
                let message = snowflake(&entry["message_id"])?;
                let mention_count = entry["mention_count"].as_u64().unwrap_or(0);
                self.dispatch_to(
                    persona,
                    "MESSAGE_ACK",
                    json!({
                        "channel_id": channel.to_string(),
                        "message_id": message.to_string(),
                        "mention_count": mention_count,
                        "manual": entry["manual"].as_bool().unwrap_or(false),
                        "version": "1",
                    }),
                );
                Some(json!({
                    "id": channel.to_string(),
                    "mention_count": mention_count,
                    "last_message_id": message.to_string(),
                    "last_pin_timestamp": null,
                    "version": "1",
                }))
            })
            .collect();
        json!({ "read_states": states })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_shows_no_token() {
        let registry = TokenRegistry::default();
        let world = registry.new_world();
        registry.register(world, "flx_secret_token");
        let token = SessionToken::new("flx_secret_token");
        let shown = format!("{registry:?} {token:?}");
        assert!(!shown.contains("flx_secret"), "{shown}");
        assert_eq!(registry.owner("flx_secret_token"), Some(world));
    }

    #[test]
    fn serials_are_shared_by_the_worlds() {
        let registry = TokenRegistry::default();
        let other = registry.clone();
        assert_eq!(registry.next_serial(), 1);
        assert_eq!(other.next_serial(), 2);
        assert_ne!(registry.new_world(), other.new_world());
    }
}
