//! Channel and category settings (spec §3.6): the screen, the Overview form, delete,
//! duplicate and the announcement switch.
//!
//! The screen (`DesktopChannelSettingsView.tsx`, `ChannelSettingsConstants.ts`) opens on a
//! tab [`channel_tabs`](super::perms::channel_tabs) allows, flashes its bar instead of
//! leaving while the Overview is dirty ([`guard`]), and closes by itself when the channel
//! goes away or the user may open no tab any more.
//!
//! The Overview (`CT/ChannelOverviewTab.tsx`, `CT/channel_overview_tab/*`) shows the fields
//! of the channel's type and saves with one `PATCH /channels/{id}` that carries only the
//! changed fields. The name travels as typed: the server normalises a text channel's unless
//! the guild has `TEXT_CHANNEL_FLEXIBLE_NAMES`, as for #663's create, and its answer becomes
//! the field. Turning the announcement switch off asks the follower count first and, when
//! some channel follows (or the count does not load), confirms with
//! [`Confirm::AnnouncementOff`] before the PATCH. A user with UPDATE_RTC_REGION but not
//! MANAGE_CHANNELS sees and saves the voice region alone.
//!
//! "Delete channel" / "Delete category" confirm ([`Confirm::DeleteChannel`],
//! [`delete_confirm`]) and send the existing `DeleteChannel`; the `CHANNEL_DELETE` closes
//! the channel's settings and, when the user deleted the channel that was open, opens the
//! guild's first channel (`UserAction::OpenGuild`, the rule `keynav` has). "Duplicate channel"
//! (`ChannelDuplicateModal.tsx`, `ChannelCreateModalUtils.duplicateChannel`) sends #663's
//! create request with the source's type, category, URL, voice settings and overrides, and
//! opens the copy when it arrives.

use std::collections::BTreeMap;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::forum::{ChannelFlags, MAX_TAGS_PER_CHANNEL, TAG_NAME_MAX};
use fluxer_proto::models::{
    AUTO_ARCHIVE_DURATIONS, CONTENT_WARNING_TEXT_MAX, ChannelUpdateRequest, DefaultReaction,
    GuildChannelCreate, InviteMetadata, PermissionOverwrite, guild_features,
};
use fluxer_proto::{
    Channel, ChannelType, ContentWarningLevel, ForumLayout, ForumSortOrder, GatewayEvent,
    Permissions, RtcRegion, Snowflake, errors,
};
use url::Url;

use super::form::{FieldEdit, Form, FormAction, Guard, Unsaved, guard};
use super::forum_settings::{
    self, AgeRestrictionModel, ContentWarningModel, ForumModel, TagBusy, TagEditor, TagEditorModel,
};
use super::guild::BarState;
use super::overwrites::OverwritesEditor;
use super::{Admin, AdminAction, AdminCtx, Loadable, SettingsTabRef, perms};
use crate::app::App;
use crate::channel_create::{
    CHANNEL_NAME, ENTER_A_URL, FILL_OUT_THIS_FIELD, UNEXPECTED_ERROR, channel_types,
};
use crate::chat::Confirm;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::EffectId;

/// The toast after a save (`ChannelOverviewTab.tsx`, "Channel updated").
pub const CHANNEL_UPDATED: &str = msg!("Channel updated");
/// The toasts after a delete (`CHANNEL_DELETED_DESCRIPTOR`, `CATEGORY_DELETED_DESCRIPTOR`).
pub const CHANNEL_DELETED: &str = msg!("Channel deleted");
pub const CATEGORY_DELETED: &str = msg!("Category deleted");
/// The sidebar's danger row, the confirm's title and its button
/// (`ChannelMessageDescriptors.ts`).
pub const DELETE_CHANNEL: &str = msg!("Delete channel");
pub const DELETE_CATEGORY: &str = msg!("Delete category");
/// A category's name field (`CATEGORY_NAME_DESCRIPTOR`, `MY_CATEGORY_DESCRIPTOR`); a
/// channel's is [`CHANNEL_NAME`] with [`CHANNEL_NAME_PLACEHOLDER`].
pub const CATEGORY_NAME: &str = msg!("Category name");
pub const CATEGORY_NAME_PLACEHOLDER: &str = msg!("My category");
/// `EXAMPLE_GENERAL_CHANNEL_NAME`.
pub const CHANNEL_NAME_PLACEHOLDER: &str = "general";
/// The name field's `maxLength`; the topic's (`MAX_TOPIC_LENGTH`) and the URL's.
pub const NAME_MAX_CHARS: usize = 100;
pub const TOPIC_MAX_CHARS: usize = 1024;
pub const URL_MAX_CHARS: usize = 1024;
/// The slowmode slider's stops, in seconds (`SlowmodeControl.tsx`, `SLOWMODE_STOP_SECONDS`).
pub const SLOWMODE_STOPS: [u32; 14] = [
    0, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600,
];
/// Bitrates in bit/s (`packages/constants/src/LimitConstants.ts`).
pub const BITRATE_MIN: u32 = 8_000;
pub const BITRATE_DEFAULT: u32 = 64_000;
pub const BITRATE_MAX_STANDARD: u32 = 96_000;
/// The participant limit's range; 0 is "∞ No limit".
pub const USER_LIMIT_MAX: u16 = 99;
/// The connection limit's range and default (`VOICE_CHANNEL_CONNECTION_LIMIT_*`).
pub const CONNECTION_LIMIT_MIN: u16 = 1;
pub const CONNECTION_LIMIT_MAX: u16 = 100;
pub const CONNECTION_LIMIT_DEFAULT: u16 = 5;
/// The region that lets the server choose (`AUTOMATIC_DESCRIPTOR`, `RtcRegionSelect.tsx`).
pub const AUTOMATIC: &str = msg!("Automatic");
/// The regions request failed (`VoiceRegionsLoadFailedModal.tsx`).
pub const VOICE_REGIONS_FAILED: &str = msg!("Couldn't load voice regions");
/// The announcement-off confirm's title and button (`ChannelOverviewTab.tsx`); its body is
/// [`announcement_off_text`].
pub const STOP_BEING_ANNOUNCEMENT: &str = msg!("Stop being an announcement channel?");
pub const CONVERT: &str = msg!("Convert");
/// The duplicate modal's title (`DUPLICATE_CHANNEL_DESCRIPTOR`); its button is
/// [`CREATE_CHANNEL`](crate::channel_create::CREATE_CHANNEL).
pub const DUPLICATE_CHANNEL: &str = msg!("Duplicate channel");
/// `MAX_GUILD_CHANNELS` and `MAX_CHANNELS_PER_CATEGORY`
/// (`packages/constants/src/LimitConstants.ts:6-7`).
pub const MAX_GUILD_CHANNELS: u32 = 500;
pub const MAX_CHANNELS_PER_CATEGORY: u32 = 50;

/// The refusals of a channel PATCH the original names
/// (`packages/errors/src/i18n/weblate/messages.json`), used when the server's answer
/// carries no message of its own.
const SAVE_REFUSALS: [(&str, &str); 3] = [
    (
        errors::MISSING_PERMISSIONS,
        msg!("You don't have the permissions required to perform this action."),
    ),
    (
        "CHANNEL_HAS_FOLLOWED_CHANNELS",
        msg!(
            "Remove the followed channels posting here before converting it to an announcement channel."
        ),
    ),
    (
        "CHANNEL_HAS_THREADS",
        msg!("Channels with threads can't be converted to announcement channels."),
    ),
];

/// The channel settings tabs this sub-project builds, in the original's order
/// (`ChannelSettingsConstants.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChannelTab {
    Overview,
    Permissions,
    Invites,
}

impl ChannelTab {
    /// The tab's name in the sidebar and the header.
    #[must_use]
    pub fn label(self) -> &'static str {
        t(match self {
            Self::Overview => msg!("Overview"),
            Self::Permissions => msg!("Permissions"),
            Self::Invites => msg!("Invites"),
        })
    }
}

/// Open channel or category settings (spec §6.1).
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelSettings {
    pub channel_id: Snowflake,
    pub tab: ChannelTab,
    pub overview: Form<ChannelDraft>,
    pub overwrites: OverwritesEditor,
    pub invites: Loadable<Vec<InviteMetadata>>,
    /// Raised each time leaving is refused while dirty: the bar flashes.
    pub flash: u32,
    /// The voice regions a voice channel offers, for a user with UPDATE_RTC_REGION.
    pub regions: Loadable<Vec<RtcRegion>>,
    /// The custom emoji the name field learnt by name from the names put in it (picks,
    /// completions); [`ChannelSettings::name_emoji`] adds the saved name's.
    pub learnt_name_emoji: crate::channel_name::EmojiNames,
    /// A forum's tag editor, while open (`ForumTagEditModal`).
    pub tag_editor: Option<TagEditor>,
}

impl ChannelSettings {
    /// Settings of `channel_id` on `tab`, with empty forms and nothing loaded.
    #[must_use]
    pub fn new(channel_id: Snowflake, tab: ChannelTab) -> Self {
        Self {
            channel_id,
            tab,
            overview: Form::default(),
            overwrites: OverwritesEditor::default(),
            invites: Loadable::Idle,
            flash: 0,
            regions: Loadable::Idle,
            learnt_name_emoji: crate::channel_name::EmojiNames::default(),
            tag_editor: None,
        }
    }

    /// The custom emoji the name field knows by name: the saved name's tokens, with those
    /// put in the field since over them ([`crate::channel_name`]).
    #[must_use]
    pub fn name_emoji(&self) -> crate::channel_name::EmojiNames {
        crate::channel_name::EmojiNames::of(&self.overview.server.name)
            .with(&self.learnt_name_emoji)
    }
}

/// The channel Overview's fields (spec §3.6; `CT/channel_overview_tab/*`); a field the
/// channel's type does not have stays at its default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelDraft {
    pub name: String,
    pub topic: String,
    /// Seconds.
    pub slowmode: u32,
    pub url: String,
    /// Bit/s.
    pub bitrate: u32,
    pub user_limit: u16,
    pub connection_limit: u16,
    /// `None` is "Automatic".
    pub rtc_region: Option<String>,
    /// The announcement switch: the channel is an announcement channel.
    pub announcement: bool,
    /// A forum or media channel's `REQUIRE_TAG` flag.
    pub require_tag: bool,
    /// A media channel's `HIDE_MEDIA_DOWNLOAD_OPTIONS` flag.
    pub hide_media_download: bool,
    /// A forum or media channel's default reaction.
    pub default_reaction: Option<DefaultReaction>,
    pub sort_order: ForumSortOrder,
    /// A forum's `List` or `Grid` (a media channel's is always `Grid`).
    pub layout: ForumLayout,
    /// Thread parents: minutes before a quiet new thread is hidden.
    pub auto_archive: u32,
    /// Thread parents: seconds of slowmode copied onto new threads.
    pub thread_slowmode: u32,
    /// The 18+ choice: `None` follows the category, then the community.
    pub nsfw_override: Option<bool>,
    /// The channel has a content warning of its own.
    pub content_warning: bool,
    /// Its text; empty shows the default text.
    pub content_warning_text: String,
    /// "Message retention" (#1589), in seconds: `None` is the community's, `Some(0)` off.
    pub message_retention: Option<u32>,
}

impl ChannelDraft {
    /// The form's values for `channel` in a guild with `features`
    /// (`ChannelOverviewTab.remoteValues`): the bitrate in whole kbps, at most the guild's
    /// maximum.
    #[must_use]
    pub fn from_channel(channel: &Channel, features: &[String]) -> Self {
        let kbps = channel
            .bitrate
            .and_then(|bits| u32::try_from(bits).ok())
            .filter(|bits| *bits > 0)
            .map_or(BITRATE_DEFAULT / 1000, |bits| {
                bits.saturating_add(500) / 1000
            });
        let mut draft = Self {
            name: channel.name.clone().unwrap_or_default(),
            topic: channel.topic.clone().unwrap_or_default(),
            slowmode: channel.rate_limit_per_user.unwrap_or(0),
            url: channel.url.clone().unwrap_or_default(),
            bitrate: kbps.saturating_mul(1000).min(max_bitrate(features)),
            user_limit: channel.user_limit.unwrap_or(0),
            connection_limit: channel
                .voice_connection_limit
                .unwrap_or(CONNECTION_LIMIT_DEFAULT),
            rtc_region: channel.rtc_region.clone(),
            announcement: channel.r#type == ChannelType::GuildAnnouncement,
            nsfw_override: channel.nsfw_override,
            content_warning: channel.content_warning_level == ContentWarningLevel::ContentWarning,
            content_warning_text: channel.content_warning_text.clone().unwrap_or_default(),
            message_retention: channel.message_retention_seconds,
            ..Self::default()
        };
        if thread_only(channel.r#type) {
            forum_settings::fill_draft(&mut draft, channel);
        }
        draft
    }
}

/// The channel menu's administration rows and the Overview's switches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChannelAdminAction {
    /// "Delete channel" / "Delete category"; without `confirmed` it asks first.
    Delete {
        channel_id: Snowflake,
        confirmed: bool,
    },
    /// "Duplicate channel": the modal, prefilled with the name.
    OpenDuplicate { channel_id: Snowflake },
    /// "Duplicate" in the modal, or the row with Shift (the source's name).
    Duplicate { channel_id: Snowflake, name: String },
    /// The announcement switch of the open channel. Without `confirmed` it changes the
    /// draft; `confirmed` is the [`Confirm::AnnouncementOff`]'s "Convert", which sends the
    /// save the follower count held.
    SetAnnouncement { on: bool, confirmed: bool },
    /// "Add tag" (`None`) or a tag's pencil: the tag editor of the open forum.
    OpenTagEditor { tag_id: Option<Snowflake> },
    /// A field of the open tag editor.
    EditTag(TagEdit),
    /// The tag editor's "Save".
    SaveTag,
    /// The tag editor's "Delete tag".
    DeleteTag,
}

/// A field of the tag editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TagEdit {
    /// "Tag name", at most 50 characters.
    Name(String),
    /// "Only moderators can use this tag".
    Moderated(bool),
    /// The emoji picked, or (`None`) "Remove".
    Emoji(Option<DefaultReaction>),
}

/// The duplicate-channel modal, while open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateModal {
    /// The channel copied.
    pub channel_id: Snowflake,
    /// The name it opened with: the source's.
    pub name: String,
    /// Under the name: the browser's check or the server's refusal.
    pub error: Option<String>,
}

/// What a channel request on its way is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChannelWrite {
    /// The Overview's PATCH.
    Save(Snowflake),
    /// The follower count asked before turning the announcement switch off.
    Followers(Snowflake),
    /// The voice regions of the open voice channel.
    Regions(Snowflake),
    /// `DELETE /channels/{id}`; whether it is a category.
    Delete {
        channel_id: Snowflake,
        category: bool,
    },
    /// The duplicate's `POST /guilds/{id}/channels`; whether its modal is open.
    Duplicate { guild_id: Snowflake, modal: bool },
    /// The tag editor's create, update or delete of a tag of this forum.
    Tag(Snowflake),
}

/// The duplicate modal and the channel requests on their way (`app.admin.channel_admin`).
#[derive(Clone, Debug, Default)]
pub struct ChannelAdmin {
    /// The duplicate-channel modal, when open.
    pub duplicate: Option<DuplicateModal>,
    writes: BTreeMap<EffectId, ChannelWrite>,
    /// A duplicate created whose `CHANNEL_CREATE` has not arrived: it opens then.
    open_on_arrival: Option<(Snowflake, Snowflake)>,
    /// Channels the user deleted whose `CHANNEL_DELETE` has not arrived.
    deleted: Vec<Snowflake>,
    /// What this event leads to, once it is through.
    follow_ups: Vec<CoreEvent>,
}

impl ChannelAdmin {
    /// The selections this event leads to: a duplicate that arrived, the guild's first
    /// channel after the open one was deleted.
    pub(crate) fn take_follow_ups(&mut self) -> Vec<CoreEvent> {
        std::mem::take(&mut self.follow_ups)
    }

    fn duplicating(&self) -> bool {
        self.writes
            .values()
            .any(|write| matches!(write, ChannelWrite::Duplicate { .. }))
    }

    /// The oldest request on its way that `wanted` matches.
    fn pending(&self, wanted: impl Fn(&ChannelWrite) -> bool) -> Option<(EffectId, ChannelWrite)> {
        self.writes
            .iter()
            .find(|(_, write)| wanted(write))
            .map(|(id, write)| (*id, *write))
    }
}

/// The highest bitrate the guild's voice channels may have, in bit/s
/// (`GuildConstants.getMaxVoiceChannelBitrate`): 96 kbps, or 128 / 256 / 384 with the
/// `AUDIO_BITRATE_*` features.
#[must_use]
pub fn max_bitrate(features: &[String]) -> u32 {
    features
        .iter()
        .map(|feature| match feature.as_str() {
            guild_features::AUDIO_BITRATE_384_KBPS => 384_000,
            guild_features::AUDIO_BITRATE_256_KBPS => 256_000,
            guild_features::AUDIO_BITRATE_128_KBPS => 128_000,
            _ => BITRATE_MAX_STANDARD,
        })
        .fold(BITRATE_MAX_STANDARD, u32::max)
}

/// The body of [`Confirm::AnnouncementOff`] (`CONVERT_TO_TEXT_CHANNEL_*_DESCRIPTOR`). A
/// known count of 0 never asks, so `followers == 0` is the count that did not load.
#[must_use]
pub fn announcement_off_text(followers: u32) -> String {
    match followers {
        0 => t(msg!(
            "Converting this channel to a text channel removes every channel that follows it."
        ))
        .to_owned(),
        n => tf!(
            msg!(
                "{count, plural, one {# channel follows} other {# channels follow}} this channel. Converting it to a text channel removes those follows."
            ),
            count = n
        ),
    }
}

/// What the channel settings screen shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelSettingsModel {
    pub channel_id: Snowflake,
    /// The header: the open tab's name.
    pub title: &'static str,
    /// The sidebar's title: the channel's name.
    pub sidebar_title: String,
    /// The tabs the user may open, in order.
    pub nav: Vec<ChannelTab>,
    /// "Delete channel" / "Delete category", with MANAGE_CHANNELS.
    pub danger: Option<&'static str>,
    pub tab: ChannelTab,
    /// The unsaved-changes bar, while the Overview has changes.
    pub bar: Option<BarState>,
    pub page: ChannelPage,
}

/// The open tab's page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChannelPage {
    Overview(Box<ChannelOverviewModel>),
    /// [`overwrites::model`](super::overwrites::model) (Server administration 17).
    Permissions,
    /// Server administration 14.
    Invites,
}

/// The Overview (spec §3.6): each field is `None` where the channel's type or the user's
/// permissions leave it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelOverviewModel {
    pub kind: ChannelType,
    /// MANAGE_CHANNELS.
    pub name: Option<NameField>,
    /// A link channel's URL.
    pub url: Option<String>,
    /// Text, announcement and voice channels; a forum or media channel's post guidelines
    /// (at most [`topic_max_chars`]).
    pub topic: Option<String>,
    /// Seconds, one of [`SLOWMODE_STOPS`]; text, announcement and voice channels, and a
    /// forum or media channel's post slowmode.
    pub slowmode: Option<u32>,
    /// Text and announcement channels: whether it is an announcement channel.
    pub announcement: Option<bool>,
    /// A voice channel, with MANAGE_CHANNELS.
    pub voice: Option<VoiceModel>,
    /// A voice channel, with UPDATE_RTC_REGION.
    pub region: Option<RegionModel>,
    /// A forum or media channel where threads are active, with MANAGE_CHANNELS: tags,
    /// default reaction, sort, layout, thread defaults (`ForumOverviewForm`).
    pub forum: Option<ForumModel>,
    /// A forum or media channel, with MANAGE_CHANNELS: the 18+ section.
    pub age_restriction: Option<AgeRestrictionModel>,
    /// A forum or media channel, with MANAGE_CHANNELS: the content warning section.
    pub content_warning: Option<ContentWarningModel>,
    /// A channel with messages (text, announcement, voice, forum, media), with
    /// MANAGE_CHANNELS, on an instance whose discovery document has `features.message_retention`: "Delete
    /// old messages" (#1589), its first choice the community's setting.
    pub message_retention: Option<super::retention::RetentionModel>,
}

/// The name field: its label and placeholder depend on the type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameField {
    pub label: &'static str,
    pub placeholder: &'static str,
    pub value: String,
}

/// A voice channel's sliders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceModel {
    /// Bit/s, from [`BITRATE_MIN`] to `max_bitrate`.
    pub bitrate: u32,
    /// The guild's maximum ([`max_bitrate`]).
    pub max_bitrate: u32,
    /// 0 (no limit) to [`USER_LIMIT_MAX`].
    pub user_limit: u16,
    /// [`CONNECTION_LIMIT_MIN`] to [`CONNECTION_LIMIT_MAX`].
    pub connection_limit: u16,
}

/// The voice region select.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionModel {
    /// The region chosen; `None` is "Automatic" (also for a region the server no longer
    /// offers).
    pub value: Option<String>,
    /// "Automatic", then the regions by name.
    pub options: Vec<RegionChoice>,
    /// The regions are on their way.
    pub loading: bool,
}

/// One region of the select.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionChoice {
    /// `None` is "Automatic".
    pub id: Option<String>,
    pub name: String,
    pub emoji: Option<String>,
}

/// The delete confirm's texts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteConfirm {
    pub title: &'static str,
    pub body: String,
    /// The danger button.
    pub button: &'static str,
}

/// The duplicate-channel modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateModel {
    pub channel_id: Snowflake,
    /// The name the field opens with.
    pub name: String,
    /// Under the field: what the copy keeps.
    pub helper: String,
    /// Under the field: why the last try failed.
    pub error: Option<String>,
    /// The request is out: the button spins.
    pub submitting: bool,
}

fn me(ctx: &AdminCtx<'_>) -> Option<Snowflake> {
    ctx.session.user().map(|user| user.id)
}

/// The user's permissions in `channel`.
fn mine(ctx: &AdminCtx<'_>, channel: &Channel) -> Permissions {
    me(ctx).map_or(Permissions::empty(), |me| {
        ctx.guilds.permissions_in(me, channel)
    })
}

fn mine_in_app(app: &App, channel: &Channel) -> Permissions {
    app.session.user().map_or(Permissions::empty(), |user| {
        app.guilds.permissions_in(user.id, channel)
    })
}

/// The features of the channel's guild.
fn features_of<'a>(guilds: &'a Guilds, channel: &Channel) -> &'a [String] {
    channel
        .guild_id
        .and_then(|id| guilds.by_id.get(&id))
        .map_or(&[], |record| record.guild.features.as_slice())
}

/// `GUILD_TEXT_BASED_CHANNEL_TYPES`: the channels with a topic and slowmode, and the ones a
/// duplicate opens.
fn text_based(kind: ChannelType) -> bool {
    matches!(
        kind,
        ChannelType::GuildText | ChannelType::GuildVoice | ChannelType::GuildAnnouncement
    )
}

/// `THREAD_ONLY_CHANNEL_TYPES`: forum and media channels, whose Overview is
/// `ForumOverviewTab`'s name, post guidelines (the `topic`) and post slowmode.
fn thread_only(kind: ChannelType) -> bool {
    matches!(kind, ChannelType::GuildForum | ChannelType::GuildMedia)
}

/// The channels whose Overview has the 18+ and content warning sections: forum and media
/// channels (`ForumOverviewTab`'s `AgeRestrictionSection`, `ContentWarningSection`). The
/// other channels' and categories' are not built.
fn has_safety(kind: ChannelType) -> bool {
    thread_only(kind)
}

/// Where threads are active and the forum fields show.
fn forum_fields(ctx: &AdminCtx<'_>, channel: &Channel) -> bool {
    thread_only(channel.r#type)
        && channel
            .guild_id
            .is_some_and(|guild_id| ctx.thread_guilds.contains(&guild_id))
}

/// The channels whose Overview has the topic (a forum's post guidelines) and slowmode.
fn has_topic(kind: ChannelType) -> bool {
    text_based(kind) || thread_only(kind)
}

/// The channels with messages, whose Overview has "Message retention" (#1589): text,
/// announcement, voice, forum and media channels (a forum's and a media channel's posts are
/// threads, which follow their channel).
fn has_messages(kind: ChannelType) -> bool {
    has_topic(kind)
}

/// The characters the topic of a `kind` channel takes: a forum's guidelines take
/// `FORUM_TOPIC_MAX_LENGTH`.
#[must_use]
pub fn topic_max_chars(kind: ChannelType) -> usize {
    if thread_only(kind) {
        fluxer_proto::models::forum::FORUM_TOPIC_MAX
    } else {
        TOPIC_MAX_CHARS
    }
}

/// `ANNOUNCEMENT_CONVERTIBLE_CHANNEL_TYPES`.
fn convertible(kind: ChannelType) -> bool {
    matches!(
        kind,
        ChannelType::GuildText | ChannelType::GuildAnnouncement
    )
}

/// The nearest slowmode stop (the lower one on a tie).
fn snap_slowmode(seconds: u32) -> u32 {
    SLOWMODE_STOPS
        .iter()
        .copied()
        .min_by_key(|stop| (stop.abs_diff(seconds), *stop))
        .unwrap_or(0)
}

/// The open channel settings screen.
#[must_use]
pub fn settings_model(app: &App) -> Option<ChannelSettingsModel> {
    let settings = app.admin.channel_settings.as_ref()?;
    let channel = app.channels.by_id.get(&settings.channel_id)?;
    let nav = perms::channel_tabs(app, settings.channel_id);
    let category = channel.r#type == ChannelType::GuildCategory;
    let danger = mine_in_app(app, channel)
        .contains(Permissions::MANAGE_CHANNELS)
        .then_some(t(if category {
            DELETE_CATEGORY
        } else {
            DELETE_CHANNEL
        }));
    let bar = settings.unsaved().then(|| match settings.tab {
        // The overrides' failure is a modal (`ChannelPermissionsUpdateFailedModal`), not
        // the bar's (Server administration 17).
        ChannelTab::Permissions => BarState {
            saving: settings.overwrites.saving,
            error: None,
            flash: settings.flash,
        },
        ChannelTab::Overview | ChannelTab::Invites => BarState {
            saving: settings.overview.saving,
            error: settings.overview.error.clone(),
            flash: settings.flash,
        },
    });
    let page = match settings.tab {
        ChannelTab::Overview => {
            ChannelPage::Overview(Box::new(overview_model(app, channel, settings)))
        }
        ChannelTab::Permissions => ChannelPage::Permissions,
        ChannelTab::Invites => ChannelPage::Invites,
    };
    Some(ChannelSettingsModel {
        channel_id: settings.channel_id,
        title: settings.tab.label(),
        sidebar_title: crate::channel_name::plain(channel.name.as_deref().unwrap_or_default())
            .into_owned(),
        nav,
        danger,
        tab: settings.tab,
        bar,
        page,
    })
}

fn overview_model(
    app: &App,
    channel: &Channel,
    settings: &ChannelSettings,
) -> ChannelOverviewModel {
    let guild = channel
        .guild_id
        .and_then(|id| app.guilds.by_id.get(&id))
        .map(|record| &record.guild);
    let channel_of = |id: Snowflake| app.channels.by_id.get(&id);
    let draft = &settings.overview.draft;
    let kind = channel.r#type;
    let mine = mine_in_app(app, channel);
    let manage = mine.contains(Permissions::MANAGE_CHANNELS);
    let voice = kind == ChannelType::GuildVoice;
    let region = voice && mine.contains(Permissions::UPDATE_RTC_REGION);
    let category = kind == ChannelType::GuildCategory;
    ChannelOverviewModel {
        kind,
        name: manage.then(|| NameField {
            label: t(if category {
                CATEGORY_NAME
            } else {
                CHANNEL_NAME
            }),
            placeholder: if category {
                t(CATEGORY_NAME_PLACEHOLDER)
            } else {
                CHANNEL_NAME_PLACEHOLDER
            },
            value: draft.name.clone(),
        }),
        url: (manage && kind == ChannelType::GuildLink).then(|| draft.url.clone()),
        topic: (manage && has_topic(kind)).then(|| draft.topic.clone()),
        slowmode: (manage && has_topic(kind)).then_some(draft.slowmode),
        announcement: (manage && convertible(kind)).then_some(draft.announcement),
        voice: (manage && voice).then(|| VoiceModel {
            bitrate: draft.bitrate,
            max_bitrate: max_bitrate(features_of(&app.guilds, channel)),
            user_limit: draft.user_limit,
            connection_limit: draft.connection_limit,
        }),
        region: region.then(|| region_model(draft, &settings.regions)),
        forum: (manage
            && thread_only(kind)
            && channel
                .guild_id
                .is_some_and(|guild_id| perms::threads_active(app, guild_id)))
        .then(|| forum_settings::forum_model(channel, draft)),
        age_restriction: (manage && has_safety(kind)).then(|| {
            forum_settings::age_restriction(channel, guild, draft.nsfw_override, channel_of)
        }),
        content_warning: (manage && has_safety(kind)).then(|| {
            forum_settings::content_warning(
                channel,
                guild,
                draft.content_warning,
                &draft.content_warning_text,
                channel_of,
            )
        }),
        message_retention: (manage && has_messages(kind) && app.session.message_retention).then(
            || {
                super::retention::channel_model(
                    draft.message_retention,
                    guild.and_then(|guild| {
                        super::retention::community_value(guild.message_retention_seconds)
                    }),
                )
            },
        ),
    }
}

/// The open forum's tag editor, while open.
#[must_use]
pub fn tag_editor_model(app: &App) -> Option<TagEditorModel> {
    let settings = app.admin.channel_settings.as_ref()?;
    let editor = settings.tag_editor.as_ref()?;
    Some(TagEditorModel::of(settings.channel_id, editor))
}

fn region_model(draft: &ChannelDraft, regions: &Loadable<Vec<RtcRegion>>) -> RegionModel {
    let mut options = vec![RegionChoice {
        id: None,
        name: t(AUTOMATIC).to_owned(),
        emoji: None,
    }];
    let mut value = draft.rtc_region.clone();
    if let Loadable::Loaded(regions) = regions {
        let mut sorted: Vec<&RtcRegion> = regions.iter().collect();
        sorted.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        options.extend(sorted.into_iter().map(|region| RegionChoice {
            id: Some(region.id.clone()),
            name: region.name.clone(),
            emoji: (!region.emoji.is_empty()).then(|| region.emoji.clone()),
        }));
        // A region the server no longer offers shows as "Automatic" (`ChannelOverviewTab`).
        if value
            .as_ref()
            .is_some_and(|id| !regions.iter().any(|region| &region.id == id))
        {
            value = None;
        }
    }
    RegionModel {
        value,
        options,
        loading: matches!(regions, Loadable::Idle | Loadable::Loading),
    }
}

/// The delete confirm of `channel_id` (`ChannelDeleteModal.tsx` for a channel,
/// `CategoryMenuData.handleDeleteCategory` for a category, which counts its channels).
#[must_use]
pub fn delete_confirm(app: &App, channel_id: Snowflake) -> Option<DeleteConfirm> {
    let channel = app.channels.by_id.get(&channel_id)?;
    let name = channel.name.clone().unwrap_or_default();
    if channel.r#type != ChannelType::GuildCategory {
        return Some(DeleteConfirm {
            title: t(DELETE_CHANNEL),
            body: tf!(
                msg!("Are you sure you want to delete {channelLabel}? This cannot be undone."),
                channelLabel = name
            ),
            button: t(DELETE_CHANNEL),
        });
    }
    let children = app
        .channels
        .by_id
        .values()
        .filter(|child| {
            child.guild_id == channel.guild_id
                && child.parent_id == Some(channel_id)
                && child.r#type != ChannelType::GuildCategory
                && !crate::chat::threads::is_thread(child.r#type)
        })
        .count();
    let body = match children {
        0 => tf!(
            msg!("Delete the category \"{categoryName}\"? Can't be undone."),
            categoryName = name
        ),
        1 => tf!(
            msg!(
                "Are you sure you want to delete the category \"{categoryName}\"? The channel inside will be moved to the top of the channel list."
            ),
            categoryName = name
        ),
        n => tf!(
            msg!(
                "Are you sure you want to delete the category \"{categoryName}\"? All {channelCount} channels inside will be moved to the top of the channel list."
            ),
            categoryName = name,
            channelCount = n
        ),
    };
    Some(DeleteConfirm {
        title: t(DELETE_CATEGORY),
        body,
        button: t(DELETE_CATEGORY),
    })
}

/// The duplicate-channel modal, while open.
#[must_use]
pub fn duplicate_model(app: &App) -> Option<DuplicateModel> {
    let channel_admin = &app.admin.channel_admin;
    let modal = channel_admin.duplicate.as_ref()?;
    let channel = app.channels.by_id.get(&modal.channel_id)?;
    let label = channel
        .name
        .as_ref()
        .filter(|name| !name.is_empty())
        .map_or_else(
            || t(msg!("this channel")).to_owned(),
            |name| format!("#{name}"),
        );
    let helper = if channel.r#type == ChannelType::GuildVoice {
        tf!(
            msg!(
                "The new voice channel will reuse the permissions, user limit, and bitrate from <0>{channelLabel}</0>."
            ),
            channelLabel = label
        )
    } else {
        tf!(
            msg!("The new channel will reuse the permissions from <0>{channelLabel}</0>."),
            channelLabel = label
        )
    };
    Some(DuplicateModel {
        channel_id: modal.channel_id,
        name: modal.name.clone(),
        helper,
        error: modal.error.clone(),
        submitting: channel_admin.duplicating(),
    })
}

/// Every channel settings event: the screen, the Overview, delete, duplicate, the answers.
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
        CoreEvent::Api(result) => on_answer(admin, result, ctx, confirm, effects),
        CoreEvent::EffectFailed { id, error } => on_failure(admin, *id, error, confirm),
        CoreEvent::Gateway(
            GatewayEvent::ChannelUpdate(_) | GatewayEvent::ChannelUpdateBulk { .. },
        ) => resync(admin, ctx),
        CoreEvent::Gateway(GatewayEvent::ChannelCreate(channel)) => {
            if let Some((guild_id, id)) = admin.channel_admin.open_on_arrival
                && id == channel.id
            {
                admin.channel_admin.open_on_arrival = None;
                open_channel(&mut admin.channel_admin, guild_id, id);
            }
        }
        CoreEvent::Gateway(GatewayEvent::ChannelDelete(channel)) => {
            on_deleted(admin, channel, ctx);
        }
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
        AdminAction::OpenChannelSettings { channel_id, tab } => {
            open(admin, *channel_id, *tab, ctx, effects);
        }
        AdminAction::SelectTab(SettingsTabRef::Channel(tab)) => select(admin, *tab, ctx),
        AdminAction::CloseSettings => {
            if let Some(settings) = admin.channel_settings.as_mut()
                && guard(settings) == Guard::Allow
            {
                admin.channel_settings = None;
            }
        }
        AdminAction::Form(form) => on_form(admin, form, ctx, confirm, effects),
        AdminAction::ConfirmRetention => {
            if matches!(confirm, Some(Confirm::MessageRetention { .. }))
                && retention_asks(admin, ctx).is_some()
            {
                *confirm = None;
                save(admin, ctx, confirm, effects, true);
            }
        }
        AdminAction::Channel(action) => match action {
            ChannelAdminAction::Delete {
                channel_id,
                confirmed,
            } => delete(admin, *channel_id, *confirmed, ctx, confirm, effects),
            ChannelAdminAction::OpenDuplicate { channel_id } => {
                if let Some(source) = duplicable(ctx, *channel_id) {
                    admin.channel_admin.duplicate = Some(DuplicateModal {
                        channel_id: *channel_id,
                        name: source.name.clone().unwrap_or_default(),
                        error: None,
                    });
                }
            }
            ChannelAdminAction::Duplicate { channel_id, name } => {
                duplicate(admin, *channel_id, name, ctx, effects);
            }
            ChannelAdminAction::SetAnnouncement { on, confirmed } => {
                set_announcement(admin, *on, *confirmed, ctx, confirm, effects);
            }
            ChannelAdminAction::OpenTagEditor { tag_id } => open_tag_editor(admin, *tag_id, ctx),
            ChannelAdminAction::EditTag(edit) => {
                if let Some(editor) = admin
                    .channel_settings
                    .as_mut()
                    .and_then(|settings| settings.tag_editor.as_mut())
                    .filter(|editor| editor.busy.is_none())
                {
                    match edit {
                        TagEdit::Name(name) => {
                            editor.name = name.chars().take(TAG_NAME_MAX).collect();
                        }
                        TagEdit::Moderated(on) => editor.moderated = *on,
                        TagEdit::Emoji(emoji) => {
                            editor.emoji = emoji.as_ref().and_then(|emoji| {
                                forum_settings::emoji_of(emoji.emoji_id, emoji.emoji_name.clone())
                            });
                        }
                    }
                }
            }
            ChannelAdminAction::SaveTag => send_tag(admin, TagBusy::Save, ctx, effects),
            ChannelAdminAction::DeleteTag => send_tag(admin, TagBusy::Delete, ctx, effects),
        },
        AdminAction::CloseModal => {
            admin.channel_admin.duplicate = None;
            if let Some(settings) = admin.channel_settings.as_mut() {
                settings.tag_editor = None;
            }
        }
        _ => {}
    }
}

/// `OpenChannelSettings`: on `tab` when the user may open it, else on the first tab they
/// may; nothing when they may open none. A voice channel's regions are asked for a user who
/// may change the region.
fn open(
    admin: &mut Admin,
    channel_id: Snowflake,
    tab: Option<ChannelTab>,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let tabs = perms::channel_tabs_with(ctx.guilds, ctx.channels, me(ctx), channel_id);
    let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
        return;
    };
    let Some(tab) = tab
        .filter(|tab| tabs.contains(tab))
        .or_else(|| tabs.first().copied())
    else {
        return;
    };
    let mut settings = ChannelSettings::new(channel_id, tab);
    settings.overview = Form::new(ChannelDraft::from_channel(
        channel,
        features_of(ctx.guilds, channel),
    ));
    if channel.r#type == ChannelType::GuildVoice
        && mine(ctx, channel).contains(Permissions::UPDATE_RTC_REGION)
    {
        settings.regions = Loadable::Loading;
        let id = effects.api(ApiRequest::FetchRtcRegions { channel_id });
        admin
            .channel_admin
            .writes
            .insert(id, ChannelWrite::Regions(channel_id));
    }
    admin.channel_settings = Some(settings);
}

fn select(admin: &mut Admin, tab: ChannelTab, ctx: &AdminCtx<'_>) {
    let Some(settings) = admin.channel_settings.as_mut() else {
        return;
    };
    if settings.tab == tab
        || !perms::channel_tabs_with(ctx.guilds, ctx.channels, me(ctx), settings.channel_id)
            .contains(&tab)
        || guard(settings) == Guard::Flash
    {
        return;
    }
    settings.tab = tab;
}

/// The settings close when the channel goes away or the user may open no tab any more; a
/// tab the user lost moves to the first one left.
fn keep_open(admin: &mut Admin, ctx: &AdminCtx<'_>) {
    let Some(settings) = admin.channel_settings.as_mut() else {
        return;
    };
    let tabs = perms::channel_tabs_with(ctx.guilds, ctx.channels, me(ctx), settings.channel_id);
    if tabs.contains(&settings.tab) {
        return;
    }
    match tabs.first() {
        Some(tab) => settings.tab = *tab,
        None => admin.channel_settings = None,
    }
}

fn on_form(
    admin: &mut Admin,
    action: &FormAction,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    let Some(settings) = admin.channel_settings.as_mut() else {
        return;
    };
    if settings.tab != ChannelTab::Overview {
        return;
    }
    let Some(channel) = ctx.channels.by_id.get(&settings.channel_id) else {
        return;
    };
    match action {
        FormAction::Edit(edit) => {
            edit_overview(&mut settings.overview.draft, edit, channel, ctx);
            if matches!(edit, FieldEdit::Name(_)) {
                settings
                    .learnt_name_emoji
                    .learn(&settings.overview.draft.name);
            }
        }
        FormAction::Reset => settings.overview.reset(),
        FormAction::Save => save(admin, ctx, confirm, effects, false),
    }
}

/// Applies one Overview field the channel's type has and the user may change; anything
/// else changes nothing.
fn edit_overview(
    draft: &mut ChannelDraft,
    edit: &FieldEdit,
    channel: &Channel,
    ctx: &AdminCtx<'_>,
) {
    let kind = channel.r#type;
    let mine = mine(ctx, channel);
    let manage = mine.contains(Permissions::MANAGE_CHANNELS);
    let voice = kind == ChannelType::GuildVoice;
    match edit {
        FieldEdit::Name(name) if manage => {
            draft.name = crate::channel_name::truncate(name, NAME_MAX_CHARS);
        }
        FieldEdit::Topic(topic) if manage && has_topic(kind) => {
            draft.topic = topic.chars().take(topic_max_chars(kind)).collect();
        }
        FieldEdit::Slowmode(seconds) if manage && has_topic(kind) => {
            draft.slowmode = snap_slowmode(*seconds);
        }
        FieldEdit::Url(url) if manage && kind == ChannelType::GuildLink => {
            draft.url = url.chars().take(URL_MAX_CHARS).collect();
        }
        FieldEdit::Bitrate(bits) if manage && voice => {
            // Whole kbps, from 8 to the guild's maximum (`VoiceBitrateSlider`).
            let max = max_bitrate(features_of(ctx.guilds, channel));
            let kbps = bits.saturating_add(500) / 1000;
            draft.bitrate = kbps.saturating_mul(1000).clamp(BITRATE_MIN, max);
        }
        FieldEdit::UserLimit(limit) if manage && voice => {
            draft.user_limit = (*limit).min(USER_LIMIT_MAX);
        }
        FieldEdit::ConnectionLimit(limit) if manage && voice => {
            draft.connection_limit = (*limit).clamp(CONNECTION_LIMIT_MIN, CONNECTION_LIMIT_MAX);
        }
        FieldEdit::Region(region) if voice && mine.contains(Permissions::UPDATE_RTC_REGION) => {
            draft.rtc_region.clone_from(region);
        }
        _ if !manage => {}
        FieldEdit::RequireTag(on) if forum_fields(ctx, channel) => draft.require_tag = *on,
        FieldEdit::HideMediaDownload(on)
            if forum_fields(ctx, channel) && kind == ChannelType::GuildMedia =>
        {
            draft.hide_media_download = *on;
        }
        FieldEdit::DefaultReaction(emoji) if forum_fields(ctx, channel) => {
            draft.default_reaction = emoji.as_ref().and_then(|emoji| {
                forum_settings::emoji_of(emoji.emoji_id, emoji.emoji_name.clone())
            });
        }
        FieldEdit::SortOrder(
            order @ (ForumSortOrder::LatestActivity | ForumSortOrder::CreationTime),
        ) if forum_fields(ctx, channel) => {
            draft.sort_order = *order;
        }
        FieldEdit::Layout(layout @ (ForumLayout::List | ForumLayout::Grid))
            if forum_fields(ctx, channel) && kind == ChannelType::GuildForum =>
        {
            draft.layout = *layout;
        }
        FieldEdit::AutoArchive(minutes)
            if forum_fields(ctx, channel) && AUTO_ARCHIVE_DURATIONS.contains(minutes) =>
        {
            draft.auto_archive = *minutes;
        }
        FieldEdit::ThreadSlowmode(seconds) if forum_fields(ctx, channel) => {
            draft.thread_slowmode = snap_slowmode(*seconds);
        }
        FieldEdit::AgeRestriction(value) if has_safety(kind) => draft.nsfw_override = *value,
        FieldEdit::ContentWarning(on) if has_safety(kind) => draft.content_warning = *on,
        FieldEdit::ContentWarningText(text) if has_safety(kind) => {
            draft.content_warning_text = text.chars().take(CONTENT_WARNING_TEXT_MAX).collect();
        }
        FieldEdit::MessageRetention(pick)
            if has_messages(kind) && ctx.session.message_retention =>
        {
            if let Some(value) =
                super::retention::channel_pick(*pick, channel.message_retention_seconds)
            {
                draft.message_retention = value;
            }
        }
        _ => {}
    }
}

/// The Overview's PATCH: the changed fields only, each only where the channel's type has
/// it and the user may change it (`ChannelOverviewTab.onSubmit`).
fn overview_request(
    draft: &ChannelDraft,
    server: &ChannelDraft,
    channel: &Channel,
    mine: Permissions,
) -> ChannelUpdateRequest {
    let kind = channel.r#type;
    let manage = mine.contains(Permissions::MANAGE_CHANNELS);
    let voice = kind == ChannelType::GuildVoice;
    let mut request = ChannelUpdateRequest::default();
    if manage {
        if draft.name != server.name {
            request.name = Some(draft.name.clone());
        }
        if has_topic(kind) {
            if draft.topic != server.topic {
                // The server refuses "": an empty topic is `null`.
                request.topic = Some((!draft.topic.is_empty()).then(|| draft.topic.clone()));
            }
            if draft.slowmode != server.slowmode {
                request.rate_limit_per_user = Some(draft.slowmode);
            }
        }
        if voice {
            if draft.bitrate != server.bitrate {
                request.bitrate = Some(draft.bitrate);
            }
            if draft.user_limit != server.user_limit {
                request.user_limit = Some(draft.user_limit);
            }
            if draft.connection_limit != server.connection_limit {
                request.voice_connection_limit = Some(draft.connection_limit);
            }
        }
        if kind == ChannelType::GuildLink && draft.url != server.url {
            request.url = Some(draft.url.clone());
        }
        if thread_only(kind) {
            forum_request(&mut request, draft, server, channel);
        }
        if has_safety(kind) {
            if draft.nsfw_override != server.nsfw_override {
                request.nsfw_override = Some(draft.nsfw_override);
            }
            if draft.content_warning != server.content_warning {
                request.content_warning_level = Some(if draft.content_warning {
                    ContentWarningLevel::ContentWarning
                } else {
                    ContentWarningLevel::Inherit
                });
            }
            if draft.content_warning_text != server.content_warning_text {
                // `ContentWarningSection`: trimmed, and empty is `null` (the default text).
                let trimmed = draft.content_warning_text.trim();
                request.content_warning_text =
                    Some((!trimmed.is_empty()).then(|| trimmed.to_owned()));
            }
        }
        if has_messages(kind) && draft.message_retention != server.message_retention {
            // `null` is the community's, `0` off (#1589); only an instance with
            // `features.message_retention` gets it (`effect::gate_retention`).
            request.message_retention_seconds = Some(draft.message_retention);
        }
        if convertible(kind) && draft.announcement != server.announcement {
            request.r#type = Some(if draft.announcement {
                ChannelType::GuildAnnouncement
            } else {
                ChannelType::GuildText
            });
        }
    }
    if voice
        && (manage || mine.contains(Permissions::UPDATE_RTC_REGION))
        && draft.rtc_region != server.rtc_region
    {
        request.rtc_region = Some(draft.rtc_region.clone());
    }
    request
}

/// A forum's fields of the PATCH (`ForumOverviewForm.onSubmit`): the flags whole, the
/// channel's other bits kept; a media channel sends no layout and never hides downloads
/// unless asked.
fn forum_request(
    request: &mut ChannelUpdateRequest,
    draft: &ChannelDraft,
    server: &ChannelDraft,
    channel: &Channel,
) {
    let media = channel.r#type == ChannelType::GuildMedia;
    if draft.default_reaction != server.default_reaction {
        request.default_reaction_emoji = Some(draft.default_reaction.clone());
    }
    if draft.sort_order != server.sort_order {
        request.default_sort_order = Some(draft.sort_order);
    }
    if !media && draft.layout != server.layout {
        request.default_forum_layout = Some(draft.layout);
    }
    if draft.require_tag != server.require_tag
        || draft.hide_media_download != server.hide_media_download
    {
        let mut flags = channel.channel_flags()
            - (ChannelFlags::REQUIRE_TAG | ChannelFlags::HIDE_MEDIA_DOWNLOAD_OPTIONS);
        if draft.require_tag {
            flags |= ChannelFlags::REQUIRE_TAG;
        }
        if media && draft.hide_media_download {
            flags |= ChannelFlags::HIDE_MEDIA_DOWNLOAD_OPTIONS;
        }
        request.flags = Some(flags.bits());
    }
    if draft.auto_archive != server.auto_archive {
        request.default_auto_archive_duration = Some(draft.auto_archive);
    }
    if draft.thread_slowmode != server.thread_slowmode {
        request.default_thread_rate_limit_per_user = Some(draft.thread_slowmode);
    }
}

/// "Save changes": the browser's checks, then the PATCH, or first the follower count when
/// the announcement switch was turned off.
/// Whether the open Overview's draft turns the channel's effective message retention on or
/// shortens it (#1589): "Use community setting" counts as the community's, "Off" as off. The
/// new retention when it does.
fn retention_asks(admin: &Admin, ctx: &AdminCtx<'_>) -> Option<u32> {
    let settings = admin
        .channel_settings
        .as_ref()
        .filter(|settings| settings.tab == ChannelTab::Overview)?;
    let channel = ctx.channels.by_id.get(&settings.channel_id)?;
    let form = &settings.overview;
    if !has_messages(channel.r#type)
        || form.draft.message_retention == form.server.message_retention
    {
        return None;
    }
    let community =
        features_guild(ctx.guilds, channel).and_then(|guild| guild.message_retention_seconds);
    super::retention::deletes_more(
        super::retention::effective(form.server.message_retention, community),
        super::retention::effective(form.draft.message_retention, community),
    )
}

/// The guild of a guild channel.
fn features_guild<'a>(guilds: &'a Guilds, channel: &Channel) -> Option<&'a fluxer_proto::Guild> {
    channel
        .guild_id
        .and_then(|id| guilds.by_id.get(&id))
        .map(|record| &record.guild)
}

/// "Save changes". A change that turns the channel's message retention on or shortens it asks
/// first unless `confirmed` (#1589, as the web app); "Cancel" sends nothing, the form keeps its
/// edits.
fn save(
    admin: &mut Admin,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
    confirmed: bool,
) {
    let asks = retention_asks(admin, ctx);
    let Some(settings) = admin.channel_settings.as_mut() else {
        return;
    };
    let Some(channel) = ctx.channels.by_id.get(&settings.channel_id) else {
        return;
    };
    let channel_id = settings.channel_id;
    let form = &mut settings.overview;
    if !form.dirty() || form.saving {
        return;
    }
    let request = overview_request(&form.draft, &form.server, channel, mine(ctx, channel));
    if request == ChannelUpdateRequest::default() {
        form.reset();
        return;
    }
    if request.name.as_ref().is_some_and(String::is_empty) {
        form.error = Some(t(FILL_OUT_THIS_FIELD).to_owned());
        return;
    }
    if request
        .url
        .as_ref()
        .is_some_and(|url| !url.is_empty() && Url::parse(url).is_err())
    {
        form.error = Some(t(ENTER_A_URL).to_owned());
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
    if channel.r#type == ChannelType::GuildAnnouncement
        && request.r#type == Some(ChannelType::GuildText)
    {
        let id = effects.api(ApiRequest::FetchFollowerStats { channel_id });
        admin
            .channel_admin
            .writes
            .insert(id, ChannelWrite::Followers(channel_id));
        return;
    }
    send_save(admin, channel_id, request, effects);
}

fn send_save(
    admin: &mut Admin,
    channel_id: Snowflake,
    request: ChannelUpdateRequest,
    effects: &mut Effects<'_>,
) {
    let id = effects.api(ApiRequest::UpdateChannel {
        channel_id,
        request: Box::new(request),
    });
    admin
        .channel_admin
        .writes
        .insert(id, ChannelWrite::Save(channel_id));
}

/// The announcement switch, and the confirm's "Convert".
fn set_announcement(
    admin: &mut Admin,
    on: bool,
    confirmed: bool,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    let Some(settings) = admin.channel_settings.as_mut() else {
        return;
    };
    let channel_id = settings.channel_id;
    let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
        return;
    };
    let mine = mine(ctx, channel);
    if !convertible(channel.r#type) || !mine.contains(Permissions::MANAGE_CHANNELS) {
        return;
    }
    if !confirmed {
        settings.overview.draft.announcement = on;
        return;
    }
    if matches!(confirm, Some(Confirm::AnnouncementOff { channel_id: asked, .. }) if *asked == channel_id)
    {
        *confirm = None;
    }
    let form = &mut settings.overview;
    if on || form.draft.announcement || form.saving {
        return;
    }
    let request = overview_request(&form.draft, &form.server, channel, mine);
    if request.r#type != Some(ChannelType::GuildText) {
        return;
    }
    form.begin_save();
    send_save(admin, channel_id, request, effects);
}

/// "Add tag" or a tag's pencil: the editor, for a user who may manage the open forum where
/// threads are active; a new tag only while the forum has fewer than 20.
fn open_tag_editor(admin: &mut Admin, tag_id: Option<Snowflake>, ctx: &AdminCtx<'_>) {
    let Some(settings) = admin.channel_settings.as_mut() else {
        return;
    };
    let Some(channel) = ctx.channels.by_id.get(&settings.channel_id) else {
        return;
    };
    if !forum_fields(ctx, channel)
        || !mine(ctx, channel).contains(Permissions::MANAGE_CHANNELS)
        || (tag_id.is_none() && channel.available_tags.len() >= MAX_TAGS_PER_CHANNEL)
    {
        return;
    }
    settings.tag_editor = TagEditor::open(channel, tag_id);
}

/// The tag editor's "Save" (a name is needed) or "Delete tag" (an existing tag): its request
/// goes at once; the editor closes when the forum comes back.
fn send_tag(admin: &mut Admin, busy: TagBusy, ctx: &AdminCtx<'_>, effects: &mut Effects<'_>) {
    let Some(settings) = admin.channel_settings.as_mut() else {
        return;
    };
    let channel_id = settings.channel_id;
    let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
        return;
    };
    let Some(editor) = settings.tag_editor.as_mut() else {
        return;
    };
    if editor.busy.is_some()
        || !forum_fields(ctx, channel)
        || !mine(ctx, channel).contains(Permissions::MANAGE_CHANNELS)
    {
        return;
    }
    let request = match (busy, editor.tag_id) {
        (TagBusy::Save, _) if editor.name.trim().is_empty() => return,
        (TagBusy::Save, None) => ApiRequest::CreateForumTag {
            channel_id,
            tag: editor.request(),
        },
        (TagBusy::Save, Some(tag_id)) => ApiRequest::UpdateForumTag {
            channel_id,
            tag_id,
            tag: editor.request(),
        },
        (TagBusy::Delete, Some(tag_id)) => ApiRequest::DeleteForumTag { channel_id, tag_id },
        (TagBusy::Delete, None) => return,
    };
    editor.busy = Some(busy);
    let id = effects.api(request);
    admin
        .channel_admin
        .writes
        .insert(id, ChannelWrite::Tag(channel_id));
}

/// The channel `channel_id` when the user may duplicate it: a guild channel of a type the
/// create modal offers (no category, no thread; forum and media only where threads are
/// active) with MANAGE_CHANNELS.
fn duplicable<'a>(ctx: &'a AdminCtx<'_>, channel_id: Snowflake) -> Option<&'a Channel> {
    let channel = ctx.channels.by_id.get(&channel_id)?;
    let guild_id = channel.guild_id?;
    ctx.guilds.by_id.get(&guild_id)?;
    let threads = ctx.thread_guilds.contains(&guild_id);
    (channel_types(threads).contains(&channel.r#type)
        && mine(ctx, channel).contains(Permissions::MANAGE_CHANNELS))
    .then_some(channel)
}

/// `duplicateChannel`: #663's create request with the source's type, category, URL, voice
/// settings and overrides (an override type other than member is sent as role).
fn duplicate(
    admin: &mut Admin,
    channel_id: Snowflake,
    name: &str,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    if admin.channel_admin.duplicating() {
        return;
    }
    let Some(source) = duplicable(ctx, channel_id) else {
        return;
    };
    let Some(guild_id) = source.guild_id else {
        return;
    };
    let modal = admin
        .channel_admin
        .duplicate
        .as_mut()
        .filter(|modal| modal.channel_id == channel_id);
    let name = crate::channel_name::truncate(name, NAME_MAX_CHARS);
    if name.is_empty() {
        match modal {
            Some(modal) => modal.error = Some(t(FILL_OUT_THIS_FIELD).to_owned()),
            None => admin.error = Some(t(FILL_OUT_THIS_FIELD).to_owned()),
        }
        return;
    }
    let in_modal = modal.is_some();
    if let Some(modal) = modal {
        modal.error = None;
    }
    let voice = source.r#type == ChannelType::GuildVoice;
    let request = GuildChannelCreate {
        name,
        url: if source.r#type == ChannelType::GuildLink {
            source.url.clone()
        } else {
            None
        },
        r#type: source.r#type,
        parent_id: source.parent_id,
        bitrate: if voice {
            source.bitrate.and_then(|bits| u32::try_from(bits).ok())
        } else {
            None
        },
        user_limit: voice.then(|| source.user_limit.unwrap_or(0)),
        voice_connection_limit: if voice {
            source.voice_connection_limit
        } else {
            None
        },
        permission_overwrites: source
            .permission_overwrites
            .iter()
            .map(|overwrite| PermissionOverwrite {
                id: overwrite.id,
                kind: u8::from(overwrite.kind == 1),
                allow: overwrite.allow,
                deny: overwrite.deny,
            })
            .collect(),
    };
    let id = effects.api(ApiRequest::CreateGuildChannel { guild_id, request });
    admin.channel_admin.writes.insert(
        id,
        ChannelWrite::Duplicate {
            guild_id,
            modal: in_modal,
        },
    );
}

/// "Delete channel" / "Delete category": asks first, then the existing `DeleteChannel`.
fn delete(
    admin: &mut Admin,
    channel_id: Snowflake,
    confirmed: bool,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
        return;
    };
    if channel.guild_id.is_none()
        || crate::chat::threads::is_thread(channel.r#type)
        || !mine(ctx, channel).contains(Permissions::MANAGE_CHANNELS)
    {
        return;
    }
    if !confirmed {
        // The danger row checks for unsaved changes first (`checkUnsavedChanges`).
        if let Some(settings) = admin
            .channel_settings
            .as_mut()
            .filter(|settings| settings.channel_id == channel_id)
            && guard(settings) == Guard::Flash
        {
            return;
        }
        *confirm = Some(Confirm::DeleteChannel { channel_id });
        return;
    }
    if matches!(confirm, Some(Confirm::DeleteChannel { channel_id: asked }) if *asked == channel_id)
    {
        *confirm = None;
    }
    let id = effects.api(ApiRequest::DeleteChannel { id: channel_id });
    admin.channel_admin.writes.insert(
        id,
        ChannelWrite::Delete {
            channel_id,
            category: channel.r#type == ChannelType::GuildCategory,
        },
    );
}

/// `selectChannel(guildId, channel.id)`, once this event is through.
fn open_channel(channel_admin: &mut ChannelAdmin, guild_id: Snowflake, channel_id: Snowflake) {
    channel_admin.follow_ups.extend([
        CoreEvent::User(UserAction::SelectGuild(Some(guild_id))),
        CoreEvent::User(UserAction::SelectChannel(channel_id)),
    ]);
}

fn on_answer(
    admin: &mut Admin,
    result: &ApiResult,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    let channel_admin = &mut admin.channel_admin;
    match result {
        ApiResult::ChannelUpdated(channel) => {
            if let Some((id, _)) =
                channel_admin.pending(|write| *write == ChannelWrite::Save(channel.id))
            {
                channel_admin.writes.remove(&id);
            }
            let Some(settings) = admin
                .channel_settings
                .as_mut()
                .filter(|settings| settings.channel_id == channel.id)
            else {
                return;
            };
            let draft = ChannelDraft::from_channel(channel, features_of(ctx.guilds, channel));
            if settings.overview.saving {
                settings.overview.saved(draft);
                admin.toast = Some(t(CHANNEL_UPDATED).to_owned());
            } else {
                settings.overview.resync(draft);
            }
        }
        ApiResult::ForumTagsChanged(channel) => {
            let Some((id, _)) =
                channel_admin.pending(|write| *write == ChannelWrite::Tag(channel.id))
            else {
                return;
            };
            channel_admin.writes.remove(&id);
            if let Some(settings) = settings_of(admin, channel.id) {
                settings.tag_editor = None;
            }
        }
        ApiResult::FollowerStats { channel_id, stats } => {
            let Some((id, _)) =
                channel_admin.pending(|write| *write == ChannelWrite::Followers(*channel_id))
            else {
                return;
            };
            channel_admin.writes.remove(&id);
            followers_known(
                admin,
                *channel_id,
                Some(stats.channel_count),
                ctx,
                confirm,
                effects,
            );
        }
        ApiResult::RtcRegions {
            channel_id,
            regions,
        } => {
            if let Some((id, _)) =
                channel_admin.pending(|write| *write == ChannelWrite::Regions(*channel_id))
            {
                channel_admin.writes.remove(&id);
            }
            if let Some(settings) = admin
                .channel_settings
                .as_mut()
                .filter(|settings| settings.channel_id == *channel_id)
            {
                settings.regions = Loadable::Loaded(regions.clone());
            }
        }
        ApiResult::ChannelDeleted { id: deleted } => {
            let Some((id, write)) = channel_admin.pending(|write| {
                matches!(write, ChannelWrite::Delete { channel_id, .. } if channel_id == deleted)
            }) else {
                return;
            };
            channel_admin.writes.remove(&id);
            channel_admin.deleted.push(*deleted);
            if let ChannelWrite::Delete { category, .. } = write {
                let toast = if category {
                    CATEGORY_DELETED
                } else {
                    CHANNEL_DELETED
                };
                admin.toast = Some(t(toast).to_owned());
            }
        }
        ApiResult::GuildChannelCreated(channel) => {
            let Some((id, _)) = channel_admin.pending(|write| {
                matches!(write, ChannelWrite::Duplicate { guild_id, .. } if Some(*guild_id) == channel.guild_id)
            }) else {
                return;
            };
            channel_admin.writes.remove(&id);
            channel_admin.duplicate = None;
            let Some(guild_id) = channel.guild_id else {
                return;
            };
            if !text_based(channel.r#type) {
                return;
            }
            if ctx.channels.by_id.contains_key(&channel.id) {
                open_channel(channel_admin, guild_id, channel.id);
            } else {
                channel_admin.open_on_arrival = Some((guild_id, channel.id));
            }
        }
        _ => {}
    }
}

/// The follower count is in (or, `None`, did not load): no follower sends the held save;
/// otherwise the confirm asks, and its "Convert" sends it.
fn followers_known(
    admin: &mut Admin,
    channel_id: Snowflake,
    followers: Option<u32>,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    let Some(settings) = admin
        .channel_settings
        .as_mut()
        .filter(|settings| settings.channel_id == channel_id)
    else {
        return;
    };
    let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
        settings.overview.abandon();
        return;
    };
    if followers == Some(0) {
        let form = &settings.overview;
        let request = overview_request(&form.draft, &form.server, channel, mine(ctx, channel));
        send_save(admin, channel_id, request, effects);
        return;
    }
    settings.overview.abandon();
    *confirm = Some(Confirm::AnnouncementOff {
        channel_id,
        followers: followers.unwrap_or(0),
    });
}

/// What a refusal of a channel PATCH shows (`useFormSubmit`): the server's message, else the
/// original's text for the code, else the generic error.
fn save_refusal(error: &CoreError) -> String {
    match error {
        CoreError::Http { message, .. } if !message.trim().is_empty() => message.clone(),
        CoreError::Http {
            code: Some(code), ..
        } => SAVE_REFUSALS
            .iter()
            .find(|(known, _)| known == code)
            .map_or(t(UNEXPECTED_ERROR), |(_, text)| t(text))
            .to_owned(),
        _ => t(UNEXPECTED_ERROR).to_owned(),
    }
}

/// The detail of a refused tag request (`FormUtils.extractErrorMessage`): the server's
/// message, else the generic error.
fn tag_refusal(error: &CoreError) -> String {
    match error {
        CoreError::Http { message, .. } if !message.trim().is_empty() => message.clone(),
        _ => t(UNEXPECTED_ERROR).to_owned(),
    }
}

/// What a refused delete shows (`ChannelDeleteFailedModal.resolveDeleteErrorContent`).
fn delete_refusal(error: &CoreError, category: bool) -> &'static str {
    let code = match error {
        CoreError::Http { code, .. } => code.as_deref(),
        _ => None,
    };
    t(match (code, category) {
        (Some(errors::MISSING_PERMISSIONS), false) => {
            msg!("You don't have permission to delete this channel.")
        }
        (Some(errors::MISSING_PERMISSIONS), true) => {
            msg!("You don't have permission to delete this category.")
        }
        (Some("UNKNOWN_CHANNEL"), false) => {
            msg!("This channel no longer exists. It may have already been deleted.")
        }
        (Some("UNKNOWN_CHANNEL"), true) => {
            msg!("This category no longer exists. It may have already been deleted.")
        }
        (Some("RATE_LIMITED"), _) => msg!("Please wait a moment and try again."),
        _ => msg!("Something went wrong. Please try again in a moment."),
    })
}

/// What a refused duplicate shows under the name (`useFormSubmit`): the server's message,
/// else the original's text for the channel limits, else the generic error.
fn duplicate_refusal(error: &CoreError) -> String {
    match error {
        CoreError::Http { message, .. } if !message.trim().is_empty() => message.clone(),
        CoreError::Http {
            code: Some(code), ..
        } if code == errors::MAX_GUILD_CHANNELS => {
            tf!(
                msg!("You've reached the maximum of {maxChannels} community channels."),
                maxChannels = MAX_GUILD_CHANNELS
            )
        }
        CoreError::Http {
            code: Some(code), ..
        } if code == errors::MAX_CATEGORY_CHANNELS => {
            tf!(
                msg!("You've reached the maximum of {maxChannels} category channels."),
                maxChannels = MAX_CHANNELS_PER_CATEGORY
            )
        }
        _ => t(UNEXPECTED_ERROR).to_owned(),
    }
}

/// The settings of `channel_id`, when they are what is open.
fn settings_of(admin: &mut Admin, channel_id: Snowflake) -> Option<&mut ChannelSettings> {
    admin
        .channel_settings
        .as_mut()
        .filter(|settings| settings.channel_id == channel_id)
}

fn on_failure(admin: &mut Admin, id: EffectId, error: &CoreError, confirm: &mut Option<Confirm>) {
    let Some(write) = admin.channel_admin.writes.remove(&id) else {
        return;
    };
    match write {
        ChannelWrite::Save(channel_id) => {
            if let Some(settings) = settings_of(admin, channel_id) {
                settings.overview.failed(save_refusal(error));
            }
        }
        ChannelWrite::Followers(channel_id) => {
            if let Some(settings) = settings_of(admin, channel_id) {
                settings.overview.abandon();
                *confirm = Some(Confirm::AnnouncementOff {
                    channel_id,
                    followers: 0,
                });
            }
        }
        ChannelWrite::Regions(channel_id) => {
            if let Some(settings) = settings_of(admin, channel_id) {
                settings.regions = Loadable::Failed(t(VOICE_REGIONS_FAILED).to_owned());
                admin.error = Some(t(VOICE_REGIONS_FAILED).to_owned());
            }
        }
        ChannelWrite::Delete { category, .. } => {
            admin.error = Some(delete_refusal(error, category).to_owned());
        }
        ChannelWrite::Tag(channel_id) => {
            if let Some(editor) =
                settings_of(admin, channel_id).and_then(|settings| settings.tag_editor.as_mut())
            {
                editor.busy = None;
            }
            admin.toast = Some(forum_settings::tag_save_failed(&tag_refusal(error)));
        }
        ChannelWrite::Duplicate { modal, .. } => {
            let message = duplicate_refusal(error);
            match admin.channel_admin.duplicate.as_mut().filter(|_| modal) {
                Some(modal) => modal.error = Some(message),
                None => admin.error = Some(message),
            }
        }
    }
}

/// A channel changed elsewhere: the Overview follows it where the user has not changed it.
fn resync(admin: &mut Admin, ctx: &AdminCtx<'_>) {
    let Some(settings) = admin.channel_settings.as_mut() else {
        return;
    };
    let Some(channel) = ctx.channels.by_id.get(&settings.channel_id) else {
        return;
    };
    settings.overview.resync(ChannelDraft::from_channel(
        channel,
        features_of(ctx.guilds, channel),
    ));
}

/// `CHANNEL_DELETE`: its settings and its duplicate modal close; when the user deleted the
/// channel that was open, the guild's first channel opens (a channel deleted elsewhere
/// leaves the guild without a selection, as before).
fn on_deleted(admin: &mut Admin, channel: &Channel, ctx: &AdminCtx<'_>) {
    if admin
        .channel_settings
        .as_ref()
        .is_some_and(|settings| settings.channel_id == channel.id)
    {
        admin.channel_settings = None;
    }
    if admin
        .channel_admin
        .duplicate
        .as_ref()
        .is_some_and(|modal| modal.channel_id == channel.id)
    {
        admin.channel_admin.duplicate = None;
    }
    let channel_admin = &mut admin.channel_admin;
    let answered = channel_admin.deleted.contains(&channel.id);
    channel_admin.deleted.retain(|id| *id != channel.id);
    let mine = answered
        || channel_admin
            .pending(|write| {
                matches!(write, ChannelWrite::Delete { channel_id, .. } if *channel_id == channel.id)
            })
            .is_some();
    if mine
        && let Some(guild_id) = channel.guild_id
        && ctx.selected_channel == Some(channel.id)
    {
        admin
            .channel_admin
            .follow_ups
            .push(CoreEvent::User(UserAction::OpenGuild(guild_id)));
    }
}
