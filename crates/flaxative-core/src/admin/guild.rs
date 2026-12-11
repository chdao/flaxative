//! Community settings (spec §3.2, §3.3, §3.9): the screen, its Overview and Moderation
//! forms, pause invites, delete community and transfer ownership.
//!
//! The screen (`DesktopGuildSettingsView.tsx`, `GuildSettingsConstants.ts`) opens on a tab
//! [`settings_tabs`](super::perms::settings_tabs) allows, flashes its bar instead of leaving
//! while the open tab is dirty ([`guard`]), and closes by itself when the user loses the
//! last permission that showed it or the guild goes away.
//!
//! The Overview (`GT/guild_overview_tab/*`,
//! `feat/guild/utils/guild_tabs/GuildOverviewTabUtils.tsx`) and Moderation
//! (`GT/GuildModerationTab.tsx`) forms save with one `PATCH /guilds/{id}` that carries only
//! the changed fields; a feature switch sends the guild's whole `features` with that one
//! name added or removed (`GuildCommands.toggleFeature`), unknown names included. "Pause
//! invites" (`feat/invite/components/DisableInvitesButton.tsx`) goes through the same writer
//! after its confirm.
//!
//! "Delete community" (`GuildDeleteModal.tsx`) and "Transfer ownership"
//! (`TransferOwnershipModal.tsx`) are the owner's: each confirms, then goes through the
//! identity check ([`sudo`](super::sudo)) like the Moderation tab's `mfa_level`; the guild
//! goes away or changes owner by its gateway event, and the settings re-gate on it. The
//! delete row flashes the bar instead while the open tab is dirty.

use std::collections::BTreeMap;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::{
    GuildBan, GuildUpdateRequest, InviteMetadata, MessageNotifications, NameplateFlags,
    SystemChannelFlags, guild_features,
};
use fluxer_proto::{
    ChannelType, ExplicitContentFilter, GatewayEvent, Guild, MfaLevel, Permissions, Snowflake,
    VerificationLevel, errors,
};

use super::form::{
    FieldEdit, Form, FormAction, Guard, ImageValue, Rebase, Unsaved, guard, rebase_fields,
};
use super::members::MembersPage;
use super::members::{MemberAction, ModerationModal};
use super::roles::RolesEditor;
use super::sudo::{self, SudoAction};
use super::{Admin, AdminAction, AdminCtx, InviteListAction, Loadable, SettingsTabRef, perms};
use crate::app::App;
use crate::channel_create::UNEXPECTED_ERROR;
use crate::chat::Confirm;
use crate::chat::dms::{GROUP_ICON_TYPES, INVALID_IMAGE_MESSAGE, file_size, icon_limit};
use crate::chat::port::FileRef;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::{GuildRecord, Guilds};
use crate::ids::EffectId;

/// The toast after a save (`COMMUNITY_UPDATED_DESCRIPTOR`, `GuildOverviewTabUtils.tsx`,
/// `GuildModerationTab.tsx`).
pub const COMMUNITY_UPDATED: &str = msg!("Community updated");
/// The title of the modal that refuses a picked image (`IMAGE_COULDN_T_BE_USED_DESCRIPTOR`,
/// `useGuildImageAssetField.tsx`); its message is [`Admin::error`].
pub const IMAGE_REFUSED: &str = msg!("Image couldn't be used");
/// The community settings' root label (`GUILD_SETTINGS_LABEL_DESCRIPTOR`).
pub const COMMUNITY_SETTINGS: &str = msg!("Community settings");
/// The sidebar's destructive row (`DELETE_COMMUNITY_DESCRIPTOR`,
/// `DesktopGuildSettingsView.tsx`).
pub const DELETE_COMMUNITY: &str = msg!("Delete community");
/// The heading of the Members, Invites and Bans rows (`PEOPLE_CATEGORY_DESCRIPTOR`).
pub const PEOPLE: &str = msg!("People");
/// The heading of the Banners row (`EXPRESSIONS_DESCRIPTOR`, the original's group of Emoji,
/// Stickers and Soundboard).
pub const EXPRESSIONS: &str = msg!("Expressions");
/// The delete confirm's body (`GuildDeleteModal.tsx`); its title and danger button are
/// [`DELETE_COMMUNITY`].
pub const DELETE_COMMUNITY_BODY: &str = msg!(
    "Are you sure you want to delete this community? This action cannot be undone. All channels, messages, and settings will be permanently deleted."
);
/// The delete confirm's secondary button (`GuildDeleteModal.tsx`).
pub const I_CHANGED_MY_MIND: &str = msg!("I changed my mind");
/// The toast after the delete (`COMMUNITY_DELETED_DESCRIPTOR`).
pub const COMMUNITY_DELETED: &str = msg!("Community deleted");
/// The transfer modal's title (`TRANSFER_COMMUNITY_OWNERSHIP_DESCRIPTOR`).
pub const TRANSFER_COMMUNITY_OWNERSHIP: &str = msg!("Transfer community ownership");
/// The transfer modal's danger button (`TransferOwnershipModal.tsx`).
pub const TRANSFER_OWNERSHIP: &str = msg!("Transfer ownership");
/// The transfer modal's secondary button.
pub const CANCEL: &str = msg!("Cancel");
/// The title of the alert after a refused transfer (`FAILED_TO_TRANSFER_OWNERSHIP_DESCRIPTOR`,
/// `GroupOwnershipTransferFailedModal.tsx`); its message is [`Admin::error`].
pub const FAILED_TO_TRANSFER_OWNERSHIP: &str = msg!("Failed to transfer ownership");
/// The name field's `maxLength` (`BrandingSection.tsx`; the server takes 1–100).
pub const NAME_MAX_CHARS: usize = 100;
/// "Communities with over 250 people…" (`LARGE_GUILD_THRESHOLD`,
/// `packages/constants/src/GatewayConstants.ts:25`).
pub const LARGE_GUILD_THRESHOLD: u64 = 250;
/// The idle timeouts offered, in seconds, with their labels (`afkTimeoutOptionsRaw`).
pub const AFK_TIMEOUTS: [(u32, &str); 5] = [
    (60, msg!("1 minute")),
    (300, msg!("5 minutes")),
    (900, msg!("15 minutes")),
    (1800, msg!("30 minutes")),
    (3600, msg!("1 hour")),
];
/// The idle timeout a guild without one shows (`guild.afkTimeout || 300`).
pub const DEFAULT_AFK_TIMEOUT: u32 = 300;
/// The warning over a forced "Mentions only" (`DefaultNotificationsSection.tsx`).
pub const LARGE_GUILD_NOTIFICATIONS: &str = msg!(
    "Communities with over 250 people are forced onto the \"mentions only\" setting. Your original setting is preserved and will be restored if the community drops below 250 members."
);
/// The 2FA switch's tooltip for anyone but the owner
/// (`ONLY_OWNER_CAN_CHANGE_TOOLTIP_DESCRIPTOR`); the switch shows to the owner only, so the
/// UI never needs it, but it is the original's.
pub const ONLY_OWNER_CAN_CHANGE: &str = msg!("Only the community owner can change this setting");
/// The 2FA switch's tooltip for an owner without 2FA
/// (`ENABLE_2FA_TO_CHANGE_TOOLTIP_DESCRIPTOR`).
pub const ENABLE_2FA_TO_CHANGE: &str = msg!("Enable 2FA on your account to change this setting");
/// "Unnamed channel" (`UNNAMED_CHANNEL_DESCRIPTOR`, `IdleSettingsSection.tsx`).
pub const UNNAMED_CHANNEL: &str = msg!("Unnamed channel");

/// The refusals the original names for a guild PATCH
/// (`packages/errors/src/i18n/weblate/messages.json`), used when the server's answer
/// carries no message of its own.
const REFUSALS: [(&str, &str); 4] = [
    (
        "MISSING_PERMISSIONS",
        msg!("You don't have the permissions required to perform this action."),
    ),
    (
        errors::validation::GUILD_FEATURE_NOT_TOGGLEABLE,
        msg!("This feature cannot be toggled."),
    ),
    (
        errors::validation::MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS,
        msg!("You must enable 2FA on your account before requiring it for moderators."),
    ),
    (
        "TWO_FACTOR_REQUIRED",
        msg!("You need two-factor authentication enabled to perform this action."),
    ),
];

/// The community settings tabs this sub-project builds, in the original's order
/// (`GuildSettingsConstants.ts`). `Members` is a link row: it closes the settings and opens
/// the members page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GuildTab {
    Overview,
    Roles,
    Moderation,
    Members,
    Invites,
    Bans,
    /// The community's own banners (Member cosmetics spec §5.8, plan Task 21): shown with
    /// `CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS`, only when the server has member
    /// cosmetics. Listed after Moderation, in the "Expressions" group, where the original
    /// puts Emoji, Stickers and Soundboard.
    Banners,
    /// The community's soundboard sounds (`GuildSoundboardTab.tsx`, #1573): shown with
    /// `CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS`, only on an instance with the
    /// soundboard. In the "Expressions" group, before Banners (the original's own tabs
    /// first).
    Soundboard,
    /// The community's tag (community tags, #1530): with `MANAGE_GUILD`, only when the
    /// server has community tags. In the first group, after Overview.
    Tag,
}

impl GuildTab {
    /// The tab's name in the sidebar and the header (`GuildSettingsConstants.ts`).
    #[must_use]
    pub fn label(self) -> &'static str {
        t(match self {
            Self::Overview => msg!("Overview"),
            Self::Roles => msg!("Roles"),
            Self::Moderation => msg!("Moderation"),
            Self::Members => msg!("Members"),
            Self::Invites => msg!("Invites"),
            Self::Bans => msg!("Bans"),
            Self::Banners => msg!("Banners"),
            Self::Soundboard => msg!("Soundboard"),
            Self::Tag => msg!("Tag"),
        })
    }

    /// The sidebar group: `None` for the first group, which has no heading
    /// (`getGuildSettingsCategoryLabel`), else its heading.
    #[must_use]
    pub fn group(self) -> Option<&'static str> {
        match self {
            Self::Overview | Self::Tag | Self::Roles | Self::Moderation => None,
            Self::Members | Self::Invites | Self::Bans => Some(t(PEOPLE)),
            Self::Banners | Self::Soundboard => Some(t(EXPRESSIONS)),
        }
    }
}

/// Open community settings (spec §6.1).
#[derive(Clone, Debug, PartialEq)]
pub struct GuildSettings {
    pub guild_id: Snowflake,
    pub tab: GuildTab,
    pub overview: Form<OverviewDraft>,
    /// The server's refusal of the last Overview save, field by field (#749).
    pub overview_errors: OverviewErrors,
    pub moderation: Form<ModerationDraft>,
    pub roles: RolesEditor,
    pub bans: Loadable<Vec<GuildBan>>,
    pub invites: Loadable<Vec<InviteMetadata>>,
    /// Raised each time leaving is refused while dirty: the bar flashes.
    pub flash: u32,
}

impl GuildSettings {
    /// Settings of `guild_id` on `tab`, with empty forms and nothing loaded.
    #[must_use]
    pub fn new(guild_id: Snowflake, tab: GuildTab) -> Self {
        Self {
            guild_id,
            tab,
            overview: Form::default(),
            overview_errors: OverviewErrors::default(),
            moderation: Form::default(),
            roles: RolesEditor::default(),
            bans: Loadable::Idle,
            invites: Loadable::Idle,
            flash: 0,
        }
    }

    /// Settings of `guild` on `tab`, the forms showing what the store holds.
    fn open(guild: &Guild, tab: GuildTab) -> Self {
        Self {
            overview: Form::new(OverviewDraft::from_guild(guild)),
            moderation: Form::new(ModerationDraft::from_guild(guild)),
            ..Self::new(guild.id, tab)
        }
    }

    /// The open tab's save is out.
    fn saving(&self) -> bool {
        match self.tab {
            GuildTab::Overview => self.overview.saving,
            GuildTab::Moderation => self.moderation.saving,
            GuildTab::Roles => self.roles.saving,
            _ => false,
        }
    }

    /// The open tab's last failure.
    fn error(&self) -> Option<&String> {
        match self.tab {
            GuildTab::Overview => self.overview.error.as_ref(),
            GuildTab::Moderation => self.moderation.error.as_ref(),
            GuildTab::Roles => self.roles.error.as_ref(),
            _ => None,
        }
    }
}

impl Unsaved for GuildSettings {
    /// The open tab's form: Overview, Moderation, or the Roles tab's edits and order.
    fn unsaved(&self) -> bool {
        match self.tab {
            GuildTab::Overview => self.overview.dirty(),
            GuildTab::Moderation => self.moderation.dirty(),
            GuildTab::Roles => self.roles.dirty(),
            GuildTab::Members
            | GuildTab::Invites
            | GuildTab::Bans
            | GuildTab::Banners
            | GuildTab::Soundboard
            | GuildTab::Tag => false,
        }
    }

    fn flash_counter(&mut self) -> &mut u32 {
        &mut self.flash
    }
}

/// The Overview tab's fields (spec §3.3; `GT/guild_overview_tab/*`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OverviewDraft {
    pub name: String,
    pub icon: ImageValue,
    pub banner: ImageValue,
    pub detached_banner: bool,
    pub afk_channel_id: Option<Snowflake>,
    /// Seconds.
    pub afk_timeout: u32,
    pub system_channel_id: Option<Snowflake>,
    pub hide_join_messages: bool,
    /// `None` before the guild is read.
    pub default_notifications: Option<MessageNotifications>,
    pub flexible_channel_names: bool,
    pub hide_owner_crown: bool,
    /// "Message retention" (#1589), in seconds; `None` is off.
    pub message_retention: Option<u32>,
}

impl OverviewDraft {
    /// The form's values for `guild` (`useGuildOverviewData.defaultValues`).
    #[must_use]
    pub fn from_guild(guild: &Guild) -> Self {
        Self {
            name: guild.name.clone(),
            icon: ImageValue::Server(guild.icon.clone()),
            banner: ImageValue::Server(guild.banner.clone()),
            detached_banner: has_feature(guild, guild_features::DETACHED_BANNER),
            afk_channel_id: guild.afk_channel_id,
            afk_timeout: if guild.afk_timeout == 0 {
                DEFAULT_AFK_TIMEOUT
            } else {
                guild.afk_timeout
            },
            system_channel_id: guild.system_channel_id,
            hide_join_messages: guild
                .system_channel_flags
                .contains(SystemChannelFlags::SUPPRESS_JOIN_NOTIFICATIONS),
            default_notifications: Some(guild.default_message_notifications),
            flexible_channel_names: has_feature(guild, guild_features::TEXT_CHANNEL_FLEXIBLE_NAMES),
            hide_owner_crown: has_feature(guild, guild_features::HIDE_OWNER_CROWN),
            message_retention: super::retention::community_value(guild.message_retention_seconds),
        }
    }
}

impl Rebase for OverviewDraft {
    fn rebase(&mut self, old: &Self, new: &Self) {
        rebase_fields!(self, old, new; name, icon, banner, detached_banner, afk_channel_id,
            afk_timeout, system_channel_id, hide_join_messages, default_notifications,
            flexible_channel_names, hide_owner_crown, message_retention);
    }
}

/// The messages a refused Overview save shows under its fields (`handleError`, `lib/forms`,
/// with `defaultErrorField: 'name'`): each `errors[]` entry under the field its path names, the
/// others under the name, several messages of one field joined by a space. Cleared by the next
/// save, "Reset", or an edit of that field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OverviewErrors {
    pub name: Option<String>,
    pub icon: Option<String>,
    pub banner: Option<String>,
}

impl OverviewErrors {
    /// The refusal's `fields`, placed.
    #[must_use]
    pub fn from_fields(fields: &[fluxer_proto::errors::ApiFieldError]) -> Self {
        let mut errors = Self::default();
        for field in fields {
            let slot = match field.path.as_str() {
                "icon" => &mut errors.icon,
                "banner" => &mut errors.banner,
                _ => &mut errors.name,
            };
            let message = field.message.trim();
            if message.is_empty() {
                continue;
            }
            match slot {
                Some(existing) => {
                    existing.push(' ');
                    existing.push_str(message);
                }
                None => *slot = Some(message.to_owned()),
            }
        }
        errors
    }
}

/// The Moderation tab's fields (spec §3.3; `GT/GuildModerationTab.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModerationDraft {
    pub verification_level: VerificationLevel,
    pub explicit_content_filter: ExplicitContentFilter,
    pub mfa_level: MfaLevel,
    /// "Show members' own banners": bit 0 of `nameplate_flags` clear (personal name banners
    /// spec §8.3). The other bits are the server's and are never written (Decision 2, as the
    /// fork's code takes it: a PATCH may set bit 0 only, and the server keeps the rest).
    pub show_personal_banners: bool,
    /// "Show flag banners": bit 2 of `nameplate_flags` clear (flag banners, #1528).
    pub show_flag_banners: bool,
    /// "Show other communities' tags": bit 3 of `nameplate_flags` clear (community tags,
    /// #1530).
    pub show_other_tags: bool,
    /// "Show banners from other communities": bit 1 of `nameplate_flags` clear (#1541).
    pub show_external_banners: bool,
    /// "Members may wear this community's banners in other communities": bit 4 of
    /// `nameplate_flags` clear (#1541).
    pub share_banners: bool,
}

impl Default for ModerationDraft {
    fn default() -> Self {
        Self {
            verification_level: VerificationLevel::None,
            explicit_content_filter: ExplicitContentFilter::Disabled,
            mfa_level: MfaLevel::None,
            show_personal_banners: true,
            show_flag_banners: true,
            show_other_tags: true,
            show_external_banners: true,
            share_banners: true,
        }
    }
}

impl ModerationDraft {
    /// The form's values for `guild` (`GuildModerationTab.remoteValues`).
    #[must_use]
    pub fn from_guild(guild: &Guild) -> Self {
        Self {
            verification_level: guild.verification_level,
            explicit_content_filter: guild.explicit_content_filter,
            mfa_level: guild.mfa_level,
            show_personal_banners: !guild.nameplate_flags.hide_personal(),
            show_flag_banners: !guild.nameplate_flags.hide_flags(),
            show_other_tags: !guild.nameplate_flags.hide_other_tags(),
            show_external_banners: !guild.nameplate_flags.hide_external(),
            share_banners: !guild.nameplate_flags.no_wear_elsewhere(),
        }
    }
}

impl Rebase for ModerationDraft {
    fn rebase(&mut self, old: &Self, new: &Self) {
        rebase_fields!(self, old, new; verification_level, explicit_content_filter, mfa_level,
            show_personal_banners, show_flag_banners, show_other_tags, show_external_banners,
            share_banners);
    }
}

/// A guild PATCH this module sent and the server has not answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuildWrite {
    /// The Overview's "Save changes".
    Overview(Snowflake),
    /// The Moderation tab's "Save changes".
    Moderation(Snowflake),
    /// "Pause invites" / "Enable invites".
    Pause(Snowflake),
    /// "Delete community", confirmed.
    Delete(Snowflake),
    /// "Transfer ownership" to `user_id`.
    Transfer {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
}

impl GuildWrite {
    fn guild_id(self) -> Snowflake {
        match self {
            Self::Overview(id) | Self::Moderation(id) | Self::Pause(id) | Self::Delete(id) => id,
            Self::Transfer { guild_id, .. } => guild_id,
        }
    }

    /// A guild PATCH (answered with `GuildUpdated`).
    fn is_patch(self) -> bool {
        matches!(
            self,
            Self::Overview(_) | Self::Moderation(_) | Self::Pause(_)
        )
    }
}

/// The guild writes on their way, by request, and the one the identity check holds.
#[derive(Clone, Debug, Default)]
pub(crate) struct GuildWrites {
    out: BTreeMap<EffectId, GuildWrite>,
    /// Refused with `SUDO_MODE_REQUIRED` (or a wrong answer): waits for the identity check,
    /// which sends it again ([`resume_held`]) or gives it up ([`release_held`]).
    held: Option<GuildWrite>,
}

impl GuildWrites {
    fn pending(&self, wanted: impl Fn(GuildWrite) -> bool) -> bool {
        self.out
            .values()
            .chain(&self.held)
            .any(|write| wanted(*write))
    }
}

/// What the community settings screen shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildSettingsModel {
    pub guild_id: Snowflake,
    /// The header: the open tab's name (`settingsTitle`).
    pub title: &'static str,
    /// The sidebar's title: the community's name.
    pub sidebar_title: String,
    /// The sidebar's groups, in order, each with the tabs the user may open.
    pub nav: Vec<NavGroup>,
    /// "Delete community", for the owner.
    pub danger: Option<&'static str>,
    pub tab: GuildTab,
    /// The unsaved-changes bar, while the open tab has changes.
    pub bar: Option<BarState>,
    pub page: GuildPage,
}

/// A group of rows in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavGroup {
    /// `None` for the first group, which has no heading.
    pub label: Option<&'static str>,
    pub tabs: Vec<GuildTab>,
}

/// The unsaved-changes bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarState {
    /// The save is out: Save spins, neither button answers.
    pub saving: bool,
    /// The last save's failure, in the original's words.
    pub error: Option<String>,
    /// Grows by one each time leaving is refused: each new value flashes the bar.
    pub flash: u32,
}

/// The open tab's page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuildPage {
    Overview(Box<OverviewModel>),
    Moderation(ModerationModel),
    /// The Roles tab: its model is [`roles::model`](super::roles::model).
    Roles,
    /// Server administration 14.
    Invites,
    /// Server administration 14.
    Bans,
    /// The Banners tab (Member cosmetics plan; its model is Task 22's
    /// `selectors::cosmetics::banners_tab`, its page Task 31's).
    Banners,
    /// The Tag tab (#1530): its model is `guild_tags::editor_model`.
    Tag,
    /// The Soundboard tab (#1573): its model is
    /// [`guild_soundboard_tab`](crate::selectors::guild_soundboard_tab).
    Soundboard,
}

/// An image field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageField {
    pub value: ImageValue,
    /// Animated images are accepted (`ANIMATED_ICON`, `ANIMATED_BANNER`).
    pub animated: bool,
    /// The largest file accepted, in bytes (the account's avatar limit).
    pub max_size: u64,
}

/// A channel the Overview offers in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelChoice {
    pub id: Snowflake,
    /// [`UNNAMED_CHANNEL`] for a channel without a name.
    pub name: String,
}

/// The Overview tab (spec §3.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverviewModel {
    pub name: String,
    /// The server's refusals under the name, the icon and the banner (#749).
    pub errors: OverviewErrors,
    pub icon: ImageField,
    /// The banner: only with the `BANNER` feature.
    pub banner: Option<ImageField>,
    /// The "Detached banner" switch: only with the `BANNER` feature.
    pub detached_banner: Option<bool>,
    /// The idle channel; `None` is "No AFK channel".
    pub afk_channel_id: Option<Snowflake>,
    /// The guild's voice channels.
    pub afk_channels: Vec<ChannelChoice>,
    /// Seconds, one of [`AFK_TIMEOUTS`].
    pub afk_timeout: u32,
    /// `None` is "No system channel".
    pub system_channel_id: Option<Snowflake>,
    /// The guild's text and announcement channels.
    pub system_channels: Vec<ChannelChoice>,
    pub hide_join_messages: bool,
    /// What the select shows: "Mentions only" for a large guild.
    pub default_notifications: MessageNotifications,
    /// A large guild: the select is disabled and [`LARGE_GUILD_NOTIFICATIONS`] shows.
    pub notifications_forced: bool,
    pub flexible_channel_names: bool,
    pub hide_owner_crown: bool,
    /// "Message retention" (#1589): only on an instance whose discovery document has
    /// `features.message_retention` ([`Session::message_retention`](crate::Session::message_retention)).
    pub message_retention: Option<super::retention::RetentionModel>,
}

/// The Moderation tab (spec §3.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModerationModel {
    /// What the radio group shows (`getEffectiveGuildVerificationLevel`).
    pub verification_level: VerificationLevel,
    /// `DISCOVERABLE`: "None" is disabled and the content filter is "Filter everyone",
    /// disabled.
    pub discoverable: bool,
    pub explicit_content_filter: ExplicitContentFilter,
    /// The 2FA requirement, shown to the owner only.
    pub two_factor: Option<TwoFactorSwitch>,
    /// "Name banners" → "Show members' own banners" (personal name banners spec §8.3): only
    /// on a server with personal name banners.
    pub name_banners: Option<NameBannersSwitch>,
    /// "Name banners" → "Show flag banners" (flag banners, #1528): only on a server with flag
    /// banners. `live` is [`App::flag_banners_live`].
    pub flag_banners: Option<NameBannersSwitch>,
    /// "Community tag" → "Show other communities' tags" (#1530): only on a server with
    /// community tags. `live` is [`App::guild_tags_live`].
    pub other_tags: Option<NameBannersSwitch>,
    /// "Name banners" → "Show banners from other communities" (#1541): only on a server with
    /// `nameplate_switches_external`. `live` is `Session::nameplate_switches_live`.
    pub external_banners: Option<NameBannersSwitch>,
    /// "Name banners" → "Members may wear this community's banners in other communities"
    /// (#1541), as [`external_banners`](Self::external_banners).
    pub share_banners: Option<NameBannersSwitch>,
}

/// The "Show members' own banners" switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameBannersSwitch {
    /// The community shows them: bit 0 of `nameplate_flags` clear (or the pending edit).
    pub on: bool,
    /// [`App::personal_nameplates_live`]: a change can be saved now.
    pub live: bool,
}

/// The "Require 2FA for moderation actions" switch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TwoFactorSwitch {
    pub on: bool,
    /// Why it is disabled, as its tooltip says.
    pub disabled: Option<&'static str>,
}

/// The open community settings screen.
#[must_use]
pub fn settings_model(app: &App) -> Option<GuildSettingsModel> {
    let settings = app.admin.guild_settings.as_ref()?;
    let record = app.guilds.by_id.get(&settings.guild_id)?;
    let mut nav: Vec<NavGroup> = Vec::new();
    for tab in perms::settings_tabs(app, settings.guild_id) {
        match nav.last_mut() {
            Some(group) if group.label == tab.group() => group.tabs.push(tab),
            _ => nav.push(NavGroup {
                label: tab.group(),
                tabs: vec![tab],
            }),
        }
    }
    let bar = settings.unsaved().then(|| BarState {
        saving: settings.saving(),
        error: settings.error().cloned(),
        flash: settings.flash,
    });
    let page = match settings.tab {
        GuildTab::Overview => GuildPage::Overview(Box::new(overview_model(app, record, settings))),
        GuildTab::Moderation => GuildPage::Moderation(moderation_model(app, record, settings)),
        GuildTab::Roles => GuildPage::Roles,
        GuildTab::Invites | GuildTab::Members => GuildPage::Invites,
        GuildTab::Bans => GuildPage::Bans,
        GuildTab::Banners => GuildPage::Banners,
        GuildTab::Soundboard => GuildPage::Soundboard,
        GuildTab::Tag => GuildPage::Tag,
    };
    Some(GuildSettingsModel {
        guild_id: settings.guild_id,
        title: settings.tab.label(),
        sidebar_title: record.guild.name.clone(),
        nav,
        danger: perms::can_delete_guild(app, settings.guild_id).then_some(t(DELETE_COMMUNITY)),
        tab: settings.tab,
        bar,
        page,
    })
}

fn has_feature(guild: &Guild, name: &str) -> bool {
    guild.features.iter().any(|feature| feature == name)
}

/// `Guild.isLargeGuild`: one of the override features, or more than
/// [`LARGE_GUILD_THRESHOLD`] members.
#[must_use]
pub fn is_large_guild(record: &GuildRecord) -> bool {
    has_feature(&record.guild, guild_features::LARGE_GUILD_OVERRIDE)
        || has_feature(&record.guild, guild_features::VERY_LARGE_GUILD)
        || record.member_count > LARGE_GUILD_THRESHOLD
}

/// The guild's channels of `kinds`, in position order.
fn channel_choices(app: &App, record: &GuildRecord, kinds: &[ChannelType]) -> Vec<ChannelChoice> {
    let mut channels: Vec<_> = record
        .channels
        .iter()
        .filter_map(|id| app.channels.by_id.get(id))
        .filter(|channel| kinds.contains(&channel.r#type))
        .collect();
    channels.sort_by_key(|channel| (channel.position.unwrap_or(0), channel.id));
    channels
        .into_iter()
        .map(|channel| ChannelChoice {
            id: channel.id,
            name: channel
                .name
                .clone()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| t(UNNAMED_CHANNEL).to_owned()),
        })
        .collect()
}

fn overview_model(app: &App, record: &GuildRecord, settings: &GuildSettings) -> OverviewModel {
    let draft = &settings.overview.draft;
    let guild = &record.guild;
    let max_size = icon_limit(&app.session);
    let banner = has_feature(guild, guild_features::BANNER);
    let forced = is_large_guild(record);
    OverviewModel {
        name: draft.name.clone(),
        errors: settings.overview_errors.clone(),
        icon: ImageField {
            value: draft.icon.clone(),
            animated: has_feature(guild, guild_features::ANIMATED_ICON),
            max_size,
        },
        banner: banner.then(|| ImageField {
            value: draft.banner.clone(),
            animated: has_feature(guild, guild_features::ANIMATED_BANNER),
            max_size,
        }),
        detached_banner: banner.then_some(draft.detached_banner),
        afk_channel_id: draft.afk_channel_id,
        afk_channels: channel_choices(app, record, &[ChannelType::GuildVoice]),
        afk_timeout: draft.afk_timeout,
        system_channel_id: draft.system_channel_id,
        system_channels: channel_choices(
            app,
            record,
            &[ChannelType::GuildText, ChannelType::GuildAnnouncement],
        ),
        hide_join_messages: draft.hide_join_messages,
        default_notifications: if forced {
            MessageNotifications::OnlyMentions
        } else {
            draft
                .default_notifications
                .unwrap_or(MessageNotifications::AllMessages)
        },
        notifications_forced: forced,
        flexible_channel_names: draft.flexible_channel_names,
        hide_owner_crown: draft.hide_owner_crown,
        message_retention: app
            .session
            .message_retention
            .then(|| super::retention::community_model(draft.message_retention)),
    }
}

/// Whether the radio group offers `level` (the four levels; an unknown one is not).
fn known_level(level: VerificationLevel) -> bool {
    matches!(
        level,
        VerificationLevel::None
            | VerificationLevel::Low
            | VerificationLevel::Medium
            | VerificationLevel::High
    )
}

/// `getEffectiveGuildVerificationLevel`: at most High; at least Low when discoverable.
fn effective_verification(level: VerificationLevel, discoverable: bool) -> VerificationLevel {
    let level = if known_level(level) {
        level
    } else {
        VerificationLevel::High
    };
    if discoverable && level == VerificationLevel::None {
        VerificationLevel::Low
    } else {
        level
    }
}

fn moderation_model(app: &App, record: &GuildRecord, settings: &GuildSettings) -> ModerationModel {
    let draft = &settings.moderation.draft;
    let discoverable = has_feature(&record.guild, guild_features::DISCOVERABLE);
    let user = app.session.user();
    let owner = user.is_some_and(|user| user.id == record.guild.owner_id);
    let mfa = user.is_some_and(|user| user.mfa_enabled);
    ModerationModel {
        verification_level: effective_verification(draft.verification_level, discoverable),
        discoverable,
        explicit_content_filter: if discoverable {
            ExplicitContentFilter::AllMembers
        } else {
            draft.explicit_content_filter
        },
        two_factor: owner.then(|| TwoFactorSwitch {
            on: draft.mfa_level == MfaLevel::Elevated,
            disabled: (!mfa).then(|| t(ENABLE_2FA_TO_CHANGE)),
        }),
        name_banners: personal_nameplates(&app.session).then(|| NameBannersSwitch {
            on: draft.show_personal_banners,
            live: app.personal_nameplates_live(),
        }),
        flag_banners: flag_banners(&app.session).then(|| NameBannersSwitch {
            on: draft.show_flag_banners,
            live: app.flag_banners_live(),
        }),
        other_tags: app.session.guild_tags.then(|| NameBannersSwitch {
            on: draft.show_other_tags,
            live: app.guild_tags_live(),
        }),
        external_banners: nameplate_switches(&app.session).then(|| NameBannersSwitch {
            on: draft.show_external_banners,
            live: app.session.nameplate_switches_live(),
        }),
        share_banners: nameplate_switches(&app.session).then(|| NameBannersSwitch {
            on: draft.share_banners,
            live: app.session.nameplate_switches_live(),
        }),
    }
}

/// Whether the server takes the community banner switches (#1541), as [`flag_banners`]: the
/// two Moderation switches show and edit only with it.
fn nameplate_switches(session: &crate::Session) -> bool {
    session.nameplate_switches && session.member_cosmetics
}

/// Whether the server has personal name banners: the last live `READY` listed them, on a
/// server with member cosmetics. The Moderation switch shows and edits only with it; what is
/// sent is gated on the live capability besides (`App::run`).
fn personal_nameplates(session: &crate::Session) -> bool {
    session.personal_nameplates && session.member_cosmetics
}

/// Whether the server has flag banners (#1528), as [`personal_nameplates`]: the Moderation
/// switch "Show flag banners" shows and edits only with it.
fn flag_banners(session: &crate::Session) -> bool {
    session.flag_banners && session.member_cosmetics
}

/// Whether flag banners are live on this connection: only then does the Moderation PATCH take
/// the masked form; on a connection that is not, exactly today's body.
fn flag_banners_live(session: &crate::Session) -> bool {
    session.flag_banners_live() && session.member_cosmetics
}

/// What a refusal of a guild PATCH shows (`FormUtils.handleError`): the server's message
/// (for a validation refusal, its fields' messages, which `fluxer-api` joins), else the
/// original's text for the code, a 429's wait, else the generic error.
pub(crate) fn refusal_text(error: &CoreError) -> String {
    match error {
        CoreError::Http { message, .. } | CoreError::Invalid { message, .. }
            if !message.trim().is_empty() =>
        {
            message.clone()
        }
        CoreError::Http {
            code: Some(code), ..
        } => REFUSALS
            .iter()
            .find(|(known, _)| known == code)
            .map_or(t(UNEXPECTED_ERROR), |(_, text)| t(text))
            .to_owned(),
        // A 429 the runtime did not retry (its wait is longer than it waits, as the fork's
        // limit on flips of `nameplate_flags`): the wait, as the cosmetics surfaces say it.
        // A wait of 0 (a server that said 0) says the generic text.
        CoreError::RateLimited { retry_after } if !retry_after.is_zero() => {
            crate::time::too_often_text(*retry_after)
        }
        // A PATCH the personal gate dropped (it held only `nameplate_flags`, on a connection
        // that is not live): its own sentence, which names nothing of the request.
        CoreError::Other(message) if message == t(crate::PERSONAL_NOT_AVAILABLE) => message.clone(),
        _ => t(UNEXPECTED_ERROR).to_owned(),
    }
}

fn me(ctx: &AdminCtx<'_>) -> Option<Snowflake> {
    ctx.session.user().map(|user| user.id)
}

fn can_manage_guild(ctx: &AdminCtx<'_>, guild_id: Snowflake) -> bool {
    me(ctx).is_some_and(|me| {
        ctx.guilds
            .guild_permissions(me, guild_id)
            .contains(Permissions::MANAGE_GUILD)
    })
}

/// Every community settings event: the screen, the forms, pause invites, the answers.
pub(crate) fn reduce(
    admin: &mut Admin,
    event: &CoreEvent,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::Admin(action)) => {
            on_action(admin, action, ctx, confirm, effects);
        }
        CoreEvent::Api(ApiResult::GuildUpdated(guild)) => on_answer(admin, guild),
        CoreEvent::Api(ApiResult::GuildDeleted { guild_id }) => on_deleted(admin, *guild_id),
        CoreEvent::Api(ApiResult::OwnershipTransferred(guild)) => {
            on_transferred(admin, guild, ctx);
        }
        CoreEvent::EffectFailed { id, error } => on_failure(admin, *id, error, ctx),
        CoreEvent::Gateway(
            GatewayEvent::GuildUpdate(_)
            | GatewayEvent::GuildCreate(_)
            | GatewayEvent::GuildSync(_),
        ) => resync(admin, ctx.guilds),
        _ => {}
    }
    keep_open(admin, ctx);
}

fn on_action(
    admin: &mut Admin,
    action: &AdminAction,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    match action {
        AdminAction::OpenGuildSettings { guild_id, tab } => open(admin, *guild_id, *tab, ctx),
        AdminAction::SelectTab(SettingsTabRef::Guild(tab)) => select(admin, *tab, ctx),
        AdminAction::CloseSettings => {
            if let Some(settings) = admin.guild_settings.as_mut()
                && guard(settings) == Guard::Allow
            {
                admin.guild_settings = None;
            }
        }
        AdminAction::DeleteGuild {
            guild_id,
            confirmed,
        } => delete_guild(admin, *guild_id, *confirmed, ctx, confirm, effects),
        AdminAction::Member(MemberAction::OpenTransfer { guild_id, user_id }) => {
            if can_transfer(ctx, *guild_id, *user_id) {
                admin.moderation = Some(ModerationModal::Transfer {
                    guild_id: *guild_id,
                    user_id: *user_id,
                });
            }
        }
        AdminAction::Member(MemberAction::Transfer { confirmed }) => {
            transfer(admin, *confirmed, ctx, confirm, effects);
        }
        AdminAction::CloseModal => {
            if matches!(admin.moderation, Some(ModerationModal::Transfer { .. })) {
                admin.moderation = None;
            }
        }
        AdminAction::Form(form) => on_form(admin, form, ctx, confirm, effects),
        AdminAction::ConfirmRetention => {
            if matches!(confirm, Some(Confirm::MessageRetention { .. }))
                && admin.guild_settings.as_ref().is_some_and(|settings| {
                    settings.tab == GuildTab::Overview && overview_retention_asks(settings)
                })
            {
                *confirm = None;
                save_overview(admin, ctx, confirm, effects, true);
            }
        }
        AdminAction::Invites(InviteListAction::SetPaused {
            guild_id,
            paused,
            confirmed,
        }) => set_paused(
            admin,
            Pause {
                guild_id: *guild_id,
                paused: *paused,
                confirmed: *confirmed,
            },
            ctx,
            confirm,
            effects,
        ),
        // Seen here before the identity check drops its prompt.
        AdminAction::Sudo(SudoAction::Cancel) => release_held(admin, None, ctx),
        _ => {}
    }
}

/// `OpenGuildSettings`: on `tab` when the user may open it, else on the first tab they may;
/// nothing when they may open none. The Members row opens the members page instead.
fn open(admin: &mut Admin, guild_id: Snowflake, tab: Option<GuildTab>, ctx: &AdminCtx<'_>) {
    let tabs = perms::settings_tabs_with(
        ctx.guilds,
        ctx.session.member_cosmetics,
        ctx.session.guild_tags,
        ctx.session.soundboard.is_supported(),
        me(ctx),
        guild_id,
    );
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return;
    };
    if tab == Some(GuildTab::Members) && tabs.contains(&GuildTab::Members) {
        admin.guild_settings = None;
        admin.members_page = Some(MembersPage::new(guild_id));
        return;
    }
    let Some(tab) = tab
        .filter(|tab| tabs.contains(tab))
        .or_else(|| first_page(&tabs))
    else {
        return;
    };
    admin.guild_settings = Some(GuildSettings::open(&record.guild, tab));
}

/// The first tab that is a page (every tab but the Members link).
fn first_page(tabs: &[GuildTab]) -> Option<GuildTab> {
    tabs.iter().copied().find(|tab| *tab != GuildTab::Members)
}

fn select(admin: &mut Admin, tab: GuildTab, ctx: &AdminCtx<'_>) {
    let Some(settings) = admin.guild_settings.as_mut() else {
        return;
    };
    if settings.tab == tab
        || !perms::settings_tabs_with(
            ctx.guilds,
            ctx.session.member_cosmetics,
            ctx.session.guild_tags,
            ctx.session.soundboard.is_supported(),
            me(ctx),
            settings.guild_id,
        )
        .contains(&tab)
        || guard(settings) == Guard::Flash
    {
        return;
    }
    if tab == GuildTab::Members {
        let guild_id = settings.guild_id;
        admin.guild_settings = None;
        admin.members_page = Some(MembersPage::new(guild_id));
    } else {
        settings.tab = tab;
    }
}

/// The settings close when the guild goes away or the user may open no tab any more; a
/// tab the user lost moves to the first one left.
fn keep_open(admin: &mut Admin, ctx: &AdminCtx<'_>) {
    if let Some(ModerationModal::Transfer { guild_id, user_id }) = admin.moderation
        && !can_transfer(ctx, guild_id, user_id)
        && !admin
            .guild_writes
            .pending(|write| matches!(write, GuildWrite::Transfer { .. }))
    {
        admin.moderation = None;
    }
    let Some(settings) = admin.guild_settings.as_mut() else {
        return;
    };
    if !personal_nameplates(ctx.session) {
        // The switch is gone with the capability: an edit of it is dropped, so the bar does
        // not stay up for a change nobody can see or save (lesson c, drafts dropped).
        let form = &mut settings.moderation;
        let server = form.server.show_personal_banners;
        form.draft.show_personal_banners = server;
        if let Some(sent) = form.sent.as_mut() {
            sent.show_personal_banners = server;
        }
    }
    if !ctx.session.guild_tags {
        // The same for "Show other communities' tags" (#1530).
        let form = &mut settings.moderation;
        let server = form.server.show_other_tags;
        form.draft.show_other_tags = server;
        if let Some(sent) = form.sent.as_mut() {
            sent.show_other_tags = server;
        }
    }
    if !flag_banners(ctx.session) {
        // The same for "Show flag banners" (#1528).
        let form = &mut settings.moderation;
        let server = form.server.show_flag_banners;
        form.draft.show_flag_banners = server;
        if let Some(sent) = form.sent.as_mut() {
            sent.show_flag_banners = server;
        }
    }
    let tabs = perms::settings_tabs_with(
        ctx.guilds,
        ctx.session.member_cosmetics,
        ctx.session.guild_tags,
        ctx.session.soundboard.is_supported(),
        me(ctx),
        settings.guild_id,
    );
    if tabs.contains(&settings.tab) {
        return;
    }
    match first_page(&tabs) {
        Some(tab) => settings.tab = tab,
        None => admin.guild_settings = None,
    }
}

fn on_form(
    admin: &mut Admin,
    action: &FormAction,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    let Some(settings) = admin.guild_settings.as_mut() else {
        return;
    };
    let guild_id = settings.guild_id;
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return;
    };
    if !can_manage_guild(ctx, guild_id) {
        return;
    }
    match (settings.tab, action) {
        (GuildTab::Overview, FormAction::Edit(edit)) => {
            match edit {
                FieldEdit::Name(_) => settings.overview_errors.name = None,
                FieldEdit::Icon(_) => settings.overview_errors.icon = None,
                FieldEdit::Banner(_) => settings.overview_errors.banner = None,
                _ => {}
            }
            if let Err(message) = edit_overview(&mut settings.overview.draft, edit, record, ctx) {
                admin.error = Some(message);
            }
        }
        (GuildTab::Moderation, FormAction::Edit(edit)) => {
            edit_moderation(&mut settings.moderation.draft, edit, record, ctx);
        }
        (GuildTab::Overview, FormAction::Reset) => {
            settings.overview.reset();
            settings.overview_errors = OverviewErrors::default();
        }
        (GuildTab::Moderation, FormAction::Reset) => settings.moderation.reset(),
        (GuildTab::Overview, FormAction::Save) => {
            save_overview(admin, ctx, confirm, effects, false);
        }
        (GuildTab::Moderation, FormAction::Save) => {
            let form = &mut settings.moderation;
            if !form.dirty() || form.saving {
                return;
            }
            let owner = me(ctx) == Some(record.guild.owner_id);
            let request = moderation_request(
                &form.draft,
                &form.server,
                owner,
                flag_banners_live(ctx.session),
                ctx.session.guild_tags_live(),
                ctx.session.nameplate_switches_live(),
            );
            if request == GuildUpdateRequest::default() {
                form.reset();
                return;
            }
            form.begin_save();
            let id = sudo::send(
                &mut admin.sudo,
                effects,
                ApiRequest::UpdateGuild {
                    guild_id,
                    request: Box::new(request),
                    icon: None,
                    banner: None,
                    sudo: None,
                },
            );
            admin
                .guild_writes
                .out
                .insert(id, GuildWrite::Moderation(guild_id));
        }
        _ => {}
    }
}

/// Whether the Overview's draft turns message retention on or shortens it (#1589), so that its
/// save asks first ([`Confirm::MessageRetention`]); the new retention when it does.
fn overview_deletes_more(settings: &GuildSettings) -> Option<u32> {
    let form = &settings.overview;
    if form.draft.message_retention == form.server.message_retention {
        return None;
    }
    super::retention::deletes_more(form.server.message_retention, form.draft.message_retention)
}

fn overview_retention_asks(settings: &GuildSettings) -> bool {
    overview_deletes_more(settings).is_some()
}

/// The Overview's "Save changes": the changed fields in one PATCH. A change that turns message
/// retention on or shortens it asks first unless `confirmed` (#1589, as the web app); "Cancel"
/// sends nothing, the form keeps its edits.
fn save_overview(
    admin: &mut Admin,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
    confirmed: bool,
) {
    let Some(settings) = admin.guild_settings.as_mut() else {
        return;
    };
    let guild_id = settings.guild_id;
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return;
    };
    if !can_manage_guild(ctx, guild_id) || settings.tab != GuildTab::Overview {
        return;
    }
    if !settings.overview.dirty() || settings.overview.saving {
        return;
    }
    let asks = overview_deletes_more(settings);
    let form = &mut settings.overview;
    settings.overview_errors = OverviewErrors::default();
    let (request, icon, banner) = overview_request(&form.draft, &form.server, &record.guild);
    if request == GuildUpdateRequest::default() && icon.is_none() && banner.is_none() {
        form.reset();
        return;
    }
    if !confirmed
        && ctx.session.message_retention
        && let Some(seconds) = asks
    {
        *confirm = Some(Confirm::MessageRetention { seconds });
        return;
    }
    form.begin_save();
    let id = sudo::send(
        &mut admin.sudo,
        effects,
        ApiRequest::UpdateGuild {
            guild_id,
            request: Box::new(request),
            icon,
            banner,
            sudo: None,
        },
    );
    admin
        .guild_writes
        .out
        .insert(id, GuildWrite::Overview(guild_id));
}

/// Applies one Overview field; a refused image answers the original's message.
fn edit_overview(
    draft: &mut OverviewDraft,
    edit: &FieldEdit,
    record: &GuildRecord,
    ctx: &AdminCtx<'_>,
) -> Result<(), String> {
    let guild = &record.guild;
    let banner = has_feature(guild, guild_features::BANNER);
    let channel_of = |id: Snowflake, kinds: &[ChannelType]| {
        record.channels.contains(&id)
            && ctx
                .channels
                .by_id
                .get(&id)
                .is_some_and(|channel| kinds.contains(&channel.r#type))
    };
    match edit {
        FieldEdit::Name(name) => draft.name = name.chars().take(NAME_MAX_CHARS).collect(),
        FieldEdit::Icon(file) => {
            draft.icon = image_value(
                file.as_ref(),
                ImageKind::Icon,
                has_feature(guild, guild_features::ANIMATED_ICON),
                icon_limit(ctx.session),
            )?;
        }
        FieldEdit::Banner(file) if banner => {
            draft.banner = image_value(
                file.as_ref(),
                ImageKind::Banner,
                has_feature(guild, guild_features::ANIMATED_BANNER),
                icon_limit(ctx.session),
            )?;
        }
        FieldEdit::DetachedBanner(on) if banner => draft.detached_banner = *on,
        FieldEdit::AfkChannel(id) => {
            if id.is_none_or(|id| channel_of(id, &[ChannelType::GuildVoice])) {
                draft.afk_channel_id = *id;
            }
        }
        FieldEdit::AfkTimeout(seconds) => {
            if AFK_TIMEOUTS.iter().any(|(value, _)| value == seconds) {
                draft.afk_timeout = *seconds;
            }
        }
        FieldEdit::SystemChannel(id) => {
            let kinds = [ChannelType::GuildText, ChannelType::GuildAnnouncement];
            if id.is_none_or(|id| channel_of(id, &kinds)) {
                draft.system_channel_id = *id;
            }
        }
        FieldEdit::HideJoinMessages(on) => draft.hide_join_messages = *on,
        FieldEdit::DefaultNotifications(level) => {
            if !is_large_guild(record)
                && matches!(
                    level,
                    MessageNotifications::AllMessages | MessageNotifications::OnlyMentions
                )
            {
                draft.default_notifications = Some(*level);
            }
        }
        FieldEdit::FlexibleChannelNames(on) => draft.flexible_channel_names = *on,
        FieldEdit::HideOwnerCrown(on) => draft.hide_owner_crown = *on,
        FieldEdit::MessageRetention(pick) if ctx.session.message_retention => {
            let server = super::retention::community_value(guild.message_retention_seconds);
            if let Some(value) = super::retention::community_pick(*pick, server) {
                draft.message_retention = value;
            }
        }
        _ => {}
    }
    Ok(())
}

fn edit_moderation(
    draft: &mut ModerationDraft,
    edit: &FieldEdit,
    record: &GuildRecord,
    ctx: &AdminCtx<'_>,
) {
    let discoverable = has_feature(&record.guild, guild_features::DISCOVERABLE);
    match edit {
        FieldEdit::VerificationLevel(level) => {
            if known_level(*level) && !(discoverable && *level == VerificationLevel::None) {
                draft.verification_level = *level;
            }
        }
        FieldEdit::ContentFilter(filter) => {
            let known = matches!(
                filter,
                ExplicitContentFilter::Disabled
                    | ExplicitContentFilter::MembersWithoutRoles
                    | ExplicitContentFilter::AllMembers
            );
            if known && !discoverable {
                draft.explicit_content_filter = *filter;
            }
        }
        FieldEdit::RequireTwoFactor(on) => {
            let user = ctx.session.user();
            let owner = user.is_some_and(|user| user.id == record.guild.owner_id);
            if owner && user.is_some_and(|user| user.mfa_enabled) {
                draft.mfa_level = if *on {
                    MfaLevel::Elevated
                } else {
                    MfaLevel::None
                };
            }
        }
        FieldEdit::ShowPersonalBanners(on) if personal_nameplates(ctx.session) => {
            draft.show_personal_banners = *on;
        }
        FieldEdit::ShowFlagBanners(on) if flag_banners(ctx.session) => {
            draft.show_flag_banners = *on;
        }
        FieldEdit::ShowOtherTags(on) if ctx.session.guild_tags => {
            draft.show_other_tags = *on;
        }
        FieldEdit::ShowExternalBanners(on) if nameplate_switches(ctx.session) => {
            draft.show_external_banners = *on;
        }
        FieldEdit::ShareBanners(on) if nameplate_switches(ctx.session) => {
            draft.share_banners = *on;
        }
        _ => {}
    }
}

#[derive(Clone, Copy)]
enum ImageKind {
    Icon,
    Banner,
}

impl ImageKind {
    /// `{label} file is too large…`, one message per kind.
    fn too_large(self, max: &str) -> String {
        match self {
            Self::Icon => tf!(
                msg!("Icon file is too large. Choose a file smaller than {imageMaxSizeLabel}."),
                imageMaxSizeLabel = max
            ),
            Self::Banner => tf!(
                msg!("Banner file is too large. Choose a file smaller than {imageMaxSizeLabel}."),
                imageMaxSizeLabel = max
            ),
        }
    }

    /// `ANIMATED_ICONS_REQUIRE_THE_COMMUNITY_FEATURE_DESCRIPTOR` and its banner twin.
    fn animated_refusal(self) -> String {
        match self {
            Self::Icon => tf!(
                msg!("Animated icons require the {animatedIconFeature} community feature."),
                animatedIconFeature = guild_features::ANIMATED_ICON
            ),
            Self::Banner => tf!(
                msg!("Animated banners require the {animatedBannerFeature} community feature."),
                animatedBannerFeature = guild_features::ANIMATED_BANNER
            ),
        }
    }
}

/// A picked image as the field takes it, in the original's order
/// (`useGuildImageAssetField.handleFile`): the size against the account's avatar limit,
/// then whether it moves (GIF and APNG, only with the animated feature), then the format
/// (`AssetFormatPolicy.ts`). `None` is "Remove".
fn image_value(
    file: Option<&FileRef>,
    kind: ImageKind,
    animated_allowed: bool,
    max: u64,
) -> Result<ImageValue, String> {
    let Some(file) = file else {
        return Ok(ImageValue::Server(None));
    };
    if file.size > max {
        return Err(kind.too_large(&file_size(max)));
    }
    let content_type = file
        .content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if matches!(content_type.as_str(), "image/gif" | "image/apng") {
        return if animated_allowed {
            Ok(ImageValue::Picked(file.clone()))
        } else {
            Err(kind.animated_refusal())
        };
    }
    if !GROUP_ICON_TYPES.contains(&content_type.as_str()) {
        return Err(t(INVALID_IMAGE_MESSAGE).to_owned());
    }
    Ok(ImageValue::Picked(file.clone()))
}

/// The Overview's PATCH: the changed fields only (`GuildOverviewTabUtils.onSubmit`), the
/// picked images as files for the runtime, and the guild's whole `features` with each
/// changed switch's name added or removed.
fn overview_request(
    draft: &OverviewDraft,
    server: &OverviewDraft,
    guild: &Guild,
) -> (GuildUpdateRequest, Option<FileRef>, Option<FileRef>) {
    let mut request = GuildUpdateRequest::default();
    if draft.name != server.name {
        request.name = Some(draft.name.clone());
    }
    let icon = image_change(&draft.icon, &server.icon, &mut request.icon);
    let banner = image_change(&draft.banner, &server.banner, &mut request.banner);
    if draft.afk_channel_id != server.afk_channel_id {
        request.afk_channel_id = Some(draft.afk_channel_id);
    }
    if draft.afk_timeout != server.afk_timeout {
        request.afk_timeout = Some(draft.afk_timeout);
    }
    if draft.system_channel_id != server.system_channel_id {
        request.system_channel_id = Some(draft.system_channel_id);
    }
    if draft.hide_join_messages != server.hide_join_messages {
        let mut flags = guild.system_channel_flags;
        flags.set(
            SystemChannelFlags::SUPPRESS_JOIN_NOTIFICATIONS,
            draft.hide_join_messages,
        );
        request.system_channel_flags = Some(flags);
    }
    if draft.default_notifications != server.default_notifications {
        request.default_message_notifications = draft.default_notifications;
    }
    let mut features = guild.features.clone();
    let mut changed = false;
    for (name, on) in [
        (
            guild_features::TEXT_CHANNEL_FLEXIBLE_NAMES,
            draft.flexible_channel_names,
        ),
        (guild_features::DETACHED_BANNER, draft.detached_banner),
        (guild_features::HIDE_OWNER_CROWN, draft.hide_owner_crown),
    ] {
        changed |= toggle(&mut features, name, on);
    }
    if changed {
        request.features = Some(features);
    }
    if draft.message_retention != server.message_retention {
        // `null` is off (#1589); only an instance with
        // `features.message_retention` gets it
        // (`effect::gate_retention`).
        request.message_retention_seconds = Some(draft.message_retention);
    }
    (request, icon, banner)
}

/// An image field's part of the PATCH: a picked file for the runtime, or `null` for
/// "Remove".
fn image_change(
    draft: &ImageValue,
    server: &ImageValue,
    field: &mut Option<Option<String>>,
) -> Option<FileRef> {
    if draft == server {
        return None;
    }
    match draft {
        ImageValue::Picked(file) => Some(file.clone()),
        ImageValue::Server(None) => {
            *field = Some(None);
            None
        }
        ImageValue::Server(Some(_)) => None,
    }
}

/// Adds or removes `name` so that its presence is `on`; whether anything changed. No other
/// name moves.
fn toggle(features: &mut Vec<String>, name: &str, on: bool) -> bool {
    let present = features.iter().any(|feature| feature == name);
    match (present, on) {
        (false, true) => features.push(name.to_owned()),
        (true, false) => features.retain(|feature| feature != name),
        _ => return false,
    }
    true
}

/// The Moderation tab's PATCH (`GuildModerationTab.onSubmit`): the changed fields, the 2FA
/// requirement only from the owner.
fn moderation_request(
    draft: &ModerationDraft,
    server: &ModerationDraft,
    owner: bool,
    flags: bool,
    tags: bool,
    switches: bool,
) -> GuildUpdateRequest {
    let mut request = GuildUpdateRequest::default();
    if draft.verification_level != server.verification_level {
        request.verification_level = Some(draft.verification_level);
    }
    if draft.explicit_content_filter != server.explicit_content_filter {
        request.explicit_content_filter = Some(draft.explicit_content_filter);
    }
    if owner && draft.mfa_level != server.mfa_level {
        request.mfa_level = Some(draft.mfa_level);
    }
    let mut changed = 0;
    if draft.show_personal_banners != server.show_personal_banners {
        changed |= NameplateFlags::HIDE_PERSONAL;
    }
    if draft.show_flag_banners != server.show_flag_banners {
        changed |= NameplateFlags::HIDE_FLAGS;
    }
    if draft.show_other_tags != server.show_other_tags && tags {
        // Only to a server with community tags live (#1530), which takes the mask.
        changed |= NameplateFlags::HIDE_OTHER_TAGS;
    }
    if switches {
        // Only to a server whose live READY listed `nameplate_switches_external` (#1541).
        if draft.show_external_banners != server.show_external_banners {
            changed |= NameplateFlags::HIDE_EXTERNAL;
        }
        if draft.share_banners != server.share_banners {
            changed |= NameplateFlags::NO_WEAR_ELSEWHERE;
        }
    }
    if changed != 0 && (flags || tags || switches) {
        // A server with flag banners (#1528): the bits changed, as a mask, and their new
        // values only; the server applies `(stored & !mask) | (flags & mask)`, so the other
        // bits stay as the community has them.
        let value = NameplateFlags::default()
            .with_hide_personal(!draft.show_personal_banners)
            .with_hide_flags(!draft.show_flag_banners)
            .with_hide_other_tags(!draft.show_other_tags)
            .with_hide_external(!draft.show_external_banners)
            .with_no_wear_elsewhere(!draft.share_banners);
        request.nameplate_flags = Some(NameplateFlags::from_bits(value.bits() & changed));
        request.nameplate_flags_mask = Some(changed);
    } else if changed & NameplateFlags::HIDE_PERSONAL != 0 {
        // A server without them: exactly what released builds send, bit 0 alone and no mask
        // (the fork refuses any other bit there and keeps the stored ones).
        request.nameplate_flags =
            Some(NameplateFlags::default().with_hide_personal(!draft.show_personal_banners));
    }
    request
}

/// What [`InviteListAction::SetPaused`] asks.
#[derive(Clone, Copy)]
struct Pause {
    guild_id: Snowflake,
    paused: bool,
    confirmed: bool,
}

/// "Pause invites" / "Enable invites": asks first, then sends the guild's whole `features`
/// with `INVITES_DISABLED` added or removed (`GuildCommands.toggleFeature`). Shared by the
/// community and channel Invites tabs; MANAGE_GUILD, as the PATCH needs.
fn set_paused(
    admin: &mut Admin,
    pause: Pause,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    let Pause {
        guild_id,
        paused,
        confirmed,
    } = pause;
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return;
    };
    if !can_manage_guild(ctx, guild_id) {
        return;
    }
    let mut features = record.guild.features.clone();
    if !toggle(&mut features, guild_features::INVITES_DISABLED, paused) {
        return;
    }
    if !confirmed {
        *confirm = Some(Confirm::PauseInvites { guild_id, paused });
        return;
    }
    if matches!(confirm, Some(Confirm::PauseInvites { guild_id: asked, .. }) if *asked == guild_id)
    {
        *confirm = None;
    }
    let id = sudo::send(
        &mut admin.sudo,
        effects,
        ApiRequest::UpdateGuild {
            guild_id,
            request: Box::new(GuildUpdateRequest {
                features: Some(features),
                ..GuildUpdateRequest::default()
            }),
            icon: None,
            banner: None,
            sudo: None,
        },
    );
    admin
        .guild_writes
        .out
        .insert(id, GuildWrite::Pause(guild_id));
}

/// The answer to a guild PATCH: the oldest write to that guild is done. A form's save
/// takes the answer as the server's word and shows the toast; an answer nobody here was
/// waiting for (a request the identity check sent again) settles a form still saving.
fn on_answer(admin: &mut Admin, guild: &Guild) {
    let oldest = admin
        .guild_writes
        .out
        .iter()
        .find(|(_, write)| write.is_patch() && write.guild_id() == guild.id)
        .map(|(id, write)| (*id, *write));
    if let Some((id, _)) = oldest {
        admin.guild_writes.out.remove(&id);
    }
    let Some(settings) = admin
        .guild_settings
        .as_mut()
        .filter(|settings| settings.guild_id == guild.id)
    else {
        return;
    };
    let write = oldest.map(|(_, write)| write);
    let overview = settings.overview.saving
        && (write.is_none() || write == Some(GuildWrite::Overview(guild.id)));
    let moderation = settings.moderation.saving
        && (write.is_none() || write == Some(GuildWrite::Moderation(guild.id)));
    if overview {
        settings.overview.saved(OverviewDraft::from_guild(guild));
    } else {
        settings.overview.resync(OverviewDraft::from_guild(guild));
    }
    if moderation {
        settings
            .moderation
            .saved(ModerationDraft::from_guild(guild));
    } else {
        settings
            .moderation
            .resync(ModerationDraft::from_guild(guild));
    }
    if overview || moderation {
        admin.toast = Some(t(COMMUNITY_UPDATED).to_owned());
    }
}

/// A guild write refused. One the identity check takes over (`SUDO_MODE_REQUIRED`, a wrong
/// answer) is held for it, and nothing is shown. A write it held before is given up
/// quietly: the new refusal replaces the prompt.
fn on_failure(admin: &mut Admin, id: EffectId, error: &CoreError, ctx: &AdminCtx<'_>) {
    let Some(write) = admin.guild_writes.out.remove(&id) else {
        return;
    };
    if sudo::holds_on_failure(&admin.sudo, id, error) {
        if let Some(previous) = admin.guild_writes.held.replace(write) {
            failed(admin, previous, None, ctx);
        }
        return;
    }
    failed(admin, write, Some(error), ctx);
}

/// The identity check sent the held write again as `id`.
pub(crate) fn resume_held(admin: &mut Admin, id: EffectId) {
    if let Some(write) = admin.guild_writes.held.take() {
        admin.guild_writes.out.insert(id, write);
    }
}

/// The identity check gave the held write up: refused with `error`, or quietly (`None`:
/// cancelled, or replaced by another request).
pub(crate) fn release_held(admin: &mut Admin, error: Option<&CoreError>, ctx: &AdminCtx<'_>) {
    if let Some(write) = admin.guild_writes.held.take() {
        failed(admin, write, error, ctx);
    }
}

/// `write` failed with `error`, or (`None`) ended without a word.
fn failed(admin: &mut Admin, write: GuildWrite, error: Option<&CoreError>, ctx: &AdminCtx<'_>) {
    match write {
        GuildWrite::Overview(guild_id) | GuildWrite::Moderation(guild_id) => {
            let Some(settings) = admin
                .guild_settings
                .as_mut()
                .filter(|settings| settings.guild_id == guild_id)
            else {
                return;
            };
            let overview = matches!(write, GuildWrite::Overview(_));
            // A validation refusal naming fields shows under them, not in the bar (#749).
            if overview && let Some(CoreError::Invalid { fields, .. }) = error {
                settings.overview.abandon();
                settings.overview_errors = OverviewErrors::from_fields(fields);
                return;
            }
            match (overview, error.map(refusal_text)) {
                (true, Some(message)) => settings.overview.failed(message),
                (true, None) => settings.overview.abandon(),
                (false, Some(message)) => settings.moderation.failed(message),
                (false, None) => settings.moderation.abandon(),
            }
        }
        // `pushApiErrorModal`: the server's message, nothing for a cancel.
        GuildWrite::Pause(_) | GuildWrite::Delete(_) => {
            if let Some(error) = error {
                admin.error = Some(refusal_text(error));
            }
        }
        // `GroupOwnershipTransferFailedModal`; a cancel (`isAbortError`) shows nothing.
        GuildWrite::Transfer { guild_id, user_id } => {
            if error.is_some() {
                admin.error = Some(tf!(
                    msg!("Ownership could not be transferred to <0>{username}</0> at this time."),
                    username = member_name(ctx, guild_id, user_id)
                ));
            }
        }
    }
}

/// "Delete community": the owner only, never the instance's stock community; while the open
/// tab is dirty the bar flashes (`checkUnsavedChanges`); then the confirm, then
/// `POST /guilds/{id}/delete` through the identity check.
fn delete_guild(
    admin: &mut Admin,
    guild_id: Snowflake,
    confirmed: bool,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    if !is_owner(ctx, guild_id) || ctx.session.stock_community == Some(guild_id) {
        return;
    }
    if !confirmed {
        if let Some(settings) = admin.guild_settings.as_mut()
            && settings.guild_id == guild_id
            && guard(settings) == Guard::Flash
        {
            return;
        }
        *confirm = Some(Confirm::DeleteGuild { guild_id });
        return;
    }
    if matches!(confirm, Some(Confirm::DeleteGuild { guild_id: asked }) if *asked == guild_id) {
        *confirm = None;
    }
    if admin
        .guild_writes
        .pending(|write| write == GuildWrite::Delete(guild_id))
    {
        return;
    }
    let id = sudo::send(
        &mut admin.sudo,
        effects,
        ApiRequest::DeleteGuild {
            guild_id,
            sudo: None,
        },
    );
    admin
        .guild_writes
        .out
        .insert(id, GuildWrite::Delete(guild_id));
}

/// "Transfer ownership" in the open transfer modal (or its store confirm): without
/// `confirmed` it asks with [`Confirm::TransferOwnership`]; then
/// `POST /guilds/{id}/transfer-ownership` through the identity check. The modal's own
/// button is the original's only confirmation and sends `confirmed`.
fn transfer(
    admin: &mut Admin,
    confirmed: bool,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    let target = match (&admin.moderation, &*confirm) {
        (Some(ModerationModal::Transfer { guild_id, user_id }), _)
        | (_, Some(Confirm::TransferOwnership { guild_id, user_id })) => (*guild_id, *user_id),
        _ => return,
    };
    let (guild_id, user_id) = target;
    if !can_transfer(ctx, guild_id, user_id) {
        return;
    }
    if !confirmed {
        *confirm = Some(Confirm::TransferOwnership { guild_id, user_id });
        return;
    }
    if matches!(confirm, Some(Confirm::TransferOwnership { .. })) {
        *confirm = None;
    }
    if admin
        .guild_writes
        .pending(|write| matches!(write, GuildWrite::Transfer { .. }))
    {
        return;
    }
    let id = sudo::send(
        &mut admin.sudo,
        effects,
        ApiRequest::TransferOwnership {
            guild_id,
            new_owner_id: user_id,
            sudo: None,
        },
    );
    admin
        .guild_writes
        .out
        .insert(id, GuildWrite::Transfer { guild_id, user_id });
}

/// The delete went through: the toast; `GUILD_DELETE` removes the guild and the settings.
fn on_deleted(admin: &mut Admin, guild_id: Snowflake) {
    let done = admin
        .guild_writes
        .out
        .iter()
        .find(|(_, write)| **write == GuildWrite::Delete(guild_id))
        .map(|(id, _)| *id);
    if let Some(id) = done {
        admin.guild_writes.out.remove(&id);
        admin.toast = Some(t(COMMUNITY_DELETED).to_owned());
    }
}

/// The transfer went through: the toast, and the modal closes. The store takes the new
/// owner from `GUILD_UPDATE`, which re-gates the settings.
fn on_transferred(admin: &mut Admin, guild: &Guild, ctx: &AdminCtx<'_>) {
    let done = admin
        .guild_writes
        .out
        .iter()
        .find(|(_, write)| write.guild_id() == guild.id && !write.is_patch())
        .and_then(|(id, write)| match write {
            GuildWrite::Transfer { user_id, .. } => Some((*id, *user_id)),
            _ => None,
        });
    let Some((id, user_id)) = done else {
        return;
    };
    admin.guild_writes.out.remove(&id);
    admin.toast = Some(tf!(
        msg!("Transferred ownership to {0}"),
        0 = member_name(ctx, guild.id, user_id)
    ));
    if matches!(admin.moderation, Some(ModerationModal::Transfer { guild_id, .. }) if guild_id == guild.id)
    {
        admin.moderation = None;
    }
}

fn is_owner(ctx: &AdminCtx<'_>, guild_id: Snowflake) -> bool {
    me(ctx).is_some_and(|me| {
        ctx.guilds
            .by_id
            .get(&guild_id)
            .is_some_and(|record| record.guild.owner_id == me)
    })
}

/// `moderation_caps(..).transfer` over the parts of the store a reducer holds: the user owns
/// the guild, the target is another member and not a bot.
fn can_transfer(ctx: &AdminCtx<'_>, guild_id: Snowflake, user_id: Snowflake) -> bool {
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return false;
    };
    let Some(member) = record.members.get(&user_id) else {
        return false;
    };
    let bot = member
        .user
        .full()
        .map(|user| user.bot)
        .or_else(|| ctx.users.get(user_id).map(|user| user.bot))
        .unwrap_or(false);
    is_owner(ctx, guild_id) && me(ctx) != Some(user_id) && !bot
}

/// `NicknameUtils.getNickname(user, guildId)`: the nickname, else the display name, else
/// the username.
fn member_name(ctx: &AdminCtx<'_>, guild_id: Snowflake, user_id: Snowflake) -> String {
    let member = ctx
        .guilds
        .by_id
        .get(&guild_id)
        .and_then(|record| record.members.get(&user_id));
    let user = ctx
        .users
        .get(user_id)
        .or_else(|| member.and_then(|member| member.user.full()));
    [
        member.and_then(|member| member.nick.as_deref()),
        user.and_then(|user| user.global_name.as_deref()),
        user.map(|user| user.username.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|name| !name.is_empty())
    .unwrap_or_else(|| t(crate::selectors::members::UNKNOWN_USER_NAME))
    .to_owned()
}

/// What the transfer modal shows (`TransferOwnershipModal.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferModel {
    pub guild_id: Snowflake,
    pub user_id: Snowflake,
    /// "Transfer community ownership".
    pub title: &'static str,
    /// The new owner's name in the guild (bold in the body).
    pub name: String,
    /// "You are about to transfer ownership of this community to {name}. This action is
    /// irreversible and you will lose all owner privileges."
    pub body: String,
    pub cancel: &'static str,
    /// The danger button.
    pub confirm: &'static str,
    /// The request is out (or held by the identity check): both buttons are disabled.
    pub transferring: bool,
}

/// The transfer modal, while it is open.
#[must_use]
pub fn transfer_model(app: &App) -> Option<TransferModel> {
    let Some(ModerationModal::Transfer { guild_id, user_id }) = app.admin.moderation else {
        return None;
    };
    let name = crate::selectors::members::display_name(app, user_id, Some(guild_id));
    Some(TransferModel {
        guild_id,
        user_id,
        title: t(TRANSFER_COMMUNITY_OWNERSHIP),
        body: tf!(
            msg!(
                "You are about to transfer ownership of this community to {name}. This action is irreversible and you will lose all owner privileges."
            ),
            name = name
        ),
        name,
        cancel: t(CANCEL),
        confirm: t(TRANSFER_OWNERSHIP),
        transferring: app
            .admin
            .guild_writes
            .pending(|write| write == GuildWrite::Transfer { guild_id, user_id }),
    })
}

/// The guild changed elsewhere: the forms follow it where the user has not changed them.
fn resync(admin: &mut Admin, guilds: &Guilds) {
    let Some(settings) = admin.guild_settings.as_mut() else {
        return;
    };
    let Some(record) = guilds.by_id.get(&settings.guild_id) else {
        return;
    };
    settings
        .overview
        .resync(OverviewDraft::from_guild(&record.guild));
    settings
        .moderation
        .resync(ModerationDraft::from_guild(&record.guild));
}
