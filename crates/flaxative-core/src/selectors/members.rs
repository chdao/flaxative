//! The member list of a guild, and what to call a user.

use std::cmp::Reverse;
use std::collections::HashMap;

use fluxer_proto::gateway::MemberListGroupId;
use fluxer_proto::{GuildMember, Role, Snowflake, UserStatus};

use crate::app::App;
use crate::member_list::ListedMember;
use crate::presence::{
    ActivityView, CustomStatusView, activity_of, activity_view, custom_status, custom_view,
};
use crate::selectors::cosmetics::{RowCosmetics, row_cosmetics};

/// Shown for a user id the client knows nothing about.
pub const UNKNOWN_USER_NAME: &str = "Unknown User";

/// What a [`MemberGroup`] collects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemberGroupKind {
    /// Online members whose highest hoisted role is [`MemberGroup::role`].
    Role,
    /// Online members without a hoisted role.
    Online,
    /// Members who are offline or invisible, whatever their roles.
    Offline,
}

/// One section of the member list.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberGroup {
    pub kind: MemberGroupKind,
    /// The hoisted role of a [`MemberGroupKind::Role`] group; `None` for the other two, and
    /// for a role the client does not know.
    pub role: Option<Role>,
    /// How many members the group has, the ones not loaded included: the header's number.
    pub count: u64,
    /// In list order (by display name, ignoring case; ties by user id), each with the status
    /// its row shows: from the server's list, what the member's own row carried, never on the
    /// other side of online/offline than the group (#1537).
    pub members: Vec<(GuildMember, UserStatus)>,
    /// What each row shows under the name, one per entry of [`MemberGroup::members`] and in
    /// the same order: from the same presence as the row's status.
    pub lines: Vec<RowLines>,
    /// What each row draws for the member's cosmetics (Member cosmetics plan, Task 22), one
    /// per entry of [`MemberGroup::members`] and in the same order. `None` for a member who
    /// wears nothing usable, and for every row while "Show member name styles" is off or the
    /// account's server has no member cosmetics.
    pub cosmetics: Vec<Option<RowCosmetics>>,
}

/// What a member list row shows under the name: the custom status and the game, from the
/// same presence as the row's status (#1537). Empty on an offline row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowLines {
    /// The custom status, while it lasts.
    pub custom_status: Option<CustomStatusView>,
    /// Another user's game. Always `None` on the user's own row: what the own row shows is
    /// the user's own broadcast, which the UI reads (`status_popout::activity`), on a row
    /// that is not offline.
    pub activity: Option<ActivityView>,
}

impl MemberGroup {
    /// The rows: each member with their status and cosmetics.
    pub fn rows(&self) -> impl Iterator<Item = (&GuildMember, &UserStatus, Option<&RowCosmetics>)> {
        self.members
            .iter()
            .enumerate()
            .map(|(index, (member, status))| {
                let cosmetics = self.cosmetics.get(index).and_then(Option::as_ref);
                (member, status, cosmetics)
            })
    }
}

/// The member list of a guild: one group per hoisted role, highest first, then "Online",
/// then "Offline". Groups without members are left out. Empty for a guild the client does
/// not know or that is unavailable.
///
/// It is the list the server sent for the channel subscribed in the guild
/// ([`MemberLists`](crate::MemberLists)): its groups, counts and order, the members of the
/// rows received so far, each with their current status. Until the server has sent one, or
/// when it never does, the list is built here from the members the client has (those of
/// `READY` and the member events), the same way the server builds it.
#[must_use]
pub fn member_list(app: &App, guild: Snowflake) -> Vec<MemberGroup> {
    let Some(record) = app.guilds.by_id.get(&guild) else {
        return Vec::new();
    };
    if record.unavailable {
        return Vec::new();
    }
    if let Some(list) = app.member_lists.get(guild) {
        return list
            .sections()
            .into_iter()
            .map(|section| {
                let (kind, role) = match section.group.kind() {
                    MemberListGroupId::Role(id) => {
                        (MemberGroupKind::Role, record.roles.get(&id).cloned())
                    }
                    MemberListGroupId::Online | MemberListGroupId::Unknown => {
                        (MemberGroupKind::Online, None)
                    }
                    MemberListGroupId::Offline => (MemberGroupKind::Offline, None),
                };
                let (statuses, lines): (Vec<_>, Vec<_>) = section
                    .members
                    .iter()
                    .map(|listed| listed_row(app, kind, listed))
                    .unzip();
                MemberGroup {
                    kind,
                    role,
                    count: section.group.count,
                    cosmetics: section
                        .members
                        .iter()
                        .map(|listed| row_cosmetics(app, listed.member.cosmetics.as_ref()))
                        .collect(),
                    members: section
                        .members
                        .iter()
                        .map(|listed| listed.member.clone())
                        .zip(statuses)
                        .collect(),
                    lines,
                }
            })
            .collect();
    }

    // Hoisted roles, the one listed first at the front. A custom hoist order
    // (`hoist_position`) replaces the role's own position.
    let mut hoisted: Vec<&Role> = record.roles.values().filter(|role| role.hoist).collect();
    hoisted.sort_by_key(|role| {
        (
            Reverse(role.hoist_position.unwrap_or(role.position)),
            role.id,
        )
    });
    let rank: HashMap<Snowflake, usize> = hoisted
        .iter()
        .enumerate()
        .map(|(index, role)| (role.id, index))
        .collect();

    let mut by_role: Vec<Vec<Entry<'_>>> = hoisted.iter().map(|_| Vec::new()).collect();
    let mut online = Vec::new();
    let mut offline = Vec::new();
    for member in record.members.values() {
        let status = status_of(app, member.user.id());
        let entry = Entry {
            sort_key: display_name(app, member.user.id(), Some(guild)).to_lowercase(),
            member,
            status,
        };
        let bucket = if is_offline(&entry.status) {
            &mut offline
        } else {
            match member.roles.iter().filter_map(|id| rank.get(id)).min() {
                Some(index) => &mut by_role[*index],
                None => &mut online,
            }
        };
        bucket.push(entry);
    }

    let groups = hoisted
        .into_iter()
        .zip(by_role)
        .map(|(role, entries)| (MemberGroupKind::Role, Some(role.clone()), entries))
        .chain([
            (MemberGroupKind::Online, None, online),
            (MemberGroupKind::Offline, None, offline),
        ]);
    groups
        .filter(|(_, _, entries)| !entries.is_empty())
        .map(|(kind, role, mut entries)| {
            entries.sort_by(|a, b| {
                (&a.sort_key, a.member.user.id()).cmp(&(&b.sort_key, b.member.user.id()))
            });
            MemberGroup {
                kind,
                role,
                count: entries.len() as u64,
                cosmetics: entries
                    .iter()
                    .map(|entry| row_cosmetics(app, entry.member.cosmetics.as_ref()))
                    .collect(),
                // Built from the account-wide store, as the groups are: they agree.
                lines: entries
                    .iter()
                    .map(|entry| global_lines(app, entry.member.user.id(), &entry.status))
                    .collect(),
                members: entries
                    .into_iter()
                    .map(|entry| (entry.member.clone(), entry.status))
                    .collect(),
            }
        })
        .collect()
}

struct Entry<'a> {
    sort_key: String,
    member: &'a GuildMember,
    status: UserStatus,
}

fn is_offline(status: &UserStatus) -> bool {
    matches!(status, UserStatus::Offline | UserStatus::Invisible)
}

/// The status and lines of a row of the server's list in a group of `kind` (#1537): what the
/// row's own entry carried (a row that carried none: the account-wide store), held to the
/// group's side of online/offline. An "Offline" row is drawn offline with no lines whatever
/// another source says; a row of an online group that would say offline is drawn online.
///
/// The user's own row is the exception: it shows the own presence at once
/// ([`status_of`]: the chosen status, idle while away), whichever section it sits in, as
/// before #1537. Until the server's `SYNC` moves it, a user who just went invisible is drawn
/// offline (dimmed, no dot, no lines) in an online section, and one who just came back is
/// drawn with their status and lines in "Offline": the user's own truth, never another
/// source's.
fn listed_row(app: &App, kind: MemberGroupKind, listed: &ListedMember) -> (UserStatus, RowLines) {
    let user_id = listed.member.user.id();
    let own = app.session.user().is_some_and(|user| user.id == user_id);
    if own {
        let status = status_of(app, user_id);
        let lines = global_lines(app, user_id, &status);
        return (status, lines);
    }
    let (said, lines) = match &listed.presence {
        Some(presence) => (
            presence.status.clone(),
            RowLines {
                custom_status: custom_view(app, presence.custom_status.as_ref()),
                activity: presence
                    .activity
                    .as_ref()
                    .map(|activity| activity_view(app, activity)),
            },
        ),
        _ => {
            let status = status_of(app, user_id);
            let lines = global_lines(app, user_id, &status);
            (status, lines)
        }
    };
    match kind {
        MemberGroupKind::Offline if is_offline(&said) => (said, RowLines::default()),
        MemberGroupKind::Offline => (UserStatus::Offline, RowLines::default()),
        MemberGroupKind::Role | MemberGroupKind::Online if is_offline(&said) => {
            (UserStatus::Online, RowLines::default())
        }
        MemberGroupKind::Role | MemberGroupKind::Online => (said, lines),
    }
}

/// The lines of `user_id` from the account-wide store, for a row showing `status`: none on an
/// offline row; no game on the user's own (see [`RowLines::activity`]).
fn global_lines(app: &App, user_id: Snowflake, status: &UserStatus) -> RowLines {
    if is_offline(status) {
        return RowLines::default();
    }
    RowLines {
        custom_status: custom_status(app, user_id),
        activity: activity_of(app, user_id),
    }
}

/// The games the rows of `guild`'s server list show (#1537), with their users, in list
/// order: `None` while the guild shows no server list (the list is then built from the
/// account-wide store). The user's own row is not in it ([`RowLines::activity`]). Cheaper
/// than [`member_list`]: no row is built.
#[must_use]
pub fn listed_games(app: &App, guild: Snowflake) -> Option<Vec<(Snowflake, ActivityView)>> {
    let record = app.guilds.by_id.get(&guild)?;
    if record.unavailable {
        return None;
    }
    let list = app.member_lists.get(guild)?;
    Some(
        list.sections()
            .into_iter()
            .filter(|section| section.group.kind() != MemberListGroupId::Offline)
            .flat_map(|section| section.members)
            .filter_map(|listed| {
                let user_id = listed.member.user.id();
                let kind = MemberGroupKind::Online;
                let (_, lines) = listed_row(app, kind, listed);
                lines.activity.map(|activity| (user_id, activity))
            })
            .collect(),
    )
}

/// The status to show for a user.
///
/// For everyone else that is what the gateway reported. The gateway does not send a client
/// its own presence, so for the logged-in user it is the presence the client sends
/// ([`own_status`](crate::presence::own_status): the chosen status, idle over online while
/// away), or before the settings arrive online: the client is connected.
#[must_use]
pub fn status_of(app: &App, user_id: Snowflake) -> UserStatus {
    // Once the settings are in, the user's own is what op 3 says (idle while away).
    if app.session.user().is_some_and(|user| user.id == user_id)
        && let Some(status) = crate::presence::own_status(app)
    {
        return status;
    }
    if let Some(status) = app.presence.by_user.get(&user_id) {
        return status.clone();
    }
    if app.session.user().is_some_and(|user| user.id == user_id) {
        return app
            .session
            .user_settings
            .as_ref()
            .map_or(UserStatus::Online, |settings| settings.status());
    }
    UserStatus::Offline
}

/// What to call a user (`getNickname`, `NicknameUtils.ts:85-115`): the nickname in
/// `guild`, else the nickname the user gave this friend (Daily use 15), else the display
/// name they chose, else the username. Empty names count as not set. [`UNKNOWN_USER_NAME`]
/// when the client has never seen the user.
#[must_use]
pub fn display_name(app: &App, user_id: Snowflake, guild: Option<Snowflake>) -> String {
    let member = guild
        .and_then(|guild| app.guilds.by_id.get(&guild))
        .and_then(|record| record.members.get(&user_id));
    // The user store is refreshed by more events than the member record; prefer it.
    let user = app
        .users
        .get(user_id)
        .or_else(|| member.and_then(|member| member.user.full()));

    let nick = member.and_then(|member| member.nick.as_deref());
    let friend = crate::social::friend_nickname(app, user_id);
    let global_name = user.and_then(|user| user.global_name.as_deref());
    let username = user.map(|user| user.username.as_str());
    [nick, friend, global_name, username]
        .into_iter()
        .flatten()
        .find(|name| !name.is_empty())
        .unwrap_or(UNKNOWN_USER_NAME)
        .to_owned()
}

/// The picture of a role's icon (`RoleIcon.tsx`, `resolveRoleIconSource`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleIconImage {
    /// The uploaded icon on the media proxy ([`crate::media_urls::role_icon`]), drawn at the
    /// icon's full size.
    Uploaded(url::Url),
    /// A Unicode emoji (its Twemoji picture), drawn a little smaller (`EMOJI_IMAGE_SIZE`).
    Emoji(url::Url),
}

impl RoleIconImage {
    /// The picture's URL.
    #[must_use]
    pub fn url(&self) -> &url::Url {
        match self {
            Self::Uploaded(url) | Self::Emoji(url) => url,
        }
    }
}

/// A role icon next to a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleIconModel {
    pub role_id: Snowflake,
    /// The tooltip (the role's name).
    pub name: String,
    pub image: RoleIconImage,
}

/// The icon of `role` at `pixels` (the CSS size times the scale), when it has one the client
/// can draw.
#[must_use]
pub fn role_icon(app: &App, role: &Role, pixels: u32) -> Option<RoleIconModel> {
    let crate::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return None;
    };
    let image = match (&role.icon, &role.unicode_emoji) {
        (Some(icon), _) => RoleIconImage::Uploaded(crate::media_urls::role_icon(
            endpoints, role.id, icon, pixels,
        )?),
        // `normalizeEmojiNameToSurrogate`: `:name:` or a name to its emoji, else as it is.
        (None, Some(emoji)) => {
            let trimmed = emoji.trim();
            let name = trimmed
                .strip_prefix(':')
                .and_then(|rest| rest.strip_suffix(':'))
                .filter(|name| !name.is_empty())
                .unwrap_or(trimmed);
            let surrogates = flaxative_emoji::dataset()
                .by_name(name)
                .map_or(trimmed, flaxative_emoji::Emoji::surrogates);
            RoleIconImage::Emoji(crate::media_urls::twemoji(endpoints, surrogates)?)
        }
        (None, None) => return None,
    };
    Some(RoleIconModel {
        role_id: role.id,
        name: role.name.clone(),
        image,
    })
}

/// `GuildMember.getIconRole`: the icon of `user`'s highest role in `guild` that has an icon
/// or an emoji, shown next to their name in messages (`UserMessage.tsx:179`, at 20 px).
#[must_use]
pub fn member_role_icon(
    app: &App,
    guild: Snowflake,
    user: Snowflake,
    pixels: u32,
) -> Option<RoleIconModel> {
    let record = app.guilds.by_id.get(&guild)?;
    let member = record.members.get(&user)?;
    let role = member
        .roles
        .iter()
        .filter_map(|role| record.roles.get(role))
        .filter(|role| role.icon.is_some() || role.unicode_emoji.is_some())
        .max_by_key(|role| (role.position, Reverse(role.id)))?;
    role_icon(app, role, pixels)
}
