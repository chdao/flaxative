//! Member lists, as the real server serves them: `READY` and `GUILD_CREATE` carry only the
//! signed-in user's own member and no guild presences, and everyone else arrives in
//! `GUILD_MEMBER_LIST_UPDATE` once a session subscribes a channel's list with op 14.
//!
//! The members and presences come from the fixtures (`ready.json` and the scenario's
//! `GUILD_CREATE`s, which hold every member); [`Members::strip`] takes them out of what is
//! sent. The list is laid out as the fork's `guild_member_list_*.erl` lays it out: hoisted roles
//! by hoist position (highest first), then `online`, then `offline`; within a group by display
//! name without case, then by id. The `offline` group and its members are left out when it has
//! more than `[member_list] offline_threshold` members (1,000, the server's
//! `OFFLINE_RENDER_THRESHOLD`, `guild_member_list_read.erl` `group_visible`). Simplification:
//! every member of the guild is in the list of every channel (no permission check).
//!
//! The subscription follows the server's rules (#195; `guild_unified_subscriptions.erl`
//! `parse_ranges`, `guild_member_list.erl` `normalize_ranges`,
//! `guild_member_list_subscribe.erl` `subscribe_ranges`):
//!
//! - of the ranges received, the valid ones (`start <= end <= 100,000`, at most 100 rows) are
//!   kept, the first 10 of them; they are sorted, merged where they overlap or touch, and cut
//!   into spans of 100 rows ([`normalize`]);
//! - they replace the session's ranges for the list; none unsubscribes it, and a session holds
//!   one list;
//! - the answer is nothing when they equal the ranges held or each lies inside one of them,
//!   and otherwise the new ranges minus the ones held ([`to_sync`]);
//! - with `[member_list] coalesce_ms`, requests are coalesced as
//!   `guild_subscription_handler.erl` does: the leading one is handled at once and opens a
//!   window; a request arriving inside it is merged into the buffered one (the union, or the
//!   newer request when the union has more than 10 ranges; an empty one replaces it), and the
//!   window's end subscribes what was merged. The server's window is the guild's; here each
//!   session has its own. Off (`0`) by default, so every older scenario answers at once.
//!
//! Each change to a listed member resends every subscribed session its ranges, as
//! `guild_member_list_write:dispatch_user_change_to_subscribed_list` does; a member hidden
//! before and after (offline above the threshold) changes nothing (`sync_body_unchanged`).
//! Every op 14 member list request is recorded, ranges as received
//! ([`DevServer::member_list_requests`](crate::DevServer::member_list_requests)).
//!
//! `[members.generate]` grows a guild of `READY` with generated members ([`generate`]).
//!
//! A member's row carries the `cosmetics` key of what they wear (member cosmetics), as their
//! fixture member has it and as the cosmetics routes changed it since
//! ([`Members::set_cosmetics`]).
//!
//! With game activity on (`[activity] presence_activities`), the row of a member shown online
//! carries the `activities` of the member's fixture presence (or of the last timeline
//! `PRESENCE_UPDATE`), `[]` without one; an offline row stays today's, without the key
//! (`guild_member_list_connected.erl` 25-30). So that the `activity` scenario can show a
//! custom status beside a game, an online row then also carries the custom status of the same
//! presence, as the real server does; with game activity off it stays `null`, as before.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fluxer_proto::gateway::{
    LazyRequest, MEMBER_LIST_MAX_RANGES, MEMBER_LIST_RANGE_ROWS, MemberListRange,
};
use fluxer_proto::models::MemberCosmetics;
use fluxer_proto::{GuildMember, GuildReadyData, Presence, Role, Snowflake, UserStatus};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::time::Instant;

use crate::chat::snowflake;
use crate::presence::serve_fixture_presence;

/// Status changes waiting for a slow session.
const STATUS_BACKLOG: usize = 64;
/// The server's `OFFLINE_RENDER_THRESHOLD` (`guild_member_list_offline.erl`).
const OFFLINE_THRESHOLD: usize = 1000;
/// Ids of the members of `[members.generate]` (`+ 1`, `+ 2`, …).
const GENERATED_USER_BASE: u64 = 1_558_000_000_000_000_000;
/// The games of generated members, in turn.
const GENERATED_GAMES: [&str; 3] = ["Example Quest", "Example Racer", "Example Farm"];

/// `[members]` of a scenario.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MembersConfig {
    /// Grows a guild of `READY` (`[members.generate]`).
    #[serde(default)]
    pub(crate) generate: Option<GenerateMembers>,
}

/// `[members.generate]`: the guild gets members until it has `members` in all, the fixture's
/// included. Deterministic: generated member `n` (from 1) is `member{n:04}` with the id
/// `1558000000000000000 + n`, its display name `Member {n:04}` (odd `n`) or `member {n:04}`
/// (even `n`), so that the list's order is seen to ignore case.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GenerateMembers {
    guild_id: Snowflake,
    members: u32,
    /// Every `online_every`-th generated member is online (`0`: none).
    #[serde(default)]
    online_every: u32,
    /// Instead of `online_every`: this many generated members are online, spread evenly.
    #[serde(default)]
    online: Option<u32>,
    /// Of the online ones (counted from 1), every `status_every`-th has a custom status
    /// (`0`: none).
    #[serde(default)]
    status_every: u32,
    /// Of the online ones, every `game_every`-th plays a game (`0`: none); it reaches the
    /// lists only with `[activity] presence_activities`.
    #[serde(default)]
    game_every: u32,
    /// Hoisted roles given to generated online members (`[[members.generate.roles]]`).
    #[serde(default)]
    roles: Vec<GeneratedRole>,
}

/// `[[members.generate.roles]]`: of the online generated members, every `every`-th gets
/// `role`. A role the guild does not have is added to it, hoisted, when `name` is given.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GeneratedRole {
    role: Snowflake,
    every: u32,
    /// The name of a role the generator adds.
    #[serde(default)]
    name: Option<String>,
    /// The position of a role the generator adds (higher is listed first).
    #[serde(default)]
    position: i64,
}

/// `[member_list]` of a scenario.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MemberListConfig {
    /// The coalescing window of op 14 requests, in milliseconds; `0` (the default) handles
    /// each at once.
    #[serde(default)]
    pub(crate) coalesce_ms: u64,
    /// The `offline` group is left out above this many members.
    #[serde(default = "default_offline_threshold")]
    pub(crate) offline_threshold: usize,
}

impl Default for MemberListConfig {
    fn default() -> Self {
        Self {
            coalesce_ms: 0,
            offline_threshold: OFFLINE_THRESHOLD,
        }
    }
}

fn default_offline_threshold() -> usize {
    OFFLINE_THRESHOLD
}

/// `[members.generate]`: adds the generated members, their presences and the roles to add
/// to `READY` (before it is checked against the protocol types).
pub(crate) fn generate(config: &GenerateMembers, ready: &mut Value) -> Result<(), String> {
    let guild = ready["guilds"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|guild| snowflake(&guild["id"]) == Some(config.guild_id))
        .ok_or_else(|| format!("guild {} is not in READY", config.guild_id))?;
    let existing = guild["members"].as_array().map_or(0, Vec::len);
    for wanted in &config.roles {
        if wanted.every == 0 {
            return Err(format!("role {}: `every` is 0", wanted.role));
        }
        let known = guild["roles"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|role| snowflake(&role["id"]) == Some(wanted.role));
        match (known, &wanted.name) {
            (Some(role), _) if role["hoist"] == json!(true) => {}
            (Some(_), _) => return Err(format!("role {} is not hoisted", wanted.role)),
            (None, None) => {
                return Err(format!(
                    "role {} is not in guild {} and has no `name` to add it",
                    wanted.role, config.guild_id
                ));
            }
            (None, Some(name)) => {
                let role = json!({
                    "id": wanted.role.to_string(),
                    "name": name,
                    "color": 0,
                    "position": wanted.position,
                    "hoist_position": null,
                    "permissions": "0",
                    "hoist": true,
                    "mentionable": false,
                    "icon": null,
                    "unicode_emoji": null,
                });
                match guild["roles"].as_array_mut() {
                    Some(roles) => roles.push(role),
                    None => guild["roles"] = json!([role]),
                }
            }
        }
    }

    let wanted = usize::try_from(config.members).unwrap_or(usize::MAX);
    let count = wanted.saturating_sub(existing);
    let mut users = Vec::with_capacity(count);
    let mut members = Vec::with_capacity(count);
    let mut presences = Vec::new();
    let mut online_index: u32 = 0;
    for n in 1..=count {
        let number = u64::try_from(n).unwrap_or(u64::MAX);
        let id = Snowflake(GENERATED_USER_BASE.saturating_add(number));
        let shown = if n % 2 == 1 { "Member" } else { "member" };
        let user = json!({
            "id": id,
            "username": format!("member{n:04}"),
            "discriminator": "0000",
            "global_name": format!("{shown} {n:04}"),
            "avatar": null,
            "avatar_color": null,
            "bot": false,
            "system": false,
            "flags": 0,
        });
        let mut roles = Vec::new();
        if generated_online(config, count, n) {
            online_index += 1;
            let k = online_index;
            let every = |every: u32| every != 0 && k.is_multiple_of(every);
            roles.extend(
                config
                    .roles
                    .iter()
                    .filter(|role| every(role.every))
                    .map(|role| json!(role.role.to_string())),
            );
            let status = match k % 7 {
                0 => "idle",
                3 => "dnd",
                _ => "online",
            };
            let custom_status = if every(config.status_every) {
                json!({
                    "text": format!("status {n:04}"),
                    "expires_at": null,
                    "emoji_id": null,
                    "emoji_name": null,
                })
            } else {
                Value::Null
            };
            let mut presence = json!({
                "user": user,
                "status": status,
                "afk": false,
                "mobile": false,
                "custom_status": custom_status,
                "guild_id": config.guild_id,
            });
            if every(config.game_every) {
                let game = GENERATED_GAMES[usize::try_from(k).unwrap_or(0) % GENERATED_GAMES.len()];
                presence["activities"] = json!([{"type": 0, "name": game}]);
            }
            presences.push(presence);
        }
        members.push(json!({
            "user": user,
            "roles": roles,
            "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false,
            "deaf": false,
        }));
        users.push(user);
    }
    crate::cosmetics::join_guild(ready, config.guild_id, users, members, presences)
}

/// Whether generated member `n` (from 1) of `count` is online.
fn generated_online(config: &GenerateMembers, count: usize, n: usize) -> bool {
    match config.online {
        // Bresenham: `online` of `count`, spread evenly.
        Some(online) => {
            let online = usize::try_from(online).unwrap_or(usize::MAX).min(count);
            n.saturating_mul(online) / count.max(1) > (n - 1).saturating_mul(online) / count.max(1)
        }
        None => {
            config.online_every != 0
                && n.is_multiple_of(usize::try_from(config.online_every).unwrap_or(usize::MAX))
        }
    }
}

/// The ranges as the server parses them (`parse_ranges`): the valid ones, the first 10.
fn parse(ranges: &[MemberListRange]) -> Vec<MemberListRange> {
    ranges
        .iter()
        .copied()
        .filter(|range| range.is_valid())
        .take(MEMBER_LIST_MAX_RANGES)
        .collect()
}

/// `normalize_ranges`: the valid ranges, sorted, merged where they overlap or touch, and cut
/// into spans of at most 100 rows.
pub(crate) fn normalize(ranges: &[MemberListRange]) -> Vec<MemberListRange> {
    let mut valid: Vec<MemberListRange> = ranges
        .iter()
        .copied()
        .filter(|range| range.is_valid())
        .collect();
    valid.sort_unstable();
    let mut merged: Vec<MemberListRange> = Vec::with_capacity(valid.len());
    for range in valid {
        match merged.last_mut() {
            Some(last) if range.0 <= last.1.saturating_add(1) => last.1 = last.1.max(range.1),
            _ => merged.push(range),
        }
    }
    let mut split = Vec::with_capacity(merged.len());
    for MemberListRange(mut start, end) in merged {
        while end - start >= MEMBER_LIST_RANGE_ROWS {
            let chunk_end = start + MEMBER_LIST_RANGE_ROWS - 1;
            split.push(MemberListRange(start, chunk_end));
            start = chunk_end + 1;
        }
        split.push(MemberListRange(start, end));
    }
    split
}

/// What a subscription to `new` (normalised) is answered with when the session held `old`
/// (`compute_ranges_to_sync`): nothing when `new` equals `old` or each of its ranges lies
/// inside one of `old`; otherwise `new` minus `old`, or all of `new` when that is empty.
pub(crate) fn to_sync(new: &[MemberListRange], old: &[MemberListRange]) -> Vec<MemberListRange> {
    if new.is_empty() || new == old {
        return Vec::new();
    }
    let inside = |&MemberListRange(start, end): &MemberListRange| {
        old.iter()
            .any(|&MemberListRange(old_start, old_end)| old_start <= start && end <= old_end)
    };
    if !old.is_empty() && new.iter().all(inside) {
        return Vec::new();
    }
    let mut left = new.to_vec();
    for &MemberListRange(cut_start, cut_end) in old {
        left = left
            .into_iter()
            .flat_map(|MemberListRange(start, end)| {
                if end < cut_start || start > cut_end {
                    return vec![MemberListRange(start, end)];
                }
                let mut pieces = Vec::new();
                if start < cut_start {
                    pieces.push(MemberListRange(start, cut_start - 1));
                }
                if end > cut_end {
                    pieces.push(MemberListRange(cut_end + 1, end));
                }
                pieces
            })
            .collect();
    }
    let delta = normalize(&left);
    if delta.is_empty() {
        new.to_vec()
    } else {
        delta
    }
}

/// The ranges a coalesced request leaves buffered (`merge_lazy_subscribe_ranges`): the union,
/// or, past 10 ranges, the first 10 of the newer request's.
fn merge_buffered(existing: &[MemberListRange], newer: &[MemberListRange]) -> Vec<MemberListRange> {
    let union = normalize(&[existing, newer].concat());
    if union.len() > MEMBER_LIST_MAX_RANGES {
        normalize(newer)
            .into_iter()
            .take(MEMBER_LIST_MAX_RANGES)
            .collect()
    } else {
        union
    }
}

/// Every op 14 member list request the server received, oldest first: guild, channel and the
/// ranges as received.
#[derive(Clone, Debug, Default)]
pub(crate) struct MemberListRequests {
    seen: Arc<Mutex<Vec<MemberListRequest>>>,
}

/// One member list request: guild, channel and the ranges as received.
pub(crate) type MemberListRequest = (Snowflake, Snowflake, Vec<MemberListRange>);

impl MemberListRequests {
    /// Records the member list channels of `request`.
    pub(crate) fn record(&self, request: &LazyRequest) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        for (guild, subscription) in &request.subscriptions {
            for (channel, ranges) in subscription.member_list_channels.iter().flatten() {
                seen.push((*guild, *channel, ranges.clone()));
            }
        }
    }

    /// Every request so far.
    pub(crate) fn all(&self) -> Vec<MemberListRequest> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Every guild's members and roles, and everyone's presence when a session starts.
#[derive(Debug, Default)]
pub(crate) struct Members {
    guilds: HashMap<Snowflake, GuildMembers>,
    /// Status per user at the start of a session; offline users are absent.
    presences: HashMap<Snowflake, UserStatus>,
    /// The presences of each timeline `GUILD_CREATE`, which take effect when it is played.
    created: HashMap<Snowflake, Vec<Presence>>,
    /// The signed-in user: online while a session is up.
    me: Snowflake,
    /// Rows carry `activities` (game activity on).
    publish_activities: bool,
    /// The custom status and `activities` of the fixtures' presences, by user, as served.
    extras: HashMap<Snowflake, RowExtras>,
    /// Those of each timeline `GUILD_CREATE`, which take effect when it is played.
    created_extras: HashMap<Snowflake, Vec<(Snowflake, RowExtras)>>,
    /// What members wear since a change while the server runs (member cosmetics), by guild
    /// and user: `None` for nothing. Members not here wear what their fixture says.
    cosmetics: Mutex<HashMap<(Snowflake, Snowflake), Option<MemberCosmetics>>>,
    /// The roles of the guilds the administration routes changed, and their members' roles,
    /// as they are now (#723): the lists group and show members by these.
    administered: Mutex<HashMap<Snowflake, AdministeredRoles>>,
    /// The `offline` group is left out above this many members.
    offline_threshold: usize,
    /// The coalescing window of op 14 requests (zero: none).
    coalesce: Duration,
}

/// A guild's roles and its members' roles as the administration state has them.
#[derive(Debug, Default)]
struct AdministeredRoles {
    roles: Vec<Role>,
    members: HashMap<Snowflake, Vec<Snowflake>>,
}

/// What a member row shows of a presence beyond its status.
#[derive(Clone, Debug, Default)]
struct RowExtras {
    custom_status: Value,
    /// With game activity on.
    activities: Option<Value>,
}

#[derive(Debug, Default)]
struct GuildMembers {
    roles: Vec<Role>,
    /// With their full users.
    members: Vec<GuildMember>,
}

impl Members {
    pub(crate) fn new(me: Snowflake, publish_activities: bool, list: &MemberListConfig) -> Self {
        Self {
            me,
            publish_activities,
            offline_threshold: list.offline_threshold,
            coalesce: Duration::from_millis(list.coalesce_ms),
            ..Self::default()
        }
    }

    /// Records the custom statuses and `activities` of raw fixture presences (of `READY`, of
    /// a guild), as this server serves them.
    pub(crate) fn fixture_extras(&mut self, presences: &Value) {
        let served = served_extras(presences, self.publish_activities);
        self.extras.extend(served);
    }

    /// Records those of a timeline `GUILD_CREATE`'s raw presences; they count from when it is
    /// played.
    pub(crate) fn created_extras(&mut self, guild: Snowflake, presences: &Value) {
        let served = served_extras(presences, self.publish_activities);
        self.created_extras.insert(guild, served);
    }

    /// Records a guild of `READY` (its users resolved): its members and presences.
    pub(crate) fn ready_guild(&mut self, guild: &GuildReadyData) {
        self.guild(guild);
        self.presences(&guild.presences);
    }

    /// Records the guild of a timeline `GUILD_CREATE`; its presences count from when it is
    /// played ([`SessionLists::guild_create`]).
    pub(crate) fn created_guild(&mut self, guild: &GuildReadyData) {
        self.guild(guild);
        self.created.insert(guild.id, guild.presences.clone());
    }

    fn guild(&mut self, guild: &GuildReadyData) {
        if guild.properties.is_none() {
            return;
        }
        let entry = self.guilds.entry(guild.id).or_default();
        entry.roles.clone_from(&guild.roles);
        for member in &guild.members {
            entry
                .members
                .retain(|known| known.user.id() != member.user.id());
            entry.members.push(member.clone());
        }
    }

    /// `user` wears `cosmetics` in `guild` from now on (`None`: nothing): the rows of every
    /// later member list say so.
    pub(crate) fn set_cosmetics(
        &self,
        guild: Snowflake,
        user: Snowflake,
        cosmetics: Option<MemberCosmetics>,
    ) {
        self.cosmetics
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((guild, user), cosmetics);
    }

    /// The guilds whose members are known, in id order: the first persona's.
    pub(crate) fn guild_ids(&self) -> Vec<Snowflake> {
        let mut ids: Vec<Snowflake> = self.guilds.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// The administration routes changed `guild` (#723): from now on its lists read the
    /// roles of `view` (`AdminState::view`) and each member's roles there. A role or member
    /// that does not read as one is left out; members not in `view` keep their fixture roles.
    pub(crate) fn set_administered(&self, guild: Snowflake, view: &Value) {
        let roles = view["roles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|role| serde_json::from_value::<Role>(role.clone()).ok())
            .collect();
        let members = view["members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|member| {
                let user = crate::chat::snowflake(&member["user"]["id"])?;
                let roles = member["roles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(crate::chat::snowflake)
                    .collect();
                Some((user, roles))
            })
            .collect();
        self.administered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(guild, AdministeredRoles { roles, members });
    }

    /// `user`'s member of `guild`, with the full user.
    pub(crate) fn member(&self, guild: Snowflake, user: Snowflake) -> Option<&GuildMember> {
        self.guilds
            .get(&guild)?
            .members
            .iter()
            .find(|member| member.user.id() == user)
    }

    /// Records presences (of `READY`, of a guild).
    pub(crate) fn presences(&mut self, presences: &[Presence]) {
        for presence in presences {
            if is_online(&presence.status) {
                self.presences
                    .insert(presence.user.id(), presence.status.clone());
            } else {
                self.presences.remove(&presence.user.id());
            }
        }
    }

    /// A `READY` guild or a `GUILD_CREATE` as the real server sends it: the members reduced
    /// to the signed-in user's own, no presences. (The members of the voice states stay in
    /// those.)
    pub(crate) fn strip(&self, guild: &mut Value) {
        let me = json!(self.me.to_string());
        if let Some(members) = guild.get_mut("members").and_then(Value::as_array_mut) {
            members.retain(|member| member["user"]["id"] == me);
        }
        if guild.get("presences").is_some() {
            guild["presences"] = json!([]);
        }
    }

    /// The presences a new session starts from.
    pub(crate) fn session(&self) -> SessionLists {
        let mut presences = self.presences.clone();
        presences.insert(self.me, UserStatus::Online);
        SessionLists {
            presences,
            extras: self.extras.clone(),
            subscribed: None,
            coalesce: self.coalesce,
            window: None,
        }
    }

    /// `d` of the `GUILD_MEMBER_LIST_UPDATE` for these ranges of `channel`'s list in `guild`;
    /// `None` for a guild the server does not know.
    fn update(
        &self,
        guild_id: Snowflake,
        channel: Snowflake,
        ranges: &[MemberListRange],
        presences: &HashMap<Snowflake, UserStatus>,
        extras: &HashMap<Snowflake, RowExtras>,
    ) -> Option<Value> {
        let fixture = self.guilds.get(&guild_id)?;
        let administered = self
            .administered
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let owned;
        let guild = match administered.get(&guild_id) {
            Some(now) => {
                owned = GuildMembers {
                    roles: now.roles.clone(),
                    members: fixture
                        .members
                        .iter()
                        .map(|member| {
                            let mut member = member.clone();
                            if let Some(roles) = now.members.get(&member.user.id()) {
                                member.roles.clone_from(roles);
                            }
                            member
                        })
                        .collect(),
                };
                &owned
            }
            None => fixture,
        };
        drop(administered);
        let status = |member: &GuildMember| {
            presences
                .get(&member.user.id())
                .cloned()
                .unwrap_or(UserStatus::Offline)
        };

        let mut hoisted: Vec<&Role> = guild
            .roles
            .iter()
            .filter(|role| role.hoist && role.id != guild_id)
            .collect();
        hoisted.sort_by_key(|role| {
            (
                Reverse(role.hoist_position.unwrap_or(role.position)),
                role.id,
            )
        });
        let mut buckets: Vec<(String, Vec<&GuildMember>)> = hoisted
            .iter()
            .map(|role| (role.id.to_string(), Vec::new()))
            .chain([
                ("online".to_owned(), Vec::new()),
                ("offline".to_owned(), Vec::new()),
            ])
            .collect();
        let online_bucket = hoisted.len();
        for member in &guild.members {
            let bucket = if !is_online(&status(member)) {
                online_bucket + 1
            } else {
                hoisted
                    .iter()
                    .position(|role| member.roles.contains(&role.id))
                    .unwrap_or(online_bucket)
            };
            buckets[bucket].1.push(member);
        }
        // Above the threshold the server leaves the offline members out.
        if buckets[online_bucket + 1].1.len() > self.offline_threshold {
            buckets[online_bucket + 1].1.clear();
        }

        // The rows, in order; only those inside the ranges are written out.
        let mut groups = Vec::new();
        let mut rows: Vec<Result<Value, &GuildMember>> = Vec::new();
        for (id, mut members) in buckets {
            if members.is_empty() {
                continue;
            }
            members.sort_by_cached_key(|member| {
                (display_name(member).to_lowercase(), member.user.id())
            });
            let group = json!({"id": id, "count": members.len()});
            groups.push(group.clone());
            rows.push(Ok(json!({"group": group})));
            rows.extend(members.into_iter().map(Err));
        }

        let worn = self
            .cosmetics
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let item = |row: &Result<Value, &GuildMember>| match row {
            Ok(group) => group.clone(),
            Err(member) => {
                let mut item = member_item(
                    member,
                    &status(member),
                    extras.get(&member.user.id()),
                    self.publish_activities,
                );
                if let (Some(now), Some(fields)) = (
                    worn.get(&(guild_id, member.user.id())),
                    item.as_object_mut(),
                ) {
                    match now {
                        Some(now) => {
                            fields.insert("cosmetics".to_owned(), json!(now));
                        }
                        None => {
                            fields.remove("cosmetics");
                        }
                    }
                }
                json!({ "member": item })
            }
        };

        let online = guild
            .members
            .iter()
            .filter(|member| is_online(&status(member)))
            .count();
        let ops: Vec<Value> = ranges
            .iter()
            .map(|&MemberListRange(start, end)| {
                let items: Vec<Value> = rows
                    .iter()
                    .skip(usize::try_from(start).unwrap_or(usize::MAX))
                    .take(usize::try_from(end.saturating_sub(start) + 1).unwrap_or(0))
                    .map(item)
                    .collect();
                json!({"op": "SYNC", "range": [start, end], "items": items})
            })
            .collect();
        Some(json!({
            "guild_id": guild_id.to_string(),
            "id": channel.to_string(),
            "channel_id": channel.to_string(),
            "member_count": guild.members.len(),
            "online_count": online,
            "groups": groups,
            "ops": ops,
        }))
    }

    /// Whether `user` has a row in `guild`'s list with these presences: online, or offline
    /// while the `offline` group is shown.
    fn listed(
        &self,
        guild: Snowflake,
        user: Snowflake,
        presences: &HashMap<Snowflake, UserStatus>,
    ) -> bool {
        let online = |user: Snowflake| presences.get(&user).is_some_and(is_online);
        if online(user) {
            return true;
        }
        let Some(guild) = self.guilds.get(&guild) else {
            return false;
        };
        guild
            .members
            .iter()
            .filter(|member| !online(member.user.id()))
            .count()
            <= self.offline_threshold
    }
}

/// What one gateway session subscribed to, and the presences it has seen change.
#[derive(Debug)]
pub(crate) struct SessionLists {
    presences: HashMap<Snowflake, UserStatus>,
    /// The members' custom statuses and `activities`, as served.
    extras: HashMap<Snowflake, RowExtras>,
    /// Guild, channel and ranges of the session's one member list.
    subscribed: Option<(Snowflake, Snowflake, Vec<MemberListRange>)>,
    /// The coalescing window of op 14 requests (zero: none).
    coalesce: Duration,
    /// The open coalescing window.
    window: Option<Window>,
}

/// A coalescing window: when it ends, and the requests buffered in it by channel, in the
/// order they last arrived (`lazy_subscribe_buffer`, `lazy_subscribe_order`).
#[derive(Debug)]
struct Window {
    ends: Instant,
    buffered: Vec<Buffered>,
}

/// A buffered request of a [`Window`].
#[derive(Debug)]
struct Buffered {
    guild: Snowflake,
    channel: Snowflake,
    ranges: Vec<MemberListRange>,
    /// Handled at once when it arrived (the leading request); skipped at the window's end
    /// unless another request merged into it.
    dispatched: bool,
}

impl SessionLists {
    /// Takes in an op 14 received at `now` and returns the `GUILD_MEMBER_LIST_UPDATE`s it is
    /// answered with at once.
    pub(crate) fn lazy_request(
        &mut self,
        members: &Members,
        request: &LazyRequest,
        now: Instant,
    ) -> Vec<Value> {
        let mut answers = Vec::new();
        for (guild_id, subscription) in &request.subscriptions {
            let Some(channels) = &subscription.member_list_channels else {
                continue;
            };
            for (channel, ranges) in channels {
                let ranges = parse(ranges);
                if self.coalesce.is_zero() {
                    answers.extend(self.subscribe(members, *guild_id, *channel, &ranges));
                    continue;
                }
                match &mut self.window {
                    None => {
                        answers.extend(self.subscribe(members, *guild_id, *channel, &ranges));
                        self.window = Some(Window {
                            ends: now + self.coalesce,
                            buffered: vec![Buffered {
                                guild: *guild_id,
                                channel: *channel,
                                ranges,
                                dispatched: true,
                            }],
                        });
                    }
                    Some(window) => {
                        let existing = window
                            .buffered
                            .iter()
                            .position(|buffered| buffered.channel == *channel)
                            .map(|at| window.buffered.remove(at));
                        let ranges = match existing {
                            Some(existing) if !existing.ranges.is_empty() && !ranges.is_empty() => {
                                merge_buffered(&existing.ranges, &ranges)
                            }
                            _ => ranges,
                        };
                        window.buffered.push(Buffered {
                            guild: *guild_id,
                            channel: *channel,
                            ranges,
                            dispatched: false,
                        });
                    }
                }
            }
        }
        answers
    }

    /// When the open coalescing window ends.
    pub(crate) fn window_ends(&self) -> Option<Instant> {
        self.window.as_ref().map(|window| window.ends)
    }

    /// Ends the coalescing window: subscribes what was merged in it and returns the answers.
    pub(crate) fn end_window(&mut self, members: &Members) -> Vec<Value> {
        let Some(window) = self.window.take() else {
            return Vec::new();
        };
        window
            .buffered
            .into_iter()
            .filter(|buffered| !buffered.dispatched)
            .filter_map(|buffered| {
                self.subscribe(members, buffered.guild, buffered.channel, &buffered.ranges)
            })
            .collect()
    }

    /// Subscribes `channel`'s list in `guild` to `ranges` (as parsed) and returns its answer.
    fn subscribe(
        &mut self,
        members: &Members,
        guild: Snowflake,
        channel: Snowflake,
        ranges: &[MemberListRange],
    ) -> Option<Value> {
        let ranges = normalize(ranges);
        let held = self
            .subscribed
            .as_ref()
            .filter(|(g, c, _)| *g == guild && *c == channel);
        if ranges.is_empty() {
            if held.is_some() {
                self.subscribed = None;
            }
            return None;
        }
        let new = to_sync(&ranges, held.map_or(&[][..], |(_, _, old)| old));
        self.subscribed = Some((guild, channel, ranges));
        if new.is_empty() {
            return None;
        }
        members.update(guild, channel, &new, &self.presences, &self.extras)
    }

    /// Takes in a timeline `GUILD_CREATE` the session was sent: the presences of the guild
    /// count from now on.
    pub(crate) fn guild_create(&mut self, members: &Members, guild: Snowflake) {
        for presence in members.created.get(&guild).into_iter().flatten() {
            self.set(presence);
        }
        for (user, extras) in members.created_extras.get(&guild).into_iter().flatten() {
            self.extras.insert(*user, extras.clone());
        }
    }

    /// Takes in a `PRESENCE_UPDATE` the session was sent (`raw` as sent) and returns the
    /// member list update it causes, when the user is in the subscribed list's guild.
    pub(crate) fn presence(
        &mut self,
        members: &Members,
        presence: &Presence,
        raw: &Value,
    ) -> Option<Value> {
        let extras = self.extras.entry(presence.user.id()).or_default();
        extras.custom_status = raw.get("custom_status").cloned().unwrap_or(Value::Null);
        extras.activities = raw.get("activities").cloned();
        self.status(members, presence.user.id(), &presence.status)
    }

    /// Takes in a member's new status and returns the member list update it causes, when the
    /// user is in the subscribed list's guild.
    pub(crate) fn status(
        &mut self,
        members: &Members,
        user: Snowflake,
        status: &UserStatus,
    ) -> Option<Value> {
        let listed_before = self
            .subscribed
            .as_ref()
            .is_some_and(|(guild, _, _)| members.listed(*guild, user, &self.presences));
        self.set_status(user, status);
        let (guild_id, channel, ranges) = self.subscribed.as_ref()?;
        let guild = members.guilds.get(guild_id)?;
        if !guild.members.iter().any(|member| member.user.id() == user) {
            return None;
        }
        // Hidden before and after (offline above the threshold): the list did not change.
        if !listed_before && !members.listed(*guild_id, user, &self.presences) {
            return None;
        }
        members.update(*guild_id, *channel, ranges, &self.presences, &self.extras)
    }
}

impl SessionLists {
    /// The member list update `user`'s changed row in `guild` causes ([`MemberRowChanges`]),
    /// when the session's subscribed list is that guild's and has them.
    pub(crate) fn member_changed(
        &self,
        members: &Members,
        guild: Snowflake,
        user: Snowflake,
    ) -> Option<Value> {
        let (guild_id, channel, ranges) = self.subscribed.as_ref()?;
        if *guild_id != guild {
            return None;
        }
        let listed = members.guilds.get(guild_id)?;
        if !listed.members.iter().any(|member| member.user.id() == user) {
            return None;
        }
        members.update(*guild_id, *channel, ranges, &self.presences, &self.extras)
    }

    /// Takes in the statuses the server holds now, without telling the client: a resumed
    /// session was not sent the member list updates of the time it was away (the real
    /// server does not replay them), but its next answer is built from the present.
    pub(crate) fn catch_up(&mut self, changed: &HashMap<Snowflake, UserStatus>) {
        for (user, status) in changed {
            self.set_status(*user, status);
        }
    }

    fn set(&mut self, presence: &Presence) {
        self.set_status(presence.user.id(), &presence.status);
    }

    fn set_status(&mut self, user: Snowflake, status: &UserStatus) {
        if is_online(status) {
            self.presences.insert(user, status.clone());
        } else {
            self.presences.remove(&user);
        }
    }
}

/// The members' statuses that changed while the server runs ([`GatewayControl`]
/// (crate::GatewayControl)): every session starts from them, and every connected session
/// is sent the member list update each change causes. A session whose connection is down
/// misses those updates for good, as on the real server, which does not replay
/// `GUILD_MEMBER_LIST_UPDATE` on a resume (`session_dispatch.erl`
/// `should_skip_replay_buffer`).
#[derive(Debug)]
pub(crate) struct MemberStatuses {
    changed: Mutex<HashMap<Snowflake, UserStatus>>,
    changes: broadcast::Sender<(Snowflake, UserStatus)>,
}

impl Default for MemberStatuses {
    fn default() -> Self {
        Self {
            changed: Mutex::new(HashMap::new()),
            changes: broadcast::channel(STATUS_BACKLOG).0,
        }
    }
}

impl MemberStatuses {
    /// `user` is now `status`.
    pub(crate) fn set(&self, user: Snowflake, status: UserStatus) {
        self.lock().insert(user, status.clone());
        // No receiver means no connected session: nobody to tell.
        let _ = self.changes.send((user, status));
    }

    /// Every status changed so far.
    pub(crate) fn changed(&self) -> HashMap<Snowflake, UserStatus> {
        self.lock().clone()
    }

    /// The changes from now on, for one connection.
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<(Snowflake, UserStatus)> {
        self.changes.subscribe()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Snowflake, UserStatus>> {
        self.changed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Members whose row changed while the server runs, by guild and user: what they wear
/// (member cosmetics). The real server follows every `GUILD_MEMBER_UPDATE` with the member
/// list update of each session subscribed to that guild's list
/// (`guild_dispatch_member_list.erl`); here only the cosmetics changes do, so that every older
/// scenario's sessions get the frames they got before.
#[derive(Debug)]
pub(crate) struct MemberRowChanges {
    changes: broadcast::Sender<(Snowflake, Snowflake)>,
}

impl Default for MemberRowChanges {
    fn default() -> Self {
        Self {
            changes: broadcast::channel(STATUS_BACKLOG).0,
        }
    }
}

impl MemberRowChanges {
    /// `user`'s row in `guild`'s lists changed.
    pub(crate) fn changed(&self, guild: Snowflake, user: Snowflake) {
        // No receiver means no connected session: nobody to tell.
        let _ = self.changes.send((guild, user));
    }

    /// The changes from now on, for one connection.
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<(Snowflake, Snowflake)> {
        self.changes.subscribe()
    }
}

fn is_online(status: &UserStatus) -> bool {
    !matches!(status, UserStatus::Offline | UserStatus::Invisible)
}

/// Nickname, else display name, else username (`get_member_display_name`).
fn display_name(member: &GuildMember) -> String {
    let user = member.user.full();
    [
        member.nick.as_deref(),
        user.and_then(|user| user.global_name.as_deref()),
        user.map(|user| user.username.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|name| !name.is_empty())
    .unwrap_or_default()
    .to_owned()
}

/// The custom statuses and `activities` of raw presences as served, by user.
fn served_extras(presences: &Value, publish_activities: bool) -> Vec<(Snowflake, RowExtras)> {
    presences
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|presence| {
            let user = presence["user"]["id"].as_str()?.parse().ok()?;
            let mut presence = presence.clone();
            serve_fixture_presence(&mut presence, publish_activities);
            let extras = RowExtras {
                custom_status: presence["custom_status"].take(),
                activities: presence.get_mut("activities").map(Value::take),
            };
            Some((user, extras))
        })
        .collect()
}

/// A member row: the member with its full user and its presence, which for someone offline
/// is the server's default presence without a user. With game activity on, an online row has
/// `activities` (`[]` for none).
fn member_item(
    member: &GuildMember,
    status: &UserStatus,
    extras: Option<&RowExtras>,
    publish_activities: bool,
) -> Value {
    let mut item = serde_json::to_value(member).unwrap_or(Value::Null);
    item["presence"] = if is_online(status) {
        let mut presence = json!({
            "user": member.user,
            "status": status,
            "mobile": false,
            "afk": false,
            "custom_status": null,
        });
        if publish_activities {
            presence["custom_status"] =
                extras.map_or(Value::Null, |extras| extras.custom_status.clone());
            presence["activities"] = extras
                .and_then(|extras| extras.activities.clone())
                .unwrap_or_else(|| json!([]));
        }
        presence
    } else {
        json!({"status": "offline", "mobile": false, "afk": false})
    };
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(start: u64, end: u64) -> MemberListRange {
        MemberListRange(start, end)
    }

    #[test]
    fn normalize_merges_touching_ranges_and_cuts_them_into_hundreds() {
        assert_eq!(
            normalize(&[r(100, 199), r(0, 99), r(250, 260), r(0, 100), r(5, 2)]),
            [r(0, 99), r(100, 199), r(250, 260)]
        );
        assert_eq!(
            normalize(&[r(50, 149), r(100, 199)]),
            [r(50, 149), r(150, 199)]
        );
        assert_eq!(normalize(&[r(0, 250), r(99_950, 100_049)]), []);
        assert_eq!(normalize(&[r(99_900, 100_000)]), []);
        assert_eq!(normalize(&[r(99_901, 100_000)]), [r(99_901, 100_000)]);
    }

    #[test]
    fn to_sync_follows_the_server() {
        let held = [r(0, 99), r(2000, 2099)];
        assert_eq!(to_sync(&held, &held), []);
        assert_eq!(to_sync(&[r(0, 99)], &held), [], "a subset");
        assert_eq!(to_sync(&[r(0, 99), r(100, 199)], &held), [r(100, 199)]);
        assert_eq!(to_sync(&[r(2050, 2149)], &held), [r(2100, 2149)]);
        assert_eq!(to_sync(&[r(0, 99)], &[]), [r(0, 99)], "nothing held");
        assert_eq!(to_sync(&[], &held), []);
    }

    #[test]
    fn a_buffered_union_past_ten_ranges_keeps_the_newer() {
        let page = |page: u64| r(page * 100, page * 100 + 99);
        let older: Vec<_> = (0..6).map(|p| page(p * 2)).collect();
        let newer: Vec<_> = (6..12).map(|p| page(p * 2)).collect();
        assert_eq!(merge_buffered(&older, &newer), newer);
        let close = [page(20)];
        assert_eq!(merge_buffered(&older, &close).len(), 7);
    }

    #[test]
    fn online_counts_are_spread_evenly() {
        let config = GenerateMembers {
            guild_id: Snowflake(1),
            members: 1500,
            online_every: 0,
            online: Some(594),
            status_every: 0,
            game_every: 0,
            roles: Vec::new(),
        };
        let online = (1..=1494)
            .filter(|&n| generated_online(&config, 1494, n))
            .count();
        assert_eq!(online, 594);
    }
}
