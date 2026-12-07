//! Member moderation, bans and the member search (Server administration spec §3.5), answered
//! as the fork's API does (as of the fork's `main` at `ba98441b`):
//!
//! - `PATCH /guilds/{id}/members/{user}` and `…/members/@me` (`GuildMemberOperationsService`
//!   `updateMember`, `GuildRequestSchemas.ts` `GuildMemberUpdateRequest`): `nick` (1–32, a
//!   blank one clears it; `CHANGE_NICKNAME` for oneself, silently ignored without it,
//!   `MANAGE_NICKNAMES` and the target check for others), `roles` (the whole list; the owner
//!   freely, else `MANAGE_ROLES` and every role added or removed below the user's highest),
//!   `communication_disabled_until` and `timeout_reason` (`MODERATE_MEMBERS`, never oneself
//!   nor an administrator, the target check, at most 365 days, a past instant clears it);
//!   `GUILD_MEMBER_UPDATE`, the member answers with its full user (a body of `@me` with a
//!   profile member and no `roles` or timeout, the member menu's `{nick}` among them, is
//!   `member_profile.rs`'s);
//! - `PUT` / `DELETE /guilds/{id}/members/{user}/roles/{role}` (`validateRoleAssignment`):
//!   `GUILD_MEMBER_UPDATE`, 204;
//! - `DELETE /guilds/{id}/members/{user}` (`removeMember`): `KICK_MEMBERS`, not oneself nor
//!   the owner (`UNKNOWN_MEMBER`), the target check; `GUILD_MEMBER_REMOVE`, 204;
//! - `PUT /guilds/{id}/bans/{user}` (`GuildModerationService.banMember`, `applyBan`):
//!   `BAN_MEMBERS`, not oneself, the target check for a member; `GUILD_BAN_ADD {guild_id,
//!   user: {id}}` then, for a member, `GUILD_MEMBER_REMOVE`; 204;
//! - `GET /guilds/{id}/bans` and `DELETE …/bans/{user}` (`listBans`, `removeBan`):
//!   `BAN_MEMBERS`; `GUILD_BAN_REMOVE`, or `USER_IS_NOT_BANNED` on `user_id`;
//! - `POST /guilds/{id}/members-search` (`GuildMemberSearchController.ts`,
//!   `GuildMemberSearchSchemas.ts`): any of `MANAGE_GUILD`, `MANAGE_ROLES`,
//!   `MANAGE_NICKNAMES`, `BAN_MEMBERS`, `MODERATE_MEMBERS`, `KICK_MEMBERS`; the query matches
//!   a username, display name or nickname (any case) or a user id; roles (all of them),
//!   join and account-creation dates, join method and invite (with `MANAGE_GUILD` only, as
//!   is the `supplemental` of each result), bots; sorted by join date; paged. With
//!   `[serveradmin] indexing_first` the first search answers `indexing: true` and nothing
//!   else.
//!
//! The target check is the gateway's `check_target_member` (`guild_members_roles.erl`): the
//! owner manages everyone, nobody manages the owner, otherwise the user's highest role must
//! be above the target's (a member without roles is below everyone with one).
//!
//! The guild's member list (op 14) is not changed by a kick or a ban; members removed here
//! are gone from the administration state, the member search and later checks.

use std::collections::HashSet;

use fluxer_proto::{Permissions, Snowflake, Timestamp};
use serde_json::{Map, Value, json};

use crate::chat::{Refused, now_iso, partial_user, snowflake};
use crate::permissions::{self, Rank};
use crate::scenario::World;

/// `MAX_TIMEOUT`: one year.
const MAX_TIMEOUT_MS: i64 = 365 * 24 * 60 * 60 * 1000;
/// The ban body's limits (`GuildBanCreateRequest`).
const MAX_DELETE_MESSAGE_SECONDS: i64 = 604_800;
const MIN_TEMP_BAN_SECONDS: i64 = 60;
const MAX_TEMP_BAN_SECONDS: i64 = 63_072_000;
const REASON_MAX: usize = 512;
const NICK_MAX: usize = 32;
/// Any of these opens the members page (`MEMBERS_PAGE_PERMISSIONS`).
const MEMBERS_PAGE: Permissions = Permissions::MANAGE_GUILD
    .union(Permissions::MANAGE_ROLES)
    .union(Permissions::MANAGE_NICKNAMES)
    .union(Permissions::BAN_MEMBERS)
    .union(Permissions::MODERATE_MEMBERS)
    .union(Permissions::KICK_MEMBERS);

const MISSING_PERMISSIONS: &str = "You don't have the permissions required to perform this action.";
const INVALID_FORMAT: &str = "The provided value is in an invalid format.";

fn missing_permissions() -> Refused {
    Refused::new(403, "MISSING_PERMISSIONS", MISSING_PERMISSIONS)
}

fn unknown_member() -> Refused {
    Refused::new(
        404,
        "UNKNOWN_MEMBER",
        "Member wasn't found in this community.",
    )
}

fn unknown_role() -> Refused {
    Refused::new(404, "UNKNOWN_ROLE", "Role wasn't found.")
}

fn invalid_format(path: &'static str) -> Refused {
    Refused::form_message(path, "INVALID_FORMAT", INVALID_FORMAT)
}

fn length_invalid(path: &'static str, max: usize) -> Refused {
    Refused::form_message(
        path,
        "STRING_LENGTH_INVALID",
        &format!("String length must be between 1 and {max} characters."),
    )
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|now| i64::try_from(now.as_millis()).ok())
        .unwrap_or(0)
}

/// A nullable string of 1 to `max` characters; a blank one (with `blank_is_null`) or `null`
/// is `None`.
fn nullable_text(
    path: &'static str,
    value: &Value,
    max: usize,
    blank_is_null: bool,
) -> Result<Option<String>, Refused> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) if blank_is_null && text.trim().is_empty() => Ok(None),
        Value::String(text) => {
            let text = text.trim();
            let length = text.chars().count();
            if length == 0 || length > max {
                return Err(length_invalid(path, max));
            }
            Ok(Some(text.to_owned()))
        }
        _ => Err(invalid_format(path)),
    }
}

/// The moderation fields of a member `PATCH`.
#[derive(Default)]
struct MemberPatch {
    nick: Option<Option<String>>,
    roles: Option<Vec<Snowflake>>,
    timeout: Option<Option<Timestamp>>,
    timeout_reason: Option<Option<String>>,
}

impl MemberPatch {
    fn parse(body: &Value, me: bool) -> Result<Self, Refused> {
        let fields = body.as_object().ok_or_else(|| invalid_format("body"))?;
        let mut patch = Self::default();
        if let Some(value) = fields.get("nick") {
            patch.nick = Some(nullable_text("nick", value, NICK_MAX, true)?);
        }
        if !me && let Some(value) = fields.get("roles") {
            let ids = value
                .as_array()
                .and_then(|list| list.iter().map(snowflake).collect::<Option<Vec<_>>>())
                .ok_or_else(|| invalid_format("roles"))?;
            let mut seen = HashSet::new();
            patch.roles = Some(ids.into_iter().filter(|id| seen.insert(*id)).collect());
        }
        if let Some(value) = fields.get("communication_disabled_until") {
            patch.timeout = Some(match value {
                Value::Null => None,
                Value::String(raw) if raw.trim().is_empty() => None,
                Value::String(raw) => Some(raw.parse::<Timestamp>().map_err(|_| {
                    Refused::form_message(
                        "communication_disabled_until",
                        "INVALID_TIMEOUT_VALUE",
                        "Invalid timeout value.",
                    )
                })?),
                _ => return Err(invalid_format("communication_disabled_until")),
            });
        }
        if let Some(value) = fields.get("timeout_reason") {
            patch.timeout_reason = Some(nullable_text("timeout_reason", value, REASON_MAX, false)?);
        }
        Ok(patch)
    }
}

/// Whether a member `PATCH` body carries moderation fields (the voice fields are
/// `voice.rs`'s).
pub(crate) fn is_moderation_patch(body: &Value) -> bool {
    [
        "nick",
        "roles",
        "communication_disabled_until",
        "timeout_reason",
    ]
    .iter()
    .any(|key| body.get(key).is_some())
}

/// The gateway's `check_target_member`.
pub(crate) fn can_manage_target(view: &Value, user: Snowflake, target: Snowflake) -> bool {
    if permissions::is_owner(view, user) {
        return true;
    }
    if permissions::is_owner(view, target) {
        return false;
    }
    match (
        permissions::highest_role(view, user),
        permissions::highest_role(view, target),
    ) {
        (Some(mine), Some(theirs)) => mine.is_higher_than(theirs),
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// The gateway's `can_manage_roles` (after `MANAGE_ROLES`): the owner, or the role is below
/// the user's highest.
fn can_manage_role(view: &Value, user: Snowflake, role: Snowflake) -> bool {
    if permissions::is_owner(view, user) {
        return true;
    }
    permissions::role(view, role)
        .and_then(Rank::of)
        .is_some_and(|rank| permissions::can_manage_role(view, user, rank))
}

impl World {
    /// A `READY`-shaped member with its full user, as answers and events carry it.
    pub(crate) fn full_member(&self, guild: Snowflake, member: &Value) -> Value {
        let mut member = member.clone();
        if let Some(user) = snowflake(&member["user"]["id"]).and_then(|id| self.users.get(&id)) {
            member["user"] = partial_user(user);
        }
        if member["communication_disabled_until"].is_null()
            && let Some(fields) = member.as_object_mut()
        {
            fields.remove("communication_disabled_until");
        }
        let mut event = member.clone();
        event["guild_id"] = json!(guild.to_string());
        event
    }

    /// Stores `member` (`READY`-shaped) in place of the guild's member with the same user.
    pub(crate) fn store_member(&self, guild: Snowflake, member: &Value) {
        let mut mutable = self.lock();
        let Some(admin) = mutable.admin.guilds.get_mut(&guild) else {
            return;
        };
        let id = snowflake(&member["user"]["id"]);
        if let Some(slot) = admin
            .members
            .iter_mut()
            .find(|known| snowflake(&known["user"]["id"]) == id)
        {
            *slot = member.clone();
        }
        drop(mutable);
        self.administration_changed(guild);
    }

    /// `PATCH /guilds/{guild}/members/{user}` (`None`: `@me`) with moderation fields.
    pub(crate) fn update_member(
        &self,
        guild: Snowflake,
        target: Option<Snowflake>,
        body: &Value,
    ) -> Result<Value, Refused> {
        let target = target.unwrap_or(self.me_id);
        let myself = target == self.me_id;
        let mut patch = MemberPatch::parse(body, myself && body.get("roles").is_none())?;
        let view = {
            let mutable = self.lock();
            self.admin_guild(&mutable, guild)?
        };
        let mine = permissions::guild_permissions(&view, self.me_id);
        if patch.nick.is_some() {
            if myself {
                if !mine.contains(Permissions::CHANGE_NICKNAME) {
                    patch.nick = None;
                }
            } else {
                if !mine.contains(Permissions::MANAGE_NICKNAMES) {
                    return Err(missing_permissions());
                }
                if !can_manage_target(&view, self.me_id, target) {
                    return Err(missing_permissions());
                }
            }
        }
        let mut timeout = None;
        if let Some(until) = patch.timeout {
            if myself || !mine.contains(Permissions::MODERATE_MEMBERS) {
                return Err(missing_permissions());
            }
            if permissions::guild_permissions(&view, target).contains(Permissions::ADMINISTRATOR) {
                return Err(missing_permissions());
            }
            if !can_manage_target(&view, self.me_id, target) {
                return Err(missing_permissions());
            }
            timeout = Some(match until {
                None => None,
                Some(until) => {
                    let ahead = until.unix_millis() - now_ms();
                    if ahead <= 0 {
                        None
                    } else if ahead > MAX_TIMEOUT_MS {
                        return Err(Refused::form_message(
                            "communication_disabled_until",
                            "TIMEOUT_CANNOT_EXCEED_365_DAYS",
                            "Timeout can't be longer than 365 days from now.",
                        ));
                    } else {
                        Some(until)
                    }
                }
            });
        }
        let current = permissions::member(&view, target)
            .cloned()
            .ok_or_else(unknown_member)?;
        if myself && patch.nick.is_some() {
            let timed_out = current["communication_disabled_until"]
                .as_str()
                .and_then(|raw| raw.parse::<Timestamp>().ok())
                .is_some_and(|until| until.unix_millis() > now_ms());
            if timed_out {
                return Err(Refused::new(
                    403,
                    "COMMUNICATION_DISABLED",
                    "Communication is disabled.",
                ));
            }
        }
        let mut member = current.clone();
        if let Some(nick) = patch.nick {
            member["nick"] = json!(nick);
        }
        if let Some(roles) = patch.roles {
            if roles.contains(&guild) {
                return Err(Refused::form("roles", "CANNOT_ASSIGN_EVERYONE_ROLE"));
            }
            // Unknown roles are dropped (`listRolesByIds`).
            let roles: Vec<Snowflake> = roles
                .into_iter()
                .filter(|role| permissions::role(&view, *role).is_some())
                .collect();
            if !permissions::is_owner(&view, self.me_id) {
                if !mine.contains(Permissions::MANAGE_ROLES) {
                    return Err(missing_permissions());
                }
                let before: Vec<Snowflake> = current["roles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(snowflake)
                    .collect();
                let changed = roles
                    .iter()
                    .filter(|role| !before.contains(role))
                    .chain(before.iter().filter(|role| !roles.contains(role)));
                for role in changed {
                    if !can_manage_role(&view, self.me_id, *role) {
                        return Err(missing_permissions());
                    }
                }
            }
            member["roles"] = json!(roles.iter().map(ToString::to_string).collect::<Vec<_>>());
        }
        if let Some(until) = timeout {
            member["communication_disabled_until"] = json!(until.map(|until| until.to_string()));
        }
        self.store_member(guild, &member);
        let event = self.full_member(guild, &member);
        self.dispatch("GUILD_MEMBER_UPDATE", event.clone());
        let mut answer = event;
        if let Some(fields) = answer.as_object_mut() {
            fields.remove("guild_id");
        }
        Ok(answer)
    }

    /// `PUT` (`add`) or `DELETE /guilds/{guild}/members/{user}/roles/{role}`: 204.
    pub(crate) fn set_member_role(
        &self,
        guild: Snowflake,
        target: Snowflake,
        role: Snowflake,
        add: bool,
    ) -> Result<(), Refused> {
        let view = {
            let mutable = self.lock();
            self.admin_guild(&mutable, guild)?
        };
        if role == guild {
            return Err(Refused::form("role_id", "CANNOT_ASSIGN_EVERYONE_ROLE"));
        }
        if permissions::is_owner(&view, self.me_id) {
            if permissions::role(&view, role).is_none() {
                return Err(unknown_role());
            }
        } else {
            if !permissions::guild_permissions(&view, self.me_id)
                .contains(Permissions::MANAGE_ROLES)
            {
                return Err(missing_permissions());
            }
            if !can_manage_role(&view, self.me_id, role) {
                return Err(missing_permissions());
            }
        }
        let mut member = permissions::member(&view, target)
            .cloned()
            .ok_or_else(unknown_member)?;
        let id = json!(role.to_string());
        let roles = member["roles"].as_array().cloned().unwrap_or_default();
        let has = roles.contains(&id);
        if add == has {
            return Ok(());
        }
        let roles: Vec<Value> = if add {
            roles.into_iter().chain([id]).collect()
        } else {
            roles.into_iter().filter(|known| *known != id).collect()
        };
        member["roles"] = Value::Array(roles);
        self.store_member(guild, &member);
        self.dispatch("GUILD_MEMBER_UPDATE", self.full_member(guild, &member));
        Ok(())
    }

    /// Takes `target` out of the guild: `GUILD_MEMBER_REMOVE`.
    fn remove_member(&self, guild: Snowflake, target: Snowflake) {
        {
            let mut mutable = self.lock();
            if let Some(admin) = mutable.admin.guilds.get_mut(&guild) {
                admin
                    .members
                    .retain(|member| snowflake(&member["user"]["id"]) != Some(target));
            }
        }
        self.administration_changed(guild);
        self.dispatch(
            "GUILD_MEMBER_REMOVE",
            json!({"guild_id": guild.to_string(), "user": {"id": target.to_string()}}),
        );
    }

    /// `DELETE /guilds/{guild}/members/{user}`: 204.
    pub(crate) fn kick_member(&self, guild: Snowflake, target: Snowflake) -> Result<(), Refused> {
        let view = {
            let mutable = self.lock();
            self.admin_guild(&mutable, guild)?
        };
        if !permissions::guild_permissions(&view, self.me_id).contains(Permissions::KICK_MEMBERS) {
            return Err(missing_permissions());
        }
        if permissions::member(&view, target).is_none()
            || target == self.me_id
            || permissions::is_owner(&view, target)
        {
            return Err(unknown_member());
        }
        if !can_manage_target(&view, self.me_id, target) {
            return Err(missing_permissions());
        }
        self.remove_member(guild, target);
        Ok(())
    }

    /// `PUT /guilds/{guild}/bans/{user}`: 204.
    pub(crate) fn ban_member(
        &self,
        guild: Snowflake,
        target: Snowflake,
        body: &Value,
    ) -> Result<(), Refused> {
        let fields = body.as_object().ok_or_else(|| invalid_format("body"))?;
        let number = |key: &'static str, valid: &dyn Fn(i64) -> bool| match fields.get(key) {
            None | Some(Value::Null) => Ok(0),
            Some(value) => value
                .as_i64()
                .filter(|number| valid(*number))
                .ok_or_else(|| invalid_format(key)),
        };
        number("delete_message_seconds", &|seconds| {
            (0..=MAX_DELETE_MESSAGE_SECONDS).contains(&seconds)
        })?;
        let duration = number("ban_duration_seconds", &|seconds| {
            seconds == 0 || (MIN_TEMP_BAN_SECONDS..=MAX_TEMP_BAN_SECONDS).contains(&seconds)
        })?;
        let reason = match fields.get("reason") {
            None => None,
            Some(value) => nullable_text("reason", value, REASON_MAX, true)?,
        };
        let view = {
            let mutable = self.lock();
            self.admin_guild(&mutable, guild)?
        };
        if !permissions::guild_permissions(&view, self.me_id).contains(Permissions::BAN_MEMBERS) {
            return Err(missing_permissions());
        }
        if target == self.me_id {
            return Err(unknown_member());
        }
        let user = self
            .users
            .get(&target)
            .ok_or_else(|| Refused::new(404, "UNKNOWN_USER", "User wasn't found."))?;
        let is_member = permissions::member(&view, target).is_some();
        if is_member && !can_manage_target(&view, self.me_id, target) {
            return Err(missing_permissions());
        }
        let now = now_ms();
        let expires = (duration > 0)
            .then(|| Timestamp::from_unix_millis(now + duration * 1000))
            .flatten();
        let ban = json!({
            "user": partial_user(user),
            "reason": reason,
            "moderator_id": self.me_id.to_string(),
            "banned_at": now_iso(),
            "expires_at": expires.map(|at| at.to_string()),
        });
        {
            let mut mutable = self.lock();
            if let Some(admin) = mutable.admin.guilds.get_mut(&guild) {
                admin
                    .bans
                    .retain(|known| snowflake(&known["user"]["id"]) != Some(target));
                admin.bans.push(ban);
            }
        }
        self.dispatch(
            "GUILD_BAN_ADD",
            json!({"guild_id": guild.to_string(), "user": {"id": target.to_string()}}),
        );
        if is_member {
            self.remove_member(guild, target);
        }
        Ok(())
    }

    /// `GET /guilds/{guild}/bans`.
    pub(crate) fn list_bans(&self, guild: Snowflake) -> Result<Value, Refused> {
        let mutable = self.lock();
        let view = self.admin_guild(&mutable, guild)?;
        if !permissions::guild_permissions(&view, self.me_id).contains(Permissions::BAN_MEMBERS) {
            return Err(missing_permissions());
        }
        Ok(Value::Array(
            mutable
                .admin
                .guilds
                .get(&guild)
                .map(|admin| admin.bans.clone())
                .unwrap_or_default(),
        ))
    }

    /// `DELETE /guilds/{guild}/bans/{user}`: 204.
    pub(crate) fn unban_member(&self, guild: Snowflake, target: Snowflake) -> Result<(), Refused> {
        {
            let mut mutable = self.lock();
            let view = self.admin_guild(&mutable, guild)?;
            if !permissions::guild_permissions(&view, self.me_id).contains(Permissions::BAN_MEMBERS)
            {
                return Err(missing_permissions());
            }
            let admin = mutable
                .admin
                .guilds
                .get_mut(&guild)
                .ok_or_else(|| Refused::new(404, "UNKNOWN_GUILD", "Community wasn't found."))?;
            let before = admin.bans.len();
            admin
                .bans
                .retain(|ban| snowflake(&ban["user"]["id"]) != Some(target));
            if admin.bans.len() == before {
                return Err(Refused::form_message(
                    "user_id",
                    "USER_IS_NOT_BANNED",
                    "This user isn't banned.",
                ));
            }
        }
        self.dispatch(
            "GUILD_BAN_REMOVE",
            json!({"guild_id": guild.to_string(), "user": {"id": target.to_string()}}),
        );
        Ok(())
    }

    /// `POST /guilds/{guild}/members-search`.
    pub(crate) fn search_members(&self, guild: Snowflake, body: &Value) -> Result<Value, Refused> {
        let search = Search::parse(body)?;
        let mut mutable = self.lock();
        let view = self.admin_guild(&mutable, guild)?;
        let mine = permissions::guild_permissions(&view, self.me_id);
        if !mine.intersects(MEMBERS_PAGE) {
            return Err(missing_permissions());
        }
        let empty = |indexing: bool| {
            json!({
                "guild_id": guild.to_string(),
                "members": [],
                "page_result_count": 0,
                "total_result_count": 0,
                "indexing": indexing,
            })
        };
        if std::mem::take(&mut mutable.admin.index_members_first) {
            return Ok(empty(true));
        }
        let show_invites = mine.contains(Permissions::MANAGE_GUILD);
        let supplemental = mutable.admin.supplemental.get(&guild);
        let mut found: Vec<(i64, Snowflake, Value)> = Vec::new();
        for member in view["members"].as_array().into_iter().flatten() {
            let Some(id) = snowflake(&member["user"]["id"]) else {
                continue;
            };
            let user = self.users.get(&id).cloned().unwrap_or(Value::Null);
            let joined = member["joined_at"]
                .as_str()
                .and_then(|raw| raw.parse::<Timestamp>().ok())
                .map_or(0, |at| at.unix_millis().div_euclid(1000));
            let created = id.timestamp().unix_millis().div_euclid(1000);
            let roles: Vec<Snowflake> = member["roles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(snowflake)
                .collect();
            let is_bot = user["bot"].as_bool() == Some(true);
            let joined_by = supplemental
                .and_then(|map| map.get(&id))
                .cloned()
                .unwrap_or_else(|| {
                    json!({"join_source_type": null, "source_invite_code": null, "inviter_id": null})
                });
            if !search.matches(&SearchCandidate {
                id,
                username: user["username"].as_str().unwrap_or_default(),
                global_name: user["global_name"].as_str(),
                nick: member["nick"].as_str(),
                roles: &roles,
                joined,
                created,
                is_bot,
                joined_by: &joined_by,
                show_invites,
            }) {
                continue;
            }
            let shown = if show_invites {
                joined_by
            } else {
                json!({"join_source_type": null, "source_invite_code": null, "inviter_id": null})
            };
            found.push((
                joined,
                id,
                json!({
                    "id": format!("{guild}:{id}"),
                    "guild_id": guild.to_string(),
                    "user_id": id.to_string(),
                    "username": user["username"],
                    "discriminator": user["discriminator"].as_str().unwrap_or("0000"),
                    "global_name": user["global_name"],
                    "nickname": member["nick"],
                    "role_ids": roles.iter().map(ToString::to_string).collect::<Vec<_>>(),
                    "joined_at": joined,
                    "supplemental": shown,
                    "is_bot": is_bot,
                }),
            ));
        }
        found.sort_by(|a, b| {
            let order = a.0.cmp(&b.0).then(a.1.cmp(&b.1));
            if search.ascending {
                order
            } else {
                order.reverse()
            }
        });
        let total = found.len();
        let page: Vec<Value> = found
            .into_iter()
            .skip(search.offset)
            .take(search.limit)
            .map(|(_, _, result)| result)
            .collect();
        Ok(json!({
            "guild_id": guild.to_string(),
            "page_result_count": page.len(),
            "members": page,
            "total_result_count": total,
            "indexing": false,
        }))
    }

    /// The next member search answers `indexing: true`.
    pub(crate) fn index_members_first(&self) {
        self.lock().admin.index_members_first = true;
    }
}

/// `GuildMemberSearchRequest`, validated.
struct Search {
    query: String,
    limit: usize,
    offset: usize,
    role_ids: Vec<Snowflake>,
    joined_at_gte: Option<i64>,
    joined_at_lte: Option<i64>,
    created_at_gte: Option<i64>,
    created_at_lte: Option<i64>,
    join_source_type: Vec<i64>,
    source_invite_code: Vec<String>,
    is_bot: Option<bool>,
    ascending: bool,
}

/// One member as the search sees it.
struct SearchCandidate<'a> {
    id: Snowflake,
    username: &'a str,
    global_name: Option<&'a str>,
    nick: Option<&'a str>,
    roles: &'a [Snowflake],
    joined: i64,
    created: i64,
    is_bot: bool,
    joined_by: &'a Value,
    show_invites: bool,
}

impl Search {
    fn parse(body: &Value) -> Result<Self, Refused> {
        let fields: &Map<String, Value> = body.as_object().ok_or_else(|| invalid_format("body"))?;
        let int = |key: &'static str| -> Result<Option<i64>, Refused> {
            fields
                .get(key)
                .map(|value| value.as_i64().ok_or_else(|| invalid_format(key)))
                .transpose()
        };
        let query = match fields.get("query") {
            None => String::new(),
            Some(Value::String(query)) if query.chars().count() <= 100 => query.trim().to_owned(),
            Some(_) => return Err(invalid_format("query")),
        };
        let limit = int("limit")?.unwrap_or(25);
        if !(1..=100).contains(&limit) {
            return Err(invalid_format("limit"));
        }
        let offset = int("offset")?.unwrap_or(0);
        if offset < 0 {
            return Err(invalid_format("offset"));
        }
        let list = |key: &'static str| -> Result<Vec<Value>, Refused> {
            match fields.get(key) {
                None => Ok(Vec::new()),
                Some(Value::Array(items)) if items.len() <= 10 => Ok(items.clone()),
                Some(_) => Err(invalid_format(key)),
            }
        };
        let role_ids = list("role_ids")?
            .iter()
            .map(|value| snowflake(value).ok_or_else(|| invalid_format("role_ids")))
            .collect::<Result<Vec<_>, _>>()?;
        let join_source_type = list("join_source_type")?
            .iter()
            .map(|value| {
                value
                    .as_i64()
                    .ok_or_else(|| invalid_format("join_source_type"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let source_invite_code = list("source_invite_code")?
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| invalid_format("source_invite_code"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let is_bot = match fields.get("is_bot") {
            None => None,
            Some(value) => Some(value.as_bool().ok_or_else(|| invalid_format("is_bot"))?),
        };
        match fields.get("sort_by").and_then(Value::as_str) {
            None | Some("joinedAt" | "relevance") => {}
            Some(_) => return Err(invalid_format("sort_by")),
        }
        let ascending = match fields.get("sort_order").and_then(Value::as_str) {
            None | Some("desc") => false,
            Some("asc") => true,
            Some(_) => return Err(invalid_format("sort_order")),
        };
        Ok(Self {
            query,
            limit: usize::try_from(limit).unwrap_or(25),
            offset: usize::try_from(offset).unwrap_or(0),
            role_ids,
            joined_at_gte: int("joined_at_gte")?,
            joined_at_lte: int("joined_at_lte")?,
            created_at_gte: int("user_created_at_gte")?,
            created_at_lte: int("user_created_at_lte")?,
            join_source_type,
            source_invite_code,
            is_bot,
            ascending,
        })
    }

    fn matches(&self, member: &SearchCandidate<'_>) -> bool {
        if !self.query.is_empty() {
            let query = self.query.to_lowercase();
            let contains =
                |text: Option<&str>| text.is_some_and(|text| text.to_lowercase().contains(&query));
            let by_text = contains(Some(member.username))
                || contains(member.global_name)
                || contains(member.nick);
            if !by_text && member.id.to_string() != self.query {
                return false;
            }
        }
        if !self.role_ids.iter().all(|role| member.roles.contains(role)) {
            return false;
        }
        let within = |value: i64, low: Option<i64>, high: Option<i64>| {
            low.is_none_or(|low| value >= low) && high.is_none_or(|high| value <= high)
        };
        if !within(member.joined, self.joined_at_gte, self.joined_at_lte)
            || !within(member.created, self.created_at_gte, self.created_at_lte)
        {
            return false;
        }
        if self.is_bot.is_some_and(|bot| bot != member.is_bot) {
            return false;
        }
        // Join details filter only for those who may see them.
        if member.show_invites {
            if !self.join_source_type.is_empty()
                && !member.joined_by["join_source_type"]
                    .as_i64()
                    .is_some_and(|kind| self.join_source_type.contains(&kind))
            {
                return false;
            }
            if !self.source_invite_code.is_empty()
                && !member.joined_by["source_invite_code"]
                    .as_str()
                    .is_some_and(|code| self.source_invite_code.iter().any(|known| known == code))
            {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUILD: u64 = 100;
    const OWNER: Snowflake = Snowflake(1);
    const MOD: Snowflake = Snowflake(2);
    const HELPER: Snowflake = Snowflake(3);
    const NOBODY: Snowflake = Snowflake(4);

    fn guild() -> Value {
        json!({
            "id": GUILD.to_string(),
            "properties": {"owner_id": OWNER.to_string()},
            "roles": [
                {"id": GUILD.to_string(), "position": 0, "permissions": "0"},
                {"id": "20", "position": 2, "permissions": "0"},
                {"id": "30", "position": 1, "permissions": "0"},
            ],
            "members": [
                {"user": {"id": OWNER.to_string()}, "roles": []},
                {"user": {"id": MOD.to_string()}, "roles": ["20"]},
                {"user": {"id": HELPER.to_string()}, "roles": ["30"]},
                {"user": {"id": NOBODY.to_string()}, "roles": []},
            ],
        })
    }

    #[test]
    fn target_check_is_the_gateways() {
        let guild = guild();
        assert!(can_manage_target(&guild, OWNER, MOD));
        assert!(
            !can_manage_target(&guild, MOD, OWNER),
            "nobody manages the owner"
        );
        assert!(!can_manage_target(&guild, MOD, MOD), "not oneself");
        assert!(can_manage_target(&guild, MOD, HELPER));
        assert!(
            can_manage_target(&guild, MOD, NOBODY),
            "a member without roles is below"
        );
        assert!(!can_manage_target(&guild, HELPER, MOD));
        assert!(!can_manage_target(&guild, NOBODY, HELPER));
    }

    #[test]
    fn search_body_limits() {
        assert!(Search::parse(&json!({})).is_ok());
        assert!(Search::parse(&json!({"limit": 0})).is_err());
        assert!(Search::parse(&json!({"limit": 101})).is_err());
        assert!(Search::parse(&json!({"query": "x".repeat(101)})).is_err());
        assert!(Search::parse(&json!({"role_ids": vec!["1"; 11]})).is_err());
        assert!(Search::parse(&json!({"sort_order": "sideways"})).is_err());
    }

    #[test]
    fn nick_patch_blank_clears_and_long_is_refused() {
        let patch = MemberPatch::parse(&json!({"nick": "   "}), false).unwrap();
        assert_eq!(patch.nick, Some(None));
        let long = MemberPatch::parse(&json!({"nick": "x".repeat(33)}), false);
        assert_eq!(
            long.err().and_then(|refused| refused.field),
            Some(("nick", "STRING_LENGTH_INVALID"))
        );
        // `@me` has no roles.
        let me = MemberPatch::parse(&json!({"roles": ["1"]}), true).unwrap();
        assert!(me.roles.is_none());
    }
}
