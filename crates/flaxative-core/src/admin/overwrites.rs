//! The channel Permissions tab (spec §3.7): permission overrides.
//!
//! The original is `CT/ChannelPermissionsTab.tsx` with `CT/channel_permissions_tab/*`
//! (the list, the editor panel, the sync banner, the row menu) and
//! `DLG/shared/{AddOverridePopout.tsx,AddOverrideMemberSearch.ts}` (the add popout).
//!
//! - The list shows the roles' overrides by position (highest first), then the members' by
//!   id, then @everyone, which is always there (0/0 when the channel has none). The first
//!   row is selected when the tab opens.
//! - Every change goes to [`OverwritesEditor::draft`]; nothing is sent before "Save
//!   changes". The bar's save sends **one** `PATCH /channels/{id}` with the whole draft,
//!   an untouched @everyone (0/0) left out and the thread bits masked when threads are not
//!   active for the guild (`ChannelPermissionsTab.handleSave`,
//!   `ChannelCommands.updatePermissionOverwrites`). "Reset" restores the server's overrides
//!   and selects @everyone (`handleReset`).
//! - A switch goes through [`perm_spec::overwrite_switch`]: a blocked change changes
//!   nothing. "Set all" sets every permission of the channel's lists the user may set
//!   (`handleSetAllPermissions` sets the ones the user holds; the ones the user may not
//!   take from themselves are skipped as well, so the header row never does what the row
//!   itself refuses).
//! - "Sync with category" replaces the draft with the category's overrides and saves at
//!   once (`handleSyncWithParent`); "synced" means the channel's and the category's override
//!   sets are equal, whatever their order (`isSyncedWithParent`).
//! - Editing needs MANAGE_CHANNELS and MANAGE_ROLES in the guild (`can_edit`); with
//!   MANAGE_ROLES only (the tab's own condition) everything is shown and nothing changes.
//! - A `CHANNEL_UPDATE` re-syncs a clean draft and never overwrites a dirty one; a deleted
//!   role's override leaves the draft with it.
//! - The add popout lists the roles without an override by position and the members
//!   without one: the cached ones at once, and those `POST /guilds/{id}/members-search`
//!   finds for the typed name 300 ms after the last key while the community is not fully
//!   loaded (`SERVER_DEBOUNCE_MS`); the server's order ranks first, then the name; ten at
//!   most (`MEMBERS_LIMIT`).

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::{
    ChannelUpdateRequest, MemberSearchRequest, MemberSearchResponse, MemberSearchResult,
    PermissionOverwrite,
};
use fluxer_proto::{Channel, ChannelType, GatewayEvent, Permissions, Role, Snowflake};

use super::channel::ChannelTab;
use super::form::FormAction;
use super::perm_spec::{self, DisabledReason, PermissionGroup};
use super::{Admin, AdminAction, AdminCtx};
use crate::app::App;
use crate::channels::Channels;
use crate::chat::Confirm;
use crate::effect::{ApiRequest, Effects};
use crate::event::{ApiResult, CoreEvent, IdKind, UserAction};
use crate::guilds::{GuildRecord, Guilds};
use crate::ids::{EffectId, TimerId};
use crate::menus::{MenuItem, MenuItemId, MenuModel};
use crate::selectors::members::display_name;

/// The toast after a save (`ChannelPermissionsTab.handleSave`).
pub const CHANNEL_ACCESS_UPDATED: &str = msg!("Channel access updated");
/// The toast after "Sync with category" (`handleSyncWithParent`).
pub const CHANNEL_SYNCED: &str = msg!("Channel synced with parent category");
/// A refused save or sync (`ChannelPermissionsUpdateFailedModal.tsx`): the title, and
/// [`TRY_AGAIN`] its body (`TRY_AGAIN_IN_A_MOMENT_DESCRIPTOR`).
pub const UPDATE_FAILED: &str = msg!("Couldn't update channel permissions");
pub const TRY_AGAIN: &str = msg!("Try again in a moment.");
/// The list's title and its button (`ChannelPermissionsSidebar.tsx`).
pub const ACCESS_OVERRIDES: &str = msg!("Access overrides");
pub const ADD_OVERRIDE: &str = msg!("Add override");
/// The sync banner's button (`SyncWithParentBanner.tsx`); its text is [`sync_text`].
pub const SYNC_WITH_CATEGORY: &str = msg!("Sync with category");
/// The editor panel (`PermissionEditorPanel.tsx`).
pub const REMOVE_OVERRIDE: &str = msg!("Remove override");
pub const SET_ALL_HINT: &str = msg!("Use these buttons to quickly set all permissions.");
pub const SEARCH_PERMISSIONS: &str = msg!("Search permissions…");
pub const NO_PERMISSIONS_FOUND: &str = msg!("No permissions found");
/// The add popout (`AddOverridePopout.tsx`).
pub const SEARCH_ROLES_OR_MEMBERS: &str = msg!("Search roles or members…");
pub const ROLES: &str = msg!("Roles");
pub const MEMBERS: &str = msg!("Members");
pub const NO_MATCHES: &str = msg!("No matches");
/// Row names (`ChannelPermissionsTab.getOverwriteName`).
pub const EVERYONE: &str = "@everyone";
pub const UNKNOWN_ROLE: &str = msg!("Unknown role");
pub const UNKNOWN_USER: &str = msg!("Unknown user");
/// The row menu's danger rows (`OverwriteContextMenu.tsx`).
pub const DELETE_ROLE: &str = msg!("Delete role");
pub const DELETE_USER: &str = msg!("Delete user");
/// The most members the add popout lists (`MEMBERS_LIMIT`).
pub const MEMBERS_LIMIT: usize = 10;
/// How many members a server search asks for (`WORKER_RESULT_LIMIT`).
pub const SEARCH_LIMIT: u32 = 25;
/// The wait after the last key before the server is asked (`SERVER_DEBOUNCE_MS`).
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);

/// The Permissions tab's editor (spec §6.1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OverwritesEditor {
    /// The override open in the editor.
    pub selected: Option<OverwriteTarget>,
    /// Every override of the channel as edited, until saved.
    pub draft: Vec<PermissionOverwrite>,
    /// The permission search.
    pub search: String,
    /// The "add a role or member" popout, when open.
    pub adding: Option<AddOverride>,
    /// The channel's overrides as the server last said.
    pub server: Vec<PermissionOverwrite>,
    /// A save or a sync is out: the bar's Save spins and nothing else changes.
    pub saving: bool,
    /// The channel and guild the editor was loaded for.
    loaded: Option<(Snowflake, Snowflake)>,
    /// The PATCH on its way.
    writes: BTreeMap<EffectId, Write>,
    /// What the member search named the members it found, for their rows once added.
    found_names: BTreeMap<Snowflake, String>,
}

impl OverwritesEditor {
    /// Whether the draft differs from the server's overrides, compared as sets and with an
    /// empty @everyone counting as none (`hasUnsavedChanges`).
    #[must_use]
    pub fn dirty(&self) -> bool {
        let everyone = self.loaded.map(|(_, guild)| guild);
        normalised(&self.draft, everyone) != normalised(&self.server, everyone)
    }
}

/// What a PATCH on its way is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Write {
    Save,
    /// "Sync with category"; the draft to restore when it fails.
    Sync {
        before: Vec<PermissionOverwrite>,
    },
}

/// The "add a role or member" popout (`DLG/shared/AddOverridePopout.tsx`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddOverride {
    /// What is typed.
    pub query: String,
    /// The members the server found for the query, in its order.
    pub found: Vec<FoundMember>,
    /// A server search waits for its debounce or its answer.
    pub searching: bool,
    /// The debounce timer.
    timer: Option<TimerId>,
    /// The search out: its sequence number and request.
    seq: Option<(u64, EffectId)>,
}

/// A member the server search found (`GuildMemberSearchResult`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundMember {
    pub user_id: Snowflake,
    pub username: String,
    pub discriminator: String,
    pub global_name: Option<String>,
    pub nickname: Option<String>,
}

impl FoundMember {
    fn from_result(result: &MemberSearchResult) -> Self {
        Self {
            user_id: result.user_id,
            username: result.username.clone(),
            discriminator: result.discriminator.clone(),
            global_name: result.global_name.clone(),
            nickname: result.nickname.clone(),
        }
    }

    /// The nickname, else the display name, else the username.
    fn label(&self) -> String {
        [self.nickname.as_deref(), self.global_name.as_deref()]
            .into_iter()
            .flatten()
            .find(|name| !name.is_empty())
            .unwrap_or(&self.username)
            .to_owned()
    }
}

/// Whose override.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverwriteTarget {
    Role(Snowflake),
    Member(Snowflake),
}

impl OverwriteTarget {
    /// The role's or the user's id.
    #[must_use]
    pub fn id(self) -> Snowflake {
        match self {
            Self::Role(id) | Self::Member(id) => id,
        }
    }

    /// The override's `type`: 0 role, 1 member.
    fn kind(self) -> u8 {
        match self {
            Self::Role(_) => 0,
            Self::Member(_) => 1,
        }
    }

    /// Whose an override is: a type 0 is a role's, anything else a member's (the original
    /// sorts every other type with the members).
    fn of(overwrite: &PermissionOverwrite) -> Self {
        if overwrite.kind == 0 {
            Self::Role(overwrite.id)
        } else {
            Self::Member(overwrite.id)
        }
    }
}

/// One permission of an override: denied, neither, allowed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TriState {
    Deny,
    #[default]
    Neutral,
    Allow,
}

/// The Permissions tab and an override's menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverwriteAction {
    Select(OverwriteTarget),
    /// A role or member picked in the popout: a new, neutral override.
    Add(OverwriteTarget),
    /// One permission of the selected override.
    Set {
        permission: Permissions,
        state: TriState,
    },
    /// The set-all row.
    SetAll(TriState),
    /// "Delete role" / "Delete user" (not @everyone).
    Remove(OverwriteTarget),
    /// "Sync with category": replaces the overrides and saves at once.
    SyncWithCategory,
    /// The permission search.
    Search(String),
    /// The popout's search; "Add override" opens the popout with an empty one, and
    /// [`AdminAction::CloseModal`] closes it.
    SearchTargets(String),
}

/// What the Permissions tab shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OverwritesModel {
    /// The overrides: roles by position, then members, @everyone last.
    pub list: Vec<OverwriteRow>,
    /// MANAGE_CHANNELS and MANAGE_ROLES: otherwise every control is disabled.
    pub can_edit: bool,
    /// The sync banner, when the channel is in a category.
    pub sync: Option<SyncState>,
    /// The category's name, for the banner.
    pub category: Option<String>,
    /// The selected override.
    pub editor: Option<OverwriteEditorModel>,
    /// The add popout, while open.
    pub adding: Option<AddOverrideModel>,
}

/// One row of the override list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverwriteRow {
    pub target: OverwriteTarget,
    pub name: String,
    /// A role's colour (`0xRRGGBB`, 0 for none); `None` for a member or an unknown role.
    pub color: Option<u32>,
    pub selected: bool,
    /// The @everyone row.
    pub everyone: bool,
}

/// Whether the channel's overrides are its category's (`SyncWithParentBanner.tsx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SyncState {
    Synced,
    NotSynced,
}

/// The banner's text for a category named `category`.
#[must_use]
pub fn sync_text(state: SyncState, category: &str) -> String {
    match state {
        SyncState::Synced => tf!(
            msg!("This channel is synced with the parent category <0>{0}</0>."),
            0 = category
        ),
        SyncState::NotSynced => tf!(
            msg!("This channel is not synced with the parent category <0>{0}</0>."),
            0 = category
        ),
    }
}

/// The selected override's editor (`PermissionEditorPanel.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverwriteEditorModel {
    pub target: OverwriteTarget,
    /// "Edit access for {name}".
    pub title: String,
    /// "Configure base access for this channel" / "… overrides for this role" / "… for
    /// this member".
    pub subtitle: &'static str,
    /// The permission groups the search keeps, each row with its state and why it cannot
    /// change.
    pub groups: Vec<TriStateGroup>,
    /// The state every row shown shares, if they share one (the header row).
    pub set_all: Option<TriState>,
    /// The header row's buttons are enabled.
    pub set_all_enabled: bool,
    /// "Remove override" is shown (not for @everyone); it is enabled with `can_edit`.
    pub can_remove: bool,
    /// The permission search.
    pub search: String,
}

/// A group of permissions in the editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriStateGroup {
    pub title: &'static str,
    pub rows: Vec<TriStateRow>,
}

/// One permission's Deny / Neutral / Allow buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriStateRow {
    pub permission: Permissions,
    pub title: &'static str,
    pub description: &'static str,
    pub state: TriState,
    /// Why the buttons are disabled; its text is `DisabledReason::text` at
    /// `PermissionScope::Channel`.
    pub disabled: Option<DisabledReason>,
}

/// The add popout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddOverrideModel {
    pub query: String,
    /// Roles without an override, by position, filtered by the query.
    pub roles: Vec<AddRoleRow>,
    /// Members without an override, at most [`MEMBERS_LIMIT`].
    pub members: Vec<AddMemberRow>,
    /// A server search is on its way.
    pub searching: bool,
}

/// A role of the add popout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddRoleRow {
    pub id: Snowflake,
    pub name: String,
    /// `0xRRGGBB`, 0 for none.
    pub color: u32,
}

/// A member of the add popout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddMemberRow {
    pub user_id: Snowflake,
    pub name: String,
}

/// The overrides compared as a set: by id, an empty @everyone left out.
fn normalised(
    list: &[PermissionOverwrite],
    everyone: Option<Snowflake>,
) -> Vec<PermissionOverwrite> {
    let mut list: Vec<PermissionOverwrite> = list
        .iter()
        .filter(|ow| !(Some(ow.id) == everyone && ow.allow.is_empty() && ow.deny.is_empty()))
        .cloned()
        .collect();
    list.sort_by_key(|ow| (ow.id, ow.kind, ow.allow.bits(), ow.deny.bits()));
    list
}

/// Two override lists hold the same overrides, whatever their order.
fn same_set(a: &[PermissionOverwrite], b: &[PermissionOverwrite]) -> bool {
    normalised(a, None) == normalised(b, None)
}

/// The list's rows in order: roles by position (unknown roles after them, by id), members
/// by id, @everyone last (`ChannelPermissionsTab.overwrites`).
fn ordered(
    draft: &[PermissionOverwrite],
    guild_id: Snowflake,
    roles: &BTreeMap<Snowflake, Role>,
) -> Vec<OverwriteTarget> {
    let mut role_rows: Vec<&PermissionOverwrite> = Vec::new();
    let mut member_rows: Vec<&PermissionOverwrite> = Vec::new();
    for ow in draft.iter().filter(|ow| ow.id != guild_id) {
        if ow.kind == 0 {
            role_rows.push(ow);
        } else {
            member_rows.push(ow);
        }
    }
    role_rows.sort_by_key(|ow| match roles.get(&ow.id) {
        Some(role) => (false, std::cmp::Reverse(role.position), ow.id),
        None => (true, std::cmp::Reverse(0), ow.id),
    });
    member_rows.sort_by_key(|ow| ow.id);
    let mut seen = HashSet::new();
    role_rows
        .into_iter()
        .chain(member_rows)
        .map(OverwriteTarget::of)
        .filter(|target| seen.insert(target.id()))
        .chain(std::iter::once(OverwriteTarget::Role(guild_id)))
        .collect()
}

/// The draft's override for `target`, or a neutral one for @everyone without any.
fn current(
    draft: &[PermissionOverwrite],
    target: OverwriteTarget,
    guild_id: Snowflake,
) -> Option<PermissionOverwrite> {
    draft
        .iter()
        .find(|ow| ow.id == target.id())
        .cloned()
        .or_else(|| {
            (target.id() == guild_id).then_some(PermissionOverwrite {
                id: guild_id,
                kind: 0,
                allow: Permissions::empty(),
                deny: Permissions::empty(),
            })
        })
}

/// `applyPermissionState`.
fn apply_state(overwrite: &mut PermissionOverwrite, permission: Permissions, state: TriState) {
    match state {
        TriState::Allow => {
            overwrite.allow.insert(permission);
            overwrite.deny.remove(permission);
        }
        TriState::Deny => {
            overwrite.deny.insert(permission);
            overwrite.allow.remove(permission);
        }
        TriState::Neutral => {
            overwrite.allow.remove(permission);
            overwrite.deny.remove(permission);
        }
    }
}

/// Puts `overwrite` in the draft, replacing the one of the same id.
fn put(draft: &mut Vec<PermissionOverwrite>, overwrite: PermissionOverwrite) {
    match draft.iter_mut().find(|ow| ow.id == overwrite.id) {
        Some(slot) => *slot = overwrite,
        None => draft.push(overwrite),
    }
}

/// Every permission the channel's lists show, in order.
fn listed(groups: &[PermissionGroup]) -> Vec<Permissions> {
    groups
        .iter()
        .flat_map(|group| group.permissions.iter().map(|row| row.permission))
        .collect()
}

/// MANAGE_CHANNELS and MANAGE_ROLES in the guild as a whole, as the original asks
/// (`Permission.can(…, {guildId})`).
fn can_edit_with(guilds: &Guilds, me: Option<Snowflake>, guild_id: Snowflake) -> bool {
    me.is_some_and(|me| {
        guilds.by_id.contains_key(&guild_id)
            && guilds
                .guild_permissions(me, guild_id)
                .contains(Permissions::MANAGE_CHANNELS | Permissions::MANAGE_ROLES)
    })
}

/// The channel's category, when it is in one.
fn category<'a>(channels: &'a Channels, channel: &Channel) -> Option<&'a Channel> {
    channel
        .parent_id
        .and_then(|id| channels.by_id.get(&id))
        .filter(|parent| parent.r#type == ChannelType::GuildCategory)
}

/// The open settings' channel, its guild and the editor, when the Permissions tab is what
/// is open.
fn open_tab(app: &App) -> Option<(&Channel, &GuildRecord, &OverwritesEditor)> {
    let settings = app.admin.channel_settings.as_ref()?;
    if settings.tab != ChannelTab::Permissions {
        return None;
    }
    let channel = app.channels.by_id.get(&settings.channel_id)?;
    let record = app.guilds.by_id.get(&channel.guild_id?)?;
    Some((channel, record, &settings.overwrites))
}

fn me(app: &App) -> Option<Snowflake> {
    app.session.user().map(|user| user.id)
}

/// Whether the client knows the user (`Users.getUser`).
fn knows(app: &App, record: &GuildRecord, user_id: Snowflake) -> bool {
    app.users.get(user_id).is_some() || record.members.contains_key(&user_id)
}

/// A row's name (`getOverwriteName`).
fn row_name(
    app: &App,
    record: &GuildRecord,
    editor: &OverwritesEditor,
    target: OverwriteTarget,
) -> String {
    let guild_id = record.guild.id;
    match target {
        OverwriteTarget::Role(id) if id == guild_id => EVERYONE.to_owned(),
        OverwriteTarget::Role(id) => record
            .roles
            .get(&id)
            .map_or_else(|| t(UNKNOWN_ROLE).to_owned(), |role| role.name.clone()),
        OverwriteTarget::Member(id) if knows(app, record, id) => {
            display_name(app, id, Some(guild_id))
        }
        OverwriteTarget::Member(id) => editor
            .found_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| t(UNKNOWN_USER).to_owned()),
    }
}

/// The Permissions tab of the open channel settings; `None` when another tab, or nothing,
/// is open.
#[must_use]
pub fn model(app: &App) -> Option<OverwritesModel> {
    let (channel, record, editor) = open_tab(app)?;
    let guild_id = record.guild.id;
    let rows = ordered(&editor.draft, guild_id, &record.roles);
    let selected = editor
        .selected
        .filter(|target| rows.contains(target))
        .or_else(|| rows.first().copied());
    let list = rows
        .iter()
        .map(|target| OverwriteRow {
            target: *target,
            name: row_name(app, record, editor, *target),
            color: match target {
                OverwriteTarget::Role(id) => record.roles.get(id).map(|role| role.color),
                OverwriteTarget::Member(_) => None,
            },
            selected: Some(*target) == selected,
            everyone: target.id() == guild_id,
        })
        .collect();
    let can_edit = can_edit_with(&app.guilds, me(app), guild_id);
    let parent = category(&app.channels, channel);
    let sync = parent.map(|parent| {
        if same_set(
            &channel.permission_overwrites,
            &parent.permission_overwrites,
        ) {
            SyncState::Synced
        } else {
            SyncState::NotSynced
        }
    });
    let editor_model =
        selected.and_then(|target| editor_model(app, channel, record, editor, target, can_edit));
    Some(OverwritesModel {
        list,
        can_edit,
        sync,
        category: parent.map(|parent| parent.name.clone().unwrap_or_default()),
        editor: editor_model,
        adding: editor
            .adding
            .as_ref()
            .map(|adding| adding_model(app, record, editor, adding)),
    })
}

fn editor_model(
    app: &App,
    channel: &Channel,
    record: &GuildRecord,
    editor: &OverwritesEditor,
    target: OverwriteTarget,
    can_edit: bool,
) -> Option<OverwriteEditorModel> {
    let guild_id = record.guild.id;
    let overwrite = current(&editor.draft, target, guild_id)?;
    let groups: Vec<TriStateGroup> =
        perm_spec::search(&perm_spec::channel(app, channel.id), &editor.search)
            .into_iter()
            .map(|group| TriStateGroup {
                title: group.title,
                rows: group
                    .permissions
                    .into_iter()
                    .map(|row| {
                        let (state, disabled) = perm_spec::overwrite_switch(
                            app,
                            channel.id,
                            &overwrite,
                            row.permission,
                        );
                        TriStateRow {
                            permission: row.permission,
                            title: row.title,
                            description: row.description,
                            state,
                            disabled,
                        }
                    })
                    .collect(),
            })
            .collect();
    let mut states = groups
        .iter()
        .flat_map(|group| group.rows.iter().map(|row| row.state));
    let first = states.next();
    let set_all = first.filter(|first| states.all(|state| state == *first));
    let everyone = target.id() == guild_id;
    Some(OverwriteEditorModel {
        target,
        title: tf!(
            msg!("Edit access for {0}"),
            0 = row_name(app, record, editor, target)
        ),
        subtitle: t(if everyone {
            msg!("Configure base access for this channel")
        } else if target.kind() == 0 {
            msg!("Configure overrides for this role")
        } else {
            msg!("Configure overrides for this member")
        }),
        groups,
        set_all,
        set_all_enabled: can_edit,
        can_remove: !everyone,
        search: editor.search.clone(),
    })
}

/// match-sorter's rank of `query` over `keys`: the best key's ranking and its index (the
/// first key winning a tie), or `None` under the threshold.
fn rank(keys: &[&str], query: &str) -> Option<(f64, usize)> {
    let mut best: Option<(f64, usize)> = None;
    for (index, key) in keys.iter().enumerate() {
        let ranking = perm_spec::match_ranking(key, query);
        if best.is_none_or(|(best, _)| ranking > best) {
            best = Some((ranking, index));
        }
    }
    best.filter(|(ranking, _)| *ranking >= perm_spec::MATCHES)
}

/// A member the popout may list.
pub(crate) struct Candidate {
    pub(crate) user_id: Snowflake,
    pub(crate) label: String,
    nick: Option<String>,
    username: String,
    discriminator: String,
}

impl Candidate {
    /// `matchOverrideMembers` for one member and a trimmed, non-empty query.
    fn matches(&self, query: &str) -> bool {
        if let Some((name, tag)) = query.split_once('#') {
            let name = name.to_lowercase();
            let tag = tag.to_lowercase();
            let nick = self.nick.as_deref().unwrap_or_default().to_lowercase();
            let username = self.username.to_lowercase();
            let name_ok = name.is_empty() || username.starts_with(&name) || nick.starts_with(&name);
            let tag_ok = tag.is_empty() || self.discriminator.to_lowercase().starts_with(&tag);
            return name_ok && tag_ok;
        }
        let tag = format!("{}#{}", self.username, self.discriminator);
        let nick = self.nick.as_deref().unwrap_or_default();
        rank(&[&self.label, nick, &self.username, &tag], query).is_some()
    }
}

/// The popout's roles: without an override, by position, then (with a query) best match
/// first (`matchSorter(roles, query, {keys: ['name', 'id']})`).
pub(crate) fn popout_roles<'a>(
    record: &'a GuildRecord,
    present: &HashSet<Snowflake>,
    query: &str,
) -> Vec<&'a Role> {
    let mut roles: Vec<&Role> = record
        .roles
        .values()
        .filter(|role| !present.contains(&role.id))
        .collect();
    roles.sort_by_key(|role| (std::cmp::Reverse(role.position), role.id));
    if query.is_empty() {
        return roles;
    }
    let mut ranked: Vec<((f64, usize), &Role)> = roles
        .into_iter()
        .filter_map(|role| {
            let id = role.id.0.to_string();
            rank(&[&role.name, &id], query).map(|rank| (rank, role))
        })
        .collect();
    ranked.sort_by(|((a, a_key), a_role), ((b, b_key), b_role)| {
        b.total_cmp(a)
            .then(a_key.cmp(b_key))
            .then_with(|| a_role.name.to_lowercase().cmp(&b_role.name.to_lowercase()))
    });
    ranked.into_iter().map(|(_, role)| role).collect()
}

/// The popout's members (`selectOverrideMembers`): the cached ones and those the server
/// found, without an override, filtered by the query; ranked by the server's order, then by
/// name; at most `limit` ([`MEMBERS_LIMIT`] for the popout).
pub(crate) fn popout_members(
    app: &App,
    record: &GuildRecord,
    present: &HashSet<Snowflake>,
    adding: &AddOverride,
    query: &str,
    limit: usize,
) -> Vec<Candidate> {
    let guild_id = record.guild.id;
    let mut candidates: BTreeMap<Snowflake, Candidate> = BTreeMap::new();
    for (user_id, member) in &record.members {
        if present.contains(user_id) {
            continue;
        }
        let user = app.users.get(*user_id).or_else(|| member.user.full());
        candidates.insert(
            *user_id,
            Candidate {
                user_id: *user_id,
                label: display_name(app, *user_id, Some(guild_id)),
                nick: member.nick.clone(),
                username: user.map(|user| user.username.clone()).unwrap_or_default(),
                discriminator: user
                    .map(|user| user.discriminator.clone())
                    .unwrap_or_default(),
            },
        );
    }
    let mut server_rank: BTreeMap<Snowflake, usize> = BTreeMap::new();
    for found in adding
        .found
        .iter()
        .filter(|found| !present.contains(&found.user_id))
    {
        let next = server_rank.len();
        server_rank.entry(found.user_id).or_insert(next);
        candidates
            .entry(found.user_id)
            .or_insert_with(|| Candidate {
                user_id: found.user_id,
                label: found.label(),
                nick: found.nickname.clone(),
                username: found.username.clone(),
                discriminator: found.discriminator.clone(),
            });
    }
    let mut members: Vec<Candidate> = candidates
        .into_values()
        .filter(|candidate| query.is_empty() || candidate.matches(query))
        .collect();
    let by_label = |a: &Candidate, b: &Candidate| {
        a.label
            .to_lowercase()
            .cmp(&b.label.to_lowercase())
            .then(a.user_id.cmp(&b.user_id))
    };
    if query.is_empty() || server_rank.is_empty() {
        members.sort_by(by_label);
    } else {
        members.sort_by(|a, b| {
            let rank_a = server_rank.get(&a.user_id).copied().unwrap_or(usize::MAX);
            let rank_b = server_rank.get(&b.user_id).copied().unwrap_or(usize::MAX);
            rank_a.cmp(&rank_b).then_with(|| by_label(a, b))
        });
    }
    members.truncate(limit);
    members
}

fn adding_model(
    app: &App,
    record: &GuildRecord,
    editor: &OverwritesEditor,
    adding: &AddOverride,
) -> AddOverrideModel {
    let present: HashSet<Snowflake> = editor
        .draft
        .iter()
        .map(|ow| ow.id)
        .chain(std::iter::once(record.guild.id))
        .collect();
    let query = adding.query.trim();
    AddOverrideModel {
        query: adding.query.clone(),
        roles: popout_roles(record, &present, query)
            .into_iter()
            .map(|role| AddRoleRow {
                id: role.id,
                name: role.name.clone(),
                color: role.color,
            })
            .collect(),
        members: popout_members(app, record, &present, adding, query, MEMBERS_LIMIT)
            .into_iter()
            .map(|candidate| AddMemberRow {
                user_id: candidate.user_id,
                name: candidate.label,
            })
            .collect(),
        searching: adding.searching,
    }
}

/// An override row's right-click menu (`OverwriteContextMenu.tsx`): "Copy role ID" for a
/// role's (@everyone's too), "Copy user ID" for a member the client knows, then "Delete
/// role" / "Delete user" with MANAGE_CHANNELS and MANAGE_ROLES, never for @everyone. Empty
/// when the Permissions tab is not open.
#[must_use]
pub fn row_menu(app: &App, target: OverwriteTarget) -> MenuModel {
    let Some((_, record, _)) = open_tab(app) else {
        return MenuModel::default();
    };
    let guild_id = record.guild.id;
    let mut copy = Vec::new();
    match target {
        OverwriteTarget::Role(id) => copy.push(MenuItem::action(
            MenuItemId::COPY_ROLE_ID,
            t(super::roles::COPY_ROLE_ID),
            UserAction::CopyId(IdKind::Role, id),
        )),
        OverwriteTarget::Member(id) if knows(app, record, id) => copy.push(MenuItem::action(
            "copy-user-id",
            t(msg!("Copy user ID")),
            UserAction::CopyId(IdKind::User, id),
        )),
        OverwriteTarget::Member(_) => {}
    }
    let mut delete = Vec::new();
    if target.id() != guild_id && can_edit_with(&app.guilds, me(app), guild_id) {
        let (id, label) = match target {
            OverwriteTarget::Role(_) => (MenuItemId::DELETE_ROLE_OVERRIDE, DELETE_ROLE),
            OverwriteTarget::Member(_) => (MenuItemId::DELETE_USER_OVERRIDE, DELETE_USER),
        };
        delete.push(
            MenuItem::action(
                id,
                t(label),
                UserAction::Admin(AdminAction::Overwrite(OverwriteAction::Remove(target))),
            )
            .with_danger(),
        );
    }
    MenuModel {
        groups: vec![copy, delete],
    }
}

/// Every override event: the tab's actions, the PATCH's answer, the member search, the
/// gateway updates.
pub(crate) fn reduce(
    admin: &mut Admin,
    event: &CoreEvent,
    ctx: &AdminCtx<'_>,
    _confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    load(admin, ctx);
    match event {
        CoreEvent::User(UserAction::Admin(action)) => on_action(admin, action, ctx, effects),
        CoreEvent::Api(ApiResult::ChannelUpdated(channel)) => on_saved(admin, channel),
        CoreEvent::Api(ApiResult::MembersFound {
            guild_id,
            seq,
            response,
        }) => {
            if let Some(adding) = adding_of(admin, *guild_id) {
                adding.on_found(*seq, response);
            }
        }
        CoreEvent::EffectFailed { id, .. } => on_failed(admin, *id),
        CoreEvent::Timer(id) => on_timer(admin, *id, effects),
        CoreEvent::Gateway(
            GatewayEvent::ChannelUpdate(_) | GatewayEvent::ChannelUpdateBulk { .. },
        ) => resync(admin, ctx),
        CoreEvent::Gateway(GatewayEvent::GuildRoleDelete { guild_id, role_id }) => {
            if let Some(editor) = editor_of(admin)
                && editor.loaded.is_some_and(|(_, guild)| guild == *guild_id)
            {
                let gone = |ow: &PermissionOverwrite| ow.kind == 0 && ow.id == *role_id;
                editor.draft.retain(|ow| !gone(ow));
                editor.server.retain(|ow| !gone(ow));
            }
        }
        _ => {}
    }
    load(admin, ctx);
    keep_selection(admin, ctx);
}

fn editor_of(admin: &mut Admin) -> Option<&mut OverwritesEditor> {
    admin
        .channel_settings
        .as_mut()
        .map(|settings| &mut settings.overwrites)
}

/// The open popout, when the editor is the guild `guild_id`'s.
fn adding_of(admin: &mut Admin, guild_id: Snowflake) -> Option<&mut AddOverride> {
    let editor = editor_of(admin)?;
    if editor.loaded.map(|(_, guild)| guild) != Some(guild_id) {
        return None;
    }
    editor.adding.as_mut()
}

/// Loads the editor from the channel when the settings opened on another channel (or
/// anew): the server's overrides, nothing selected yet.
fn load(admin: &mut Admin, ctx: &AdminCtx<'_>) {
    let Some(settings) = admin.channel_settings.as_mut() else {
        return;
    };
    let Some(channel) = ctx.channels.by_id.get(&settings.channel_id) else {
        return;
    };
    let Some(guild_id) = channel.guild_id else {
        return;
    };
    let editor = &mut settings.overwrites;
    if editor.loaded == Some((channel.id, guild_id)) {
        return;
    }
    *editor = OverwritesEditor {
        draft: channel.permission_overwrites.clone(),
        server: channel.permission_overwrites.clone(),
        loaded: Some((channel.id, guild_id)),
        ..OverwritesEditor::default()
    };
}

/// The selection stays on a row of the list: the first one when it has none or its row
/// went away (the original's `useLayoutEffect`).
fn keep_selection(admin: &mut Admin, ctx: &AdminCtx<'_>) {
    let Some(editor) = editor_of(admin) else {
        return;
    };
    let Some((_, guild_id)) = editor.loaded else {
        return;
    };
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return;
    };
    let rows = ordered(&editor.draft, guild_id, &record.roles);
    if editor.selected.is_none_or(|target| !rows.contains(&target)) {
        editor.selected = rows.first().copied();
    }
}

/// What the tab's actions need: the channel, its guild, whether the user may edit.
struct OpenTab<'a> {
    channel: &'a Channel,
    guild_id: Snowflake,
    can_edit: bool,
}

fn open_tab_in<'a>(admin: &Admin, ctx: &AdminCtx<'a>) -> Option<OpenTab<'a>> {
    let settings = admin.channel_settings.as_ref()?;
    if settings.tab != ChannelTab::Permissions {
        return None;
    }
    let channel = ctx.channels.by_id.get(&settings.channel_id)?;
    let guild_id = channel.guild_id?;
    if settings.overwrites.loaded != Some((channel.id, guild_id)) {
        return None;
    }
    let me = ctx.session.user().map(|user| user.id);
    Some(OpenTab {
        channel,
        guild_id,
        can_edit: can_edit_with(ctx.guilds, me, guild_id),
    })
}

fn on_action(
    admin: &mut Admin,
    action: &AdminAction,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    if matches!(action, AdminAction::CloseModal) {
        if let Some(editor) = editor_of(admin) {
            editor.adding = None;
        }
        return;
    }
    let Some(open) = open_tab_in(admin, ctx) else {
        return;
    };
    match action {
        AdminAction::Form(FormAction::Save) => save(admin, &open, ctx, effects),
        AdminAction::Form(FormAction::Reset) => {
            if let Some(editor) = editor_of(admin)
                && !editor.saving
            {
                editor.draft = editor.server.clone();
                editor.selected = Some(OverwriteTarget::Role(open.guild_id));
            }
        }
        AdminAction::Overwrite(action) => on_overwrite(admin, action, &open, ctx, effects),
        _ => {}
    }
}

fn on_overwrite(
    admin: &mut Admin,
    action: &OverwriteAction,
    open: &OpenTab<'_>,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let guild_id = open.guild_id;
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return;
    };
    let Some(editor) = editor_of(admin) else {
        return;
    };
    let rows = ordered(&editor.draft, guild_id, &record.roles);
    match action {
        OverwriteAction::Select(target) => {
            if rows.contains(target) {
                editor.selected = Some(*target);
            }
        }
        OverwriteAction::Search(query) => editor.search.clone_from(query),
        _ if !open.can_edit || editor.saving => {}
        OverwriteAction::SearchTargets(query) => {
            let adding = editor.adding.get_or_insert_with(AddOverride::default);
            search_targets(adding, query, record, effects);
        }
        OverwriteAction::Add(target) => add(editor, *target, guild_id),
        OverwriteAction::Set { permission, state } => {
            let groups = perm_spec::channel_with(
                ctx.channels,
                ctx.thread_guilds,
                ctx.session.soundboard.is_supported(),
                open.channel.id,
            );
            if permission.is_empty() || !listed(&groups).contains(permission) {
                return;
            }
            set(editor, &rows, &[*permission], *state, open, ctx);
        }
        OverwriteAction::SetAll(state) => {
            let groups = perm_spec::channel_with(
                ctx.channels,
                ctx.thread_guilds,
                ctx.session.soundboard.is_supported(),
                open.channel.id,
            );
            set(editor, &rows, &listed(&groups), *state, open, ctx);
        }
        OverwriteAction::Remove(target) => {
            if target.id() == guild_id {
                return;
            }
            let Some(index) = rows.iter().position(|row| row == target) else {
                return;
            };
            editor.draft.retain(|ow| ow.id != target.id());
            if editor.selected == Some(*target) {
                let left: Vec<OverwriteTarget> =
                    rows.iter().filter(|row| *row != target).copied().collect();
                editor.selected = left.get(index).or_else(|| left.first()).copied();
            }
        }
        OverwriteAction::SyncWithCategory => {
            let Some(parent) = category(ctx.channels, open.channel) else {
                return;
            };
            let before = std::mem::replace(&mut editor.draft, parent.permission_overwrites.clone());
            editor.saving = true;
            let id = effects.api(ApiRequest::UpdateChannel {
                channel_id: open.channel.id,
                request: Box::new(ChannelUpdateRequest {
                    permission_overwrites: Some(parent.permission_overwrites.clone()),
                    ..ChannelUpdateRequest::default()
                }),
            });
            editor.writes.insert(id, Write::Sync { before });
        }
    }
}

/// `handleAddOverride`: a neutral override for a role or member that has none, selected;
/// the popout closes.
fn add(editor: &mut OverwritesEditor, target: OverwriteTarget, guild_id: Snowflake) {
    if target.id() == guild_id || editor.draft.iter().any(|ow| ow.id == target.id()) {
        return;
    }
    if let OverwriteTarget::Member(id) = target
        && let Some(found) = editor
            .adding
            .as_ref()
            .and_then(|adding| adding.found.iter().find(|found| found.user_id == id))
    {
        editor.found_names.insert(id, found.label());
    }
    editor.draft.push(PermissionOverwrite {
        id: target.id(),
        kind: target.kind(),
        allow: Permissions::empty(),
        deny: Permissions::empty(),
    });
    editor.selected = Some(target);
    editor.adding = None;
}

/// Sets each of `permissions` the user may set to `state` in the selected override.
fn set(
    editor: &mut OverwritesEditor,
    rows: &[OverwriteTarget],
    permissions: &[Permissions],
    state: TriState,
    open: &OpenTab<'_>,
    ctx: &AdminCtx<'_>,
) {
    let me = ctx.session.user().map(|user| user.id);
    let Some(target) = editor.selected.filter(|target| rows.contains(target)) else {
        return;
    };
    let Some(mut overwrite) = current(&editor.draft, target, open.guild_id) else {
        return;
    };
    let before = overwrite.clone();
    for permission in permissions {
        let (_, blocked) = perm_spec::overwrite_switch_with(
            ctx.guilds,
            ctx.channels,
            me,
            open.channel.id,
            &overwrite,
            *permission,
        );
        if blocked.is_none() {
            apply_state(&mut overwrite, *permission, state);
        }
    }
    if overwrite != before {
        put(&mut editor.draft, overwrite);
    }
}

/// The popout's search: the cache answers at once; while the community is not fully loaded
/// the server is asked too, [`SEARCH_DEBOUNCE`] after the last key, for the name before any
/// `#` (`AddOverridePopout`'s effect).
pub(crate) fn search_targets(
    adding: &mut AddOverride,
    query: &str,
    record: &GuildRecord,
    effects: &mut Effects<'_>,
) {
    query.clone_into(&mut adding.query);
    let trimmed = query.trim();
    let name = trimmed
        .split_once('#')
        .map_or(trimmed, |(name, _)| name)
        .trim();
    adding.seq = None;
    adding.timer = None;
    let loaded = u64::try_from(record.members.len()).unwrap_or(u64::MAX);
    if name.is_empty() || loaded >= record.member_count {
        adding.searching = false;
        if name.is_empty() {
            adding.found.clear();
        }
        return;
    }
    adding.timer = Some(effects.schedule(SEARCH_DEBOUNCE));
    adding.searching = true;
}

/// The debounce is over: one `members-search` for the name typed.
fn on_timer(admin: &mut Admin, id: TimerId, effects: &mut Effects<'_>) {
    let Some(editor) = editor_of(admin) else {
        return;
    };
    let Some((_, guild_id)) = editor.loaded else {
        return;
    };
    if let Some(adding) = editor.adding.as_mut() {
        adding.on_timer(id, guild_id, effects);
    }
}

impl AddOverride {
    /// The debounce `id` is over, when it is this search's: one `members-search` in
    /// `guild_id` for the name typed. Whether it was.
    pub(crate) fn on_timer(
        &mut self,
        id: TimerId,
        guild_id: Snowflake,
        effects: &mut Effects<'_>,
    ) -> bool {
        if self.timer != Some(id) {
            return false;
        }
        self.timer = None;
        let trimmed = self.query.trim();
        let name: String = trimmed
            .split_once('#')
            .map_or(trimmed, |(name, _)| name)
            .trim()
            .chars()
            .take(MemberSearchRequest::QUERY_MAX)
            .collect();
        // The timer's id is unique in the store: it numbers the search.
        let seq = id.0;
        let request = effects.api(ApiRequest::SearchMembers {
            guild_id,
            seq,
            request: Box::new(MemberSearchRequest {
                query: Some(name),
                limit: SEARCH_LIMIT,
                ..MemberSearchRequest::default()
            }),
        });
        self.seq = Some((seq, request));
        true
    }

    /// The server's answer to search `seq`, when it is this one's.
    pub(crate) fn on_found(&mut self, seq: u64, response: &MemberSearchResponse) {
        if self.seq.is_some_and(|(sent, _)| sent == seq) {
            self.seq = None;
            self.searching = self.timer.is_some();
            self.found = response
                .members
                .iter()
                .map(FoundMember::from_result)
                .collect();
        }
    }

    /// Effect `id` failed: whether it was this search.
    pub(crate) fn on_failed(&mut self, id: EffectId) -> bool {
        if self.seq.is_some_and(|(_, request)| request == id) {
            self.seq = None;
            self.searching = self.timer.is_some();
            return true;
        }
        false
    }
}

/// "Save changes": the whole draft in one PATCH, an empty @everyone left out, the thread
/// bits masked when threads are not active.
fn save(admin: &mut Admin, open: &OpenTab<'_>, ctx: &AdminCtx<'_>, effects: &mut Effects<'_>) {
    if !open.can_edit {
        return;
    }
    let Some(editor) = editor_of(admin) else {
        return;
    };
    if editor.saving || !editor.dirty() {
        return;
    }
    let threads = ctx.thread_guilds.contains(&open.guild_id);
    let list: Vec<PermissionOverwrite> = editor
        .draft
        .iter()
        .filter(|ow| !(ow.id == open.guild_id && ow.allow.is_empty() && ow.deny.is_empty()))
        .map(|ow| PermissionOverwrite {
            id: ow.id,
            kind: ow.kind,
            allow: perm_spec::mask_with(threads, ow.allow),
            deny: perm_spec::mask_with(threads, ow.deny),
        })
        .collect();
    editor.saving = true;
    let id = effects.api(ApiRequest::UpdateChannel {
        channel_id: open.channel.id,
        request: Box::new(ChannelUpdateRequest {
            permission_overwrites: Some(list),
            ..ChannelUpdateRequest::default()
        }),
    });
    editor.writes.insert(id, Write::Save);
}

/// The PATCH went through: the answer is the server's word and the draft.
fn on_saved(admin: &mut Admin, channel: &Channel) {
    let Some(settings) = admin
        .channel_settings
        .as_mut()
        .filter(|settings| settings.channel_id == channel.id)
    else {
        return;
    };
    let editor = &mut settings.overwrites;
    let Some(write) = editor.writes.pop_first().map(|(_, write)| write) else {
        return;
    };
    editor.server = channel.permission_overwrites.clone();
    editor.draft = editor.server.clone();
    editor.saving = false;
    admin.toast = Some(
        t(match write {
            Write::Save => CHANNEL_ACCESS_UPDATED,
            Write::Sync { .. } => CHANNEL_SYNCED,
        })
        .to_owned(),
    );
}

/// The PATCH or the member search failed.
fn on_failed(admin: &mut Admin, id: EffectId) {
    let Some(editor) = editor_of(admin) else {
        return;
    };
    if let Some(adding) = editor.adding.as_mut()
        && adding.on_failed(id)
    {
        return;
    }
    let Some(write) = editor.writes.remove(&id) else {
        return;
    };
    editor.saving = false;
    if let Write::Sync { before } = write {
        editor.draft = before;
    }
    admin.error = Some(t(UPDATE_FAILED).to_owned());
}

/// The channel changed elsewhere: a clean draft follows it; a dirty one is kept.
fn resync(admin: &mut Admin, ctx: &AdminCtx<'_>) {
    let Some(settings) = admin.channel_settings.as_mut() else {
        return;
    };
    let Some(channel) = ctx.channels.by_id.get(&settings.channel_id) else {
        return;
    };
    let editor = &mut settings.overwrites;
    if editor.loaded.map(|(id, _)| id) != Some(channel.id)
        || editor.server == channel.permission_overwrites
    {
        return;
    }
    if !editor.dirty() {
        editor.draft = channel.permission_overwrites.clone();
    }
    editor.server = channel.permission_overwrites.clone();
}
