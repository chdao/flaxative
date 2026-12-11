//! The member list of a guild, and what to call a user.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::ops::Range;

use flaxative_i18n::{msg, t};
use fluxer_proto::gateway::{MemberListGroup, MemberListGroupId};
use fluxer_proto::{GuildMember, Role, Snowflake, UserStatus};

use crate::app::App;
use crate::guilds::GuildRecord;
use crate::member_list::layout::{MAX_ROWS, RowKind};
use crate::member_list::{ListedMember, MemberListRow};
use crate::presence::{
    ActivityView, CustomStatusView, activity_of, activity_view, custom_status, custom_view,
};
use crate::selectors::cosmetics::{RowCosmetics, row_cosmetics};

/// Shown for a user id the client knows nothing about.
pub const UNKNOWN_USER_NAME: &str = msg!("Unknown User");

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
                let (kind, role) = group_kind(record, section.group);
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

    fallback_groups(app, guild, record)
}

/// What a group of the server's list collects, and its hoisted role.
fn group_kind(record: &GuildRecord, group: &MemberListGroup) -> (MemberGroupKind, Option<Role>) {
    match group.kind() {
        MemberListGroupId::Role(id) => (MemberGroupKind::Role, record.roles.get(&id).cloned()),
        MemberListGroupId::Online | MemberListGroupId::Unknown => (MemberGroupKind::Online, None),
        MemberListGroupId::Offline => (MemberGroupKind::Offline, None),
    }
}

/// The list built from the members the client has (`READY` and the member events), the way
/// the server builds it: for a guild the server has sent no list for.
fn fallback_groups(app: &App, guild: Snowflake, record: &GuildRecord) -> Vec<MemberGroup> {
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

/// The rows of a member list between two row indexes ([`member_window`]): what the windowed
/// list draws, never more (member list ranges spec §5.6, §9).
#[derive(Clone, Debug, PartialEq)]
pub struct MemberWindow {
    /// Every group with members, in list order: what a [`WindowRow::Header`] points at, and
    /// what the list's height is laid out from.
    pub groups: Vec<WindowGroup>,
    /// The rows of the whole list (headers included), at most
    /// [`MAX_ROWS`](crate::member_list::layout::MAX_ROWS).
    pub total_rows: u64,
    /// The row of `rows[0]`: the start asked for, cut to the list.
    pub first: u64,
    /// The rows asked for that lie inside the list, in order.
    pub rows: Vec<WindowRow>,
}

/// One group of a [`MemberWindow`]: a header's label and number.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowGroup {
    pub kind: MemberGroupKind,
    /// The hoisted role of a [`MemberGroupKind::Role`] group; `None` for the other two, and
    /// for a role the client does not know.
    pub role: Option<Role>,
    /// How many members the group has, the ones not loaded included.
    pub count: u64,
}

/// One row of a [`MemberWindow`].
#[derive(Clone, Debug, PartialEq)]
pub enum WindowRow {
    /// The header of [`MemberWindow::groups`]`[i]`: known from the groups, whether or not
    /// its row is held.
    Header(usize),
    /// A member row the client holds.
    Member(Box<WindowMember>),
    /// A member row the client does not hold (yet): a placeholder.
    Missing,
}

/// A member row of a [`MemberWindow`]: what [`MemberGroup`] gives for one row.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowMember {
    pub member: GuildMember,
    /// The row's own status, held to its group's side of online/offline (#1537).
    pub status: UserStatus,
    /// What the row shows under the name, from the same presence as `status`.
    pub lines: RowLines,
    /// What the row draws for the member's cosmetics (see [`MemberGroup::cosmetics`]).
    pub cosmetics: Option<RowCosmetics>,
}

/// The rows `rows` of the list shown in `guild`: the server's list, else the list built from
/// the members the client has (every row held, as [`member_list`] builds it). `None` for an
/// unknown or unavailable guild.
///
/// With a server list it costs the rows asked for (each a binary search over the groups and
/// a lookup of the rows held), never the list's length: it never builds the list's
/// sections. A range past the list, or one whose start is past its end, gives no row.
#[must_use]
pub fn member_window(app: &App, guild: Snowflake, rows: Range<u64>) -> Option<MemberWindow> {
    let record = app.guilds.by_id.get(&guild)?;
    if record.unavailable {
        return None;
    }
    let Some(list) = app.member_lists.get(guild) else {
        return Some(fallback_window(app, guild, record, rows));
    };
    let groups: Vec<(MemberGroupKind, Option<Role>)> = list
        .groups
        .iter()
        .map(|group| group_kind(record, group))
        .collect();
    let layout = list.layout();
    let total_rows = layout.total_rows();
    let first = rows.start.min(total_rows);
    let end = rows.end.clamp(first, total_rows);
    let mut held = list.rows_in(first..end).peekable();
    let mut window = Vec::with_capacity(usize::try_from(end - first).unwrap_or(0));
    for index in first..end {
        // The held row at `index`, if any: `held` yields in ascending order.
        while held.next_if(|(at, _)| *at < index).is_some() {}
        let row = held.next_if(|(at, _)| *at == index).map(|(_, row)| row);
        window.push(match layout.kind(index) {
            RowKind::Header { group } => WindowRow::Header(group),
            RowKind::Member { group, .. } => match row {
                Some(MemberListRow::Member(listed)) => {
                    // A list without groups lists online members (as `listed_games` reads it).
                    let kind = groups
                        .get(group)
                        .map_or(MemberGroupKind::Online, |(kind, _)| *kind);
                    let (status, lines) = listed_row(app, kind, listed);
                    WindowRow::Member(Box::new(WindowMember {
                        member: listed.member.clone(),
                        status,
                        lines,
                        cosmetics: row_cosmetics(app, listed.member.cosmetics.as_ref()),
                    }))
                }
                Some(MemberListRow::Group(_)) | None => WindowRow::Missing,
            },
            RowKind::Past => break,
        });
    }
    Some(MemberWindow {
        groups: list
            .groups
            .iter()
            .zip(groups)
            .map(|(group, (kind, role))| WindowGroup {
                kind,
                role,
                count: group.count,
            })
            .collect(),
        total_rows,
        first,
        rows: window,
    })
}

/// [`member_window`] over the list built from the members the client has: each group a
/// header row then a row per member, every row held. Laid out like the server's list, and
/// cut at [`MAX_ROWS`] the same way.
fn fallback_window(
    app: &App,
    guild: Snowflake,
    record: &GuildRecord,
    rows: Range<u64>,
) -> MemberWindow {
    let built = fallback_groups(app, guild, record);
    let total_rows = built
        .iter()
        .fold(0u64, |rows, group| {
            rows.saturating_add(group.count.saturating_add(1))
        })
        .min(MAX_ROWS);
    let first = rows.start.min(total_rows);
    let end = rows.end.clamp(first, total_rows);
    let mut window = Vec::new();
    let mut groups = Vec::with_capacity(built.len());
    let mut header = 0u64;
    for (index, group) in built.into_iter().enumerate() {
        let next = header.saturating_add(group.count.saturating_add(1));
        groups.push(WindowGroup {
            kind: group.kind,
            role: group.role,
            count: group.count,
        });
        if next > first && header < end {
            if (first..end).contains(&header) {
                window.push(WindowRow::Header(index));
            }
            let members = group
                .members
                .into_iter()
                .zip(group.lines)
                .zip(group.cosmetics);
            for (nth, (((member, status), lines), cosmetics)) in members.enumerate() {
                let row = header.saturating_add(1).saturating_add(nth as u64);
                if row >= end {
                    break;
                }
                if row >= first {
                    window.push(WindowRow::Member(Box::new(WindowMember {
                        member,
                        status,
                        lines,
                        cosmetics,
                    })));
                }
            }
        }
        header = next;
    }
    MemberWindow {
        groups,
        total_rows,
        first,
        rows: window,
    }
}

/// The rows the Activity section draws on (member list ranges spec §5.5): rows 0–99, the
/// range that is always subscribed.
const RESIDENT_ROWS: Range<u64> = 0..100;

/// The members of rows 0–99 of the list shown in `guild` whose row shows a game, in row
/// order: the Activity section's players (member list ranges spec §5.5). The user's own row
/// is never among them ([`RowLines::activity`]: the UI reads the own broadcast, with
/// [`resident_has`]). Empty for an unknown or unavailable guild.
#[must_use]
pub fn resident_players(app: &App, guild: Snowflake) -> Vec<WindowMember> {
    let me = app.session.user().map(|user| user.id);
    member_window(app, guild, RESIDENT_ROWS)
        .map(|window| window.rows)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| match row {
            WindowRow::Member(member)
                if member.lines.activity.is_some() && Some(member.member.user.id()) != me =>
            {
                Some(*member)
            }
            _ => None,
        })
        .collect()
}

/// Whether one of rows 0–99 of the list shown in `guild` is `user`'s (for the Activity
/// section's clock, `clock_shown`). False for an unknown or unavailable guild. Builds no row.
#[must_use]
pub fn resident_has(app: &App, guild: Snowflake, user: Snowflake) -> bool {
    let Some(record) = app.guilds.by_id.get(&guild) else {
        return false;
    };
    if record.unavailable {
        return false;
    }
    match app.member_lists.get(guild) {
        Some(list) => list.rows_in(RESIDENT_ROWS).any(|(_, row)| {
            matches!(row, MemberListRow::Member(listed) if listed.member.user.id() == user)
        }),
        None => fallback_window(app, guild, record, RESIDENT_ROWS)
            .rows
            .iter()
            .any(|row| matches!(row, WindowRow::Member(member) if member.member.user.id() == user)),
    }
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
        .unwrap_or(t(UNKNOWN_USER_NAME))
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
