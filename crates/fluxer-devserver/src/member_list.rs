//! Member lists, as the real server serves them: `READY` and `GUILD_CREATE` carry only the
//! signed-in user's own member and no guild presences, and everyone else arrives in
//! `GUILD_MEMBER_LIST_UPDATE` once a session subscribes a channel's list with op 14.
//!
//! The members and presences come from the fixtures (`ready.json` and the scenario's
//! `GUILD_CREATE`s, which hold every member); [`Members::strip`] takes them out of what is
//! sent. The list is laid out as the fork's `guild_member_list_*.erl` lays it out: hoisted roles
//! by hoist position (highest first), then `online`, then `offline`; within a group by display
//! name without case, then by id. Simplifications: every member of the guild is in the list
//! of every channel (no permission check), and a range extension is answered with the new
//! ranges only, as the server does, but every change resends all of them.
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
use std::sync::{Mutex, PoisonError};

use fluxer_proto::gateway::{LazyRequest, MemberListRange};
use fluxer_proto::models::MemberCosmetics;
use fluxer_proto::{GuildMember, GuildReadyData, Presence, Role, Snowflake, UserStatus};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::presence::serve_fixture_presence;

/// Status changes waiting for a slow session.
const STATUS_BACKLOG: usize = 64;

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
    pub(crate) fn new(me: Snowflake, publish_activities: bool) -> Self {
        Self {
            me,
            publish_activities,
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

        let worn = self
            .cosmetics
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut groups = Vec::new();
        let mut rows = Vec::new();
        for (id, mut members) in buckets {
            if members.is_empty() {
                continue;
            }
            members.sort_by_key(|member| (display_name(member).to_lowercase(), member.user.id()));
            let group = json!({"id": id, "count": members.len()});
            groups.push(group.clone());
            rows.push(json!({"group": group}));
            for member in members {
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
                rows.push(json!({ "member": item }));
            }
        }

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
                    .take(usize::try_from(end - start + 1).unwrap_or(0))
                    .cloned()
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
}

/// What one gateway session subscribed to, and the presences it has seen change.
#[derive(Debug)]
pub(crate) struct SessionLists {
    presences: HashMap<Snowflake, UserStatus>,
    /// The members' custom statuses and `activities`, as served.
    extras: HashMap<Snowflake, RowExtras>,
    /// Guild, channel and ranges of the session's one member list.
    subscribed: Option<(Snowflake, Snowflake, Vec<MemberListRange>)>,
}

impl SessionLists {
    /// Takes in an op 14 and returns the `GUILD_MEMBER_LIST_UPDATE`s it is answered with.
    pub(crate) fn lazy_request(&mut self, members: &Members, request: &LazyRequest) -> Vec<Value> {
        let mut answers = Vec::new();
        for (guild_id, subscription) in &request.subscriptions {
            let Some(channels) = &subscription.member_list_channels else {
                continue;
            };
            for (channel, ranges) in channels {
                let mut ranges: Vec<MemberListRange> = ranges
                    .iter()
                    .copied()
                    .filter(|range| range.is_valid())
                    .collect();
                ranges.sort_unstable();
                ranges.dedup();
                ranges.truncate(fluxer_proto::gateway::MEMBER_LIST_MAX_RANGES);
                if ranges.is_empty() {
                    if self
                        .subscribed
                        .as_ref()
                        .is_some_and(|(g, c, _)| g == guild_id && c == channel)
                    {
                        self.subscribed = None;
                    }
                    continue;
                }
                // Only what the session did not have yet is sent.
                let new: Vec<MemberListRange> = match &self.subscribed {
                    Some((g, c, old)) if g == guild_id && c == channel => ranges
                        .iter()
                        .copied()
                        .filter(|range| !old.contains(range))
                        .collect(),
                    _ => ranges.clone(),
                };
                self.subscribed = Some((*guild_id, *channel, ranges));
                if new.is_empty() {
                    continue;
                }
                answers.extend(members.update(
                    *guild_id,
                    *channel,
                    &new,
                    &self.presences,
                    &self.extras,
                ));
            }
        }
        answers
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
        self.set_status(user, status);
        let (guild_id, channel, ranges) = self.subscribed.as_ref()?;
        let guild = members.guilds.get(guild_id)?;
        if !guild.members.iter().any(|member| member.user.id() == user) {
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
