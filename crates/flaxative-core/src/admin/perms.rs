//! The rules every other part of the administration asks (spec §3.2, §3.4, §3.5, §7): role
//! hierarchy, who may manage whom, which tabs show. No other module compares role
//! positions.
//!
//! Each rule is the original's:
//!
//! - `fluxer_app/src/features/permissions/utils/PermissionUtils.ts:185-219`
//!   (`isRoleHigher`, `getHighestRole`, `canManageTargetUser`);
//! - `fluxer_app/src/features/permissions/hooks/useRoleHierarchy.ts` (`canManageRole`,
//!   `canManageTarget`);
//! - `fluxer_app/src/features/guild/components/modals/guild_tabs/GuildRolesTab.tsx:220-232`
//!   (`isRoleLocked`);
//! - `fluxer_app/src/features/guild/utils/GuildModerationCapabilityUtils.ts` and
//!   `fluxer_app/src/features/ui/action_menu/GuildMemberContextMenu.tsx:83-116` (what the
//!   member menu offers);
//! - `fluxer_app/src/features/user/components/settings_utils/GuildSettingsConstants.ts`
//!   (community tabs), `fluxer_app/src/features/channel/utils/ChannelSettingsModalUtils.ts`
//!   (channel tabs);
//! - `fluxer_app/src/features/threads/state/ThreadGuilds.ts` (`isActive`).
//!
//! The user is the logged-in user; a rule asked while logged out, or about a guild or channel
//! the client does not know, allows nothing.

use fluxer_proto::{Channel, ChannelType, Permissions, Role, Snowflake};

use super::channel::ChannelTab;
use super::guild::GuildTab;
use crate::app::App;
use crate::channels::Channels;
use crate::guilds::{GuildRecord, Guilds};

/// What the member menu may offer for one member (spec §3.5): the rows of
/// `GuildMemberContextMenu.tsx` this sub-project builds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModerationCaps {
    /// "Change nickname": one's own with CHANGE_NICKNAME while not timed out; another's with
    /// MANAGE_NICKNAMES over a member the user manages.
    pub nickname: bool,
    /// "Roles ▸" as checkboxes: MANAGE_ROLES, a known member and a role besides @everyone.
    /// Each checkbox is further enabled by [`can_manage_role`].
    pub roles: bool,
    /// "Timeout" or "Remove timeout".
    pub timeout: TimeoutCap,
    /// "Kick member".
    pub kick: bool,
    /// "Ban member"; the only row that needs no member record.
    pub ban: bool,
    /// "Transfer ownership": the user owns the guild, the target is a member, neither the
    /// user nor a bot.
    pub transfer: bool,
}

/// The timeout row of the member menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimeoutCap {
    /// Not offered.
    #[default]
    No,
    /// "Timeout": the member is not timed out.
    Timeout,
    /// "Remove timeout": the member's timeout is running.
    Remove,
}

/// The logged-in user's id.
fn me(app: &App) -> Option<Snowflake> {
    app.session.user().map(|user| user.id)
}

fn record(app: &App, guild_id: Snowflake) -> Option<&GuildRecord> {
    app.guilds.by_id.get(&guild_id)
}

/// Whether `user_id` owns the guild.
fn is_owner(record: &GuildRecord, user_id: Snowflake) -> bool {
    record.guild.owner_id == user_id
}

/// The user's permissions in the guild as a whole.
fn guild_permissions(app: &App, guild_id: Snowflake) -> Permissions {
    me(app).map_or(Permissions::empty(), |me| {
        app.guilds.guild_permissions(me, guild_id)
    })
}

/// `user_id`'s highest role in the guild (`getHighestRole`): of the roles the member holds,
/// the highest position, an equal position going to the lower id. Never @everyone, which
/// no member holds by name; `None` for a member without roles or not in the member cache.
#[must_use]
pub fn highest_role(app: &App, guild_id: Snowflake, user_id: Snowflake) -> Option<&Role> {
    highest_role_in(&app.guilds, guild_id, user_id)
}

/// [`highest_role`] over the guild store a reducer holds.
pub(crate) fn highest_role_in(
    guilds: &Guilds,
    guild_id: Snowflake,
    user_id: Snowflake,
) -> Option<&Role> {
    let record = guilds.by_id.get(&guild_id)?;
    let member = record.members.get(&user_id)?;
    member
        .roles
        .iter()
        .filter_map(|id| record.roles.get(id))
        .reduce(|best, role| {
            if is_role_higher(role, best) {
                role
            } else {
                best
            }
        })
}

/// Whether role `a` is above role `b` (`isRoleHigher` without its owner shortcut): the
/// higher position wins; at an equal position the lower id is the higher role. A role is
/// not above itself.
#[must_use]
pub fn is_role_higher(a: &Role, b: &Role) -> bool {
    if a.position == b.position {
        a.id < b.id
    } else {
        a.position > b.position
    }
}

/// Whether the user's place in the hierarchy lets them manage `role`
/// (`useRoleHierarchy.canManageRole`): the owner manages every role; otherwise the user's
/// highest role must be above it. MANAGE_ROLES is the caller's to check, as in the
/// original (the member menu's checkboxes; [`is_role_locked`] checks it).
#[must_use]
pub fn can_manage_role(app: &App, guild_id: Snowflake, role: &Role) -> bool {
    let (Some(me), Some(record)) = (me(app), record(app, guild_id)) else {
        return false;
    };
    if is_owner(record, me) {
        return true;
    }
    highest_role(app, guild_id, me).is_some_and(|highest| is_role_higher(highest, role))
}

/// Whether the user may manage the member `user_id` (`useRoleHierarchy.canManageTarget`):
/// never oneself; the owner manages everyone else, nobody manages the owner; otherwise the
/// member must be known and the user's highest role above the member's (a member without
/// roles is below any role, a user without roles manages nobody).
#[must_use]
pub fn can_manage_target(app: &App, guild_id: Snowflake, user_id: Snowflake) -> bool {
    let (Some(me), Some(record)) = (me(app), record(app, guild_id)) else {
        return false;
    };
    if user_id == me {
        return false;
    }
    if is_owner(record, me) {
        return true;
    }
    if is_owner(record, user_id) || !record.members.contains_key(&user_id) {
        return false;
    }
    match (
        highest_role(app, guild_id, me),
        highest_role(app, guild_id, user_id),
    ) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(mine), Some(theirs)) => is_role_higher(mine, theirs),
    }
}

/// Whether `role` is locked in the Roles tab (`GuildRolesTab.isRoleLocked`): it cannot be
/// edited, dragged or dropped across. Never for the owner, never @everyone; always without
/// MANAGE_ROLES or without a role; otherwise when the user's highest role is not above it.
#[must_use]
pub fn is_role_locked(app: &App, guild_id: Snowflake, role: &Role) -> bool {
    is_role_locked_with(&app.guilds, me(app), guild_id, role)
}

/// [`is_role_locked`] over the parts of the store a reducer holds.
pub(crate) fn is_role_locked_with(
    guilds: &Guilds,
    me: Option<Snowflake>,
    guild_id: Snowflake,
    role: &Role,
) -> bool {
    let (Some(me), Some(record)) = (me, guilds.by_id.get(&guild_id)) else {
        return true;
    };
    if is_owner(record, me) || role.id == guild_id {
        return false;
    }
    if !guilds
        .guild_permissions(me, guild_id)
        .contains(Permissions::MANAGE_ROLES)
    {
        return true;
    }
    highest_role_in(guilds, guild_id, me).is_none_or(|highest| !is_role_higher(highest, role))
}

/// Whether the member `user_id`'s timeout is running at the store's clock
/// (`GuildMember.isTimedOut`).
fn is_timed_out(app: &App, record: &GuildRecord, user_id: Snowflake) -> bool {
    record
        .members
        .get(&user_id)
        .and_then(|member| member.communication_disabled_until)
        .is_some_and(|until| until.unix_millis() > app.notif_settings.now().unix_millis())
}

/// Whether `user_id` is a bot, by their member record or the user cache.
fn is_bot(app: &App, record: &GuildRecord, user_id: Snowflake) -> bool {
    record
        .members
        .get(&user_id)
        .and_then(|member| member.user.full())
        .map(|user| user.bot)
        .or_else(|| app.users.get(user_id).map(|user| user.bot))
        .unwrap_or(false)
}

/// What the member menu offers the user for the member `user_id`
/// (`useGuildMemberModerationCapabilities`, `GuildMemberContextMenu`): see
/// [`ModerationCaps`]. Kick, timeout, nickname, transfer and the role checkboxes need the
/// member in the cache; the ban does not (it still needs [`can_manage_target`], which only
/// the owner has over an uncached member).
#[must_use]
pub fn moderation_caps(app: &App, guild_id: Snowflake, user_id: Snowflake) -> ModerationCaps {
    let (Some(me), Some(record)) = (me(app), record(app, guild_id)) else {
        return ModerationCaps::default();
    };
    let mine = guild_permissions(app, guild_id);
    let is_self = user_id == me;
    let member = record.members.contains_key(&user_id);
    let manages = can_manage_target(app, guild_id, user_id);
    // `PermissionUtils.can(ADMINISTRATOR, target, guild)`: the owner counts as one.
    let target_admin = app
        .guilds
        .guild_permissions(user_id, guild_id)
        .contains(Permissions::ADMINISTRATOR);
    let timed_out = is_timed_out(app, record, user_id);
    let moderates = !is_self && manages;

    let nickname = member
        && ((is_self && mine.contains(Permissions::CHANGE_NICKNAME) && !timed_out)
            || (mine.contains(Permissions::MANAGE_NICKNAMES) && manages));
    let has_roles = record.roles.keys().any(|id| *id != guild_id);
    let can_timeout =
        member && moderates && mine.contains(Permissions::MODERATE_MEMBERS) && !target_admin;
    ModerationCaps {
        nickname,
        roles: member && has_roles && mine.contains(Permissions::MANAGE_ROLES),
        timeout: match (can_timeout, timed_out) {
            (false, _) => TimeoutCap::No,
            (true, false) => TimeoutCap::Timeout,
            (true, true) => TimeoutCap::Remove,
        },
        kick: member && moderates && mine.contains(Permissions::KICK_MEMBERS),
        ban: moderates && mine.contains(Permissions::BAN_MEMBERS),
        transfer: member && !is_self && is_owner(record, me) && !is_bot(app, record, user_id),
    }
}

/// The community settings tabs the user may open, in the original's order
/// (`GuildSettingsConstants.ts`): Overview (MANAGE_GUILD), Roles (MANAGE_ROLES), Moderation
/// (MANAGE_GUILD), the "Expressions" group's Banners (CREATE_EXPRESSIONS or
/// MANAGE_EXPRESSIONS, and only while the server has member cosmetics; Member cosmetics
/// plan Task 21), then the "People" group: Members (MANAGE_GUILD; a link to the members
/// page), Invites (MANAGE_GUILD), Bans (BAN_MEMBERS). The tabs sub-project 10 builds
/// (Activity log, Emoji, Stickers, Soundboard, Explore, Vanity URL, Webhooks) are omitted.
#[must_use]
pub fn settings_tabs(app: &App, guild_id: Snowflake) -> Vec<GuildTab> {
    settings_tabs_with(
        &app.guilds,
        app.cosmetics_supported(),
        app.guild_tags_shown(),
        app.session.soundboard.is_supported(),
        me(app),
        guild_id,
    )
}

/// [`settings_tabs`] over the parts of the store a reducer holds; `cosmetics` is
/// [`App::cosmetics_supported`].
pub(crate) fn settings_tabs_with(
    guilds: &Guilds,
    cosmetics: bool,
    tags: bool,
    soundboard: bool,
    me: Option<Snowflake>,
    guild_id: Snowflake,
) -> Vec<GuildTab> {
    let (Some(me), true) = (me, guilds.by_id.contains_key(&guild_id)) else {
        return Vec::new();
    };
    let mine = guilds.guild_permissions(me, guild_id);
    let banners = if cosmetics {
        Permissions::CREATE_EXPRESSIONS | Permissions::MANAGE_EXPRESSIONS
    } else {
        Permissions::empty()
    };
    [
        (GuildTab::Overview, Permissions::MANAGE_GUILD),
        // The community's tag (#1530): only on a server with community tags.
        (GuildTab::Tag, Permissions::MANAGE_GUILD),
        (GuildTab::Roles, Permissions::MANAGE_ROLES),
        (GuildTab::Moderation, Permissions::MANAGE_GUILD),
        // `GuildSettingsConstants.ts`: either expression permission (#1573).
        (
            GuildTab::Soundboard,
            Permissions::CREATE_EXPRESSIONS | Permissions::MANAGE_EXPRESSIONS,
        ),
        (GuildTab::Banners, banners),
        (GuildTab::Members, Permissions::MANAGE_GUILD),
        (GuildTab::Invites, Permissions::MANAGE_GUILD),
        (GuildTab::Bans, Permissions::BAN_MEMBERS),
    ]
    .into_iter()
    .filter(|(tab, _)| *tab != GuildTab::Tag || tags)
    .filter(|(tab, _)| *tab != GuildTab::Soundboard || soundboard)
    .filter(|(tab, needed)| {
        if matches!(tab, GuildTab::Banners | GuildTab::Soundboard) {
            // Either permission; none without the capability.
            mine.intersects(*needed)
        } else {
            mine.contains(*needed)
        }
    })
    .map(|(tab, _)| tab)
    .collect()
}

/// Whether "Delete community" shows: the owner only.
///
/// Never for the instance's stock community (`GuildCommunityUtils.isStockCommunityGuild`:
/// the one every user joins on a single-community instance).
#[must_use]
pub fn can_delete_guild(app: &App, guild_id: Snowflake) -> bool {
    if app.session.stock_community == Some(guild_id) {
        return false;
    }
    match (me(app), record(app, guild_id)) {
        (Some(me), Some(record)) => is_owner(record, me),
        _ => false,
    }
}

/// The channel settings tabs the user may open for `channel_id`, in the original's order
/// (`ChannelSettingsModalUtils.getAvailableTabs`), each by the user's permissions in that
/// channel: Overview (MANAGE_CHANNELS, or UPDATE_RTC_REGION on a voice channel),
/// Permissions (MANAGE_ROLES), Invites (MANAGE_CHANNELS). A category has Overview and
/// Permissions; so do forum and media channels, whose Overview is the minimal one of spec
/// §17 Q9's alternative (name, guidelines, post slowmode): without it they could not be
/// renamed. Their Invites tab (the original's) is not built yet. Webhooks are sub-project
/// 10's. Threads, DMs and unknown channels
/// have none.
#[must_use]
pub fn channel_tabs(app: &App, channel_id: Snowflake) -> Vec<ChannelTab> {
    channel_tabs_with(&app.guilds, &app.channels, me(app), channel_id)
}

/// [`channel_tabs`] over the parts of the store a reducer holds.
pub(crate) fn channel_tabs_with(
    guilds: &Guilds,
    channels: &Channels,
    me: Option<Snowflake>,
    channel_id: Snowflake,
) -> Vec<ChannelTab> {
    let Some(channel) = channels.by_id.get(&channel_id) else {
        return Vec::new();
    };
    let (Some(guild_id), Some(me)) = (channel.guild_id, me) else {
        return Vec::new();
    };
    if !guilds.by_id.contains_key(&guild_id) {
        return Vec::new();
    }
    let types: &[ChannelTab] = match channel.r#type {
        ChannelType::GuildText
        | ChannelType::GuildAnnouncement
        | ChannelType::GuildLink
        | ChannelType::GuildVoice => &[
            ChannelTab::Overview,
            ChannelTab::Permissions,
            ChannelTab::Invites,
        ],
        ChannelType::GuildCategory | ChannelType::GuildForum | ChannelType::GuildMedia => {
            &[ChannelTab::Overview, ChannelTab::Permissions]
        }
        _ => &[],
    };
    let mine = guilds.permissions_in(me, channel);
    types
        .iter()
        .copied()
        .filter(|tab| channel_tab_allowed(channel, *tab, mine))
        .collect()
}

fn channel_tab_allowed(channel: &Channel, tab: ChannelTab, mine: Permissions) -> bool {
    match tab {
        ChannelTab::Overview => {
            mine.contains(Permissions::MANAGE_CHANNELS)
                || (channel.r#type == ChannelType::GuildVoice
                    && mine.contains(Permissions::UPDATE_RTC_REGION))
        }
        ChannelTab::Permissions => mine.contains(Permissions::MANAGE_ROLES),
        ChannelTab::Invites => mine.contains(Permissions::MANAGE_CHANNELS),
    }
}

/// Whether the user may manage the guild's channels (MANAGE_CHANNELS): drag to reorder,
/// delete, duplicate.
#[must_use]
pub fn can_manage_channels(app: &App, guild_id: Snowflake) -> bool {
    record(app, guild_id).is_some()
        && guild_permissions(app, guild_id).contains(Permissions::MANAGE_CHANNELS)
}

/// Whether threads are active for the guild (`ThreadGuilds.isActive`), the same test Text
/// chat uses: the guild's snapshot carried `threads`.
#[must_use]
pub fn threads_active(app: &App, guild_id: Snowflake) -> bool {
    app.chat.threads.enabled.contains(&guild_id)
}
