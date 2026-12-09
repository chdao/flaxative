//! Invites and guild membership (Daily use spec §3.6), answered as the fork's API does:
//!
//! - `GET /invites/{code}` needs no token (`fluxer_api/src/api/invite/InviteController.ts:20-40`);
//!   the answer is `GuildInviteResponse | GroupDmInviteResponse` as `InviteModel.ts:43-174`
//!   maps it (`packages/schema/src/domains/invite/InviteSchemas.ts:42-91`). An unknown,
//!   expired or used-up code is `404 UNKNOWN_INVITE`.
//! - `POST /invites/{code}` (`InviteService.ts:261-344`): a group DM the user is in, or a guild
//!   they are a member of, gives the invite back and changes nothing; otherwise the use is
//!   counted and the user joins: a guild arrives as `GUILD_CREATE` (shaped like a `READY`
//!   guild, with only the user's own member), a group DM as `CHANNEL_CREATE`.
//! - `POST /channels/{id}/invites` (`InviteService.ts:160-259`): a matching invite of the same
//!   inviter is reused unless `unique`; `GET /channels/{id}/invites` lists the channel's,
//!   newest first, with their metadata.
//! - `POST /guilds` (`GuildOperationsService.ts:324-470`, `buildDefaultEntities` `:908-1010`):
//!   the categories "Text channels" and "Voice channels", #general (the system channel) and
//!   the voice channel "General", the `@everyone` role with the default permissions; the
//!   guild comes back as `GuildResponse` and goes out as `GUILD_CREATE`.
//! - `DELETE /users/@me/guilds/{id}` (`GuildMemberOperationsService.ts:542-570`): the owner
//!   cannot leave (`CANNOT_LEAVE_GUILD_AS_OWNER` on `guild_id`); `GUILD_DELETE` with only `id`
//!   (`fluxer_gateway/src/session/session_guilds.erl:18-33`), and the user's voice
//!   connections there end.
//!
//! - `GET /guilds/{id}/invites` (`InviteService.getGuildInvites`, `MANAGE_GUILD`) and
//!   `DELETE /invites/{code}` (`deleteInvite`: its inviter, else `MANAGE_GUILD`;
//!   `INVITE_DELETE {code, channel_id, guild_id}`, `dispatchInviteDelete`) for server
//!   administration (Task 21b).
//!
//! Joined and created guilds are in later `READY`s, left ones are not. Their channels take
//! messages; voice in them is not simulated (op 4 answers `VOICE_CHANNEL_NOT_FOUND`).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use fluxer_proto::{Permissions, Snowflake, Timestamp};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;
use crate::chat::{Refused, now_iso, partial_user, snowflake, unknown_channel};
use crate::scenario::{Mutable, World, read_json};

/// `InviteTypes` (`packages/constants/src/ChannelConstants.ts:53-56`).
const GUILD_INVITE: u64 = 0;
const GROUP_DM_INVITE: u64 = 1;
/// Channel types.
const GUILD_TEXT: u64 = 0;
const DM: u64 = 1;
const GUILD_VOICE: u64 = 2;
const GROUP_DM: u64 = 3;
const GUILD_CATEGORY: u64 = 4;
/// `MAX_INVITE_AGE_SECONDS` and `MAX_INVITE_USES` (`C/LimitConstants.ts`).
const MAX_INVITE_AGE: u64 = 604_800;
const MAX_INVITE_USES: u64 = 100;
/// `GuildCreateRequest.name`: 1 to 100 characters.
const MAX_GUILD_NAME: usize = 100;
/// Length of a generated invite code (`createRandomInviteCode`).
const CODE_LENGTH: usize = 8;
/// `BASE_GUILD_FEATURES` and `VISITS_ENABLED`, which a new guild gets
/// (`GuildOperationsService.ts:154-159,367-369`).
const NEW_GUILD_FEATURES: [&str; 5] = [
    "ANIMATED_ICON",
    "ANIMATED_BANNER",
    "BANNER",
    "INVITE_SPLASH",
    "VISITS_ENABLED",
];

/// `[[dailyuse.invite]]`: an invite the server knows from the start.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InviteConfig {
    pub(crate) code: String,
    /// A channel of `READY` (a guild channel or a group DM), or of `guild`.
    pub(crate) channel_id: Snowflake,
    /// Who made it; `None` for an invite without an inviter.
    #[serde(default)]
    pub(crate) inviter_id: Option<Snowflake>,
    /// A guild the user is not in, a file under `fixtures/` shaped like the files of
    /// `[dailyuse] guilds`: accepting the invite joins it.
    #[serde(default)]
    pub(crate) guild: Option<String>,
    /// Seconds after the server starts before it expires; 0 never.
    #[serde(default)]
    pub(crate) max_age: u64,
    /// 0: no limit.
    #[serde(default)]
    pub(crate) max_uses: u64,
    #[serde(default)]
    pub(crate) temporary: bool,
}

/// An invite as the server stores it (`InviteRow`).
#[derive(Clone, Debug)]
struct Invite {
    code: String,
    kind: u64,
    guild: Option<Snowflake>,
    channel: Snowflake,
    inviter: Option<Snowflake>,
    /// Unix milliseconds.
    created_at: i64,
    uses: u64,
    max_uses: u64,
    max_age: u64,
    temporary: bool,
}

impl Invite {
    fn expires_at(&self) -> Option<i64> {
        (self.max_age > 0)
            .then(|| self.created_at + i64::try_from(self.max_age * 1000).unwrap_or(i64::MAX))
    }

    fn usable(&self, now: i64) -> bool {
        let used_up = self.max_uses > 0 && self.uses >= self.max_uses;
        let expired = self.expires_at().is_some_and(|at| at <= now);
        !used_up && !expired
    }
}

/// Guild membership and invites: what changes while the server runs.
#[derive(Debug, Default)]
pub(crate) struct Membership {
    invites: Vec<Invite>,
    /// Guilds of `READY` the user left.
    left: HashSet<Snowflake>,
    /// Guilds joined or created while the server runs, shaped like `READY` guilds, in order.
    joined: Vec<Value>,
    /// Guilds that invites lead to and `READY` lacks, as their files have them.
    elsewhere: HashMap<Snowflake, Value>,
    /// Group DMs of `READY`, kept to rejoin one through its invite after leaving it.
    group_dms: HashMap<Snowflake, Value>,
    /// Invite codes handed out so far.
    generated: u64,
}

impl Membership {
    /// The invites of `[dailyuse]`, checked against `READY` (and the guild files they name).
    pub(crate) fn load(
        fixtures_dir: &Path,
        scenario_path: &Path,
        configs: &[InviteConfig],
        ready: &Value,
    ) -> Result<Self, Error> {
        let invalid = |reason: String| Error::Fixture {
            path: scenario_path.to_owned(),
            reason,
        };
        let mut membership = Self {
            group_dms: ready["private_channels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|channel| channel["type"].as_u64() == Some(GROUP_DM))
                .filter_map(|channel| Some((snowflake(&channel["id"])?, channel.clone())))
                .collect(),
            ..Self::default()
        };
        let created_at = now_ms();
        for config in configs {
            let mut guild = None;
            if let Some(file) = &config.guild {
                let path = fixtures_dir.join(file);
                let payload = read_json(&path)?["guild"].take();
                let id = snowflake(&payload["id"]).ok_or_else(|| Error::Fixture {
                    path: path.clone(),
                    reason: "no `guild` with an id".to_owned(),
                })?;
                membership.elsewhere.insert(id, payload);
                guild = Some(id);
            }
            let in_guild = |payload: &Value| channel_in(payload, config.channel_id).is_some();
            let (kind, guild) = if let Some(id) = guild {
                if !membership.elsewhere.get(&id).is_some_and(in_guild) {
                    return Err(invalid(format!(
                        "invite {}: channel {} is not in its guild",
                        config.code, config.channel_id
                    )));
                }
                (GUILD_INVITE, Some(id))
            } else if membership.group_dms.contains_key(&config.channel_id) {
                (GROUP_DM_INVITE, None)
            } else {
                let guild = ready["guilds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|guild| in_guild(guild))
                    .and_then(|guild| snowflake(&guild["id"]))
                    .ok_or_else(|| {
                        invalid(format!(
                            "invite {}: channel {} is neither a guild channel nor a group DM of READY",
                            config.code, config.channel_id
                        ))
                    })?;
                (GUILD_INVITE, Some(guild))
            };
            membership.invites.push(Invite {
                code: config.code.clone(),
                kind,
                guild,
                channel: config.channel_id,
                inviter: config.inviter_id,
                created_at,
                uses: 0,
                max_uses: config.max_uses,
                max_age: config.max_age,
                temporary: config.temporary,
            });
        }
        Ok(membership)
    }

    /// Forgets the invites of a deleted channel (`deleteChannel` drops them without an event).
    pub(crate) fn forget_channel_invites(&mut self, channel: Snowflake) {
        self.invites.retain(|invite| invite.channel != channel);
    }

    /// The user is no longer in `guild` (it was deleted): later `READY`s lack it.
    pub(crate) fn remove_guild(&mut self, guild: Snowflake) {
        let joined = self.joined.len();
        self.joined
            .retain(|known| snowflake(&known["id"]) != Some(guild));
        if self.joined.len() == joined {
            self.left.insert(guild);
        }
        self.invites.retain(|invite| invite.guild != Some(guild));
    }

    /// Whether the user left (or lost) `guild` of `READY`.
    pub(crate) fn has_left(&self, guild: Snowflake) -> bool {
        self.left.contains(&guild)
    }

    /// `READY`'s guilds as they are now: without the ones left, with the ones joined.
    pub(crate) fn ready_guilds(&self, guilds: &mut Vec<Value>) {
        guilds.retain(|guild| snowflake(&guild["id"]).is_none_or(|id| !self.left.contains(&id)));
        guilds.extend(self.joined.iter().cloned());
    }

    fn next_code(&mut self) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        loop {
            self.generated += 1;
            // A fixed walk through the alphabet: different every time, the same every run.
            let mut seed = self
                .generated
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .rotate_left(17);
            let code: String = (0..CODE_LENGTH)
                .map(|_| {
                    let at = usize::try_from(seed % 62).unwrap_or(0);
                    seed = seed / 62 + 0x2545_F491_4F6C_DD1D;
                    char::from(ALPHABET[at])
                })
                .collect();
            if self.invites.iter().all(|invite| invite.code != code) {
                return code;
            }
        }
    }
}

/// A channel of a `READY`-shaped guild.
fn channel_in(guild: &Value, channel: Snowflake) -> Option<&Value> {
    guild["channels"]
        .as_array()?
        .iter()
        .find(|known| snowflake(&known["id"]) == Some(channel))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|now| i64::try_from(now.as_millis()).ok())
        .unwrap_or(0)
}

fn iso(ms: i64) -> Value {
    Timestamp::from_unix_millis(ms).map_or(Value::Null, |at| json!(at.to_string()))
}

fn unknown_invite() -> Refused {
    Refused::new(
        404,
        "UNKNOWN_INVITE",
        "Invite wasn't found or is no longer valid.",
    )
}

fn missing_permissions() -> Refused {
    Refused::new(
        403,
        "MISSING_PERMISSIONS",
        "You don't have the permissions required to perform this action.",
    )
}

fn unknown_guild() -> Refused {
    Refused::new(404, "UNKNOWN_GUILD", "Community wasn't found.")
}

/// An optional integer of a body between 0 and `max`; `null` or absent is 0.
fn bounded(body: &Value, key: &'static str, max: u64) -> Result<u64, Refused> {
    match &body[key] {
        Value::Null => Ok(0),
        value => value
            .as_u64()
            .filter(|value| *value <= max)
            .ok_or_else(|| Refused::form(key, "NUMBER_TYPE_OUT_OF_RANGE")),
    }
}

/// An optional boolean of a body; `null` or absent is `false`.
fn flag(body: &Value, key: &'static str) -> Result<bool, Refused> {
    match &body[key] {
        Value::Null => Ok(false),
        Value::Bool(value) => Ok(*value),
        _ => Err(Refused::form(key, "BASE_TYPE_INVALID")),
    }
}

impl World {
    /// The `READY`-shaped payload of a guild the user is in now.
    pub(crate) fn member_guild(&self, mutable: &Mutable, guild: Snowflake) -> Option<Value> {
        if let Some(joined) = mutable
            .membership
            .joined
            .iter()
            .find(|known| snowflake(&known["id"]) == Some(guild))
        {
            return Some(joined.clone());
        }
        if mutable.membership.left.contains(&guild) {
            return None;
        }
        // As administration has changed it (`admin.rs`).
        let mut payload = self.ready_guild(guild).cloned()?;
        mutable.admin.overlay(&mut payload);
        Some(payload)
    }

    /// A guild an invite leads to, whether or not the user is in it.
    fn invite_guild(&self, mutable: &Mutable, guild: Snowflake) -> Option<Value> {
        self.member_guild(mutable, guild)
            .or_else(|| mutable.membership.elsewhere.get(&guild).cloned())
            .or_else(|| self.ready_guild(guild).cloned())
    }

    /// `InviteResponse` (`mapInviteToGuildInviteResponse` / `…GroupDmInviteResponse`), with
    /// the metadata fields when `metadata`.
    fn invite_json(&self, mutable: &Mutable, invite: &Invite, metadata: bool) -> Option<Value> {
        let inviter = invite
            .inviter
            .and_then(|user| self.users.get(&user))
            .map(partial_user);
        let mut answer = json!({
            "code": invite.code,
            "type": invite.kind,
            "inviter": inviter,
            "expires_at": invite.expires_at().map_or(Value::Null, iso),
            "temporary": invite.temporary,
        });
        if invite.kind == GROUP_DM_INVITE {
            let dm = mutable
                .chat
                .private_channels
                .get(&invite.channel)
                .or_else(|| mutable.membership.group_dms.get(&invite.channel))?;
            let mut usernames = vec![json!({"username": self.author["username"]})];
            usernames.extend(
                dm["recipients"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|user| snowflake(&user["id"]) != Some(self.me_id))
                    .map(|user| json!({"username": user["username"]})),
            );
            answer["member_count"] = json!(usernames.len());
            answer["channel"] = json!({
                "id": invite.channel.to_string(),
                "name": dm["name"],
                "type": GROUP_DM,
                "recipients": usernames,
            });
        } else {
            let guild = self.invite_guild(mutable, invite.guild?)?;
            let properties = &guild["properties"];
            let field = |key: &str| properties.get(key).cloned().unwrap_or(Value::Null);
            answer["guild"] = json!({
                "id": guild["id"],
                "name": field("name"),
                "icon": field("icon"),
                "banner": field("banner"),
                "banner_width": null,
                "banner_height": null,
                "splash": field("splash"),
                "splash_width": null,
                "splash_height": null,
                "embed_splash": field("embed_splash"),
                "embed_splash_width": null,
                "embed_splash_height": null,
                "splash_card_alignment": 0,
                "features": properties.get("features").cloned().unwrap_or_else(|| json!([])),
                "badge_ids": [],
            });
            let channel = channel_in(&guild, invite.channel)?;
            answer["channel"] = json!({
                "id": channel["id"],
                "name": channel["name"],
                "type": channel["type"],
            });
            answer["member_count"] = guild["member_count"].clone();
            answer["presence_count"] = guild["online_count"].clone();
        }
        if metadata {
            answer["created_at"] = iso(invite.created_at);
            answer["uses"] = json!(invite.uses);
            answer["max_uses"] = json!(invite.max_uses);
            if invite.kind == GUILD_INVITE {
                answer["max_age"] = json!(invite.max_age);
            }
        }
        Some(answer)
    }

    /// The usable invite with `code` (exactly, else in lower case, as the server looks it up).
    fn find_invite(mutable: &Mutable, code: &str) -> Option<usize> {
        let now = now_ms();
        let invites = &mutable.membership.invites;
        let lower = code.to_lowercase();
        invites
            .iter()
            .position(|invite| invite.code == code)
            .or_else(|| invites.iter().position(|invite| invite.code == lower))
            .filter(|at| invites[*at].usable(now))
    }

    /// `GET /invites/{code}`.
    pub(crate) fn get_invite(&self, code: &str) -> Result<Value, Refused> {
        let mutable = self.lock();
        let at = Self::find_invite(&mutable, code).ok_or_else(unknown_invite)?;
        let invite = mutable.membership.invites[at].clone();
        self.invite_json(&mutable, &invite, false)
            .ok_or_else(unknown_invite)
    }

    /// `POST /invites/{code}`.
    pub(crate) fn accept_invite(&self, code: &str) -> Result<Value, Refused> {
        let mut mutable = self.lock();
        let at = Self::find_invite(&mutable, code).ok_or_else(unknown_invite)?;
        let invite = mutable.membership.invites[at].clone();
        let mut dispatch = None;
        if invite.kind == GROUP_DM_INVITE {
            if !mutable.chat.private_channels.contains_key(&invite.channel) {
                let dm = mutable
                    .membership
                    .group_dms
                    .get(&invite.channel)
                    .cloned()
                    .ok_or_else(unknown_invite)?;
                mutable
                    .chat
                    .private_channels
                    .insert(invite.channel, dm.clone());
                dispatch = Some(("CHANNEL_CREATE", dm));
            }
        } else {
            let guild = invite.guild.ok_or_else(unknown_invite)?;
            if self.member_guild(&mutable, guild).is_none() {
                let mut payload = self
                    .invite_guild(&mutable, guild)
                    .ok_or_else(unknown_invite)?;
                payload["joined_at"] = json!(now_iso());
                payload["members"] = json!([self.my_member(&[])]);
                // The standing flag or preset, worn as the membership is made (cosmetics).
                if let Some(cosmetics) = self.cosmetics_joined(&mut mutable, guild) {
                    payload["members"][0]["cosmetics"] = cosmetics;
                }
                payload["voice_states"] = json!(self.voice.guild_states(guild));
                payload["presences"] = json!([]);
                for channel in payload["channels"].as_array().into_iter().flatten() {
                    if let Some(id) = snowflake(&channel["id"]) {
                        mutable.extra_channels.insert(id, Some(guild));
                    }
                }
                let membership = &mut mutable.membership;
                if !membership.left.remove(&guild) {
                    membership.joined.push(payload.clone());
                }
                dispatch = Some(("GUILD_CREATE", payload));
            }
        }
        if dispatch.is_some() {
            mutable.membership.invites[at].uses += 1;
        }
        let answer = self.invite_json(&mutable, &invite, false);
        drop(mutable);
        if let Some((t, d)) = dispatch {
            self.dispatch(t, d);
        }
        answer.ok_or_else(unknown_invite)
    }

    /// The user's own member of a guild they join or create now.
    fn my_member(&self, roles: &[Snowflake]) -> Value {
        json!({
            "user": self.author,
            "nick": null,
            "avatar": null,
            "roles": roles,
            "joined_at": now_iso(),
            "mute": false,
            "deaf": false,
        })
    }

    /// `POST /channels/{id}/invites`.
    pub(crate) fn create_invite(&self, channel: Snowflake, body: &Value) -> Result<Value, Refused> {
        if !body.is_object() {
            return Err(Refused::form("body", "BASE_TYPE_INVALID"));
        }
        let max_uses = bounded(body, "max_uses", MAX_INVITE_USES)?;
        let max_age = bounded(body, "max_age", MAX_INVITE_AGE)?;
        let unique = flag(body, "unique")?;
        let temporary = flag(body, "temporary")?;
        let mut mutable = self.lock();
        let (kind, guild) = match self.guild_of_in(&mutable, channel) {
            None => return Err(unknown_channel()),
            Some(Some(guild)) => {
                self.require(&mutable, channel, Permissions::CREATE_INSTANT_INVITE)?;
                (GUILD_INVITE, Some(guild))
            }
            Some(None) => match mutable
                .chat
                .private_channels
                .get(&channel)
                .and_then(|dm| dm["type"].as_u64())
            {
                Some(GROUP_DM) => (GROUP_DM_INVITE, None),
                Some(DM) | None => {
                    return Err(Refused::new(
                        400,
                        "INVALID_CHANNEL_TYPE",
                        "Invalid channel type.",
                    ));
                }
                Some(_) => return Err(unknown_channel()),
            },
        };
        let now = now_ms();
        let reusable = (!unique)
            .then(|| {
                mutable.membership.invites.iter().position(|invite| {
                    invite.channel == channel
                        && invite.inviter == Some(self.me_id)
                        && invite.max_uses == max_uses
                        && invite.max_age == max_age
                        && invite.temporary == temporary
                        && invite.kind == kind
                        && invite.usable(now)
                })
            })
            .flatten();
        let invite = match reusable {
            Some(at) => mutable.membership.invites[at].clone(),
            None => {
                let invite = Invite {
                    code: mutable.membership.next_code(),
                    kind,
                    guild,
                    channel,
                    inviter: Some(self.me_id),
                    created_at: now,
                    uses: 0,
                    max_uses,
                    max_age,
                    temporary,
                };
                mutable.membership.invites.push(invite.clone());
                invite
            }
        };
        self.invite_json(&mutable, &invite, true)
            .ok_or_else(unknown_channel)
    }

    /// `GET /channels/{id}/invites`: newest first.
    pub(crate) fn channel_invites(&self, channel: Snowflake) -> Result<Value, Refused> {
        let mutable = self.lock();
        if self.guild_of_in(&mutable, channel).is_none() {
            return Err(unknown_channel());
        }
        let now = now_ms();
        let mut invites: Vec<&Invite> = mutable
            .membership
            .invites
            .iter()
            .filter(|invite| invite.channel == channel && invite.usable(now))
            .collect();
        invites.sort_by_key(|invite| std::cmp::Reverse(invite.created_at));
        Ok(Value::Array(
            invites
                .into_iter()
                .filter_map(|invite| self.invite_json(&mutable, invite, true))
                .collect(),
        ))
    }

    /// `GET /guilds/{id}/invites` (`InviteService.getGuildInvites`): `MANAGE_GUILD`; the
    /// scenario's invites (`[serveradmin] invites`) and the others of the guild (those of
    /// `[dailyuse]` and those made since) with their metadata, each code once.
    pub(crate) fn guild_invites(&self, guild: Snowflake) -> Result<Value, Refused> {
        let mutable = self.lock();
        let view = self.admin_guild(&mutable, guild)?;
        if !crate::permissions::guild_permissions(&view, self.me_id)
            .contains(Permissions::MANAGE_GUILD)
        {
            return Err(missing_permissions());
        }
        let now = now_ms();
        let mut invites: Vec<Value> = mutable
            .admin
            .invites
            .iter()
            .filter(|invite| snowflake(&invite["guild"]["id"]) == Some(guild))
            .cloned()
            .collect();
        invites.extend(
            mutable
                .membership
                .invites
                .iter()
                .filter(|invite| invite.guild == Some(guild) && invite.usable(now))
                .filter(|invite| {
                    !mutable
                        .admin
                        .invites
                        .iter()
                        .any(|listed| listed["code"].as_str() == Some(invite.code.as_str()))
                })
                .filter_map(|invite| self.invite_json(&mutable, invite, true)),
        );
        Ok(Value::Array(invites))
    }

    /// `DELETE /invites/{code}` (`InviteService.deleteInvite`): its inviter, or `MANAGE_GUILD`
    /// in its guild; `INVITE_DELETE {code, channel_id, guild_id}`; 204.
    pub(crate) fn delete_invite(&self, code: &str) -> Result<(), Refused> {
        let mut mutable = self.lock();
        let scenario = mutable
            .admin
            .invites
            .iter()
            .position(|invite| invite["code"].as_str() == Some(code));
        let made = mutable
            .membership
            .invites
            .iter()
            .position(|invite| invite.code == code);
        let (guild, channel, inviter) = match (scenario, made) {
            (Some(at), _) => {
                let invite = &mutable.admin.invites[at];
                (
                    snowflake(&invite["guild"]["id"]),
                    snowflake(&invite["channel"]["id"]),
                    snowflake(&invite["inviter"]["id"]),
                )
            }
            (None, Some(at)) => {
                let invite = &mutable.membership.invites[at];
                (invite.guild, Some(invite.channel), invite.inviter)
            }
            (None, None) => return Err(unknown_invite()),
        };
        if let Some(guild) = guild
            && inviter != Some(self.me_id)
        {
            let view = self
                .admin_guild(&mutable, guild)
                .map_err(|_| unknown_invite())?;
            if !crate::permissions::guild_permissions(&view, self.me_id)
                .contains(Permissions::MANAGE_GUILD)
            {
                return Err(missing_permissions());
            }
        }
        // The code is gone from both lists.
        mutable
            .admin
            .invites
            .retain(|invite| invite["code"].as_str() != Some(code));
        mutable
            .membership
            .invites
            .retain(|invite| invite.code != code);
        drop(mutable);
        let mut event = json!({"code": code});
        if let Some(channel) = channel {
            event["channel_id"] = json!(channel.to_string());
        }
        if let Some(guild) = guild {
            event["guild_id"] = json!(guild.to_string());
        }
        self.dispatch("INVITE_DELETE", event);
        Ok(())
    }

    /// `POST /guilds`; with a `template`, the community's structure is built from it
    /// (`templates::build`, #1533), else the default two categories and two channels.
    pub(crate) fn create_guild(&self, body: &Value) -> Result<Value, Refused> {
        let name = body["name"]
            .as_str()
            .map(str::trim)
            .filter(|name| (1..=MAX_GUILD_NAME).contains(&name.chars().count()))
            .ok_or_else(|| Refused::form("name", "BASE_TYPE_BAD_LENGTH"))?;
        let icon = match &body["icon"] {
            Value::Null => None,
            Value::String(uri) => {
                Some(icon_hash(uri).ok_or_else(|| Refused::form("icon", "INVALID_IMAGE_FORMAT"))?)
            }
            _ => return Err(Refused::form("icon", "BASE_TYPE_INVALID")),
        };
        let template = match &body["template"] {
            Value::Null => None,
            Value::Object(_) => Some(&body["template"]),
            _ => return Err(Refused::form("template", "BASE_TYPE_INVALID")),
        };
        let mut mutable = self.lock();
        let guild = Self::new_id(&mut mutable);
        let built = match template {
            Some(template) => Some(crate::templates::build(
                guild,
                template,
                &mut mutable,
                Self::new_id,
            )?),
            None => None,
        };
        let text_category = Self::new_id(&mut mutable);
        let voice_category = Self::new_id(&mut mutable);
        let general = Self::new_id(&mut mutable);
        let general_voice = Self::new_id(&mut mutable);
        let channel = |id: Snowflake, kind: u64, name: &str, parent: Option<Snowflake>| {
            let mut channel = json!({
                "id": id.to_string(),
                "guild_id": guild.to_string(),
                "name": name,
                "topic": null,
                "type": kind,
                "position": 0,
                "parent_id": parent.map(|parent| parent.to_string()),
                "last_message_id": null,
                "last_pin_timestamp": null,
                "permission_overwrites": [],
                "nsfw": false,
                "rate_limit_per_user": 0,
            });
            if kind == GUILD_VOICE {
                channel["bitrate"] = json!(64_000);
                channel["user_limit"] = json!(0);
            }
            channel
        };
        let mut voice_category_channel =
            channel(voice_category, GUILD_CATEGORY, "Voice channels", None);
        voice_category_channel["position"] = json!(1);
        let (channels, mut roles, everyone_permissions, system_channel, channel_ids) = match built {
            Some(built) => (
                built.channels,
                built.roles,
                built.everyone_permissions,
                built.system_channel,
                built.channel_ids,
            ),
            None => (
                vec![
                    channel(text_category, GUILD_CATEGORY, "Text channels", None),
                    voice_category_channel,
                    channel(general, GUILD_TEXT, "general", Some(text_category)),
                    channel(general_voice, GUILD_VOICE, "General", Some(voice_category)),
                ],
                Vec::new(),
                None,
                general,
                vec![text_category, voice_category, general, general_voice],
            ),
        };
        roles.insert(
            0,
            json!({
                "id": guild.to_string(),
                "name": "@everyone",
                "color": 0,
                "position": 0,
                "hoist_position": null,
                "permissions": everyone_permissions
                    .unwrap_or_else(|| default_permissions().bits().to_string()),
                "hoist": false,
                "mentionable": false,
                "icon": null,
                "unicode_emoji": null,
            }),
        );
        let response = json!({
            "id": guild.to_string(),
            "name": name,
            "icon": icon,
            "banner": null,
            "banner_width": null,
            "banner_height": null,
            "splash": null,
            "splash_width": null,
            "splash_height": null,
            "embed_splash": null,
            "embed_splash_width": null,
            "embed_splash_height": null,
            "splash_card_alignment": 0,
            "features": NEW_GUILD_FEATURES,
            "badge_ids": [],
            "vanity_url_code": null,
            "owner_id": self.me_id.to_string(),
            "system_channel_id": system_channel.to_string(),
            "system_channel_flags": 0,
            "rules_channel_id": null,
            "afk_channel_id": null,
            "afk_timeout": 300,
            "verification_level": 0,
            "mfa_level": 0,
            "nsfw_level": 0,
            "nsfw": false,
            "content_warning_level": 0,
            "content_warning_text": null,
            "explicit_content_filter": 0,
            "default_message_notifications": 0,
            "disabled_operations": 0,
            "message_history_cutoff": null,
        });
        let payload = json!({
            "id": guild.to_string(),
            "properties": response,
            "channels": channels,
            "emojis": [],
            "stickers": [],
            "members": [self.my_member(&[])],
            "member_count": 1,
            "online_count": 1,
            "presences": [],
            "voice_states": [],
            "roles": roles,
            "joined_at": now_iso(),
            "unavailable": false,
        });
        for id in channel_ids {
            mutable.extra_channels.insert(id, Some(guild));
        }
        mutable.membership.joined.push(payload.clone());
        drop(mutable);
        self.dispatch("GUILD_CREATE", payload);
        Ok(response)
    }

    /// `DELETE /users/@me/guilds/{id}`.
    pub(crate) fn leave_guild(&self, guild: Snowflake) -> Result<(), Refused> {
        let mut mutable = self.lock();
        let payload = self
            .member_guild(&mutable, guild)
            .ok_or_else(unknown_guild)?;
        if snowflake(&payload["properties"]["owner_id"]) == Some(self.me_id) {
            return Err(Refused::form("guild_id", "CANNOT_LEAVE_GUILD_AS_OWNER"));
        }
        let membership = &mut mutable.membership;
        let before = membership.joined.len();
        membership
            .joined
            .retain(|known| snowflake(&known["id"]) != Some(guild));
        if membership.joined.len() == before {
            membership.left.insert(guild);
        }
        drop(mutable);
        self.voice.leave_guild(guild);
        self.dispatch("GUILD_DELETE", json!({"id": guild.to_string()}));
        // The community's banners the user wears elsewhere come off (member cosmetics).
        self.cosmetics_source_left(guild, self.me_id);
        Ok(())
    }
}

/// `DEFAULT_PERMISSIONS` (`packages/constants/src/ChannelConstants.ts:255-272`), the
/// `@everyone` permissions of a new guild.
fn default_permissions() -> Permissions {
    Permissions::CREATE_INSTANT_INVITE
        | Permissions::ADD_REACTIONS
        | Permissions::STREAM
        | Permissions::VIEW_CHANNEL
        | Permissions::SEND_MESSAGES
        | Permissions::EMBED_LINKS
        | Permissions::ATTACH_FILES
        | Permissions::READ_MESSAGE_HISTORY
        | Permissions::USE_EXTERNAL_EMOJIS
        | Permissions::CONNECT
        | Permissions::SPEAK
        | Permissions::USE_VAD
        | Permissions::CHANGE_NICKNAME
        | Permissions::USE_EXTERNAL_STICKERS
        | Permissions::USE_SOUNDBOARD
        | Permissions::USE_EXTERNAL_SOUNDS
        | Permissions::VIEW_CHANNEL_MEMBERS
}

/// The hash a `data:image/…;base64,…` icon is stored under; `None` for anything else.
fn icon_hash(uri: &str) -> Option<String> {
    let (header, data) = uri.strip_prefix("data:")?.split_once(',')?;
    let (mime, encoding) = header.split_once(';')?;
    if !mime.starts_with("image/") || encoding != "base64" || data.is_empty() {
        return None;
    }
    if !data
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
    {
        return None;
    }
    // FNV-1a: stable across runs, like the content hashes the server derives.
    let hash = data.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    Some(format!("{hash:016x}"))
}
