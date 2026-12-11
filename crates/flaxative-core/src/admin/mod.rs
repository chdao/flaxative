//! Server administration (Server administration spec §4, §6): community and channel
//! settings, roles, member moderation, bans, invites, permission overrides, channel reorder
//! and the identity check, one file per area, one state value, `app.admin`.
//!
//! Server administration 9a lands the ports: every action ([`AdminAction`]), the requests and
//! answers ([`ApiRequest`](crate::ApiRequest) and [`ApiResult`](crate::ApiResult)), the
//! store confirms ([`Confirm`](crate::chat::Confirm)) and the state skeleton of spec §6.1,
//! with stub reducers wired into [`App::apply`](crate::App::apply) and stub selectors that
//! answer empty models. The later core tasks (9b–20) fill one file each.
//!
//! [`perms`] holds every rule about roles and hierarchy: no other module compares role
//! positions.

pub mod bans;
pub mod channel;
pub mod form;
pub mod forum_settings;
pub mod guild;
pub mod invites;
pub mod members;
pub mod overwrites;
pub mod perm_spec;
pub mod perms;
pub mod reorder;
pub mod retention;
pub mod roles;
pub mod sudo;

use std::collections::HashSet;

use fluxer_proto::{Snowflake, Timestamp};

pub use bans::BanListAction;
pub use channel::{ChannelAdminAction, ChannelDraft, ChannelSettings, ChannelTab};
pub use form::{FieldEdit, Form, FormAction, Guard, ImageValue, Rebase, Unsaved, guard};
pub use guild::{GuildSettings, GuildSettingsModel, GuildTab, ModerationDraft, OverviewDraft};
pub use invites::InviteListAction;
pub use members::{
    BanForm, DateFilter, MemberAction, MemberFilters, MemberPageSort, MembersPage,
    MembersPageAction, MembersPageModel, ModerationModal,
};
pub use overwrites::{AddOverride, OverwriteAction, OverwriteTarget, OverwritesEditor, TriState};
pub use reorder::{ChannelMove, MoveTarget, PendingMove};
pub use roles::{
    PermissionGroupModel, PermissionSwitchRow, RoleAction, RoleEdit, RoleEditorModel, RoleMove,
    RoleMoveTarget, RoleRow, RolesEditor, RolesModel,
};
pub use sudo::{Sudo, SudoAction, SudoAnswer, SudoMethod, SudoPrompt};

use crate::channels::Channels;
use crate::chat::Confirm;
use crate::effect::Effects;
use crate::event::CoreEvent;
use crate::guilds::Guilds;
use crate::menus::MenuItemId;
use crate::session::Session;
use crate::users::Users;

/// The administration state (`app.admin`, spec §6.1). Everything is `None` or empty until
/// the user opens something; a logout resets it.
#[derive(Clone, Debug, Default)]
pub struct Admin {
    /// Community settings, when open.
    pub guild_settings: Option<GuildSettings>,
    /// Channel or category settings, when open.
    pub channel_settings: Option<ChannelSettings>,
    /// The members page of a guild, when it is what the main area shows.
    pub members_page: Option<MembersPage>,
    /// The moderation modal that is open, if any.
    pub moderation: Option<ModerationModal>,
    /// The duplicate-channel modal and the channel writes on their way (Server
    /// administration 16).
    pub channel_admin: channel::ChannelAdmin,
    /// What member moderation has on its way: role checkboxes, a modal's or a confirm's
    /// request, a member being fetched (Server administration 13).
    pub member_moderation: members::MemberModeration,
    /// The channel order shown before the server confirms a drop.
    pub reorder: Option<PendingMove>,
    /// The identity check.
    pub sudo: Sudo,
    /// A short confirmation shown after an action ("Copied", "Password changed", …): the
    /// last one put up, kept until the next.
    pub toast: Option<String>,
    /// How many toasts were put up: each event that sets [`Admin::toast`] counts one, the
    /// same text again included (`App::run`). The screen shows the toast when this changes
    /// (#1551).
    pub toasts: u64,
    /// The failure of the last action, in the original's words, until dismissed.
    pub error: Option<String>,
    /// The guild PATCHes on their way (Server administration 11).
    pub(crate) guild_writes: guild::GuildWrites,
    /// The roles requests on their way (Server administration 12).
    pub(crate) role_writes: roles::RoleWrites,
    /// The `seq` of the last members page search (Server administration 15).
    pub(crate) members_search_seq: u64,
    /// The Bans tab's search and requests (Server administration 14).
    pub(crate) bans_tab: bans::BansTab,
    /// The Invites tabs' date toggle, requests and countdown (Server administration 14).
    pub(crate) invites_tab: invites::InvitesTab,
}

/// Something fetched when a tab opens: a list of bans, invites, a page of members.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Loadable<T> {
    /// Not asked for yet.
    #[default]
    Idle,
    Loading,
    /// The original's text for the failure.
    Failed(String),
    Loaded(T),
}

/// A tab of either settings screen ([`AdminAction::SelectTab`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsTabRef {
    Guild(GuildTab),
    Channel(ChannelTab),
}

/// Everything the user can do in server administration (`UserAction::Admin`). Not
/// comparable, as [`UserAction`](crate::UserAction): [`SudoAction`] may carry a secret.
#[derive(Clone, Debug)]
pub enum AdminAction {
    /// Open community settings on `tab`, or (`None`) on the first tab the user may open.
    OpenGuildSettings {
        guild_id: Snowflake,
        tab: Option<GuildTab>,
    },
    /// Open channel or category settings on `tab`, or (`None`) on the first allowed.
    OpenChannelSettings {
        channel_id: Snowflake,
        tab: Option<ChannelTab>,
    },
    /// A tab of the open settings screen; flashes the bar while the form is dirty.
    SelectTab(SettingsTabRef),
    /// The close button or Escape; flashes the bar while the form is dirty.
    CloseSettings,
    /// The open tab's form and the unsaved-changes bar.
    Form(FormAction),
    /// "Delete old messages" of [`Confirm::MessageRetention`]: the open Overview's save, which
    /// turned message retention on or shortened it (#1589), sent as it is.
    ConfirmRetention,
    /// The Roles tab.
    Role(RoleAction),
    /// The member menu rows and the moderation modals.
    Member(MemberAction),
    /// The Bans tab.
    Bans(BanListAction),
    /// The community and channel Invites tabs.
    Invites(InviteListAction),
    /// The members page.
    MembersPage(MembersPageAction),
    /// Delete, duplicate, the announcement switch.
    Channel(ChannelAdminAction),
    /// The channel Permissions tab.
    Overwrite(OverwriteAction),
    /// A channel or category dropped in the sidebar.
    MoveChannel(ChannelMove),
    /// "Delete community"; without `confirmed` it asks first.
    DeleteGuild {
        guild_id: Snowflake,
        confirmed: bool,
    },
    /// The identity check.
    Sudo(SudoAction),
    /// Close the moderation modal that is open.
    CloseModal,
    /// Close the error shown by the last action.
    DismissError,
}

/// What the administration reducers read besides their own state.
pub(crate) struct AdminCtx<'a> {
    pub(crate) session: &'a Session,
    pub(crate) guilds: &'a Guilds,
    pub(crate) channels: &'a Channels,
    pub(crate) users: &'a Users,
    /// The guilds where threads are active (`ThreadGuilds.isActive`).
    pub(crate) thread_guilds: &'a HashSet<Snowflake>,
    /// The store's clock.
    pub(crate) now: Timestamp,
    /// The channel the main area shows, before this event changes it.
    pub(crate) selected_channel: Option<Snowflake>,
}

/// Every administration reducer sees every event while someone is logged in. The store's
/// one confirm is `confirm` (`app.chat.confirm`).
pub(crate) fn reduce(
    admin: &mut Admin,
    event: &CoreEvent,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    guild::reduce(admin, event, ctx, confirm, effects);
    roles::reduce(admin, event, ctx, confirm, effects);
    members::reduce(admin, event, ctx, confirm, effects);
    bans::reduce(admin, event, ctx, confirm, effects);
    invites::reduce(admin, event, ctx, confirm, effects);
    channel::reduce(admin, event, ctx, confirm, effects);
    overwrites::reduce(admin, event, ctx, confirm, effects);
    reorder::reduce(admin, event, ctx, confirm, effects);
    sudo::reduce(admin, event, ctx, confirm, effects);
    // Once every area has moved the screens: a list tab that just opened fetches its list.
    bans::sync(admin, effects);
    invites::sync(admin, effects);
}

/// The ids of the administration rows of the menus (spec §3.1 rows 36, 59–61, 63–68, and the
/// role, ban and override row menus), kebab-case as the others.
impl MenuItemId {
    pub const EDIT_CHANNEL: Self = Self::admin("edit-channel");
    pub const DUPLICATE_CHANNEL: Self = Self::admin("duplicate-channel");
    pub const DELETE_CHANNEL: Self = Self::admin("delete-channel");
    pub const EDIT_CATEGORY: Self = Self::admin("edit-category");
    pub const DELETE_CATEGORY: Self = Self::admin("delete-category");
    /// "Community settings ▸"; its rows are `community-settings-<tab>`.
    pub const COMMUNITY_SETTINGS: Self = Self::admin("community-settings");
    pub const COMMUNITY_SETTINGS_OVERVIEW: Self = Self::admin("community-settings-overview");
    pub const COMMUNITY_SETTINGS_ROLES: Self = Self::admin("community-settings-roles");
    pub const COMMUNITY_SETTINGS_MODERATION: Self = Self::admin("community-settings-moderation");
    pub const COMMUNITY_SETTINGS_MEMBERS: Self = Self::admin("community-settings-members");
    pub const COMMUNITY_SETTINGS_INVITES: Self = Self::admin("community-settings-invites");
    pub const COMMUNITY_SETTINGS_BANS: Self = Self::admin("community-settings-bans");
    pub const CHANGE_NICKNAME: Self = Self::admin("change-nickname");
    pub const TRANSFER_OWNERSHIP: Self = Self::admin("transfer-ownership");
    pub const TIMEOUT_MEMBER: Self = Self::admin("timeout-member");
    pub const REMOVE_TIMEOUT: Self = Self::admin("remove-timeout");
    pub const KICK_MEMBER: Self = Self::admin("kick-member");
    pub const BAN_MEMBER: Self = Self::admin("ban-member");
    /// "Roles ▸"; its rows are `role-<id>`.
    pub const ROLES: Self = Self::admin("roles");
    /// "Roles ▸" shown read-only, without MANAGE_ROLES (#640).
    pub const ROLES_READ_ONLY: Self = Self::admin("roles-read-only");
    pub const COPY_ROLE_ID: Self = Self::admin("copy-role-id");
    pub const DUPLICATE_ROLE: Self = Self::admin("duplicate-role");
    pub const DELETE_ROLE: Self = Self::admin("delete-role");
    pub const VIEW_BAN_DETAILS: Self = Self::admin("view-ban-details");
    pub const REVOKE_BAN: Self = Self::admin("revoke-ban");
    pub const DELETE_ROLE_OVERRIDE: Self = Self::admin("delete-role-override");
    pub const DELETE_USER_OVERRIDE: Self = Self::admin("delete-user-override");
    /// "Community settings ▸ Banners" (Member cosmetics plan, Task 21).
    pub const COMMUNITY_SETTINGS_BANNERS: Self = Self::admin("community-settings-banners");
    /// "Community settings ▸ Tag" (community tags, #1530).
    pub const COMMUNITY_SETTINGS_TAG: Self = Self::admin("community-settings-tag");
    /// "Community settings ▸ Soundboard" (#1573).
    pub const COMMUNITY_SETTINGS_SOUNDBOARD: Self = Self::admin("community-settings-soundboard");

    /// Every id above.
    pub const ADMIN_ROWS: [Self; 30] = [
        Self::EDIT_CHANNEL,
        Self::DUPLICATE_CHANNEL,
        Self::DELETE_CHANNEL,
        Self::EDIT_CATEGORY,
        Self::DELETE_CATEGORY,
        Self::COMMUNITY_SETTINGS,
        Self::COMMUNITY_SETTINGS_OVERVIEW,
        Self::COMMUNITY_SETTINGS_ROLES,
        Self::COMMUNITY_SETTINGS_MODERATION,
        Self::COMMUNITY_SETTINGS_MEMBERS,
        Self::COMMUNITY_SETTINGS_INVITES,
        Self::COMMUNITY_SETTINGS_BANS,
        Self::CHANGE_NICKNAME,
        Self::TRANSFER_OWNERSHIP,
        Self::TIMEOUT_MEMBER,
        Self::REMOVE_TIMEOUT,
        Self::KICK_MEMBER,
        Self::BAN_MEMBER,
        Self::ROLES,
        Self::COPY_ROLE_ID,
        Self::DUPLICATE_ROLE,
        Self::DELETE_ROLE,
        Self::VIEW_BAN_DETAILS,
        Self::REVOKE_BAN,
        Self::DELETE_ROLE_OVERRIDE,
        Self::DELETE_USER_OVERRIDE,
        Self::COMMUNITY_SETTINGS_BANNERS,
        Self::ROLES_READ_ONLY,
        Self::COMMUNITY_SETTINGS_TAG,
        Self::COMMUNITY_SETTINGS_SOUNDBOARD,
    ];

    const fn admin(id: &'static str) -> Self {
        Self(std::borrow::Cow::Borrowed(id))
    }
}
