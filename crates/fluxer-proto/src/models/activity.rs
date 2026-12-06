//! Activities in presence: what a user is playing (game activity spec §5.1).
//!
//! Carried by the `activities` member of a presence (`PRESENCE_UPDATE`, the `presences` of
//! `READY` and `GUILD_CREATE`, member-list rows) and of the client's own presence (Identify's
//! `presence`, op 3), on servers that advertise the capability
//! ([`WellKnown::presence_activities`](super::WellKnown::presence_activities),
//! [`ReadyPayload::presence_activities`](crate::gateway::ReadyPayload::presence_activities)).
//! Shapes from the server branch `feature/presence-activities` at `217c77735`, re-checked
//! unchanged at the commit that merged it into the fork, `a654f1286`
//! (`fluxer_gateway/src/presence/presence_activities.erl:43-83`,
//! `packages/schema/src/domains/user/PresenceActivitySchemas.ts`): an array of at most one
//! entry `{type, name, started_at?}`, `type` 0 "playing", `started_at` an integer of Unix
//! milliseconds, absent when none.
//!
//! The game's name is private to the user who plays it: `Debug` of [`Activity`] prints only
//! its kind, so no log line can carry it.
//!
//! Game icons (game icons spec §5), on servers that also advertise `game_icons`
//! ([`WellKnown::game_icons`](super::WellKnown::game_icons)): the client's own entry may carry
//! `steam_app_id` (an integer from 1 to 4,294,967,295; written only, never read, since the
//! server never republishes it), and another user's entry may carry `icon: {source, hash}`
//! ([`GameIcon`]; read only and leniently, never written: the server drops a client-sent one).
//! `Debug` prints `Activity(Playing)` or `Activity(Playing, icon)` and never the app id or
//! the hash.

use std::fmt;
use std::num::NonZeroU32;
use std::time::Duration;

use serde::de::{self, Deserializer};
use serde::ser::{SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::GameIcon;
use crate::Timestamp;

/// Maximum length of an activity's name, in **UTF-16 code units**, as the server counts it
/// (`PresenceActivitySchemas.ts:42`, JavaScript `.length`).
pub const ACTIVITY_NAME_LIMIT: usize = 128;

/// The oldest start the client sends: 364 days, one day under the server's 365
/// (`PresenceActivitySchemas.ts:29`), past which the server refuses — and so clears — the
/// whole entry. A game that has run longer is sent without a time.
pub const ACTIVITY_MAX_AGE: Duration = Duration::from_secs(364 * 24 * 60 * 60);

/// The characters the server removes from a name before trimming it
/// (`PresenceActivitySchemas.ts:22`, as a custom status text): right-to-left override and
/// form feed.
const REMOVED: [char; 2] = ['\u{202e}', '\u{000c}'];

/// What a user is doing. Only "playing" exists (wire `type` 0); entries of any other type
/// are skipped when read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActivityKind {
    /// Playing a game (`type: 0`).
    Playing,
}

impl ActivityKind {
    /// The wire `type`.
    #[must_use]
    pub const fn wire(self) -> u64 {
        match self {
            Self::Playing => 0,
        }
    }

    /// The kind of a wire `type`; `None` for any type this client does not know.
    #[must_use]
    pub const fn from_wire(kind: u64) -> Option<Self> {
        match kind {
            0 => Some(Self::Playing),
            _ => None,
        }
    }
}

/// One entry of `activities`. `Debug` prints `Activity(Playing)` (or `Activity(Playing,
/// icon)` when it holds an icon) and never the name, the app id or the hash.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Activity {
    /// What the user is doing.
    pub kind: ActivityKind,
    /// The game's display name: normalised, non-empty, at most [`ACTIVITY_NAME_LIMIT`]
    /// UTF-16 code units.
    pub name: String,
    /// Since when; `None` when the user shares no time.
    pub started_at: Option<Timestamp>,
    /// The Steam app id of the client's own game (spec §5.1): written when `Some`, left out
    /// when `None`, and never read from the server (it does not republish it). Set only
    /// through the caller's rule (both capabilities, a Steam-detected game that is shown).
    pub steam_app_id: Option<NonZeroU32>,
    /// The stored icon the server attached to another user's activity (spec §5.2): read
    /// leniently (a bad value is `None`), never written.
    pub icon: Option<GameIcon>,
}

impl fmt::Debug for Activity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.icon.is_some() {
            write!(f, "Activity({:?}, icon)", self.kind)
        } else {
            write!(f, "Activity({:?})", self.kind)
        }
    }
}

impl Activity {
    /// The client's own activity: the name normalised as the server does (U+202E and form
    /// feed removed, then trimmed) and, when longer than [`ACTIVITY_NAME_LIMIT`] UTF-16 code
    /// units, cut on a character boundary and ended with `…` so that the whole fits; the
    /// start truncated to whole seconds and left out when before 1970 (the server refuses a
    /// negative one). `None` when nothing of the name is left. The age limit
    /// ([`ACTIVITY_MAX_AGE`]) needs a clock and is the caller's.
    #[must_use]
    pub fn playing(name: &str, started_at: Option<Timestamp>) -> Option<Self> {
        let name = normalise(name);
        if name.is_empty() {
            return None;
        }
        let name = if utf16_len(&name) > ACTIVITY_NAME_LIMIT {
            let mut cut = cut_to(&name, ACTIVITY_NAME_LIMIT - 1);
            cut.push('\u{2026}');
            cut
        } else {
            name
        };
        let started_at = started_at
            .map(|at| at.unix_millis())
            .filter(|millis| *millis >= 0)
            .and_then(|millis| Timestamp::from_unix_millis(millis - millis % 1000));
        Some(Self {
            kind: ActivityKind::Playing,
            name,
            started_at,
            steam_app_id: None,
            icon: None,
        })
    }

    /// The same activity carrying the own game's Steam app id (spec §5.1), written as
    /// `steam_app_id`.
    #[must_use]
    pub fn with_steam_app_id(self, id: NonZeroU32) -> Self {
        Self {
            steam_app_id: Some(id),
            ..self
        }
    }

    /// Reads one entry leniently (spec §5.1): `None` when it is not an object, its `type` is
    /// not 0, or it has no name left after normalising and trimming. The name is cut to
    /// [`ACTIVITY_NAME_LIMIT`] UTF-16 code units; unknown members are ignored; a `started_at`
    /// that is neither an integer of Unix milliseconds nor an ISO 8601 string reads as no
    /// time. `icon` is read by [`GameIcon::from_json`] (anything it cannot read is no icon);
    /// `steam_app_id` is never read. Never fails, never panics.
    #[must_use]
    pub fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let kind = object
            .get("type")
            .and_then(Value::as_u64)
            .and_then(ActivityKind::from_wire)?;
        let name = normalise(object.get("name")?.as_str()?);
        if name.is_empty() {
            return None;
        }
        let name = if utf16_len(&name) > ACTIVITY_NAME_LIMIT {
            cut_to(&name, ACTIVITY_NAME_LIMIT)
        } else {
            name
        };
        let started_at = object.get("started_at").and_then(started_at);
        let icon = object.get("icon").and_then(GameIcon::from_json);
        Some(Self {
            kind,
            name,
            started_at,
            steam_app_id: None,
            icon,
        })
    }
}

/// Reads `activities` leniently (spec §5.1): anything that is not an array is none; entries
/// that [`Activity::from_json`] cannot read are skipped, and the first one it can is the
/// user's activity — the rest are dropped, so the result holds at most one. Never fails,
/// never panics.
#[must_use]
pub fn activities_from_json(value: &Value) -> Vec<Activity> {
    value
        .as_array()
        .and_then(|entries| entries.iter().find_map(Activity::from_json))
        .into_iter()
        .collect()
}

fn started_at(value: &Value) -> Option<Timestamp> {
    match value {
        Value::Number(number) => number.as_i64().and_then(Timestamp::from_unix_millis),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

fn normalise(name: &str) -> String {
    let kept: String = name.chars().filter(|c| !REMOVED.contains(c)).collect();
    kept.trim().to_owned()
}

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The longest prefix of `text` of at most `limit` UTF-16 code units, cut between
/// characters.
fn cut_to(text: &str, limit: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= limit
        })
        .collect()
}

impl Serialize for Activity {
    /// `{type, name, started_at?, steam_app_id?}`; `icon` is never written.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let fields =
            2 + usize::from(self.started_at.is_some()) + usize::from(self.steam_app_id.is_some());
        let mut entry = serializer.serialize_struct("Activity", fields)?;
        entry.serialize_field("type", &self.kind.wire())?;
        entry.serialize_field("name", &self.name)?;
        match self.started_at {
            Some(at) => entry.serialize_field("started_at", &at.unix_millis())?,
            None => entry.skip_field("started_at")?,
        }
        match self.steam_app_id {
            Some(id) => entry.serialize_field("steam_app_id", &id.get())?,
            None => entry.skip_field("steam_app_id")?,
        }
        entry.end()
    }
}

impl<'de> Deserialize<'de> for Activity {
    /// [`Activity::from_json`]; an entry it skips is an error here, whose message never
    /// holds the entry.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_json(&value)
            .ok_or_else(|| de::Error::custom("not an activity this client can read"))
    }
}

/// `deserialize_with` for the `activities` of a presence: [`activities_from_json`].
pub(crate) fn activities<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Activity>, D::Error> {
    Ok(activities_from_json(&Value::deserialize(deserializer)?))
}

/// `deserialize_with` for the `activities` of the client's own presence: a key that is
/// present is `Some` ([`activities_from_json`], so `null` and `[]` are both `Some(vec![])`);
/// with `#[serde(default)]` an absent key stays `None`.
pub(crate) fn present_activities<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<Activity>>, D::Error> {
    Ok(Some(activities(deserializer)?))
}
