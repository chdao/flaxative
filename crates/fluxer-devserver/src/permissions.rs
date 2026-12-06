//! The server's permission and hierarchy checks, for a user of a `READY`-shaped guild
//! (`properties.owner_id`, `roles`, `members`), as the fork computes them:
//!
//! - guild permissions (`guild_permissions.erl` `get_member_permissions`, no channel): every
//!   permission for the owner, else `@everyone` (the role whose id is the guild's) and the
//!   member's roles, and every permission with `ADMINISTRATOR`;
//! - the hierarchy (`GuildRoleService.ts` `isRoleHigherThan`, `guild_members_roles.erl`
//!   `can_rank_manage_role`): the higher position wins and, at equal positions, the lower id;
//!   a member's highest role is the highest of theirs by that order;
//! - [`can_manage_role`]: the gateway's `can_manage_role`, which `updateRole` and
//!   `deleteRole` ask after their owner check: the user's highest role is above the role;
//! - [`reorder_check`]: `buildRoleManageCheck` of a reorder: the owner manages every role,
//!   nobody else `@everyone`, the others those below their highest role.
//!
//! The server answers a violation with `MISSING_PERMISSIONS` (403); there is no separate
//! hierarchy code.

use std::cmp::Ordering;

use fluxer_proto::{Permissions, Snowflake};
use serde_json::Value;

use crate::chat::snowflake;
use crate::scenario::World;

/// A role's place in the hierarchy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rank {
    pub(crate) id: Snowflake,
    pub(crate) position: i64,
}

impl Rank {
    /// A role object's rank; `None` without an id.
    pub(crate) fn of(role: &Value) -> Option<Self> {
        Some(Self {
            id: snowflake(&role["id"])?,
            position: role["position"].as_i64().unwrap_or(0),
        })
    }

    /// `isRoleHigherThan`: a higher position, or the same position and a lower id.
    pub(crate) fn is_higher_than(self, other: Self) -> bool {
        match self.position.cmp(&other.position) {
            Ordering::Greater => true,
            Ordering::Equal => self.id < other.id,
            Ordering::Less => false,
        }
    }

    /// Highest first, as the server lists roles (`listRoles`, `getCurrentRoleOrder`).
    pub(crate) fn order(a: Self, b: Self) -> Ordering {
        b.position.cmp(&a.position).then(a.id.cmp(&b.id))
    }
}

/// The guild's id.
fn guild_id(guild: &Value) -> Option<Snowflake> {
    snowflake(&guild["id"])
}

/// Whether `user` owns the guild.
pub(crate) fn is_owner(guild: &Value, user: Snowflake) -> bool {
    snowflake(&guild["properties"]["owner_id"]) == Some(user)
}

/// `user`'s member object, `None` for someone who is not a member.
pub(crate) fn member(guild: &Value, user: Snowflake) -> Option<&Value> {
    guild["members"]
        .as_array()?
        .iter()
        .find(|member| snowflake(&member["user"]["id"]) == Some(user))
}

/// The ids of `user`'s roles (not `@everyone`).
fn member_roles(guild: &Value, user: Snowflake) -> Vec<Snowflake> {
    member(guild, user)
        .and_then(|member| member["roles"].as_array())
        .into_iter()
        .flatten()
        .filter_map(snowflake)
        .collect()
}

/// The guild's role objects.
pub(crate) fn roles(guild: &Value) -> &[Value] {
    guild["roles"].as_array().map_or(&[], Vec::as_slice)
}

/// A role object by id.
pub(crate) fn role(guild: &Value, id: Snowflake) -> Option<&Value> {
    roles(guild)
        .iter()
        .find(|role| snowflake(&role["id"]) == Some(id))
}

/// `user`'s permissions in the guild, without channel overwrites.
pub(crate) fn guild_permissions(guild: &Value, user: Snowflake) -> Permissions {
    if is_owner(guild, user) {
        return Permissions::all();
    }
    let everyone = guild_id(guild);
    let mine = member_roles(guild, user);
    let permissions = roles(guild)
        .iter()
        .filter(|role| {
            snowflake(&role["id"]).is_some_and(|id| Some(id) == everyone || mine.contains(&id))
        })
        .filter_map(|role| role["permissions"].as_str()?.parse::<u64>().ok())
        .fold(Permissions::empty(), |all, bits| {
            all | Permissions::from_bits_retain(bits)
        });
    if permissions.contains(Permissions::ADMINISTRATOR) {
        Permissions::all()
    } else {
        permissions
    }
}

/// `user`'s highest role (`getUserHighestRole`); `None` without roles.
pub(crate) fn highest_role(guild: &Value, user: Snowflake) -> Option<Rank> {
    member_roles(guild, user)
        .into_iter()
        .filter_map(|id| Rank::of(role(guild, id)?))
        .min_by(|a, b| Rank::order(*a, *b))
}

/// The gateway's `can_manage_role`: `user`'s highest role is above `target` (asked after the
/// owner check, and after `MANAGE_ROLES`).
pub(crate) fn can_manage_role(guild: &Value, user: Snowflake, target: Rank) -> bool {
    highest_role(guild, user).is_some_and(|highest| highest.is_higher_than(target))
}

/// `buildRoleManageCheck` of a reorder: which roles `user` may move.
pub(crate) fn reorder_check(guild: &Value, user: Snowflake) -> impl Fn(Rank) -> bool + use<> {
    let owner = is_owner(guild, user);
    let everyone = guild_id(guild);
    let highest = highest_role(guild, user);
    move |role: Rank| {
        if owner {
            return true;
        }
        if Some(role.id) == everyone {
            return false;
        }
        highest.is_some_and(|highest| highest.is_higher_than(role))
    }
}

impl World {
    /// The administration routes changed `guild` (its roles, members, owner or channels):
    /// the member lists and the chat and voice permission checks read it as it is now from
    /// here on, instead of the fixtures (#723). Call it with the world's lock released.
    pub(crate) fn administration_changed(&self, guild: Snowflake) {
        let (view, channels) = {
            let mutable = self.lock();
            (
                mutable.admin.view(guild),
                self.admin_channels(&mutable, guild),
            )
        };
        let Some(view) = view else {
            return;
        };
        self.members.set_administered(guild, &view);
        self.voice.set_administered(guild, view, channels);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GUILD: u64 = 100;
    const OWNER: Snowflake = Snowflake(1);
    const MOD: Snowflake = Snowflake(2);
    const NOBODY: Snowflake = Snowflake(3);

    /// Admins (3, ADMINISTRATOR) > Mods (2) > Helpers (1, id 30) > Members (1, id 40).
    fn guild() -> Value {
        json!({
            "id": GUILD.to_string(),
            "properties": {"owner_id": OWNER.to_string()},
            "roles": [
                {"id": GUILD.to_string(), "position": 0, "permissions": "1024"},
                {"id": "10", "position": 3, "permissions": "8"},
                {"id": "20", "position": 2, "permissions": (1u64 << 28).to_string()},
                {"id": "30", "position": 1, "permissions": "0"},
                {"id": "40", "position": 1, "permissions": "0"},
            ],
            "members": [
                {"user": {"id": OWNER.to_string()}, "roles": []},
                {"user": {"id": MOD.to_string()}, "roles": ["20", "40"]},
                {"user": {"id": NOBODY.to_string()}, "roles": []},
            ],
        })
    }

    fn rank(id: u64, position: i64) -> Rank {
        Rank {
            id: Snowflake(id),
            position,
        }
    }

    #[test]
    fn equal_positions_lower_id_is_higher() {
        assert!(rank(30, 1).is_higher_than(rank(40, 1)));
        assert!(!rank(40, 1).is_higher_than(rank(30, 1)));
        assert!(!rank(30, 1).is_higher_than(rank(30, 1)));
        assert!(rank(40, 2).is_higher_than(rank(30, 1)));
    }

    #[test]
    fn permissions_owner_everyone_roles_administrator() {
        let guild = guild();
        assert_eq!(guild_permissions(&guild, OWNER), Permissions::all());
        assert_eq!(
            guild_permissions(&guild, MOD),
            Permissions::VIEW_CHANNEL | Permissions::MANAGE_ROLES
        );
        assert_eq!(guild_permissions(&guild, NOBODY), Permissions::VIEW_CHANNEL);
        let mut admin = guild.clone();
        admin["members"][2]["roles"] = json!(["10"]);
        assert_eq!(guild_permissions(&admin, NOBODY), Permissions::all());
    }

    #[test]
    fn highest_role_and_management() {
        let guild = guild();
        assert_eq!(highest_role(&guild, MOD), Some(rank(20, 2)));
        assert_eq!(highest_role(&guild, NOBODY), None);
        assert!(!can_manage_role(&guild, MOD, rank(10, 3)));
        assert!(
            !can_manage_role(&guild, MOD, rank(20, 2)),
            "not their own highest"
        );
        assert!(can_manage_role(&guild, MOD, rank(30, 1)));
        assert!(can_manage_role(&guild, MOD, rank(GUILD, 0)));
        assert!(!can_manage_role(&guild, NOBODY, rank(30, 1)));
    }

    #[test]
    fn reorder_check_owner_everyone_hierarchy() {
        let guild = guild();
        let owner = reorder_check(&guild, OWNER);
        assert!(owner(rank(10, 3)) && owner(rank(GUILD, 0)));
        let moderator = reorder_check(&guild, MOD);
        assert!(!moderator(rank(GUILD, 0)));
        assert!(!moderator(rank(10, 3)));
        assert!(moderator(rank(40, 1)));
        let nobody = reorder_check(&guild, NOBODY);
        assert!(!nobody(rank(40, 1)));
    }
}
