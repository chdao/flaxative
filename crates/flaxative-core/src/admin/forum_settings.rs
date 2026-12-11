//! A forum or media channel's own Overview fields (`forum/components/settings/
//! ForumOverviewTab.tsx`, `ForumTagSettings.tsx`, `ForumTagEditModal.tsx`,
//! `threads/components/ThreadDefaultsSection.tsx`) and the 18+ and content warning sections
//! (`CT/channel_overview_tab/{AgeRestrictionSection,ContentWarningSection}.tsx`,
//! `messaging/utils/ContentWarningUtils.ts`).
//!
//! The fields that save with the Overview live in [`ChannelDraft`]; the tags have their own
//! editor ([`TagEditor`]) whose "Save" and "Delete tag" go at once, as the original's modal
//! does (`ForumCommands.createForumTag`, `updateForumTag`, `deleteForumTag`).
//!
//! What the page shows is built here: [`ForumModel`] where threads are active in the
//! community (`ForumOverviewForm` is shown only then), [`AgeRestrictionModel`] and
//! [`ContentWarningModel`] for every forum and media channel.

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::forum::{ChannelFlags, MAX_TAGS_PER_CHANNEL};
use fluxer_proto::models::{DefaultReaction, ForumTag};
use fluxer_proto::{
    Channel, ChannelType, ContentWarningLevel, ForumLayout, ForumSortOrder, Guild, Snowflake,
};

use super::channel::ChannelDraft;

// `ForumMessageDescriptors.ts`.
/// `TAGS_DESCRIPTOR`.
pub const TAGS: &str = msg!("Tags");
/// `TAGS_HINT_DESCRIPTOR`.
const TAGS_HINT: &str = msg!("Tags help people find posts. You can add up to {count} tags.");
/// `NO_TAGS_DESCRIPTOR`.
pub const NO_TAGS: &str = msg!("This forum has no tags yet.");
/// `ADD_TAG_DESCRIPTOR`.
pub const ADD_TAG: &str = msg!("Add tag");
/// `EDIT_TAG_DESCRIPTOR`: the pencil's label and the editor's title for a tag.
pub const EDIT_TAG: &str = msg!("Edit tag");
/// `CREATE_TAG_DESCRIPTOR`: the editor's title for a new tag.
pub const CREATE_TAG: &str = msg!("Create tag");
/// `TAG_NAME_DESCRIPTOR`.
pub const TAG_NAME: &str = msg!("Tag name");
/// `TAG_EMOJI_DESCRIPTOR`.
pub const TAG_EMOJI: &str = msg!("Emoji");
/// `TAG_MODERATED_DESCRIPTOR`: the switch, and the lock's label in the list.
pub const TAG_MODERATED: &str = msg!("Only moderators can use this tag");
/// `TAG_MODERATED_HINT_DESCRIPTOR`.
pub const TAG_MODERATED_HINT: &str = msg!("Members who can manage posts can add or remove it.");
/// `DELETE_TAG_DESCRIPTOR`.
pub const DELETE_TAG: &str = msg!("Delete tag");
/// `TAG_SAVE_FAILED_DESCRIPTOR`, with the server's message.
const TAG_SAVE_FAILED: &str = msg!("Couldn't save the tag: {detail}");
/// `REQUIRE_TAG_DESCRIPTOR`.
pub const REQUIRE_TAG: &str = msg!("Require people to select tags when posting");
/// `DEFAULT_REACTION_DESCRIPTOR`, `DEFAULT_REACTION_HINT_DESCRIPTOR`.
pub const DEFAULT_REACTION: &str = msg!("Default reaction");
pub const DEFAULT_REACTION_HINT: &str =
    msg!("Shown on every post so people can react with one click.");
/// `PICK_EMOJI_DESCRIPTOR`: the emoji button's label.
pub const PICK_EMOJI: &str = msg!("Pick an emoji");
/// `REMOVE_DESCRIPTOR`: clears the default reaction or the tag's emoji.
pub const REMOVE: &str = msg!("Remove");
/// `DEFAULT_SORT_ORDER_DESCRIPTOR` and its options (`SORT_RECENT_ACTIVITY_DESCRIPTOR`,
/// `SORT_CREATION_DATE_DESCRIPTOR`).
pub const DEFAULT_SORT_ORDER: &str = msg!("Default sort order");
pub const SORT_RECENT_ACTIVITY: &str = msg!("Recently active");
pub const SORT_CREATION_DATE: &str = msg!("Date posted");
/// `DEFAULT_LAYOUT_DESCRIPTOR` and its options (`LAYOUT_LIST_DESCRIPTOR`,
/// `LAYOUT_GALLERY_DESCRIPTOR`).
pub const DEFAULT_LAYOUT: &str = msg!("Default layout");
pub const LAYOUT_LIST: &str = msg!("List");
pub const LAYOUT_GALLERY: &str = msg!("Gallery");
/// `HIDE_MEDIA_DOWNLOAD_DESCRIPTOR`, `HIDE_MEDIA_DOWNLOAD_HINT_DESCRIPTOR`.
pub const HIDE_MEDIA_DOWNLOAD: &str = msg!("Hide media download options");
pub const HIDE_MEDIA_DOWNLOAD_HINT: &str = msg!(
    "Hides the download, open in browser and copy buttons on images and videos in this channel."
);

// `ThreadMessageDescriptors.ts`, `ThreadAutoArchiveOptions.ts`.
/// `DEFAULT_HIDE_AFTER_INACTIVITY_DESCRIPTOR`, `HIDE_AFTER_INACTIVITY_HINT_DESCRIPTOR`.
pub const DEFAULT_HIDE_AFTER_INACTIVITY: &str = msg!("Default hide after inactivity");
pub const HIDE_AFTER_INACTIVITY_HINT: &str =
    msg!("New threads will stop showing in the channel list after this period of inactivity.");
/// `DEFAULT_THREAD_SLOWMODE_DESCRIPTOR`.
pub const DEFAULT_THREAD_SLOWMODE: &str = msg!("Default thread slowmode");
/// The auto-archive choices, in minutes, with their labels (`getAutoArchiveOptions`).
pub const AUTO_ARCHIVE_CHOICES: [(u32, &str); 4] = [
    (60, msg!("1 hour")),
    (1440, msg!("24 hours")),
    (4320, msg!("3 days")),
    (10080, msg!("1 week")),
];

// `AgeRestrictionSection.tsx`.
/// `AGE_RESTRICTION_HEADING_DESCRIPTOR`.
pub const AGE_RESTRICTION: &str = msg!("Age restriction");
const WHO_CAN_OPEN_CHANNEL: &str = msg!("Who can open this channel");
const WHO_CAN_OPEN_CATEGORY: &str = msg!("Who can open channels in this category");
const SAME_AS_COMMUNITY: &str = msg!("Same as the community");
const SAME_AS_CATEGORY: &str = msg!("Same as the {categoryName} category");
const IS_18_NOW_FOLLOWS_CATEGORY: &str = msg!("18+ right now. Changes when the category changes.");
const NOT_18_NOW_FOLLOWS_CATEGORY: &str =
    msg!("Not 18+ right now. Changes when the category changes.");
const NOT_18_NOW_FOLLOWS_CATEGORY_IN_18_COMMUNITY: &str = msg!(
    "Not 18+ right now. Changes when the category changes. Members under 18 can't open any channel in an 18+ community."
);
const IS_18_NOW_FOLLOWS_COMMUNITY: &str =
    msg!("18+ right now. Changes when the community setting changes.");
const NOT_18_NOW_FOLLOWS_COMMUNITY: &str =
    msg!("Not 18+ right now. Changes when the community setting changes.");
const IS_18: &str = msg!("18+");
const NOT_18: &str = msg!("Not 18+");
const CHANNEL_IS_18_DESCRIPTION: &str =
    msg!("Members see an 18+ notice before they open it. Members under 18 can't open it.");
const CATEGORY_IS_18_DESCRIPTION: &str = msg!(
    "Members see an 18+ notice before they open its channels. Members under 18 can't open them."
);
const CHANNEL_NOT_18_DESCRIPTION: &str = msg!("Members of any age can open it.");
const CATEGORY_NOT_18_DESCRIPTION: &str = msg!("Members of any age can open its channels.");
const CHANNEL_NOT_18_IN_18_COMMUNITY_DESCRIPTION: &str = msg!(
    "Adults open it without the 18+ notice. Members under 18 can't open any channel in an 18+ community."
);
const CATEGORY_NOT_18_IN_18_COMMUNITY_DESCRIPTION: &str = msg!(
    "Adults open its channels without the 18+ notice. Members under 18 can't open any channel in an 18+ community."
);

// `ContentWarningSection.tsx`, `ContentWarningUtils.ts`.
/// `CONTENT_WARNING_HEADING_DESCRIPTOR`, `CONTENT_WARNING_EXPLAINER_DESCRIPTOR`.
pub const CONTENT_WARNING: &str = msg!("Content warning");
pub const CONTENT_WARNING_EXPLAINER: &str = msg!(
    "A notice members see once before they open a channel. Anyone can continue, including members under 18."
);
const SHOW_CONTENT_WARNING: &str = msg!("Show a content warning");
const INHERITED_FROM_CATEGORY: &str = msg!("Members see the {categoryName} category's warning.");
const INHERITED_FROM_COMMUNITY: &str = msg!("Members see the community's warning.");
const REMOVE_IN_CATEGORY: &str = msg!("To remove it, turn it off in the {categoryName} category.");
const REMOVE_IN_COMMUNITY: &str = msg!("To remove it, turn it off in the community settings.");
const USE_DIFFERENT_TEXT_CHANNEL: &str = msg!("Use different text in this channel");
const USE_DIFFERENT_TEXT_CATEGORY: &str = msg!("Use different text in this category");
/// `WARNING_TEXT_DESCRIPTOR`.
pub const WARNING_TEXT: &str = msg!("Warning text");
/// `THIS_CONTAINS_SENSITIVE_CONTENT_DESCRIPTOR`: the text of a warning without its own.
pub const DEFAULT_WARNING_TEXT: &str = msg!("This contains sensitive content.");

/// The forum fields of the Overview (`ForumOverviewForm`), where threads are active.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForumModel {
    /// A media channel: no layout, the download switch instead.
    pub media: bool,
    /// The forum's tags as the server has them (the editor saves them one at a time).
    pub tags: Vec<ForumTag>,
    /// "Add tag" is enabled: fewer than [`MAX_TAGS_PER_CHANNEL`] tags.
    pub can_add_tag: bool,
    /// "Require people to select tags when posting".
    pub require_tag: bool,
    /// The default reaction; `None` shows the smiley.
    pub default_reaction: Option<DefaultReaction>,
    pub sort_order: ForumSortOrder,
    /// A forum's default layout (`List` or `Grid`); `None` for a media channel.
    pub layout: Option<ForumLayout>,
    /// A media channel's "Hide media download options"; `None` for a forum.
    pub hide_media_download: Option<bool>,
    /// Minutes, one of [`AUTO_ARCHIVE_CHOICES`] (or the server's value when it is none).
    pub auto_archive: u32,
    /// Seconds, as the slowmode slider shows them.
    pub thread_slowmode: u32,
}

/// The tags section's help text, with the most a forum may have.
#[must_use]
pub fn tags_hint() -> String {
    tf!(TAGS_HINT, count = MAX_TAGS_PER_CHANNEL)
}

/// One choice of the 18+ section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgeChoice {
    /// `None` follows the category, then the community.
    pub value: Option<bool>,
    pub label: String,
    pub description: String,
}

/// The 18+ section (`AgeRestrictionSection`): "Who can open this channel" and its three
/// choices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgeRestrictionModel {
    /// The label above the choices.
    pub label: &'static str,
    /// The choice that is on.
    pub value: Option<bool>,
    /// Same as the category (or the community), 18+, not 18+.
    pub choices: Vec<AgeChoice>,
}

/// The warning the channel shows without one of its own (`hasInherited && !hasOwn`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InheritedWarning {
    /// "Members see the … category's warning." / "Members see the community's warning."
    pub source: String,
    /// The warning's text, the default one when it has none.
    pub text: String,
    /// How to remove it.
    pub remove: String,
}

/// The content warning section (`ContentWarningSection`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentWarningModel {
    /// The warning inherited from the category or the community, while the channel has
    /// none of its own.
    pub inherited: Option<InheritedWarning>,
    /// "Show a content warning", or "Use different text in this channel" when one is
    /// inherited.
    pub switch_label: &'static str,
    /// The switch: the channel has a warning of its own.
    pub on: bool,
    /// The text field while the switch is on: its value (empty shows the default text as the
    /// placeholder).
    pub text: Option<String>,
}

/// The tag editor, while open (`ForumTagEditModal`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagEditor {
    /// The tag edited; `None` creates one.
    pub tag_id: Option<Snowflake>,
    pub name: String,
    pub moderated: bool,
    /// The tag's emoji; `None` shows the smiley.
    pub emoji: Option<DefaultReaction>,
    /// The request on its way.
    pub busy: Option<TagBusy>,
}

/// Which of the editor's buttons spins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagBusy {
    Save,
    Delete,
}

impl TagEditor {
    /// The editor of `tag_id` in `forum` (its values), or of a new tag; `None` when the tag
    /// is not the forum's.
    #[must_use]
    pub fn open(forum: &Channel, tag_id: Option<Snowflake>) -> Option<Self> {
        let Some(tag_id) = tag_id else {
            return Some(Self {
                tag_id: None,
                name: String::new(),
                moderated: false,
                emoji: None,
                busy: None,
            });
        };
        let tag = forum.available_tags.iter().find(|tag| tag.id == tag_id)?;
        Some(Self {
            tag_id: Some(tag_id),
            name: tag.name.clone(),
            moderated: tag.moderated,
            emoji: emoji_of(tag.emoji_id, tag.emoji_name.clone()),
            busy: None,
        })
    }

    /// The request "Save" sends: the name trimmed, every field, the emoji fields `null`
    /// when there is none.
    #[must_use]
    pub fn request(&self) -> fluxer_proto::models::ForumTagRequest {
        let emoji = self.emoji.clone();
        fluxer_proto::models::ForumTagRequest {
            name: self.name.trim().to_owned(),
            moderated: self.moderated,
            emoji_id: emoji.as_ref().and_then(|emoji| emoji.emoji_id),
            emoji_name: emoji.and_then(|emoji| emoji.emoji_name),
        }
    }
}

/// What the tag editor shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagEditorModel {
    pub channel_id: Snowflake,
    /// "Edit tag" or "Create tag".
    pub title: &'static str,
    pub name: String,
    pub moderated: bool,
    pub emoji: Option<DefaultReaction>,
    /// "Delete tag" (an existing tag).
    pub can_delete: bool,
    /// "Save": a name, and nothing on its way.
    pub can_save: bool,
    pub busy: Option<TagBusy>,
}

impl TagEditorModel {
    #[must_use]
    pub fn of(channel_id: Snowflake, editor: &TagEditor) -> Self {
        Self {
            channel_id,
            title: t(if editor.tag_id.is_some() {
                EDIT_TAG
            } else {
                CREATE_TAG
            }),
            name: editor.name.clone(),
            moderated: editor.moderated,
            emoji: editor.emoji.clone(),
            can_delete: editor.tag_id.is_some(),
            can_save: editor.busy.is_none() && !editor.name.trim().is_empty(),
            busy: editor.busy,
        }
    }
}

/// The toast of a refused tag save or delete.
#[must_use]
pub fn tag_save_failed(detail: &str) -> String {
    tf!(TAG_SAVE_FAILED, detail = detail)
}

/// An emoji as a forum names it, `None` when neither field is set
/// (`forumEmojiFromPicker`: a custom emoji by id alone, a Unicode one by its character).
#[must_use]
pub fn emoji_of(
    emoji_id: Option<Snowflake>,
    emoji_name: Option<String>,
) -> Option<DefaultReaction> {
    let emoji_name = emoji_name.filter(|name| !name.is_empty());
    match (emoji_id, emoji_name) {
        (None, None) => None,
        (Some(id), _) => Some(DefaultReaction {
            emoji_id: Some(id),
            emoji_name: None,
        }),
        (None, name) => Some(DefaultReaction {
            emoji_id: None,
            emoji_name: name,
        }),
    }
}

/// A forum's draft values (`remoteValuesFor`): its flags, default reaction, sort, layout
/// (a media channel's is always the gallery) and thread defaults.
pub(super) fn fill_draft(draft: &mut ChannelDraft, channel: &Channel) {
    let media = channel.r#type == ChannelType::GuildMedia;
    let flags = channel.channel_flags();
    draft.require_tag = flags.contains(ChannelFlags::REQUIRE_TAG);
    draft.hide_media_download = media && flags.contains(ChannelFlags::HIDE_MEDIA_DOWNLOAD_OPTIONS);
    draft.default_reaction = channel
        .default_reaction_emoji
        .as_ref()
        .and_then(|emoji| emoji_of(emoji.emoji_id, emoji.emoji_name.clone()));
    draft.sort_order = if channel.default_sort_order == Some(ForumSortOrder::CreationTime) {
        ForumSortOrder::CreationTime
    } else {
        ForumSortOrder::LatestActivity
    };
    draft.layout = if media || channel.default_forum_layout == Some(ForumLayout::Grid) {
        ForumLayout::Grid
    } else {
        ForumLayout::List
    };
    draft.auto_archive = channel
        .default_auto_archive_duration
        .unwrap_or(fluxer_proto::models::DEFAULT_AUTO_ARCHIVE_DURATION);
    draft.thread_slowmode = channel.default_thread_rate_limit_per_user.unwrap_or(0);
}

/// The forum fields of the page.
pub(super) fn forum_model(channel: &Channel, draft: &ChannelDraft) -> ForumModel {
    let media = channel.r#type == ChannelType::GuildMedia;
    ForumModel {
        media,
        tags: channel.available_tags.clone(),
        can_add_tag: channel.available_tags.len() < MAX_TAGS_PER_CHANNEL,
        require_tag: draft.require_tag,
        default_reaction: draft.default_reaction.clone(),
        sort_order: draft.sort_order,
        layout: (!media).then_some(draft.layout),
        hide_media_download: media.then_some(draft.hide_media_download),
        auto_archive: draft.auto_archive,
        thread_slowmode: draft.thread_slowmode,
    }
}

/// The category `channel` is in, when it is one (`getParentCategory`).
fn parent_category<'a>(
    channel: &Channel,
    channel_of: impl Fn(Snowflake) -> Option<&'a Channel>,
) -> Option<&'a Channel> {
    if channel.r#type == ChannelType::GuildCategory {
        return None;
    }
    channel_of(channel.parent_id?).filter(|parent| parent.r#type == ChannelType::GuildCategory)
}

/// The 18+ section of `channel` in `guild`, its choice `value`
/// (`resolveEffectiveChannelMatureContent` with the channel's own setting left out).
pub(super) fn age_restriction<'a>(
    channel: &Channel,
    guild: Option<&Guild>,
    value: Option<bool>,
    channel_of: impl Fn(Snowflake) -> Option<&'a Channel>,
) -> AgeRestrictionModel {
    let category = channel.r#type == ChannelType::GuildCategory;
    let parent = parent_category(channel, channel_of);
    let from_category = parent.and_then(|parent| parent.nsfw_override.map(|on| (parent, on)));
    let community_18 = guild.is_some_and(|guild| guild.nsfw);
    let (same_as, inherit_description) = match from_category {
        Some((parent, on)) => {
            let name =
                crate::channel_name::plain(parent.name.as_deref().unwrap_or_default()).into_owned();
            let description = if on {
                IS_18_NOW_FOLLOWS_CATEGORY
            } else if community_18 {
                NOT_18_NOW_FOLLOWS_CATEGORY_IN_18_COMMUNITY
            } else {
                NOT_18_NOW_FOLLOWS_CATEGORY
            };
            (tf!(SAME_AS_CATEGORY, categoryName = name), description)
        }
        None => (
            t(SAME_AS_COMMUNITY).to_owned(),
            if community_18 {
                IS_18_NOW_FOLLOWS_COMMUNITY
            } else {
                NOT_18_NOW_FOLLOWS_COMMUNITY
            },
        ),
    };
    let not_18 = match (category, community_18) {
        (true, true) => CATEGORY_NOT_18_IN_18_COMMUNITY_DESCRIPTION,
        (true, false) => CATEGORY_NOT_18_DESCRIPTION,
        (false, true) => CHANNEL_NOT_18_IN_18_COMMUNITY_DESCRIPTION,
        (false, false) => CHANNEL_NOT_18_DESCRIPTION,
    };
    AgeRestrictionModel {
        label: t(if category {
            WHO_CAN_OPEN_CATEGORY
        } else {
            WHO_CAN_OPEN_CHANNEL
        }),
        value,
        choices: vec![
            AgeChoice {
                value: None,
                label: same_as,
                description: t(inherit_description).to_owned(),
            },
            AgeChoice {
                value: Some(true),
                label: t(IS_18).to_owned(),
                description: t(if category {
                    CATEGORY_IS_18_DESCRIPTION
                } else {
                    CHANNEL_IS_18_DESCRIPTION
                })
                .to_owned(),
            },
            AgeChoice {
                value: Some(false),
                label: t(NOT_18).to_owned(),
                description: t(not_18).to_owned(),
            },
        ],
    }
}

/// The content warning section of `channel` in `guild`, its own warning `on` with `text`
/// (`getEffectiveChannelContentWarning` with the channel's own left out).
pub(super) fn content_warning<'a>(
    channel: &Channel,
    guild: Option<&Guild>,
    on: bool,
    text: &str,
    channel_of: impl Fn(Snowflake) -> Option<&'a Channel>,
) -> ContentWarningModel {
    let category = channel.r#type == ChannelType::GuildCategory;
    let parent = parent_category(channel, channel_of)
        .filter(|parent| parent.content_warning_level != ContentWarningLevel::Inherit);
    let inherited = match parent {
        Some(parent) => Some((
            parent.content_warning_level,
            parent.content_warning_text.clone(),
            Some(
                crate::channel_name::plain(parent.name.as_deref().unwrap_or_default()).into_owned(),
            ),
        )),
        None => guild
            .filter(|guild| guild.content_warning_level != ContentWarningLevel::Inherit)
            .map(|guild| {
                (
                    guild.content_warning_level,
                    guild.content_warning_text.clone(),
                    None,
                )
            }),
    }
    .filter(|(level, ..)| *level == ContentWarningLevel::ContentWarning);
    let has_inherited = inherited.is_some();
    let shown = inherited.filter(|_| !on).map(|(_, text, category_name)| {
        let text = text
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| t(DEFAULT_WARNING_TEXT).to_owned());
        match category_name {
            Some(name) => InheritedWarning {
                source: tf!(INHERITED_FROM_CATEGORY, categoryName = name.as_str()),
                text,
                remove: tf!(REMOVE_IN_CATEGORY, categoryName = name.as_str()),
            },
            None => InheritedWarning {
                source: t(INHERITED_FROM_COMMUNITY).to_owned(),
                text,
                remove: t(REMOVE_IN_COMMUNITY).to_owned(),
            },
        }
    });
    ContentWarningModel {
        inherited: shown,
        switch_label: t(match (has_inherited, category) {
            (false, _) => SHOW_CONTENT_WARNING,
            (true, true) => USE_DIFFERENT_TEXT_CATEGORY,
            (true, false) => USE_DIFFERENT_TEXT_CHANNEL,
        }),
        on,
        text: on.then(|| text.to_owned()),
    }
}
