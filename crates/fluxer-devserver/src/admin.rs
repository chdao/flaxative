//! Server administration, community and roles (Server administration spec §3.3, §3.4, §9):
//! the `[serveradmin]` table of a scenario, the guild state the administration endpoints
//! change, and those endpoints, answered as the fork's API does (as of the fork's `main` at
//! `ba98441b`):
//!
//! - `PATCH /guilds/{id}` (`GuildOperationsService.updateGuild`,
//!   `packages/schema/src/domains/guild/GuildRequestSchemas.ts` `GuildUpdateRequest`): the
//!   body validated as the schema does (`fluxer_api/src/api/ZodErrorMap.ts` turns a range or
//!   type error into `INVALID_FORMAT`; `name` 1–100 characters after normalisation,
//!   `afk_timeout` 60–3600, `content_warning_text` at most 200), then `MANAGE_GUILD`, the
//!   discoverable verification floor, `mfa_level` for the owner only, the features rule
//!   (adding a feature outside the seven toggleable ones is `GUILD_FEATURE_NOT_TOGGLEABLE`,
//!   leaving one out that is not toggleable keeps it), the AFK and system channels, and the
//!   image gates (`BANNER`, `INVITE_SPLASH`, `ANIMATED_BANNER`); the whole guild
//!   (`GuildResponse`) answers and goes out as `GUILD_UPDATE`;
//! - roles (`GuildRoleService.ts`): `POST /guilds/{id}/roles` (position 1, @everyone's
//!   permissions when none are given, `MAX_GUILD_ROLES` at the scenario's limit),
//!   `PATCH …/roles/{role}` (only the fields sent; @everyone keeps its name, hoist and
//!   mentionable), `DELETE …/roles/{role}` (the role leaves its members), each with its
//!   `GUILD_ROLE_CREATE|UPDATE|DELETE`, and `PATCH /guilds/{id}/roles` (the reorder of
//!   `updateRolePositionsByList`, roles the user cannot manage keeping their place, every role
//!   renumbered from the top, `GUILD_ROLE_UPDATE_BULK` with only the roles that moved, 204);
//! - the checks of [`permissions`](crate::permissions): `MANAGE_ROLES`, the hierarchy, and a
//!   non-owner granting nothing they lack, all answered `MISSING_PERMISSIONS`;
//! - the reorder lock: with `lock_next_reorder` the next reorder is refused once as
//!   `ResourceLockedError` refuses it (423, `GENERAL_ERROR`, `Retry-After: 2`);
//! - a scripted "other client" ([`AdminStep`]) that reorders roles and channels, for the bulk
//!   events.
//!
//! Channels (Task 21b; `channel_data/ChannelOperationsService.ts`, `ChannelRequestSchemas.ts`,
//! `GuildChannelOrdering.ts`):
//!
//! - `PATCH /channels/{id}` for a guild channel or category: the fields of spec §3.6 with the
//!   schema's limits, `MANAGE_CHANNELS` in the channel, `UPDATE_RTC_REGION` for the region,
//!   and `permission_overwrites` replacing the whole list (`MANAGE_ROLES`, a non-owner
//!   granting nothing they lack in the channel); a category's new overrides reach the
//!   channels that were synced with it; `CHANNEL_UPDATE`;
//! - `PATCH /guilds/{id}/channels` (`updateChannelPositionsByList`,
//!   `computeGuildChannelReorderPlan`): `parent_id` and `preceding_sibling_id` applied as the
//!   server does, a category moving with its channels, every channel renumbered from 1, the
//!   voice-below-text rule, 50 channels per category, `CHANNEL_UPDATE_BULK` with every
//!   channel, 204;
//! - `DELETE /channels/{id}` for a guild channel or category: a category's channels lose
//!   their parent first (each a `CHANNEL_UPDATE`), the channel's invites go, `CHANNEL_DELETE`;
//! - `GET /channels/{id}/follower-stats`: the channels following it and their guilds;
//! - a forum or media channel's fields in the same `PATCH` (the default reaction, sort order,
//!   a forum's layout, the flags it may set, the thread defaults, a 4,096-character topic),
//!   the 18+ setting and content warning of any channel, and its tags' routes
//!   (`POST /channels/{id}/tags`, `PUT|DELETE /channels/{id}/tags/{tag}`).
//!
//! Members, bans and the member search are in [`moderation`](crate::moderation); the identity
//! check, deleting the guild and transferring it are in [`sudo`](crate::sudo). Every accepted
//! administration request is recorded ([`RecordedRequest`]) for tests to assert on.
//!
//! Later `READY`s carry what changed. Not modelled: role icons beyond storing a hash, thread
//! permission masking, the member list's hoisting after a role change, and protected thread
//! bits in overrides.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fluxer_proto::models::guild_features;
use fluxer_proto::models::invite::InviteMetadata;
use fluxer_proto::models::moderation::{GuildBan, MemberSearchSupplemental};
use fluxer_proto::{GuildMember, Permissions, Snowflake, Timestamp, UserPartial};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::Error;
use crate::chat::{Refused, snowflake};
use crate::guild_channels::MAX_CHANNELS_PER_CATEGORY;
use crate::permissions::{self, Rank};
use crate::scenario::{Mutable, World, read_json};
use crate::sudo::SudoState;

/// `MAX_GUILD_ROLES` (`packages/constants/src/LimitConstants.ts`).
const MAX_GUILD_ROLES: usize = 250;
/// The shortest period of a repeated step.
const MIN_STEP_PERIOD: Duration = Duration::from_millis(100);
/// `USER_TOGGLEABLE_GUILD_FEATURES` (`GuildOperationsService.ts`).
const TOGGLEABLE: [&str; 7] = [
    guild_features::INVITES_DISABLED,
    guild_features::TEXT_CHANNEL_FLEXIBLE_NAMES,
    guild_features::DETACHED_BANNER,
    guild_features::CLONE_EMOJI_ENABLED,
    guild_features::CLONE_STICKER_ENABLED,
    guild_features::HIDE_OWNER_CROWN,
    "VISITS_ENABLED",
];
/// `SUPPORTED_SYSTEM_CHANNEL_FLAGS`: `SUPPRESS_JOIN_NOTIFICATIONS`.
const SUPPORTED_SYSTEM_CHANNEL_FLAGS: i64 = 1;
/// `CONTENT_WARNING_TEXT_MAX_LENGTH`.
const CONTENT_WARNING_TEXT_MAX: usize = 200;

const GUILD_TEXT: u64 = 0;
const GUILD_VOICE: u64 = 2;
const GUILD_ANNOUNCEMENT: u64 = 5;

/// The server's English messages (`packages/errors/src/i18n/weblate/messages.json`).
const MISSING_PERMISSIONS: &str = "You don't have the permissions required to perform this action.";
const INVALID_FORMAT: &str = "The provided value is in an invalid format.";

/// `[serveradmin]` of a scenario.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ServerAdminConfig {
    /// Members added to a guild of `READY`: a file under `fixtures/` holding `{"guild_id",
    /// "users", "members", "supplemental"}` (`READY`-shaped members, partial users, and how
    /// each joined, by user id).
    #[serde(default)]
    members: Option<String>,
    /// The bans the guild starts with: a file under `fixtures/` holding `GuildBan`s.
    #[serde(default)]
    bans: Option<String>,
    /// The guild invites it starts with: a file under `fixtures/` holding invite metadata.
    #[serde(default)]
    invites: Option<String>,
    /// How many roles a guild may have (`MAX_GUILD_ROLES`).
    #[serde(default = "default_max_roles")]
    max_roles: usize,
    /// The next role reorder is refused once, as if another one held the lock.
    #[serde(default)]
    lock_next_reorder: bool,
    /// Members timed out from the start (`[[serveradmin.timeout]]`).
    #[serde(default, rename = "timeout")]
    timeouts: Vec<TimeoutConfig>,
    /// What another administrator's client does (`[[serveradmin.step]]`).
    #[serde(default, rename = "step")]
    steps: Vec<StepConfig>,
    /// The first member search answers `indexing: true` with no members.
    #[serde(default)]
    indexing_first: bool,
    /// The account's password, which answers the identity check without 2FA.
    #[serde(default = "default_password")]
    password: String,
    /// The authenticator code that answers the identity check with 2FA.
    #[serde(default = "default_totp_code")]
    totp_code: String,
    /// The account has an authenticator: the identity check asks for a code, not the
    /// password, and the owner may require 2FA for moderators.
    #[serde(default)]
    account_has_2fa: bool,
}

fn default_password() -> String {
    crate::DEMO_PASSWORD.to_owned()
}

fn default_totp_code() -> String {
    crate::MFA_CODE.to_owned()
}

impl Default for ServerAdminConfig {
    fn default() -> Self {
        Self {
            members: None,
            bans: None,
            invites: None,
            max_roles: default_max_roles(),
            lock_next_reorder: false,
            timeouts: Vec::new(),
            steps: Vec::new(),
            indexing_first: false,
            password: default_password(),
            totp_code: default_totp_code(),
            account_has_2fa: false,
        }
    }
}

fn default_max_roles() -> usize {
    MAX_GUILD_ROLES
}

/// `[[serveradmin.timeout]]`: `user_id`'s timeout in `guild_id` ends `after_ms` after the
/// server starts.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TimeoutConfig {
    guild_id: Snowflake,
    user_id: Snowflake,
    after_ms: u64,
}

/// `[[serveradmin.step]]`: a step, the name a test triggers it by, and when the timeline
/// plays it.
#[derive(Clone, Debug, Deserialize)]
struct StepConfig {
    #[serde(default)]
    name: Option<String>,
    /// Milliseconds after the first `READY` of the server; absent: only on request.
    #[serde(default)]
    after_ms: Option<u64>,
    /// Played again this often after `after_ms` (at least 100 ms), until the server stops.
    #[serde(default)]
    every_ms: Option<u64>,
    #[serde(flatten)]
    step: AdminStep,
}

/// What another administrator's client does, as the server reports it. In a scenario file it
/// is a `[[serveradmin.step]]` whose `kind` is the variant in snake case.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AdminStep {
    /// Two roles trade positions: one `GUILD_ROLE_UPDATE_BULK` with both.
    SwapRoles {
        /// The guild.
        guild_id: Snowflake,
        /// The two roles (not `@everyone`).
        role_ids: [Snowflake; 2],
    },
    /// Two channels of a guild trade positions: one `CHANNEL_UPDATE_BULK` with both.
    SwapChannels {
        /// The guild.
        guild_id: Snowflake,
        /// The two channels.
        channel_ids: [Snowflake; 2],
    },
}

/// Why an [`AdminStep`] could not be played.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AdminScriptError {
    /// No step of the scenario has this name.
    #[error("the scenario has no administration step named {0:?}")]
    UnknownStep(String),
    /// The step names a guild, role or channel the scenario does not have.
    #[error("the administration step cannot be played: {0}")]
    Invalid(String),
}

/// The scenario's steps; they do not change while the server runs.
#[derive(Debug, Default)]
pub(crate) struct AdminSteps {
    steps: Vec<StepConfig>,
    timeline_started: AtomicBool,
}

/// One guild as administration changes it.
#[derive(Clone, Debug)]
pub(crate) struct AdminGuild {
    /// `properties` of the `READY` guild: a `GuildResponse`.
    pub(crate) properties: Value,
    /// Every role, `@everyone` included.
    pub(crate) roles: Vec<Value>,
    /// Every member, `READY`-shaped (`user` is `{id}`).
    pub(crate) members: Vec<Value>,
    /// The channels of the `READY` guild still there (created ones are
    /// `Mutable::created_channels`).
    pub(crate) channels: Vec<Value>,
    /// Channels of the `READY` guild deleted since.
    pub(crate) deleted_channels: HashSet<Snowflake>,
    /// The bans, as the bans list answers them (`GuildBanResponse`).
    pub(crate) bans: Vec<Value>,
}

/// An administration request the server accepted, as it arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedRequest {
    /// `GET`, `POST`, `PATCH`, `PUT` or `DELETE`.
    pub method: String,
    /// The path, `/api/v1/…`.
    pub path: String,
    /// The JSON body (`null` without one).
    pub body: Value,
    /// The `X-Fluxer-Sudo-Mode-JWT` it carried.
    pub sudo_token: Option<String>,
}

/// What administration changes while the server runs: the guilds of `READY`.
#[derive(Debug)]
pub(crate) struct AdminState {
    pub(crate) guilds: HashMap<Snowflake, AdminGuild>,
    max_roles: usize,
    lock_next_reorder: bool,
    /// The guild invites the scenario starts with (`InviteMetadata`), until revoked.
    pub(crate) invites: Vec<Value>,
    /// How each member joined (`MemberSearchSupplemental`), by guild and user.
    pub(crate) supplemental: HashMap<Snowflake, HashMap<Snowflake, Value>>,
    /// The next member search answers `indexing: true`.
    pub(crate) index_members_first: bool,
    /// The identity check.
    pub(crate) sudo: SudoState,
    /// Every administration request accepted, oldest first.
    pub(crate) recorded: Vec<RecordedRequest>,
}

impl Default for AdminState {
    fn default() -> Self {
        Self {
            guilds: HashMap::new(),
            max_roles: MAX_GUILD_ROLES,
            lock_next_reorder: false,
            invites: Vec::new(),
            supplemental: HashMap::new(),
            index_members_first: false,
            sudo: SudoState::default(),
            recorded: Vec::new(),
        }
    }
}

/// Adds `[serveradmin]`'s members to `READY` and starts its timeouts, before `READY` is
/// checked against the protocol types.
pub(crate) fn prepare_ready(
    fixtures_dir: &Path,
    scenario_path: &Path,
    config: &ServerAdminConfig,
    ready: &mut Value,
) -> Result<(), Error> {
    if let Some(name) = &config.members {
        add_members(&fixtures_dir.join(name), ready)?;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|now| i64::try_from(now.as_millis()).ok())
        .unwrap_or(0);
    for timeout in &config.timeouts {
        let until = i64::try_from(timeout.after_ms)
            .ok()
            .and_then(|after| Timestamp::from_unix_millis(now.checked_add(after)?));
        let member =
            guild_mut(ready, timeout.guild_id).and_then(|guild| member_mut(guild, timeout.user_id));
        match (member, until) {
            (Some(member), Some(until)) => {
                member["communication_disabled_until"] = json!(until);
            }
            _ => {
                return Err(Error::Fixture {
                    path: scenario_path.to_owned(),
                    reason: format!(
                        "no member {} in guild {} to time out",
                        timeout.user_id, timeout.guild_id
                    ),
                });
            }
        }
    }
    Ok(())
}

/// The members file of `[serveradmin]`: its users join `READY.users` (those it lacks), its
/// members the guild's.
fn add_members(path: &Path, ready: &mut Value) -> Result<(), Error> {
    let file = read_json(path)?;
    let invalid = |reason: String| Error::Fixture {
        path: path.to_owned(),
        reason,
    };
    typed::<Vec<UserPartial>>(path, &file["users"])?;
    typed::<Vec<GuildMember>>(path, &file["members"])?;
    typed::<HashMap<Snowflake, MemberSearchSupplemental>>(path, &file["supplemental"])?;
    let guild_id = snowflake(&file["guild_id"]).ok_or_else(|| invalid("no `guild_id`".into()))?;
    let known: Vec<Value> = ready["users"].as_array().cloned().unwrap_or_default();
    let users = file["users"].as_array().cloned().unwrap_or_default();
    if let Some(list) = ready["users"].as_array_mut() {
        for user in users {
            if !known.iter().any(|known| known["id"] == user["id"]) {
                list.push(user);
            }
        }
    }
    let guild = guild_mut(ready, guild_id)
        .ok_or_else(|| invalid(format!("guild {guild_id} is not in READY")))?;
    let members = file["members"].as_array().cloned().unwrap_or_default();
    match guild["members"].as_array_mut() {
        Some(list) => list.extend(members),
        None => guild["members"] = Value::Array(members),
    }
    Ok(())
}

fn guild_mut(ready: &mut Value, guild: Snowflake) -> Option<&mut Value> {
    ready["guilds"]
        .as_array_mut()?
        .iter_mut()
        .find(|known| snowflake(&known["id"]) == Some(guild))
}

fn member_mut(guild: &mut Value, user: Snowflake) -> Option<&mut Value> {
    guild["members"]
        .as_array_mut()?
        .iter_mut()
        .find(|member| snowflake(&member["user"]["id"]) == Some(user))
}

fn typed<T: serde::de::DeserializeOwned>(path: &Path, value: &Value) -> Result<T, Error> {
    T::deserialize(value).map_err(|source| Error::Json {
        path: path.to_owned(),
        source,
    })
}

impl AdminState {
    /// The guilds of `READY` (every member still in it) and the `[serveradmin]` files.
    pub(crate) fn load(
        fixtures_dir: &Path,
        config: &ServerAdminConfig,
        ready: &Value,
    ) -> Result<Self, Error> {
        let mut guilds = HashMap::new();
        for guild in ready["guilds"].as_array().into_iter().flatten() {
            let (Some(id), true) = (snowflake(&guild["id"]), guild["properties"].is_object())
            else {
                continue;
            };
            let list = |key: &str| guild[key].as_array().cloned().unwrap_or_default();
            guilds.insert(
                id,
                AdminGuild {
                    properties: guild["properties"].clone(),
                    roles: list("roles"),
                    members: list("members"),
                    channels: list("channels"),
                    deleted_channels: HashSet::new(),
                    bans: Vec::new(),
                },
            );
        }
        let mut supplemental = HashMap::new();
        // The guild of the members file is the scenario's: the bans file is its bans.
        let mut scenario_guild = None;
        if let Some(name) = &config.members {
            let file = read_json(&fixtures_dir.join(name))?;
            if let (Some(guild), Some(map)) = (
                snowflake(&file["guild_id"]),
                file["supplemental"].as_object(),
            ) {
                scenario_guild = Some(guild);
                let entries = map
                    .iter()
                    .filter_map(|(user, value)| Some((user.parse().ok()?, value.clone())))
                    .collect();
                supplemental.insert(guild, entries);
            }
        }
        let bans = match &config.bans {
            Some(name) => {
                let path = fixtures_dir.join(name);
                let file = read_json(&path)?;
                typed::<Vec<GuildBan>>(&path, &file)?;
                file.as_array().cloned().unwrap_or_default()
            }
            None => Vec::new(),
        };
        let invites = match &config.invites {
            Some(name) => {
                let path = fixtures_dir.join(name);
                let file = read_json(&path)?;
                typed::<Vec<InviteMetadata>>(&path, &file)?;
                let mut invites = file.as_array().cloned().unwrap_or_default();
                rebase_invite_dates(&mut invites, now_unix_ms());
                invites
            }
            None => Vec::new(),
        };
        if let Some(guild) = scenario_guild.and_then(|id| guilds.get_mut(&id)) {
            guild.bans = bans;
        }
        Ok(Self {
            guilds,
            max_roles: config.max_roles,
            lock_next_reorder: config.lock_next_reorder,
            invites,
            supplemental,
            index_members_first: config.indexing_first,
            sudo: SudoState::new(
                config.password.clone(),
                config.totp_code.clone(),
                config.account_has_2fa,
            ),
            recorded: Vec::new(),
        })
    }

    /// The guilds administration holds.
    pub(crate) fn guild_ids(&self) -> impl Iterator<Item = Snowflake> + '_ {
        self.guilds.keys().copied()
    }

    /// Sets (or, with `None`, removes) one field of `user`'s member of `guild`, as a later
    /// `READY` and the member answers carry it (member cosmetics' `cosmetics`).
    pub(crate) fn set_member_field(
        &mut self,
        guild: Snowflake,
        user: Snowflake,
        key: &str,
        value: Option<Value>,
    ) {
        let Some(member) = self.guilds.get_mut(&guild).and_then(|admin| {
            admin
                .members
                .iter_mut()
                .find(|member| snowflake(&member["user"]["id"]) == Some(user))
        }) else {
            return;
        };
        match (value, member.as_object_mut()) {
            (Some(value), Some(fields)) => {
                fields.insert(key.to_owned(), value);
            }
            (None, Some(fields)) => {
                fields.remove(key);
            }
            (_, None) => {}
        }
    }

    /// A `READY` guild (or one the user is in) as it is now: its properties, roles, channel
    /// positions and the members it carries.
    pub(crate) fn overlay(&self, guild: &mut Value) {
        let Some(admin) = snowflake(&guild["id"]).and_then(|id| self.guilds.get(&id)) else {
            return;
        };
        if guild["properties"].is_object() {
            guild["properties"] = admin.properties.clone();
        }
        guild["roles"] = Value::Array(admin.roles.clone());
        if let Some(channels) = guild["channels"].as_array_mut() {
            channels.retain(|channel| {
                snowflake(&channel["id"]).is_none_or(|id| !admin.deleted_channels.contains(&id))
            });
        }
        for list in ["channels", "members"] {
            let current = if list == "channels" {
                &admin.channels
            } else {
                &admin.members
            };
            let key = |item: &Value| {
                if list == "channels" {
                    snowflake(&item["id"])
                } else {
                    snowflake(&item["user"]["id"])
                }
            };
            for item in guild[list].as_array_mut().into_iter().flatten() {
                if let Some(now) = current.iter().find(|now| key(now) == key(item)) {
                    *item = now.clone();
                }
            }
        }
    }

    /// The guild as the permission checks read it.
    pub(crate) fn view(&self, guild: Snowflake) -> Option<Value> {
        let admin = self.guilds.get(&guild)?;
        Some(json!({
            "id": guild.to_string(),
            "properties": admin.properties,
            "roles": admin.roles,
            "members": admin.members,
        }))
    }
}

impl AdminSteps {
    pub(crate) fn new(config: &ServerAdminConfig) -> Self {
        Self {
            steps: config.steps.clone(),
            timeline_started: AtomicBool::new(false),
        }
    }
}

// ---- validation, as the request schemas and `ZodErrorMap.ts` do it ---------------------------

fn invalid_format(path: &'static str) -> Refused {
    Refused::form_message(path, "INVALID_FORMAT", INVALID_FORMAT)
}

fn missing_permissions() -> Refused {
    Refused::new(403, "MISSING_PERMISSIONS", MISSING_PERMISSIONS)
}

fn unknown_guild() -> Refused {
    Refused::new(404, "UNKNOWN_GUILD", "Community wasn't found.")
}

fn unknown_role() -> Refused {
    Refused::new(404, "UNKNOWN_ROLE", "Role wasn't found.")
}

/// `createStringType(1, max)`: `normalizeString` (control and invisible characters out,
/// trimmed), then 1 to `max` characters. `""` is `null` to the validator.
fn name(path: &'static str, value: &Value, max: usize) -> Result<String, Refused> {
    let raw = value
        .as_str()
        .filter(|raw| !raw.is_empty())
        .ok_or_else(|| invalid_format(path))?;
    let normalized: String = raw
        .chars()
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .collect::<String>()
        .trim()
        .to_owned();
    let length = normalized.chars().count();
    if length == 0 || length > max {
        return Err(Refused::form_message(
            path,
            "STRING_LENGTH_INVALID",
            &format!("String length must be between 1 and {max} characters."),
        ));
    }
    Ok(normalized)
}

/// The zero-width, direction and other invisible characters `normalizeString` drops.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFFE}'
            | '\u{FFFF}'
    )
}

/// An `Int32Type`-based value: an integer in `range`.
fn int_in(
    path: &'static str,
    value: &Value,
    range: std::ops::RangeInclusive<i64>,
) -> Result<i64, Refused> {
    value
        .as_i64()
        .filter(|number| range.contains(number))
        .ok_or_else(|| invalid_format(path))
}

/// A nullable snowflake (`SnowflakeType.nullish()`): `None` for null.
fn nullable_snowflake(path: &'static str, value: &Value) -> Result<Option<Snowflake>, Refused> {
    match value {
        Value::Null => Ok(None),
        Value::String(raw) if raw.is_empty() => Ok(None),
        Value::String(raw) => raw.parse().map(Some).map_err(|_| {
            Refused::form_message(path, "INVALID_SNOWFLAKE_FORMAT", "Invalid snowflake.")
        }),
        _ => Err(Refused::form_message(
            path,
            "INVALID_SNOWFLAKE_FORMAT",
            "Invalid snowflake.",
        )),
    }
}

/// `UnsignedInt64Type`: a decimal string (or a whole number).
fn permissions_value(path: &'static str, value: &Value) -> Result<Permissions, Refused> {
    let bits = match value {
        Value::String(raw) if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) => {
            raw.parse::<u64>().ok()
        }
        Value::Number(number) => number.as_u64(),
        _ => None,
    };
    bits.map(Permissions::from_bits_retain).ok_or_else(|| {
        Refused::form_message(path, "INVALID_INTEGER_FORMAT", "Invalid integer format.")
    })
}

/// `ColorType`: 0 to 0xffffff.
fn color(value: &Value) -> Result<i64, Refused> {
    let number = value.as_i64().ok_or_else(|| invalid_format("color"))?;
    if number < 0 {
        return Err(Refused::form_message(
            "color",
            "COLOR_VALUE_TOO_LOW",
            "Color value must be at least 0x000000.",
        ));
    }
    if number > 0x00ff_ffff {
        return Err(Refused::form_message(
            "color",
            "COLOR_VALUE_TOO_HIGH",
            "Color value must not exceed 0xffffff.",
        ));
    }
    Ok(number)
}

fn boolean(path: &'static str, value: &Value) -> Result<bool, Refused> {
    value.as_bool().ok_or_else(|| invalid_format(path))
}

/// An image of `createBase64ImageType().nullish()`: `None` clears it; otherwise the stored
/// hash (`a_` for an animated GIF), the picture's size and its decoded bytes. Shared with the
/// profile (`profile_edit.rs`).
pub(crate) struct Image {
    pub(crate) hash: String,
    pub(crate) animated: bool,
    /// Width and height, when the `image` crate can decode it.
    pub(crate) size: Option<(u32, u32)>,
    /// The type the `data:` URI named (`image/png` for bare base64).
    pub(crate) mime: String,
    /// The decoded bytes, as sent.
    pub(crate) bytes: Vec<u8>,
}

pub(crate) fn image(path: &'static str, value: &Value) -> Result<Option<Image>, Refused> {
    let raw = match value {
        Value::Null => return Ok(None),
        Value::String(raw) if raw.is_empty() => return Ok(None),
        Value::String(raw) => raw,
        _ => return Err(invalid_format(path)),
    };
    let refused = || {
        Refused::form_message(
            path,
            "INVALID_IMAGE_FORMAT",
            "Invalid image format. Supported extensions: png, jpg, jpeg, gif, webp, avif.",
        )
    };
    let uri = if raw.starts_with("data:") {
        raw.clone()
    } else {
        format!("data:image/png;base64,{raw}")
    };
    let (mime, bytes) = crate::voice::decode_data_uri(&uri).ok_or_else(refused)?;
    if !mime.starts_with("image/") || bytes.is_empty() {
        return Err(refused());
    }
    let size = image::load_from_memory(&bytes)
        .ok()
        .map(|picture| (picture.width(), picture.height()));
    let animated = mime == "image/gif";
    // FNV-1a: stable across runs, like the content hashes the server derives.
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let prefix = if animated { "a_" } else { "" };
    Ok(Some(Image {
        hash: format!("{prefix}{hash:016x}"),
        animated,
        size,
        mime,
        bytes,
    }))
}

/// A body that must be a JSON object.
fn object(body: &Value) -> Result<&Map<String, Value>, Refused> {
    body.as_object().ok_or_else(|| invalid_format("body"))
}

/// `GuildUpdateRequest`, validated in the schema's field order.
#[derive(Default)]
struct GuildPatch {
    /// Plain fields, already as the guild stores them.
    set: Vec<(&'static str, Value)>,
    system_channel_id: Option<Option<Snowflake>>,
    afk_channel_id: Option<Option<Snowflake>>,
    verification_level: Option<i64>,
    mfa_level: Option<i64>,
    nsfw: Option<bool>,
    nsfw_level: Option<i64>,
    content_warning_level: Option<i64>,
    images: Vec<(&'static str, Option<Image>)>,
    features: Option<Vec<String>>,
    /// `nameplate_flags` as sent, checked only on a server with members' own banners (any
    /// other ignores the key, as the fork before them does).
    nameplate_flags: Option<Value>,
    /// `nameplate_flags_mask` as sent (flag banners): which bits apply.
    nameplate_flags_mask: Option<Value>,
    /// `message_retention_seconds` as sent, checked only on a server with message retention
    /// (#1589; any other ignores the key).
    message_retention_seconds: Option<Value>,
}

impl GuildPatch {
    fn parse(body: &Value) -> Result<Self, Refused> {
        let fields = object(body)?;
        let mut patch = Self::default();
        let present = |key: &str| fields.get(key);
        patch.nameplate_flags = present("nameplate_flags").cloned();
        patch.nameplate_flags_mask = present("nameplate_flags_mask").cloned();
        patch.message_retention_seconds = present(crate::message_retention::FIELD).cloned();
        if let Some(value) = present("name") {
            patch.set.push(("name", json!(name("name", value, 100)?)));
        }
        if let Some(value) = present("icon") {
            patch.images.push(("icon", image("icon", value)?));
        }
        if let Some(value) = present("system_channel_id") {
            patch.system_channel_id = Some(nullable_snowflake("system_channel_id", value)?);
        }
        if let Some(value) = present("system_channel_flags") {
            let flags = int_in("system_channel_flags", value, 0..=i64::from(i32::MAX))?;
            patch.set.push((
                "system_channel_flags",
                json!(flags & SUPPORTED_SYSTEM_CHANNEL_FLAGS),
            ));
        }
        if let Some(value) = present("afk_channel_id") {
            patch.afk_channel_id = Some(nullable_snowflake("afk_channel_id", value)?);
        }
        if let Some(value) = present("afk_timeout") {
            patch.set.push((
                "afk_timeout",
                json!(int_in("afk_timeout", value, 60..=3600)?),
            ));
        }
        if let Some(value) = present("default_message_notifications") {
            let level = int_in("default_message_notifications", value, 0..=1)?;
            patch
                .set
                .push(("default_message_notifications", json!(level)));
        }
        if let Some(value) = present("verification_level") {
            // `GuildVerificationLevelInputSchema`: the retired 4 reads as HIGH.
            let level = int_in("verification_level", value, 0..=4)?.min(3);
            patch.verification_level = Some(level);
        }
        if let Some(value) = present("mfa_level") {
            patch.mfa_level = Some(int_in("mfa_level", value, 0..=1)?);
        }
        if let Some(value) = present("nsfw_level") {
            patch.nsfw_level = Some(int_in("nsfw_level", value, 0..=3)?);
        }
        if let Some(value) = present("nsfw") {
            patch.nsfw = Some(boolean("nsfw", value)?);
        }
        if let Some(value) = present("content_warning_level") {
            patch.content_warning_level = Some(int_in("content_warning_level", value, 0..=1)?);
        }
        if let Some(value) = present("content_warning_text") {
            let text = match value {
                Value::Null => None,
                Value::String(text) => Some(text.trim().to_owned()),
                _ => return Err(invalid_format("content_warning_text")),
            };
            if text
                .as_ref()
                .is_some_and(|text| text.chars().count() > CONTENT_WARNING_TEXT_MAX)
            {
                return Err(Refused::form_message(
                    "content_warning_text",
                    "CONTENT_EXCEEDS_MAX_LENGTH",
                    &format!("Text must not exceed {CONTENT_WARNING_TEXT_MAX} characters."),
                ));
            }
            let text = text.filter(|text| !text.is_empty());
            patch.set.push(("content_warning_text", json!(text)));
        }
        if let Some(value) = present("explicit_content_filter") {
            let level = int_in("explicit_content_filter", value, 0..=2)?;
            patch.set.push(("explicit_content_filter", json!(level)));
        }
        for key in ["banner", "splash", "embed_splash"] {
            if let Some(value) = present(key) {
                patch.images.push((key, image(key, value)?));
            }
        }
        if let Some(value) = present("splash_card_alignment") {
            let alignment = int_in("splash_card_alignment", value, 0..=2)?;
            patch.set.push(("splash_card_alignment", json!(alignment)));
        }
        if let Some(value) = present("features") {
            let features = value
                .as_array()
                .filter(|list| list.len() <= 100)
                .and_then(|list| {
                    list.iter()
                        .map(|feature| feature.as_str().map(str::to_owned))
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or_else(|| invalid_format("features"))?;
            patch.features = Some(features);
        }
        if let Some(value) = present("message_history_cutoff") {
            match value {
                Value::Null | Value::String(_) => {
                    patch.set.push(("message_history_cutoff", value.clone()));
                }
                _ => return Err(invalid_format("message_history_cutoff")),
            }
        }
        Ok(patch)
    }
}

/// The fields of a role create or update body.
#[derive(Default)]
struct RolePatch {
    name: Option<String>,
    color: Option<i64>,
    permissions: Option<Permissions>,
    hoist: Option<bool>,
    hoist_position: Option<Value>,
    mentionable: Option<bool>,
    icon: Option<Option<Image>>,
    unicode_emoji: Option<Value>,
    icon_source_role_id: Option<Snowflake>,
}

impl RolePatch {
    /// `GuildRoleCreateRequest` (`create`: `name` required, no hoist fields) or
    /// `GuildRoleUpdateRequest`.
    fn parse(body: &Value, create: bool) -> Result<Self, Refused> {
        let fields = object(body)?;
        let mut patch = Self::default();
        match fields.get("name") {
            Some(value) => patch.name = Some(name("name", value, 100)?),
            None if create => return Err(invalid_format("name")),
            None => {}
        }
        if let Some(value) = fields.get("color") {
            patch.color = Some(color(value)?);
        }
        if let Some(value) = fields.get("permissions") {
            patch.permissions = Some(permissions_value("permissions", value)?);
        }
        if !create {
            if let Some(value) = fields.get("hoist") {
                patch.hoist = Some(boolean("hoist", value)?);
            }
            if let Some(value) = fields.get("hoist_position") {
                if !(value.is_null() || value.is_i64()) {
                    return Err(invalid_format("hoist_position"));
                }
                patch.hoist_position = Some(value.clone());
            }
            if let Some(value) = fields.get("mentionable") {
                patch.mentionable = Some(boolean("mentionable", value)?);
            }
        }
        if let Some(value) = fields.get("icon") {
            patch.icon = Some(image("icon", value)?);
        }
        if let Some(value) = fields.get("unicode_emoji") {
            if !(value.is_null() || value.is_string()) {
                return Err(invalid_format("unicode_emoji"));
            }
            patch.unicode_emoji = Some(value.clone());
        }
        // `requireExclusiveRoleIcon`.
        if matches!(patch.icon, Some(Some(_)))
            && patch.unicode_emoji.as_ref().is_some_and(Value::is_string)
        {
            return Err(Refused::form("icon", "ROLE_ICON_AND_EMOJI_EXCLUSIVE"));
        }
        if create && let Some(value) = fields.get("icon_source_role_id") {
            patch.icon_source_role_id = nullable_snowflake("icon_source_role_id", value)?;
        }
        Ok(patch)
    }
}

/// `{id, position?}` of a reorder body.
struct PositionUpdate {
    id: Snowflake,
    position: Option<i64>,
}

fn positions(body: &Value) -> Result<Vec<PositionUpdate>, Refused> {
    let list = body
        .as_array()
        .filter(|list| list.len() <= 10_000)
        .ok_or_else(|| invalid_format("body"))?;
    list.iter()
        .map(|item| {
            let id = match item.get("id") {
                Some(value) => nullable_snowflake("id", value)?,
                None => None,
            }
            .ok_or_else(|| invalid_format("id"))?;
            let position = match item.get("position") {
                None => None,
                Some(value) => Some(value.as_i64().ok_or_else(|| invalid_format("position"))?),
            };
            Ok(PositionUpdate { id, position })
        })
        .collect()
}

// ---- the endpoints ---------------------------------------------------------------------------

impl World {
    /// The guild `guild` as the administration endpoints see it, for a member: the
    /// permission view and its channels (`READY`'s and those created since).
    pub(crate) fn admin_guild(
        &self,
        mutable: &Mutable,
        guild: Snowflake,
    ) -> Result<Value, Refused> {
        let payload = self
            .member_guild(mutable, guild)
            .ok_or_else(unknown_guild)?;
        let mut view = mutable.admin.view(guild).ok_or_else(unknown_guild)?;
        let mut channels = payload["channels"].as_array().cloned().unwrap_or_default();
        channels.extend(self.created_channels_of(mutable, guild));
        view["channels"] = Value::Array(channels);
        Ok(view)
    }

    /// `PATCH /guilds/{guild}`. Changing `mfa_level` goes through the identity check first
    /// (`GuildBaseController.ts`); the token it issued or accepted comes back with the guild.
    pub(crate) fn update_guild(
        &self,
        guild: Snowflake,
        body: &Value,
        sudo_token: Option<&str>,
    ) -> Result<(Value, Option<String>), Refused> {
        let patch = GuildPatch::parse(body)?;
        let mut mutable = self.lock();
        let view = self.admin_guild(&mutable, guild)?;
        let mut token = None;
        if patch
            .mfa_level
            .is_some_and(|level| Some(level) != view["properties"]["mfa_level"].as_i64())
        {
            token = Some(mutable.admin.sudo.verify(sudo_token, body)?);
        }
        let permissions = permissions::guild_permissions(&view, self.me_id);
        if !permissions.contains(Permissions::MANAGE_GUILD) {
            return Err(missing_permissions());
        }
        let mut properties = view["properties"].clone();
        let features: Vec<String> = properties["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|feature| feature.as_str().map(str::to_owned))
            .collect();
        let has = |feature: &str| features.iter().any(|known| known == feature);
        if patch.verification_level.is_some_and(|level| level < 1)
            && has(guild_features::DISCOVERABLE)
        {
            return Err(Refused::form(
                "verification_level",
                "DISCOVERABLE_GUILD_VERIFICATION_LEVEL_TOO_LOW",
            ));
        }
        if patch
            .mfa_level
            .is_some_and(|level| Some(level) != properties["mfa_level"].as_i64())
        {
            if !permissions::is_owner(&view, self.me_id) {
                return Err(missing_permissions());
            }
            if !mutable.admin.sudo.has_2fa() {
                return Err(Refused::form(
                    "mfa_level",
                    "MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS",
                ));
            }
        }
        let features = match &patch.features {
            Some(desired) => updated_features(&features, desired)?,
            None => features.clone(),
        };
        let retention = match &patch.message_retention_seconds {
            Some(value) if self.message_retention => {
                Some(crate::message_retention::guild_value(value)?)
            }
            _ => None,
        };
        // Members' own banners (`PersonalDisplaySwitch.prepare`): bit 0 only; the stored
        // value's other bits stay.
        let personal = self.cosmetics.personal_advertised();
        // With flag banners, `nameplate_flags_mask` (1, 4 or 5) says which bits apply.
        let flags = self.cosmetics.flags_advertised();
        let nameplate_flags = match (&patch.nameplate_flags, &patch.nameplate_flags_mask) {
            (None, Some(_)) if personal && flags => {
                return Err(Refused::form("nameplate_flags_mask", "INVALID_FORMAT"));
            }
            (Some(value), mask) if personal => {
                let mask = match mask {
                    Some(mask) if flags => Some(crate::personal_nameplates::requested_mask(mask)?),
                    _ => None,
                };
                let requested = crate::personal_nameplates::requested_flags(value, mask)?;
                let stored = properties["nameplate_flags"]
                    .as_u64()
                    .and_then(|bits| u32::try_from(bits).ok())
                    .unwrap_or(0);
                Some((
                    stored,
                    crate::personal_nameplates::next_flags(stored, requested, mask),
                ))
            }
            _ => None,
        };
        let channel = |id: Snowflake| {
            view["channels"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|channel| snowflake(&channel["id"]) == Some(id))
        };
        if let Some(Some(afk)) = patch.afk_channel_id {
            let found = channel(afk).ok_or_else(|| {
                Refused::form_message(
                    "afk_channel_id",
                    "AFK_CHANNEL_MUST_BE_IN_GUILD",
                    "AFK channel must be in this community.",
                )
            })?;
            if found["type"].as_u64() != Some(GUILD_VOICE) {
                return Err(Refused::form_message(
                    "afk_channel_id",
                    "AFK_CHANNEL_MUST_BE_VOICE",
                    "AFK channel must be a voice channel.",
                ));
            }
        }
        if let Some(Some(system)) = patch.system_channel_id {
            let found = channel(system).ok_or_else(|| {
                Refused::form_message(
                    "system_channel_id",
                    "SYSTEM_CHANNEL_MUST_BE_IN_GUILD",
                    "System channel must be in this community.",
                )
            })?;
            if !matches!(
                found["type"].as_u64(),
                Some(GUILD_TEXT | GUILD_ANNOUNCEMENT)
            ) {
                return Err(Refused::form_message(
                    "system_channel_id",
                    "SYSTEM_CHANNEL_MUST_BE_TEXT",
                    "System channel must be a text channel.",
                ));
            }
        }
        for (field, image) in &patch.images {
            let Some(image) = image else { continue };
            let gate = match *field {
                "banner" => Some((
                    guild_features::BANNER,
                    "GUILD_BANNER_REQUIRES_FEATURE",
                    "Community banner requires BANNER feature.",
                )),
                "splash" => Some((
                    guild_features::INVITE_SPLASH,
                    "INVITE_SPLASH_REQUIRES_FEATURE",
                    "Invite splash requires INVITE_SPLASH feature.",
                )),
                "embed_splash" => Some((
                    guild_features::INVITE_SPLASH,
                    "EMBED_SPLASH_REQUIRES_FEATURE",
                    "Embed splash requires INVITE_SPLASH feature.",
                )),
                _ => None,
            };
            if let Some((feature, code, message)) = gate
                && !has(feature)
            {
                return Err(Refused::form_message(field, code, message));
            }
            if *field == "banner" && image.animated && !has(guild_features::ANIMATED_BANNER) {
                return Err(Refused::form(
                    "banner",
                    "ANIMATED_GUILD_BANNER_REQUIRES_FEATURE",
                ));
            }
        }

        // Everything checked: apply.
        for (key, value) in &patch.set {
            properties[*key] = value.clone();
        }
        if let Some(system) = patch.system_channel_id {
            properties["system_channel_id"] = json!(system.map(|id| id.to_string()));
        }
        if let Some(afk) = patch.afk_channel_id {
            properties["afk_channel_id"] = json!(afk.map(|id| id.to_string()));
        }
        if let Some(level) = patch.verification_level {
            properties["verification_level"] = json!(level);
        }
        if let Some(level) = patch.mfa_level {
            properties["mfa_level"] = json!(level);
        }
        // `nsfw` wins over the legacy `nsfw_level`.
        let nsfw = patch.nsfw.or(patch.nsfw_level.map(|level| level == 3));
        if let Some(nsfw) = nsfw {
            properties["nsfw"] = json!(nsfw);
            properties["nsfw_level"] = json!(if nsfw { 3 } else { 2 });
        }
        if let Some(level) = patch.content_warning_level {
            properties["content_warning_level"] = json!(level);
        }
        for (field, image) in patch.images {
            properties[field] = json!(image.as_ref().map(|image| image.hash.clone()));
            if field != "icon" {
                let size = image.and_then(|image| image.size);
                properties[format!("{field}_width")] = json!(size.map(|(width, _)| width));
                properties[format!("{field}_height")] = json!(size.map(|(_, height)| height));
            }
        }
        properties["features"] = json!(features);
        if let Some(retention) = retention {
            properties[crate::message_retention::FIELD] = retention;
        } else if self.message_retention
            && let Some(properties) = properties.as_object_mut()
        {
            // Always present on a server with it, `null` included.
            properties
                .entry(crate::message_retention::FIELD)
                .or_insert(Value::Null);
        }
        if let Some((_, next)) = nameplate_flags {
            properties["nameplate_flags"] = json!(next);
        }
        if let Some(admin) = mutable.admin.guilds.get_mut(&guild) {
            admin.properties = properties.clone();
        }
        drop(mutable);
        let mut event = properties.clone();
        event["guild_id"] = json!(guild.to_string());
        self.dispatch("GUILD_UPDATE", event);
        if nameplate_flags.is_some_and(|(stored, next)| stored != next) {
            self.personal_display_changed(guild);
        }
        Ok((properties, token))
    }

    /// `POST /guilds/{guild}/roles`.
    pub(crate) fn create_role(&self, guild: Snowflake, body: &Value) -> Result<Value, Refused> {
        let patch = RolePatch::parse(body, true)?;
        let mut mutable = self.lock();
        let view = self.admin_guild(&mutable, guild)?;
        let mine = permissions::guild_permissions(&view, self.me_id);
        if !mine.contains(Permissions::MANAGE_ROLES) {
            return Err(missing_permissions());
        }
        let roles = permissions::roles(&view);
        if roles.len() >= mutable.admin.max_roles {
            let limit = mutable.admin.max_roles;
            return Err(Refused::new(
                400,
                "MAX_GUILD_ROLES",
                &format!(
                    "You've reached the maximum of {limit} community role{}.",
                    if limit == 1 { "" } else { "s" }
                ),
            ));
        }
        let permissions = match patch.permissions {
            Some(requested) => {
                if !permissions::is_owner(&view, self.me_id) && !mine.contains(requested) {
                    return Err(missing_permissions());
                }
                requested.bits().to_string()
            }
            // @everyone's permissions.
            None => permissions::role(&view, guild)
                .and_then(|everyone| everyone["permissions"].as_str())
                .unwrap_or("0")
                .to_owned(),
        };
        let (icon, unicode_emoji) = match patch.icon_source_role_id {
            Some(source) => {
                let source = permissions::role(&view, source).ok_or_else(unknown_role)?;
                if source["icon"].is_string() {
                    (source["icon"].clone(), Value::Null)
                } else {
                    (Value::Null, source["unicode_emoji"].clone())
                }
            }
            None => (
                json!(patch.icon.flatten().map(|image| image.hash)),
                patch.unicode_emoji.unwrap_or(Value::Null),
            ),
        };
        let id = Self::new_id(&mut mutable);
        let role = json!({
            "id": id.to_string(),
            "name": patch.name.unwrap_or_default(),
            "color": patch.color.unwrap_or(0),
            "position": 1,
            "hoist_position": null,
            "permissions": permissions,
            "hoist": false,
            "mentionable": false,
            "icon": icon,
            "unicode_emoji": unicode_emoji,
        });
        if let Some(admin) = mutable.admin.guilds.get_mut(&guild) {
            admin.roles.push(role.clone());
        }
        drop(mutable);
        self.administration_changed(guild);
        self.dispatch(
            "GUILD_ROLE_CREATE",
            json!({"guild_id": guild.to_string(), "role": role}),
        );
        Ok(role)
    }

    /// `PATCH /guilds/{guild}/roles/{role}`.
    pub(crate) fn update_role(
        &self,
        guild: Snowflake,
        role_id: Snowflake,
        body: &Value,
    ) -> Result<Value, Refused> {
        let patch = RolePatch::parse(body, false)?;
        let mut mutable = self.lock();
        let view = self.admin_guild(&mutable, guild)?;
        let mine = permissions::guild_permissions(&view, self.me_id);
        if !mine.contains(Permissions::MANAGE_ROLES) {
            return Err(missing_permissions());
        }
        let current = permissions::role(&view, role_id)
            .cloned()
            .ok_or_else(unknown_role)?;
        let owner = permissions::is_owner(&view, self.me_id);
        let rank = Rank::of(&current).ok_or_else(unknown_role)?;
        if !owner && !permissions::can_manage_role(&view, self.me_id, rank) {
            return Err(missing_permissions());
        }
        let everyone = role_id == guild;
        if everyone {
            if matches!(patch.icon, Some(Some(_))) {
                return Err(Refused::form_message(
                    "icon",
                    "CANNOT_SET_ICON_ON_EVERYONE_ROLE",
                    "The @everyone role can't have an icon.",
                ));
            }
            if patch.unicode_emoji.as_ref().is_some_and(Value::is_string) {
                return Err(Refused::form_message(
                    "unicode_emoji",
                    "CANNOT_SET_ICON_ON_EVERYONE_ROLE",
                    "The @everyone role can't have an icon.",
                ));
            }
        }
        if let Some(requested) = patch.permissions
            && !owner
            && !mine.contains(requested)
        {
            return Err(missing_permissions());
        }
        let mut role = current;
        if !everyone {
            if let Some(name) = patch.name {
                role["name"] = json!(name);
            }
            if let Some(hoist) = patch.hoist {
                role["hoist"] = json!(hoist);
            }
            if let Some(position) = patch.hoist_position {
                role["hoist_position"] = position;
            }
            if let Some(mentionable) = patch.mentionable {
                role["mentionable"] = json!(mentionable);
            }
        }
        if let Some(color) = patch.color {
            role["color"] = json!(color);
        }
        if let Some(permissions) = patch.permissions {
            role["permissions"] = json!(permissions.bits().to_string());
        }
        // `prepareRoleIcon`: an image clears the emoji, an emoji the image.
        match (patch.icon, patch.unicode_emoji) {
            (Some(Some(image)), _) => {
                role["icon"] = json!(image.hash);
                role["unicode_emoji"] = Value::Null;
            }
            (Some(None), emoji) => {
                role["icon"] = Value::Null;
                if let Some(emoji) = emoji {
                    role["unicode_emoji"] = emoji;
                }
            }
            (None, Some(emoji)) => {
                if emoji.is_string() {
                    role["icon"] = Value::Null;
                }
                role["unicode_emoji"] = emoji;
            }
            (None, None) => {}
        }
        if let Some(admin) = mutable.admin.guilds.get_mut(&guild)
            && let Some(stored) = admin
                .roles
                .iter_mut()
                .find(|stored| snowflake(&stored["id"]) == Some(role_id))
        {
            *stored = role.clone();
        }
        drop(mutable);
        self.administration_changed(guild);
        self.dispatch(
            "GUILD_ROLE_UPDATE",
            json!({"guild_id": guild.to_string(), "role": role}),
        );
        Ok(role)
    }

    /// `DELETE /guilds/{guild}/roles/{role}`.
    pub(crate) fn delete_role(&self, guild: Snowflake, role_id: Snowflake) -> Result<(), Refused> {
        let mut mutable = self.lock();
        let view = self.admin_guild(&mutable, guild)?;
        if !permissions::guild_permissions(&view, self.me_id).contains(Permissions::MANAGE_ROLES) {
            return Err(missing_permissions());
        }
        if role_id == guild {
            return Err(unknown_role());
        }
        let rank = permissions::role(&view, role_id)
            .and_then(Rank::of)
            .ok_or_else(unknown_role)?;
        if !permissions::is_owner(&view, self.me_id)
            && !permissions::can_manage_role(&view, self.me_id, rank)
        {
            return Err(missing_permissions());
        }
        if let Some(admin) = mutable.admin.guilds.get_mut(&guild) {
            admin
                .roles
                .retain(|role| snowflake(&role["id"]) != Some(role_id));
            let id = json!(role_id.to_string());
            for member in &mut admin.members {
                if let Some(roles) = member["roles"].as_array_mut() {
                    roles.retain(|role| *role != id);
                }
            }
        }
        drop(mutable);
        self.administration_changed(guild);
        self.dispatch(
            "GUILD_ROLE_DELETE",
            json!({"guild_id": guild.to_string(), "role_id": role_id.to_string()}),
        );
        Ok(())
    }

    /// `PATCH /guilds/{guild}/roles` (`updateRolePositions`, `updateRolePositionsByList`).
    /// A refusal with status 423 is the lock's, which the route answers with `Retry-After`.
    pub(crate) fn update_role_positions(
        &self,
        guild: Snowflake,
        body: &Value,
    ) -> Result<(), Refused> {
        let updates = positions(body)?;
        let mut mutable = self.lock();
        let view = self.admin_guild(&mutable, guild)?;
        if !permissions::guild_permissions(&view, self.me_id).contains(Permissions::MANAGE_ROLES) {
            return Err(missing_permissions());
        }
        if std::mem::take(&mut mutable.admin.lock_next_reorder) {
            // `ResourceLockedError`: a `LockedError` whose code is `GENERAL_ERROR`.
            return Err(Refused::new(
                423,
                "GENERAL_ERROR",
                "Something went wrong. Please try again later.",
            ));
        }
        let ranks: Vec<Rank> = permissions::roles(&view)
            .iter()
            .filter_map(Rank::of)
            .collect();
        for update in &updates {
            if update.id == guild {
                return Err(Refused::form_message(
                    "id",
                    "CANNOT_REORDER_EVERYONE_ROLE",
                    "You can't reorder the @everyone role.",
                ));
            }
            if !ranks.iter().any(|rank| rank.id == update.id) {
                return Err(Refused::form_message(
                    "id",
                    "INVALID_ROLE_ID",
                    &format!("Invalid role ID: {}.", update.id),
                ));
            }
        }
        let can_manage = permissions::reorder_check(&view, self.me_id);
        for update in &updates {
            let Some(rank) = ranks.iter().find(|rank| rank.id == update.id) else {
                continue;
            };
            if !can_manage(*rank) && update.position.is_some_and(|p| p != rank.position) {
                return Err(missing_permissions());
            }
        }
        let explicit: HashMap<Snowflake, i64> = updates
            .iter()
            .filter_map(|update| Some((update.id, update.position?)))
            .collect();
        let new_positions = reordered(guild, &ranks, &can_manage, &explicit);
        let changed = apply_positions(&mut mutable.admin, guild, &new_positions);
        drop(mutable);
        self.administration_changed(guild);
        if !changed.is_empty() {
            self.dispatch(
                "GUILD_ROLE_UPDATE_BULK",
                json!({"guild_id": guild.to_string(), "roles": changed}),
            );
        }
        Ok(())
    }

    /// Plays one administration step.
    pub(crate) fn run_admin_step(&self, step: &AdminStep) -> Result<(), AdminScriptError> {
        let mut mutable = self.lock();
        match step {
            AdminStep::SwapRoles { guild_id, role_ids } => {
                let admin = mutable
                    .admin
                    .guilds
                    .get_mut(guild_id)
                    .ok_or_else(|| AdminScriptError::Invalid(format!("no guild {guild_id}")))?;
                let position = |id: Snowflake| {
                    admin
                        .roles
                        .iter()
                        .find(|role| snowflake(&role["id"]) == Some(id))
                        .map(|role| role["position"].clone())
                };
                let (Some(first), Some(second)) = (position(role_ids[0]), position(role_ids[1]))
                else {
                    return Err(AdminScriptError::Invalid(format!(
                        "roles {role_ids:?} are not both in guild {guild_id}"
                    )));
                };
                let mut changed = Vec::new();
                for role in &mut admin.roles {
                    let id = snowflake(&role["id"]);
                    if id == Some(role_ids[0]) {
                        role["position"] = second.clone();
                        changed.push(role.clone());
                    } else if id == Some(role_ids[1]) {
                        role["position"] = first.clone();
                        changed.push(role.clone());
                    }
                }
                drop(mutable);
                self.administration_changed(*guild_id);
                self.dispatch(
                    "GUILD_ROLE_UPDATE_BULK",
                    json!({"guild_id": guild_id.to_string(), "roles": changed}),
                );
            }
            AdminStep::SwapChannels {
                guild_id,
                channel_ids,
            } => {
                let admin = mutable
                    .admin
                    .guilds
                    .get_mut(guild_id)
                    .ok_or_else(|| AdminScriptError::Invalid(format!("no guild {guild_id}")))?;
                let position = |id: Snowflake| {
                    admin
                        .channels
                        .iter()
                        .find(|channel| snowflake(&channel["id"]) == Some(id))
                        .map(|channel| channel["position"].clone())
                };
                let (Some(first), Some(second)) =
                    (position(channel_ids[0]), position(channel_ids[1]))
                else {
                    return Err(AdminScriptError::Invalid(format!(
                        "channels {channel_ids:?} are not both in guild {guild_id}"
                    )));
                };
                let mut changed = Vec::new();
                for channel in &mut admin.channels {
                    let id = snowflake(&channel["id"]);
                    if id == Some(channel_ids[0]) {
                        channel["position"] = second.clone();
                        changed.push(channel.clone());
                    } else if id == Some(channel_ids[1]) {
                        channel["position"] = first.clone();
                        changed.push(channel.clone());
                    }
                }
                drop(mutable);
                self.dispatch("CHANNEL_UPDATE_BULK", json!({"channels": changed}));
            }
        }
        Ok(())
    }

    /// The scenario's step called `name`.
    pub(crate) fn admin_step(&self, name: &str) -> Option<AdminStep> {
        self.admin_steps
            .steps
            .iter()
            .find(|step| step.name.as_deref() == Some(name))
            .map(|step| step.step.clone())
    }

    /// The names of the scenario's steps, in file order.
    pub(crate) fn admin_step_names(&self) -> Vec<String> {
        self.admin_steps
            .steps
            .iter()
            .filter_map(|step| step.name.clone())
            .collect()
    }

    /// `user`'s member of `guild` as it is now, `READY`-shaped.
    pub(crate) fn admin_member(&self, guild: Snowflake, user: Snowflake) -> Option<Value> {
        let mutable = self.lock();
        let view = mutable.admin.view(guild)?;
        permissions::member(&view, user).cloned()
    }

    /// Every role of `guild` as it is now.
    pub(crate) fn admin_roles(&self, guild: Snowflake) -> Vec<Value> {
        self.lock()
            .admin
            .guilds
            .get(&guild)
            .map(|admin| admin.roles.clone())
            .unwrap_or_default()
    }

    /// `MAX_GUILD_ROLES` from now on.
    pub(crate) fn set_max_roles(&self, limit: usize) {
        self.lock().admin.max_roles = limit;
    }

    /// The next role reorder is refused once (423).
    pub(crate) fn lock_next_reorder(&self) {
        self.lock().admin.lock_next_reorder = true;
    }

    /// Starts the timed administration steps, once per server, relative to the first
    /// `READY`.
    pub(crate) fn start_admin_timeline(world: &Arc<World>) {
        if world
            .admin_steps
            .timeline_started
            .swap(true, Ordering::SeqCst)
        {
            return;
        }
        let started = tokio::time::Instant::now();
        for step in &world.admin_steps.steps {
            let Some(after) = step.after_ms.map(Duration::from_millis) else {
                continue;
            };
            let every = step
                .every_ms
                .map(|every| Duration::from_millis(every).max(MIN_STEP_PERIOD));
            let step = step.step.clone();
            let world = Arc::clone(world);
            let mut shutdown = world.shutdown.clone();
            tokio::spawn(async move {
                let play = async {
                    let mut next = started + after;
                    loop {
                        tokio::time::sleep_until(next).await;
                        if let Err(error) = world.run_admin_step(&step) {
                            tracing::warn!(%error, ?step, "a timed administration step failed");
                        }
                        match every {
                            Some(every) => next += every,
                            None => break,
                        }
                    }
                };
                tokio::select! {
                    () = play => {}
                    _ = shutdown.changed() => {}
                }
            });
        }
    }
}

// ---- channels (Task 21b) ---------------------------------------------------------------------

const GUILD_CATEGORY: u64 = 4;
const GUILD_FORUM: u64 = 15;
const GUILD_MEDIA: u64 = 16;
const GUILD_LINK: u64 = 998;
/// `FORUM_TOPIC_MAX_LENGTH`: a forum's guidelines.
const FORUM_TOPIC_MAX: usize = 4096;
/// `THREAD_AUTO_ARCHIVE_DURATIONS`, in minutes.
const AUTO_ARCHIVE_DURATIONS: [i64; 4] = [60, 1440, 4320, 10_080];
/// `MAX_FORUM_TAGS_PER_CHANNEL`, `FORUM_TAG_NAME_MAX_LENGTH` and the emoji name's limit
/// (`ForumRequestSchemas.ts`).
const MAX_FORUM_TAGS: usize = 20;
const FORUM_TAG_NAME_MAX: usize = 50;
const EMOJI_NAME_MAX: usize = 64;
/// `ChannelFlags.REQUIRE_TAG`, `HIDE_MEDIA_DOWNLOAD_OPTIONS` (`settableChannelFlags`).
const REQUIRE_TAG: u64 = 1 << 4;
const HIDE_MEDIA_DOWNLOAD_OPTIONS: u64 = 1 << 15;
/// `VOICE_CHANNEL_BITRATE_MIN`, `…_MAX` (`LimitConstants.ts`).
const BITRATE_MIN: i64 = 8_000;
const BITRATE_MAX: i64 = 384_000;
/// `CHANNEL_TOPIC_MAX_LENGTH`, `CHANNEL_RATE_LIMIT_PER_USER_MAX`, the link URL's limit.
const TOPIC_MAX: usize = 1024;
const RATE_LIMIT_MAX: i64 = 21_600;
const URL_MAX: usize = 1024;

fn unknown_channel() -> Refused {
    Refused::new(404, "UNKNOWN_CHANNEL", "Channel wasn't found.")
}

fn missing_access() -> Refused {
    Refused::new(
        403,
        "MISSING_ACCESS",
        "You don't have access to this resource or feature.",
    )
}

/// `isTextLikeChannelType`: text, announcement, link, forum and media.
fn text_like(kind: u64) -> bool {
    matches!(kind, GUILD_TEXT | GUILD_ANNOUNCEMENT | GUILD_LINK | 15 | 16)
}

/// `channelLayoutRank`: text-like channels, then voice, then the rest.
fn layout_rank(kind: u64) -> u8 {
    if text_like(kind) {
        0
    } else if kind == GUILD_VOICE {
        1
    } else {
        2
    }
}

/// `getMaxVoiceChannelBitrate`: 96 kbps, more with an `AUDIO_BITRATE_*` feature.
fn max_bitrate(features: &Value) -> i64 {
    let has = |feature: &str| {
        features
            .as_array()
            .into_iter()
            .flatten()
            .any(|known| known.as_str() == Some(feature))
    };
    if has(guild_features::AUDIO_BITRATE_384_KBPS) {
        384_000
    } else if has(guild_features::AUDIO_BITRATE_256_KBPS) {
        256_000
    } else if has(guild_features::AUDIO_BITRATE_128_KBPS) {
        128_000
    } else {
        96_000
    }
}

/// A decimal-string (or whole-number) permission value; absent or `null` is none.
fn bits_of(value: &Value) -> Permissions {
    let bits = match value {
        Value::String(raw) => raw.parse::<u64>().unwrap_or(0),
        Value::Number(number) => number.as_u64().unwrap_or(0),
        _ => 0,
    };
    Permissions::from_bits_retain(bits)
}

/// The `(allow, deny)` of the override of `target` in a channel, if any.
fn overwrite_of(overwrites: &[Value], target: Snowflake) -> Option<(Permissions, Permissions)> {
    overwrites
        .iter()
        .find(|overwrite| snowflake(&overwrite["id"]) == Some(target))
        .map(|overwrite| (bits_of(&overwrite["allow"]), bits_of(&overwrite["deny"])))
}

/// `user`'s permissions in `channel` of the guild `view`: the guild's, then the overrides of
/// `@everyone`, of their roles and of themselves (`guild_permissions.erl`).
pub(crate) fn channel_permissions(view: &Value, channel: &Value, user: Snowflake) -> Permissions {
    let base = permissions::guild_permissions(view, user);
    if base == Permissions::all() {
        return base;
    }
    let overwrites = channel["permission_overwrites"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let mut current = base;
    if let Some((allow, deny)) = snowflake(&view["id"]).and_then(|id| overwrite_of(overwrites, id))
    {
        current = (current & !deny) | allow;
    }
    let roles: Vec<Snowflake> = permissions::member(view, user)
        .and_then(|member| member["roles"].as_array())
        .into_iter()
        .flatten()
        .filter_map(snowflake)
        .collect();
    let (mut allow, mut deny) = (Permissions::empty(), Permissions::empty());
    for role in roles {
        if let Some((role_allow, role_deny)) = overwrite_of(overwrites, role) {
            allow |= role_allow;
            deny |= role_deny;
        }
    }
    current = (current & !deny) | allow;
    if let Some((allow, deny)) = overwrite_of(overwrites, user) {
        current = (current & !deny) | allow;
    }
    current
}

/// The overrides of a `PATCH /channels/{id}` body (`ChannelOverwriteRequest`), as stored.
fn overwrites_value(value: &Value) -> Result<Vec<Value>, Refused> {
    let list = value
        .as_array()
        .filter(|list| list.len() <= 10_000)
        .ok_or_else(|| invalid_format("permission_overwrites"))?;
    list.iter()
        .map(|item| {
            let id = match item.get("id") {
                Some(value) => nullable_snowflake("permission_overwrites", value)?,
                None => None,
            }
            .ok_or_else(|| invalid_format("permission_overwrites"))?;
            let kind = item["type"]
                .as_u64()
                .filter(|kind| *kind <= 1)
                .ok_or_else(|| invalid_format("permission_overwrites"))?;
            let bits = |key: &str| match item.get(key) {
                None | Some(Value::Null) => Ok(Permissions::empty()),
                Some(value) => permissions_value("permission_overwrites", value),
            };
            let allow = bits("allow")?;
            let deny = bits("deny")?;
            Ok(json!({
                "id": id.to_string(),
                "type": kind,
                "allow": allow.bits().to_string(),
                "deny": deny.bits().to_string(),
            }))
        })
        .collect()
}

/// `overwriteGrantedBits`: what a change of one override grants (newly allowed, or no longer
/// denied).
fn granted_bits(
    before: Option<(Permissions, Permissions)>,
    after: Option<(Permissions, Permissions)>,
) -> Permissions {
    let (before_allow, before_deny) = before.unwrap_or_default();
    let (after_allow, after_deny) = after.unwrap_or_default();
    (after_allow & !before_allow) | (before_deny & !after_deny)
}

/// Two override lists hold the same overrides (`arePermissionsEqual`).
fn same_overwrites(a: &Value, b: &Value) -> bool {
    let key = |list: &Value| {
        let mut entries: Vec<(Option<Snowflake>, Option<u64>, Permissions, Permissions)> = list
            .as_array()
            .into_iter()
            .flatten()
            .map(|overwrite| {
                (
                    snowflake(&overwrite["id"]),
                    overwrite["type"].as_u64(),
                    bits_of(&overwrite["allow"]),
                    bits_of(&overwrite["deny"]),
                )
            })
            .collect();
        entries.sort_by_key(|entry| (entry.0, entry.1, entry.2.bits(), entry.3.bits()));
        entries
    };
    key(a) == key(b)
}

/// `sortChannelsForOrdering`: roots by position (then id), each category's channels after it
/// by layout rank then position; channels whose parent is missing go last.
fn sort_for_ordering(channels: &[Value]) -> Vec<Value> {
    let id = |channel: &Value| channel["id"].as_str().unwrap_or_default().to_owned();
    let position = |channel: &Value| channel["position"].as_i64().unwrap_or(0);
    let kind = |channel: &Value| channel["type"].as_u64().unwrap_or(0);
    let parent = |channel: &Value| snowflake(&channel["parent_id"]);
    let known: HashSet<Snowflake> = channels
        .iter()
        .filter_map(|c| snowflake(&c["id"]))
        .collect();
    let mut roots: Vec<&Value> = channels
        .iter()
        .filter(|channel| parent(channel).is_none_or(|p| !known.contains(&p)))
        .collect();
    roots.sort_by(|a, b| {
        position(a)
            .cmp(&position(b))
            .then_with(|| id(a).cmp(&id(b)))
    });
    let mut ordered: Vec<Value> = Vec::with_capacity(channels.len());
    let mut seen: HashSet<String> = HashSet::new();
    for root in roots {
        ordered.push(root.clone());
        seen.insert(id(root));
        if kind(root) != GUILD_CATEGORY {
            continue;
        }
        let root_id = snowflake(&root["id"]);
        let mut children: Vec<&Value> = channels
            .iter()
            .filter(|channel| parent(channel).is_some() && parent(channel) == root_id)
            .collect();
        children.sort_by(|a, b| {
            layout_rank(kind(a))
                .cmp(&layout_rank(kind(b)))
                .then(position(a).cmp(&position(b)))
                .then_with(|| id(a).cmp(&id(b)))
        });
        for child in children {
            ordered.push(child.clone());
            seen.insert(id(child));
        }
    }
    let mut remaining: Vec<Value> = channels
        .iter()
        .filter(|channel| !seen.contains(&id(channel)))
        .cloned()
        .collect();
    remaining.sort_by(|a, b| {
        position(a)
            .cmp(&position(b))
            .then_with(|| id(a).cmp(&id(b)))
    });
    ordered.extend(remaining);
    ordered
}

/// `computeChannelMoveBlockIds`: the channel, and a category's channels with it.
fn move_block(channels: &[Value], target: &Value) -> HashSet<Snowflake> {
    let mut block = HashSet::new();
    let Some(target_id) = snowflake(&target["id"]) else {
        return block;
    };
    block.insert(target_id);
    if target["type"].as_u64() == Some(GUILD_CATEGORY) {
        block.extend(
            channels
                .iter()
                .filter(|channel| snowflake(&channel["parent_id"]) == Some(target_id))
                .filter_map(|channel| snowflake(&channel["id"])),
        );
    }
    block
}

/// One element of `PATCH /guilds/{id}/channels`; `None`: the key was absent.
struct ChannelMove {
    id: Snowflake,
    position: Option<i64>,
    parent_id: Option<Option<Snowflake>>,
    preceding_sibling_id: Option<Option<Snowflake>>,
    lock_permissions: bool,
}

/// `ChannelPositionUpdateRequest`.
fn channel_moves(body: &Value) -> Result<Vec<ChannelMove>, Refused> {
    let list = body
        .as_array()
        .filter(|list| list.len() <= 10_000)
        .ok_or_else(|| invalid_format("body"))?;
    list.iter()
        .map(|item| {
            let id = match item.get("id") {
                Some(value) => nullable_snowflake("id", value)?,
                None => None,
            }
            .ok_or_else(|| invalid_format("id"))?;
            let position = match item.get("position") {
                None => None,
                Some(value) => Some(
                    value
                        .as_i64()
                        .filter(|position| *position >= 0)
                        .ok_or_else(|| invalid_format("position"))?,
                ),
            };
            let optional = |key: &'static str| -> Result<Option<Option<Snowflake>>, Refused> {
                item.get(key)
                    .map(|value| nullable_snowflake(key, value))
                    .transpose()
            };
            let lock_permissions = match item.get("lock_permissions") {
                None | Some(Value::Null) => false,
                Some(value) => boolean("lock_permissions", value)?,
            };
            Ok(ChannelMove {
                id,
                position,
                parent_id: optional("parent_id")?,
                preceding_sibling_id: optional("preceding_sibling_id")?,
                lock_permissions,
            })
        })
        .collect()
}

/// Every channel in its new order, and the moved channel's parent.
type ReorderPlan = (Vec<Value>, Option<Snowflake>);

/// `computeGuildChannelReorderPlan`: every channel in its new order and the moved channel's
/// parent; `None` when nothing changes.
fn reorder_plan(
    channels: &[Value],
    target_id: Snowflake,
    parent_id: Option<Option<Snowflake>>,
    preceding_id: Option<Snowflake>,
) -> Result<Option<ReorderPlan>, Refused> {
    let ordered = sort_for_ordering(channels);
    let find = |id: Snowflake| {
        ordered
            .iter()
            .find(|channel| snowflake(&channel["id"]) == Some(id))
    };
    let target = find(target_id).ok_or_else(|| {
        Refused::form_message(
            "channel_id",
            "INVALID_CHANNEL_ID",
            &format!("Invalid channel ID: {target_id}."),
        )
    })?;
    let is_category = target["type"].as_u64() == Some(GUILD_CATEGORY);
    let current_parent = snowflake(&target["parent_id"]);
    let desired_parent = if is_category {
        None
    } else {
        parent_id.unwrap_or(current_parent)
    };
    if is_category && parent_id.flatten().is_some() {
        return Err(Refused::form_message(
            "parent_id",
            "CATEGORIES_CANNOT_HAVE_PARENT_CHANNEL",
            "Categories can't have a parent channel.",
        ));
    }
    let invalid_parent = || {
        Refused::form_message(
            "parent_id",
            "INVALID_PARENT_CHANNEL",
            "Invalid parent channel.",
        )
    };
    if let Some(parent) = desired_parent {
        let parent = find(parent).ok_or_else(invalid_parent)?;
        if parent["type"].as_u64() != Some(GUILD_CATEGORY) {
            return Err(invalid_parent());
        }
    }
    let preceding = match preceding_id {
        Some(id) => Some(find(id).ok_or_else(|| {
            Refused::form_message(
                "preceding_sibling_id",
                "INVALID_CHANNEL_ID",
                &format!("Invalid channel ID: {id}."),
            )
        })?),
        None => None,
    };
    let block = move_block(&ordered, target);
    if preceding_id.is_some_and(|id| block.contains(&id)) {
        return Err(Refused::form_message(
            "preceding_sibling_id",
            "CANNOT_POSITION_CHANNEL_RELATIVE_TO_ITSELF",
            "You can't position a channel relative to itself or its descendants.",
        ));
    }
    let in_block =
        |channel: &Value| snowflake(&channel["id"]).is_some_and(|id| block.contains(&id));
    let remaining: Vec<Value> = ordered.iter().filter(|c| !in_block(c)).cloned().collect();
    let moved: Vec<Value> = ordered.iter().filter(|c| in_block(c)).cloned().collect();
    if let Some(preceding) = preceding
        && snowflake(&preceding["parent_id"]) != desired_parent
    {
        return Err(Refused::form_message(
            "preceding_sibling_id",
            "PRECEDING_CHANNEL_MUST_SHARE_PARENT",
            "Preceding channel must share the same parent as the moved channel.",
        ));
    }
    let index_of = |id: Snowflake| {
        remaining
            .iter()
            .position(|channel| snowflake(&channel["id"]) == Some(id))
    };
    let insert = match (preceding, desired_parent) {
        (Some(preceding), _) => {
            let preceding_id = snowflake(&preceding["id"]).unwrap_or_default();
            let at = index_of(preceding_id).ok_or_else(|| {
                Refused::form_message(
                    "preceding_sibling_id",
                    "PRECEDING_CHANNEL_NOT_IN_GUILD",
                    "Preceding channel isn't present in the community.",
                )
            })?;
            if preceding["type"].as_u64() == Some(GUILD_CATEGORY) {
                // After the category and its channels.
                let mut end = at + 1;
                while remaining
                    .get(end)
                    .is_some_and(|channel| snowflake(&channel["parent_id"]) == Some(preceding_id))
                {
                    end += 1;
                }
                end
            } else {
                at + 1
            }
        }
        (None, Some(parent)) => {
            index_of(parent).ok_or_else(|| {
                Refused::form_message(
                    "parent_id",
                    "PARENT_CHANNEL_NOT_IN_GUILD",
                    "Parent channel isn't present in the community.",
                )
            })? + 1
        }
        (None, None) => 0,
    };
    let mut final_order = remaining;
    let tail = final_order.split_off(insert);
    final_order.extend(moved);
    final_order.extend(tail);
    let unchanged = final_order
        .iter()
        .zip(&ordered)
        .all(|(a, b)| a["id"] == b["id"])
        && current_parent == desired_parent;
    if unchanged {
        return Ok(None);
    }
    Ok(Some((final_order, desired_parent)))
}

impl World {
    /// Whether the guild's administration is simulated (a `READY` guild with properties).
    pub(crate) fn administers(&self, guild: Snowflake) -> bool {
        self.lock().admin.guilds.contains_key(&guild)
    }

    /// Records an accepted administration request.
    pub(crate) fn record_admin(&self, request: RecordedRequest) {
        self.lock().admin.recorded.push(request);
    }

    /// Every administration request accepted so far.
    pub(crate) fn recorded_admin(&self) -> Vec<RecordedRequest> {
        self.lock().admin.recorded.clone()
    }

    /// The channels of a guild as they are now, `READY`'s and created ones.
    pub(crate) fn admin_channels(&self, mutable: &Mutable, guild: Snowflake) -> Vec<Value> {
        let mut channels = mutable
            .admin
            .guilds
            .get(&guild)
            .map(|admin| admin.channels.clone())
            .unwrap_or_default();
        channels.extend(self.created_channels_of(mutable, guild));
        channels
    }

    /// Replaces a stored channel (of `READY` or created) with `channel`.
    fn store_channel(mutable: &mut Mutable, guild: Snowflake, channel: &Value) {
        let id = snowflake(&channel["id"]);
        if let Some(admin) = mutable.admin.guilds.get_mut(&guild)
            && let Some(slot) = admin
                .channels
                .iter_mut()
                .find(|known| snowflake(&known["id"]) == id)
        {
            *slot = channel.clone();
            return;
        }
        if let Some(slot) = mutable
            .created_channels
            .iter_mut()
            .find(|known| snowflake(&known["id"]) == id)
        {
            *slot = channel.clone();
        }
    }

    /// A guild channel, its guild and the guild's permission view; `UNKNOWN_CHANNEL` for one
    /// that is not (or no longer) there.
    fn admin_channel(
        &self,
        mutable: &Mutable,
        channel: Snowflake,
    ) -> Result<(Snowflake, Value, Value), Refused> {
        let guild = self
            .guild_of_in(mutable, channel)
            .flatten()
            .ok_or_else(unknown_channel)?;
        let view = self
            .admin_guild(mutable, guild)
            .map_err(|_| unknown_channel())?;
        let found = self
            .admin_channels(mutable, guild)
            .into_iter()
            .find(|known| snowflake(&known["id"]) == Some(channel))
            .ok_or_else(unknown_channel)?;
        Ok((guild, view, found))
    }

    /// `PATCH /channels/{id}` for a guild channel or category (`editChannel`).
    #[expect(
        clippy::too_many_lines,
        reason = "the fields in the server's order, each with its own rule"
    )]
    pub(crate) fn update_guild_channel(
        &self,
        channel_id: Snowflake,
        body: &Value,
    ) -> Result<Value, Refused> {
        let fields = object(body)?;
        let mut mutable = self.lock();
        let (guild, view, current) = self.admin_channel(&mutable, channel_id)?;
        let mine = channel_permissions(&view, &current, self.me_id);
        if !mine.contains(Permissions::VIEW_CHANNEL) {
            return Err(missing_access());
        }
        if !mine.contains(Permissions::MANAGE_CHANNELS) {
            return Err(missing_permissions());
        }
        let kind = current["type"].as_u64().unwrap_or(GUILD_TEXT);
        let features = &view["properties"]["features"];
        let mut channel = current.clone();
        channel["guild_id"] = json!(guild.to_string());

        if let Some(value) = fields.get("type")
            && matches!(kind, GUILD_TEXT | GUILD_ANNOUNCEMENT)
        {
            // `ChannelTypeConversionField`: text ↔ announcement only.
            let next = value
                .as_u64()
                .filter(|next| matches!(*next, GUILD_TEXT | GUILD_ANNOUNCEMENT))
                .ok_or_else(|| invalid_format("type"))?;
            channel["type"] = json!(next);
        }
        if let Some(value) = fields.get("name")
            && !value.is_null()
        {
            // `ChannelNameType` for a text-named channel unless the guild has flexible names;
            // `GeneralChannelNameType` (as a category's) otherwise.
            let flexible = features.as_array().into_iter().flatten().any(|feature| {
                feature.as_str() == Some(guild_features::TEXT_CHANNEL_FLEXIBLE_NAMES)
            });
            let as_kind = if flexible { GUILD_CATEGORY } else { kind };
            channel["name"] = json!(crate::guild_channels::channel_name(as_kind, value)?);
        }
        if let Some(value) = fields.get("topic") {
            // A forum's guidelines take `FORUM_TOPIC_MAX_LENGTH`.
            let max = if matches!(kind, GUILD_FORUM | GUILD_MEDIA) {
                FORUM_TOPIC_MAX
            } else {
                TOPIC_MAX
            };
            channel["topic"] = match value {
                Value::Null => Value::Null,
                Value::String(topic) => {
                    let topic = topic.trim();
                    let length = topic.chars().count();
                    if length == 0 || length > max {
                        return Err(Refused::form_message(
                            "topic",
                            "STRING_LENGTH_INVALID",
                            &format!("String length must be between 1 and {max} characters."),
                        ));
                    }
                    json!(topic)
                }
                _ => return Err(invalid_format("topic")),
            };
        }
        if let Some(value) = fields.get("url")
            && kind == GUILD_LINK
        {
            channel["url"] = match value {
                Value::Null => Value::Null,
                Value::String(url)
                    if url.chars().count() <= URL_MAX
                        && (url.starts_with("https://") || url.starts_with("http://")) =>
                {
                    json!(url)
                }
                _ => {
                    return Err(Refused::form_message(
                        "url",
                        "URL_INVALID",
                        "Must be a valid URL.",
                    ));
                }
            };
        }
        let nullable_int = |key: &'static str, range: std::ops::RangeInclusive<i64>| {
            fields
                .get(key)
                .map(|value| match value {
                    Value::Null => Ok(None),
                    value => int_in(key, value, range).map(Some),
                })
                .transpose()
        };
        if let Some(rate) = nullable_int("rate_limit_per_user", 0..=RATE_LIMIT_MAX)?
            && kind != GUILD_CATEGORY
            && kind != GUILD_LINK
        {
            channel["rate_limit_per_user"] = json!(rate);
        }
        let bitrate = nullable_int("bitrate", BITRATE_MIN..=BITRATE_MAX)?;
        let user_limit = nullable_int("user_limit", 0..=99)?;
        let connection_limit = nullable_int("voice_connection_limit", 1..=100)?;
        if kind == GUILD_VOICE {
            if let Some(bitrate) = bitrate {
                channel["bitrate"] =
                    json!(bitrate.map(|bitrate| bitrate.min(max_bitrate(features))));
            }
            if let Some(limit) = user_limit {
                channel["user_limit"] = json!(limit);
            }
            if let Some(limit) = connection_limit {
                channel["voice_connection_limit"] = json!(limit);
            }
            if let Some(region) = fields.get("rtc_region") {
                if !mine.contains(Permissions::UPDATE_RTC_REGION) {
                    return Err(missing_permissions());
                }
                match region {
                    Value::Null => channel["rtc_region"] = Value::Null,
                    Value::String(region) => {
                        let known = self
                            .rtc_regions
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|known| known["id"].as_str() == Some(region));
                        if !known {
                            return Err(Refused::form_message(
                                "rtc_region",
                                "INVALID_RTC_REGION",
                                &format!("Invalid RTC region: {region}."),
                            ));
                        }
                        channel["rtc_region"] = json!(region);
                    }
                    _ => return Err(invalid_format("rtc_region")),
                }
            }
        }
        let previous_overwrites = current["permission_overwrites"].clone();
        let mut overwrites_changed = false;
        if let Some(value) = fields.get("permission_overwrites") {
            let next = overwrites_value(value)?;
            if !mine.contains(Permissions::MANAGE_ROLES) {
                return Err(missing_permissions());
            }
            if !permissions::is_owner(&view, self.me_id) {
                let before = previous_overwrites
                    .as_array()
                    .map_or(&[][..], Vec::as_slice);
                let targets: HashSet<Snowflake> = before
                    .iter()
                    .chain(&next)
                    .filter_map(|overwrite| snowflake(&overwrite["id"]))
                    .collect();
                for target in targets {
                    let granted =
                        granted_bits(overwrite_of(before, target), overwrite_of(&next, target));
                    if !(granted & !mine).is_empty() {
                        return Err(missing_permissions());
                    }
                }
            }
            channel["permission_overwrites"] = Value::Array(next);
            overwrites_changed = true;
        }
        if let Some(value) = fields.get("parent_id") {
            let parent = nullable_snowflake("parent_id", value)?;
            if let Some(parent) = parent {
                if kind == GUILD_CATEGORY {
                    return Err(Refused::form_message(
                        "parent_id",
                        "CATEGORIES_CANNOT_HAVE_PARENTS",
                        "Categories can't have parents.",
                    ));
                }
                let channels = self.admin_channels(&mutable, guild);
                let category = channels
                    .iter()
                    .find(|known| snowflake(&known["id"]) == Some(parent))
                    .ok_or_else(|| {
                        Refused::form_message(
                            "parent_id",
                            "INVALID_PARENT_CHANNEL",
                            "Invalid parent channel.",
                        )
                    })?;
                if category["type"].as_u64() != Some(GUILD_CATEGORY) {
                    return Err(Refused::form_message(
                        "parent_id",
                        "PARENT_MUST_BE_CATEGORY",
                        "Parent must be a category.",
                    ));
                }
                if Some(parent) != snowflake(&current["parent_id"]) {
                    check_category_capacity(&channels, parent)?;
                }
            }
            channel["parent_id"] = json!(parent.map(|parent| parent.to_string()));
        }

        safety_fields(fields, &mut channel)?;
        if self.message_retention
            && matches!(
                kind,
                GUILD_TEXT | GUILD_ANNOUNCEMENT | GUILD_VOICE | GUILD_FORUM | GUILD_MEDIA
            )
            && let Some(value) = fields.get(crate::message_retention::FIELD)
        {
            // #1589: `null` the community's, 0 off, else one of the choices.
            channel[crate::message_retention::FIELD] =
                crate::message_retention::channel_value(value)?;
        }
        if self.message_retention
            && crate::message_retention::has_messages(kind)
            && let Some(fields) = channel.as_object_mut()
        {
            fields
                .entry(crate::message_retention::FIELD)
                .or_insert(Value::Null);
        }
        if matches!(
            kind,
            GUILD_TEXT | GUILD_ANNOUNCEMENT | GUILD_FORUM | GUILD_MEDIA
        ) {
            thread_parent_fields(&mut channel, &nullable_int)?;
        }
        if matches!(kind, GUILD_FORUM | GUILD_MEDIA) {
            forum_fields(fields, kind, &mut channel)?;
        }

        Self::store_channel(&mut mutable, guild, &channel);
        // `propagatePermissionsToSyncedChildren`: a category's channels that had its old
        // overrides get the new ones.
        let mut synced = Vec::new();
        if kind == GUILD_CATEGORY && overwrites_changed {
            for mut child in self.admin_channels(&mutable, guild) {
                if snowflake(&child["parent_id"]) == Some(channel_id)
                    && same_overwrites(&child["permission_overwrites"], &previous_overwrites)
                {
                    child["permission_overwrites"] = channel["permission_overwrites"].clone();
                    child["guild_id"] = json!(guild.to_string());
                    Self::store_channel(&mut mutable, guild, &child);
                    synced.push(child);
                }
            }
        }
        drop(mutable);
        self.administration_changed(guild);
        self.dispatch("CHANNEL_UPDATE", channel.clone());
        for child in synced {
            self.dispatch("CHANNEL_UPDATE", child);
        }
        Ok(channel)
    }

    /// `PATCH /guilds/{guild}/channels` (`updateChannelPositionsByList`): 204.
    pub(crate) fn update_channel_positions(
        &self,
        guild: Snowflake,
        body: &Value,
    ) -> Result<(), Refused> {
        let moves = channel_moves(body)?;
        let mut mutable = self.lock();
        let view = self.admin_guild(&mutable, guild)?;
        if !permissions::guild_permissions(&view, self.me_id).contains(Permissions::MANAGE_CHANNELS)
        {
            return Err(missing_permissions());
        }
        let known = |channels: &[Value], id: Snowflake| {
            channels
                .iter()
                .any(|channel| snowflake(&channel["id"]) == Some(id))
        };
        let channels = self.admin_channels(&mutable, guild);
        for update in &moves {
            if !known(&channels, update.id) {
                return Err(Refused::form_message(
                    "id",
                    "CHANNEL_NOT_FOUND",
                    "Channel not found.",
                ));
            }
            if let Some(Some(parent)) = update.parent_id
                && !known(&channels, parent)
            {
                return Err(Refused::form_message(
                    "parent_id",
                    "INVALID_PARENT_CHANNEL",
                    "Invalid parent channel.",
                ));
            }
            if let Some(Some(preceding)) = update.preceding_sibling_id
                && !known(&channels, preceding)
            {
                return Err(Refused::form_message(
                    "preceding_sibling_id",
                    "INVALID_CHANNEL_ID",
                    &format!("Invalid channel ID: {preceding}."),
                ));
            }
        }
        let mut changed = false;
        for update in &moves {
            changed |= self.apply_channel_move(&mut mutable, guild, &view, update)?;
        }
        if !changed {
            return Ok(());
        }
        let channels: Vec<Value> = self
            .admin_channels(&mutable, guild)
            .into_iter()
            .map(|mut channel| {
                channel["guild_id"] = json!(guild.to_string());
                channel
            })
            .collect();
        drop(mutable);
        self.administration_changed(guild);
        self.dispatch("CHANNEL_UPDATE_BULK", json!({"channels": channels}));
        Ok(())
    }

    /// `applySinglePositionUpdate` then `executeChannelReorder`; whether anything moved.
    fn apply_channel_move(
        &self,
        mutable: &mut Mutable,
        guild: Snowflake,
        view: &Value,
        update: &ChannelMove,
    ) -> Result<bool, Refused> {
        let channels = self.admin_channels(mutable, guild);
        let find = |id: Snowflake| {
            channels
                .iter()
                .find(|channel| snowflake(&channel["id"]) == Some(id))
        };
        let target = find(update.id).ok_or_else(|| {
            Refused::form_message("id", "CHANNEL_NOT_FOUND", "Channel not found.")
        })?;
        let current_parent = snowflake(&target["parent_id"]);
        let desired_parent = update.parent_id.unwrap_or(current_parent);
        if let Some(parent) = desired_parent {
            let parent = find(parent).ok_or_else(|| {
                Refused::form_message(
                    "parent_id",
                    "INVALID_PARENT_CHANNEL",
                    "Invalid parent channel.",
                )
            })?;
            if parent["type"].as_u64() != Some(GUILD_CATEGORY) {
                return Err(Refused::form_message(
                    "parent_id",
                    "PARENT_MUST_BE_CATEGORY",
                    "Parent must be a category.",
                ));
            }
        }
        let kind = target["type"].as_u64().unwrap_or(GUILD_TEXT);
        if kind == GUILD_CATEGORY && desired_parent.is_some() {
            return Err(Refused::form_message(
                "parent_id",
                "CATEGORIES_CANNOT_HAVE_PARENTS",
                "Categories can't have parents.",
            ));
        }
        let preceding = match update.preceding_sibling_id {
            Some(preceding) => preceding,
            None => {
                // From `position` (or the end of the text channels) among the siblings.
                let ordered = sort_for_ordering(&channels);
                let block = move_block(&ordered, target);
                let siblings: Vec<&Value> = ordered
                    .iter()
                    .filter(|channel| snowflake(&channel["parent_id"]) == desired_parent)
                    .filter(|channel| {
                        snowflake(&channel["id"]).is_some_and(|id| !block.contains(&id))
                    })
                    .collect();
                let insert = match update.position {
                    Some(position) => usize::try_from(position)
                        .unwrap_or(usize::MAX)
                        .min(siblings.len()),
                    None if kind == GUILD_VOICE => siblings.len(),
                    None => siblings
                        .iter()
                        .position(|channel| channel["type"].as_u64() == Some(GUILD_VOICE))
                        .unwrap_or(siblings.len()),
                };
                insert
                    .checked_sub(1)
                    .and_then(|at| snowflake(&siblings[at]["id"]))
            }
        };
        let Some((final_order, parent)) =
            reorder_plan(&channels, update.id, Some(desired_parent), preceding)?
        else {
            return Ok(false);
        };
        if let Some(parent) = parent
            && Some(parent) != current_parent
        {
            check_category_capacity(&channels, parent)?;
        }
        check_voice_placement(&final_order, update.id, parent)?;
        for (index, channel) in final_order.iter().enumerate() {
            let mut channel = channel.clone();
            let position = i64::try_from(index).unwrap_or(i64::MAX - 1) + 1;
            channel["position"] = json!(position);
            if snowflake(&channel["id"]) == Some(update.id) {
                channel["parent_id"] = json!(parent.map(|parent| parent.to_string()));
            }
            Self::store_channel(mutable, guild, &channel);
        }
        if update.lock_permissions
            && let Some(parent) = parent
            && Some(parent) != current_parent
        {
            // `syncPermissionsWithParent`: the category's overrides replace the channel's.
            if !permissions::guild_permissions(view, self.me_id).contains(Permissions::MANAGE_ROLES)
            {
                return Err(missing_permissions());
            }
            let overwrites = find(parent)
                .map(|category| category["permission_overwrites"].clone())
                .unwrap_or_else(|| json!([]));
            if let Some(mut moved) = self
                .admin_channels(mutable, guild)
                .into_iter()
                .find(|channel| snowflake(&channel["id"]) == Some(update.id))
            {
                moved["permission_overwrites"] = overwrites;
                Self::store_channel(mutable, guild, &moved);
            }
        }
        Ok(true)
    }

    /// `DELETE /channels/{id}` for a guild channel or category: 204.
    pub(crate) fn delete_guild_channel(&self, channel_id: Snowflake) -> Result<(), Refused> {
        let mut mutable = self.lock();
        let (guild, view, channel) = self.admin_channel(&mutable, channel_id)?;
        let mine = channel_permissions(&view, &channel, self.me_id);
        if !mine.contains(Permissions::VIEW_CHANNEL) {
            return Err(missing_access());
        }
        if !mine.contains(Permissions::MANAGE_CHANNELS) {
            return Err(missing_permissions());
        }
        let mut orphans = Vec::new();
        if channel["type"].as_u64() == Some(GUILD_CATEGORY) {
            for mut child in self.admin_channels(&mutable, guild) {
                if snowflake(&child["parent_id"]) == Some(channel_id) {
                    child["parent_id"] = Value::Null;
                    child["guild_id"] = json!(guild.to_string());
                    Self::store_channel(&mut mutable, guild, &child);
                    orphans.push(child);
                }
            }
        }
        if let Some(admin) = mutable.admin.guilds.get_mut(&guild) {
            admin
                .channels
                .retain(|known| snowflake(&known["id"]) != Some(channel_id));
            admin.deleted_channels.insert(channel_id);
        }
        mutable
            .created_channels
            .retain(|known| snowflake(&known["id"]) != Some(channel_id));
        // Its invites go with it, without an event (`deleteChannel`).
        mutable
            .admin
            .invites
            .retain(|invite| snowflake(&invite["channel"]["id"]) != Some(channel_id));
        mutable.membership.forget_channel_invites(channel_id);
        drop(mutable);
        for orphan in orphans {
            self.dispatch("CHANNEL_UPDATE", orphan);
        }
        let mut deleted = channel;
        deleted["guild_id"] = json!(guild.to_string());
        self.dispatch("CHANNEL_DELETE", deleted);
        Ok(())
    }

    /// `GET /channels/{id}/follower-stats`: the channels following it and their guilds.
    pub(crate) fn follower_stats(&self, channel: Snowflake) -> Result<Value, Refused> {
        let mutable = self.lock();
        if self.guild_of_in(&mutable, channel).is_none() {
            return Err(unknown_channel());
        }
        let targets: Vec<Snowflake> = mutable
            .chat
            .follows
            .iter()
            .filter(|follow| follow.0 == channel)
            .map(|follow| follow.1)
            .collect();
        let guilds: HashSet<Option<Snowflake>> = targets
            .iter()
            .map(|target| self.guild_of_in(&mutable, *target).flatten())
            .collect();
        Ok(json!({"channel_count": targets.len(), "guild_count": guilds.len()}))
    }
}

/// `assertCategoryCapacity`: at most [`MAX_CHANNELS_PER_CATEGORY`] channels in a category.
fn check_category_capacity(channels: &[Value], category: Snowflake) -> Result<(), Refused> {
    let count = channels
        .iter()
        .filter(|channel| snowflake(&channel["parent_id"]) == Some(category))
        .count();
    if count >= MAX_CHANNELS_PER_CATEGORY {
        return Err(Refused::new(
            400,
            "MAX_CATEGORY_CHANNELS",
            &format!(
                "You've reached the maximum of {MAX_CHANNELS_PER_CATEGORY} category channels."
            ),
        ));
    }
    Ok(())
}

/// `validateChannelVoicePlacement` for the moved channel, in its new category: a
/// voice channel is not directly above a text channel, a text channel not directly below a
/// voice channel.
fn check_voice_placement(
    final_order: &[Value],
    moved: Snowflake,
    parent: Option<Snowflake>,
) -> Result<(), Refused> {
    let Some(parent) = parent else {
        return Ok(());
    };
    let siblings: Vec<&Value> = final_order
        .iter()
        .filter(|channel| {
            let id = snowflake(&channel["id"]);
            let channel_parent = if id == Some(moved) {
                Some(parent)
            } else {
                snowflake(&channel["parent_id"])
            };
            channel_parent == Some(parent)
        })
        .collect();
    let Some(at) = siblings
        .iter()
        .position(|channel| snowflake(&channel["id"]) == Some(moved))
    else {
        return Ok(());
    };
    let kind = |channel: &Value| channel["type"].as_u64().unwrap_or(GUILD_TEXT);
    let refused = || {
        Refused::form_message(
            "preceding_sibling_id",
            "VOICE_CHANNELS_CANNOT_BE_ABOVE_TEXT_CHANNELS",
            "Voice channels can't be positioned above text channels within the same category.",
        )
    };
    let moved_kind = kind(siblings[at]);
    if moved_kind == GUILD_VOICE {
        if siblings
            .get(at + 1)
            .is_some_and(|next| text_like(kind(next)))
        {
            return Err(refused());
        }
    } else if text_like(moved_kind)
        && at
            .checked_sub(1)
            .and_then(|before| siblings.get(before))
            .is_some_and(|previous| kind(previous) == GUILD_VOICE)
    {
        return Err(refused());
    }
    Ok(())
}

/// `updateFeatures` of `computeUpdatedFeatures`: `desired` is the whole list the client
/// wants; a feature it adds must be toggleable, one it leaves out is removed only if it is.
fn updated_features(current: &[String], desired: &[String]) -> Result<Vec<String>, Refused> {
    let mut next: Vec<String> = current.to_vec();
    for feature in desired {
        if current.contains(feature) || next.contains(feature) {
            continue;
        }
        if !TOGGLEABLE.contains(&feature.as_str()) {
            return Err(Refused::form_message(
                "features",
                "GUILD_FEATURE_NOT_TOGGLEABLE",
                "This feature cannot be toggled.",
            ));
        }
        next.push(feature.clone());
    }
    next.retain(|feature| desired.contains(feature) || !TOGGLEABLE.contains(&feature.as_str()));
    Ok(next)
}

/// The new position of every role after a reorder (`mergeManageableRoleOrder`, then
/// `reorderRolePositions`): the roles the user may move sorted into the slots they held,
/// by their requested (else current) position, then everything renumbered from the top;
/// @everyone stays 0.
fn reordered(
    guild: Snowflake,
    ranks: &[Rank],
    can_manage: &impl Fn(Rank) -> bool,
    explicit: &HashMap<Snowflake, i64>,
) -> Vec<(Snowflake, i64)> {
    let mut current: Vec<Rank> = ranks.iter().copied().filter(|r| r.id != guild).collect();
    current.sort_by(|a, b| Rank::order(*a, *b));
    let slots: Vec<usize> = (0..current.len())
        .filter(|index| can_manage(current[*index]))
        .collect();
    let mut manageable: Vec<(Rank, usize)> = slots
        .iter()
        .map(|index| (current[*index], *index))
        .collect();
    manageable.sort_by(|(a, a_index), (b, b_index)| {
        let a_position = explicit.get(&a.id).copied().unwrap_or(a.position);
        let b_position = explicit.get(&b.id).copied().unwrap_or(b.position);
        b_position.cmp(&a_position).then(a_index.cmp(b_index))
    });
    let mut target = current.clone();
    for (slot, (rank, _)) in slots.iter().zip(manageable) {
        target[*slot] = rank;
    }
    let top = i64::try_from(target.len()).unwrap_or(i64::MAX);
    let mut positions = vec![(guild, 0)];
    positions.extend(
        target
            .iter()
            .zip((1..=top).rev())
            .map(|(rank, position)| (rank.id, position)),
    );
    positions
}

/// Stores the new positions; the roles whose position changed, as they are now.
fn apply_positions(
    admin: &mut AdminState,
    guild: Snowflake,
    positions: &[(Snowflake, i64)],
) -> Vec<Value> {
    let Some(stored) = admin.guilds.get_mut(&guild) else {
        return Vec::new();
    };
    let mut changed = Vec::new();
    for role in &mut stored.roles {
        let Some(id) = snowflake(&role["id"]) else {
            continue;
        };
        let Some((_, position)) = positions.iter().find(|(known, _)| *known == id) else {
            continue;
        };
        if role["position"].as_i64() != Some(*position) {
            role["position"] = json!(position);
            changed.push(role.clone());
        }
    }
    changed
}

/// The day the dates in the invite fixtures are written for (the clock the screen tests
/// stand on).
const INVITE_FIXTURE_NOW: &str = "2026-11-15T12:00:00Z";

/// Moves `created_at` and `expires_at` of the scenario's invites by the time passed since
/// [`INVITE_FIXTURE_NOW`], so an invite is as old and as close to expiring on any day the
/// server starts as the fixture says for that day. With the dates as written, the invite
/// that expires on 19 November 2026 left the client's list from then on (#943).
fn rebase_invite_dates(invites: &mut [Value], now_ms: i64) {
    let Ok(written_for) = INVITE_FIXTURE_NOW.parse::<Timestamp>() else {
        return;
    };
    let shift = now_ms - written_for.unix_millis();
    for invite in invites {
        for key in ["created_at", "expires_at"] {
            let moved = invite[key]
                .as_str()
                .and_then(|text| text.parse::<Timestamp>().ok())
                .and_then(|at| Timestamp::from_unix_millis(at.unix_millis() + shift));
            if let Some(moved) = moved {
                invite[key] = json!(moved.to_string());
            }
        }
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|now| i64::try_from(now.as_millis()).ok())
        .unwrap_or(0)
}

// ---- forum and media channels (`ForumRequestSchemas.ts`, `ThreadParentSettings.ts`) -------

/// `ChannelContentWarningFields`: the 18+ setting and the content warning, on any guild
/// channel or category.
fn safety_fields(fields: &Map<String, Value>, channel: &mut Value) -> Result<(), Refused> {
    if let Some(value) = fields.get("nsfw_override") {
        if !matches!(value, Value::Null | Value::Bool(_)) {
            return Err(invalid_format("nsfw_override"));
        }
        channel["nsfw_override"] = value.clone();
    }
    if let Some(value) = fields.get("content_warning_level") {
        channel["content_warning_level"] = json!(int_in("content_warning_level", value, 0..=1)?);
    }
    if let Some(value) = fields.get("content_warning_text") {
        channel["content_warning_text"] = match value {
            Value::Null => Value::Null,
            Value::String(text) if text.chars().count() <= CONTENT_WARNING_TEXT_MAX => {
                json!(text)
            }
            _ => {
                return Err(Refused::form_message(
                    "content_warning_text",
                    "STRING_LENGTH_INVALID",
                    &format!(
                        "String length must be between 0 and {CONTENT_WARNING_TEXT_MAX} characters."
                    ),
                ));
            }
        };
    }
    Ok(())
}

/// `ThreadParentDefaultsRequestFields`: the auto-archive duration (one of the four) and the
/// slowmode copied onto new threads.
fn thread_parent_fields(
    channel: &mut Value,
    nullable_int: &dyn Fn(
        &'static str,
        std::ops::RangeInclusive<i64>,
    ) -> Result<Option<Option<i64>>, Refused>,
) -> Result<(), Refused> {
    if let Some(minutes) = nullable_int("default_auto_archive_duration", 60..=10_080)? {
        if minutes.is_some_and(|minutes| !AUTO_ARCHIVE_DURATIONS.contains(&minutes)) {
            return Err(invalid_format("default_auto_archive_duration"));
        }
        channel["default_auto_archive_duration"] = json!(minutes);
    }
    if let Some(seconds) = nullable_int("default_thread_rate_limit_per_user", 0..=RATE_LIMIT_MAX)? {
        channel["default_thread_rate_limit_per_user"] = json!(seconds.unwrap_or(0));
    }
    Ok(())
}

/// `ForumChannelRequestFields`: the default reaction, sort order, a forum's layout and the
/// flags a forum (`REQUIRE_TAG`) or media channel (and `HIDE_MEDIA_DOWNLOAD_OPTIONS`) may set.
fn forum_fields(
    fields: &Map<String, Value>,
    kind: u64,
    channel: &mut Value,
) -> Result<(), Refused> {
    if let Some(value) = fields.get("default_reaction_emoji") {
        channel["default_reaction_emoji"] = match value {
            Value::Null => Value::Null,
            Value::Object(_) => {
                let (emoji_id, emoji_name) = emoji_fields("default_reaction_emoji", value)?;
                if emoji_id.is_none() && emoji_name.is_none() {
                    Value::Null
                } else {
                    json!({
                        "emoji_id": emoji_id.map(|id| id.to_string()),
                        "emoji_name": emoji_name,
                    })
                }
            }
            _ => return Err(invalid_format("default_reaction_emoji")),
        };
    }
    if let Some(value) = fields.get("default_sort_order") {
        channel["default_sort_order"] = match value {
            Value::Null => Value::Null,
            value => json!(int_in("default_sort_order", value, 0..=1)?),
        };
    }
    if let Some(value) = fields.get("default_forum_layout")
        && kind == GUILD_FORUM
    {
        channel["default_forum_layout"] = match value {
            Value::Null => Value::Null,
            value => json!(int_in("default_forum_layout", value, 0..=2)?),
        };
    }
    if let Some(value) = fields.get("flags") {
        let wanted = u64::try_from(int_in("flags", value, 0..=i64::from(i32::MAX))?).unwrap_or(0);
        let settable = if kind == GUILD_MEDIA {
            REQUIRE_TAG | HIDE_MEDIA_DOWNLOAD_OPTIONS
        } else {
            REQUIRE_TAG
        };
        let current = channel["flags"].as_u64().unwrap_or(0);
        channel["flags"] = json!((current & !settable) | (wanted & settable));
    }
    Ok(())
}

/// A tag's or the default reaction's emoji fields (`SnowflakeType.nullish()`,
/// `createStringType(1, 64).nullish()`).
fn emoji_fields(
    path: &'static str,
    value: &Value,
) -> Result<(Option<Snowflake>, Option<String>), Refused> {
    let emoji_id = match value.get("emoji_id") {
        None => None,
        Some(id) => nullable_snowflake(path, id)?,
    };
    let emoji_name = match value.get("emoji_name") {
        None | Some(Value::Null) => None,
        Some(name) => Some(self::name(path, name, EMOJI_NAME_MAX)?),
    };
    Ok((emoji_id, emoji_name))
}

/// One edit of a forum's tags (`ForumTagEdit`, `applyForumTagEdit`).
pub(crate) enum ForumTagEdit<'a> {
    Create(&'a Value),
    Update(Snowflake, &'a Value),
    Delete(Snowflake),
}

/// A tag as `ForumTagRequest` has it, read from `body`.
fn forum_tag(id: Snowflake, body: &Value) -> Result<Value, Refused> {
    object(body)?;
    let name = name(
        "name",
        body.get("name").unwrap_or(&Value::Null),
        FORUM_TAG_NAME_MAX,
    )?;
    let moderated = match body.get("moderated") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(invalid_format("moderated")),
    };
    let (emoji_id, emoji_name) = emoji_fields("emoji_name", body)?;
    Ok(json!({
        "id": id.to_string(),
        "name": name,
        "moderated": moderated,
        "emoji_id": emoji_id.map(|id| id.to_string()),
        "emoji_name": if emoji_id.is_some() { None } else { emoji_name },
    }))
}

impl World {
    /// `POST /channels/{id}/tags`, `PUT|DELETE /channels/{id}/tags/{tag}`
    /// (`ChannelRequestService.editForumTags`): a forum or media channel, `MANAGE_CHANNELS`,
    /// at most 20 tags with distinct names; the forum as it is now, and `CHANNEL_UPDATE`.
    pub(crate) fn edit_forum_tags(
        &self,
        channel_id: Snowflake,
        edit: &ForumTagEdit<'_>,
    ) -> Result<Value, Refused> {
        let mut mutable = self.lock();
        let (guild, view, current) = self.admin_channel(&mutable, channel_id)?;
        let kind = current["type"].as_u64().unwrap_or(GUILD_TEXT);
        if !matches!(kind, GUILD_FORUM | GUILD_MEDIA) {
            return Err(Refused::new(
                400,
                "INVALID_CHANNEL_TYPE",
                "Invalid channel type.",
            ));
        }
        let mine = channel_permissions(&view, &current, self.me_id);
        if !mine.contains(Permissions::VIEW_CHANNEL) {
            return Err(missing_access());
        }
        if !mine.contains(Permissions::MANAGE_CHANNELS) {
            return Err(missing_permissions());
        }
        let mut tags: Vec<Value> = current["available_tags"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let unknown = || Refused::new(404, "UNKNOWN_FORUM_TAG", "Tag wasn't found.");
        let position = |tag_id: Snowflake| {
            tags.iter()
                .position(|tag| snowflake(&tag["id"]) == Some(tag_id))
        };
        match edit {
            ForumTagEdit::Create(body) => {
                let id = World::new_id(&mut mutable);
                tags.push(forum_tag(id, body)?);
            }
            ForumTagEdit::Update(tag_id, body) => {
                let index = position(*tag_id).ok_or_else(unknown)?;
                tags[index] = forum_tag(*tag_id, body)?;
            }
            ForumTagEdit::Delete(tag_id) => {
                let index = position(*tag_id).ok_or_else(unknown)?;
                tags.remove(index);
            }
        }
        if tags.len() > MAX_FORUM_TAGS {
            return Err(Refused::new(
                400,
                "MAX_FORUM_TAGS",
                &format!("This channel is at its tag limit of {MAX_FORUM_TAGS}."),
            ));
        }
        let mut names = HashSet::new();
        if !tags
            .iter()
            .all(|tag| names.insert(tag["name"].as_str().unwrap_or_default().to_owned()))
        {
            return Err(Refused::new(
                400,
                "FORUM_TAG_NAMES_MUST_BE_UNIQUE",
                "Tag names must be unique.",
            ));
        }
        let mut channel = current.clone();
        channel["guild_id"] = json!(guild.to_string());
        channel["available_tags"] = Value::Array(tags);
        Self::store_channel(&mut mutable, guild, &channel);
        drop(mutable);
        self.administration_changed(guild);
        self.dispatch("CHANNEL_UPDATE", channel.clone());
        Ok(channel)
    }
}

#[cfg(test)]
mod tests {
    /// #943: the scenario's invites keep their age and time left on any day.
    #[test]
    fn fixture_invites_are_rebased_on_the_day_the_server_starts() {
        let mut invites = vec![
            serde_json::json!({
                "code": "a",
                "created_at": "2026-11-12T08:00:00.000Z",
                "expires_at": "2026-11-19T08:00:00.000Z",
            }),
            serde_json::json!({ "code": "b", "created_at": "2026-11-01T00:00:00.000Z", "expires_at": null }),
        ];
        let later: fluxer_proto::Timestamp = "2027-03-01T12:00:00Z".parse().expect("time");
        super::rebase_invite_dates(&mut invites, later.unix_millis());
        let at = |value: &serde_json::Value| -> i64 {
            value
                .as_str()
                .expect("text")
                .parse::<fluxer_proto::Timestamp>()
                .expect("time")
                .unix_millis()
        };
        // Three days and twenty hours left, as on 15 November at noon.
        assert_eq!(
            at(&invites[0]["expires_at"]) - later.unix_millis(),
            (3 * 24 + 20) * 3_600_000
        );
        assert_eq!(
            later.unix_millis() - at(&invites[0]["created_at"]),
            (3 * 24 + 4) * 3_600_000
        );
        assert!(invites[1]["expires_at"].is_null());
    }

    use super::*;

    fn rank(id: u64, position: i64) -> Rank {
        Rank {
            id: Snowflake(id),
            position,
        }
    }

    /// `flaxative --devserver serveradmin` shows the other client's bulk events without a test
    /// triggering them: every step of the shipped scenario plays on a repeating timer.
    #[test]
    fn shipped_scenario_steps_play_on_a_timer() {
        #[derive(Deserialize)]
        struct File {
            serveradmin: ServerAdminConfig,
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/scenarios/serveradmin.toml");
        let file: File = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(file.serveradmin.steps.len(), 2);
        for step in &file.serveradmin.steps {
            assert!(step.after_ms.is_some(), "{:?} has no after_ms", step.name);
            assert!(step.every_ms.is_some(), "{:?} has no every_ms", step.name);
        }
    }

    #[test]
    fn features_rule() {
        let current = vec!["BANNER".to_owned(), "INVITES_DISABLED".to_owned()];
        // Leaving out a toggleable one removes it; a non-toggleable one stays.
        assert_eq!(
            updated_features(&current, &[]).unwrap(),
            vec!["BANNER".to_owned()]
        );
        // Adding a toggleable one works, a non-toggleable one is refused.
        assert_eq!(
            updated_features(&current, &["HIDE_OWNER_CROWN".to_owned()]).unwrap(),
            vec!["BANNER".to_owned(), "HIDE_OWNER_CROWN".to_owned()]
        );
        let refused = updated_features(&current, &["VANITY_URL".to_owned()]).unwrap_err();
        assert_eq!(
            refused.field,
            Some(("features", "GUILD_FEATURE_NOT_TOGGLEABLE"))
        );
    }

    #[test]
    fn reorder_keeps_unmanageable_roles_in_place() {
        // @everyone 100; A 3 (not manageable), B 2, C 1, D 1.
        let ranks = [
            rank(100, 0),
            rank(10, 3),
            rank(20, 2),
            rank(30, 1),
            rank(40, 1),
        ];
        let can = |r: Rank| r.id != Snowflake(10) && r.id != Snowflake(100);
        // Ask D above everything: it can only take the highest manageable slot.
        let explicit = HashMap::from([(Snowflake(40), 9)]);
        let positions = reordered(Snowflake(100), &ranks, &can, &explicit);
        assert_eq!(
            positions,
            vec![
                (Snowflake(100), 0),
                (Snowflake(10), 4),
                (Snowflake(40), 3),
                (Snowflake(20), 2),
                (Snowflake(30), 1),
            ]
        );
    }

    #[test]
    fn names_are_normalised_and_bounded() {
        assert_eq!(
            name("name", &json!("  Mods\u{200B} "), 100).unwrap(),
            "Mods"
        );
        assert_eq!(
            name("name", &json!(""), 100).unwrap_err().field,
            Some(("name", "INVALID_FORMAT"))
        );
        assert_eq!(
            name("name", &json!(" \u{200B}"), 100).unwrap_err().field,
            Some(("name", "STRING_LENGTH_INVALID"))
        );
    }

    #[test]
    fn images_hash_and_gates() {
        let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let icon = image("icon", &json!(png)).unwrap().unwrap();
        assert_eq!(icon.size, Some((1, 1)));
        assert!(!icon.animated);
        assert_eq!(icon.hash.len(), 16);
        assert!(image("icon", &Value::Null).unwrap().is_none());
        assert!(image("icon", &json!("data:text/plain;base64,aGk=")).is_err());
    }
}
