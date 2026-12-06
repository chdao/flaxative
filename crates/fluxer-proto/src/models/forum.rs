//! Forum and media channels (spec §18.2.1–§18.2.2, §18.3): the parent fields a forum or media
//! channel carries (`S/channel/ChannelSchemas.ts`, emitted by `api/channel/services/thread/
//! ThreadParentSettings.ts:180-222`), creating a post (`S/channel/ForumRequestSchemas.ts:
//! 125-173`), searching posts and threads (`:208-283`), and the post previews (`:181-206`).
//!
//! The channel-level fields themselves live on [`Channel`]; this module holds their types,
//! the requests and answers, and the limits of `C/ThreadConstants.ts:134-148`.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::{AttachmentPayload, Channel, GuildMember, Message, ReactionEmoji, ThreadMember};
use crate::Snowflake;
use crate::lenient::{lenient_map, lenient_option, lenient_vec};

pub use crate::enums::{ForumLayout, ForumSortOrder, ForumTagSetting};

/// Tags a forum or media channel can have (`MAX_FORUM_TAGS_PER_CHANNEL`).
pub const MAX_TAGS_PER_CHANNEL: usize = 20;
/// Tags one post can carry (`MAX_APPLIED_TAGS_PER_THREAD`).
pub const MAX_APPLIED_TAGS: usize = 5;
/// Characters in a tag name (`FORUM_TAG_NAME_MAX_LENGTH`).
pub const TAG_NAME_MAX: usize = 50;
/// Characters in a forum's guidelines, its `topic` (`FORUM_TOPIC_MAX_LENGTH`).
pub const FORUM_TOPIC_MAX: usize = 4096;
/// Threads one search returns at most, and its default (`THREAD_SEARCH_MAX_LIMIT`).
pub const THREAD_SEARCH_LIMIT_MAX: u8 = 25;
/// The highest search offset the server accepts (`THREAD_SEARCH_MAX_OFFSET`).
pub const THREAD_SEARCH_OFFSET_MAX: u32 = 9975;
/// Posts one post-data request may name (`POST_DATA_MAX_IDS`).
pub const POST_DATA_MAX_IDS: usize = 100;
/// Threads one op 28 request may name; the server ignores the rest
/// (`FORUM_UNREADS_MAX_THREADS`, `guild_request_forum_unreads.erl:8`).
pub const FORUM_UNREADS_MAX_THREADS: usize = 40;
/// The highest unread count `FORUM_UNREADS` reports (`FORUM_UNREAD_COUNT_CAP`,
/// `guild_request_forum_unreads.erl:9`).
pub const FORUM_UNREAD_COUNT_CAP: u32 = 25;
/// The smallest page of an archived-threads list (`THREAD_ARCHIVED_LIST_MIN_LIMIT`).
pub const THREAD_ARCHIVED_LIMIT_MIN: u8 = 2;
/// The largest page of an archived-threads list (`THREAD_ARCHIVED_LIST_MAX_LIMIT`).
pub const THREAD_ARCHIVED_LIMIT_MAX: u8 = 100;

bitflags::bitflags! {
    /// Channel flags (`ChannelFlags`, `C/ThreadConstants.ts:44-48`). [`Channel::flags`] holds
    /// the raw `u32`; read it with [`Channel::channel_flags`].
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct ChannelFlags: u32 {
        /// A forum post pinned to the top of its forum (at most one per forum).
        const PINNED = 1 << 1;
        /// A forum or media channel whose posts need at least one tag.
        const REQUIRE_TAG = 1 << 4;
        /// A media channel that hides the download, open and copy buttons on its media.
        const HIDE_MEDIA_DOWNLOAD_OPTIONS = 1 << 15;

        // Keep bits this client does not model instead of truncating them.
        const _ = !0;
    }
}

bitflags::bitflags! {
    /// A thread membership's flags (`ThreadMemberFlags`, `C/ThreadConstants.ts:64-69`): the
    /// notification level is exactly one of `ALL_MESSAGES`, `ONLY_MENTIONS` and `NO_MESSAGES`
    /// (`isValidThreadMemberSettingsFlags`, `:74-79`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct ThreadMemberFlags: u32 {
        const HAS_INTERACTED = 1 << 0;
        const ALL_MESSAGES = 1 << 1;
        const ONLY_MENTIONS = 1 << 2;
        const NO_MESSAGES = 1 << 3;

        const _ = !0;
    }
}

impl Channel {
    /// [`flags`](Self::flags) as [`ChannelFlags`], unknown bits kept.
    #[must_use]
    pub fn channel_flags(&self) -> ChannelFlags {
        ChannelFlags::from_bits_retain(self.flags)
    }
}

/// An emoji as a forum names it: a custom emoji's id, or a Unicode emoji's character.
fn emoji_of(emoji_id: Option<Snowflake>, emoji_name: Option<&str>) -> Option<ReactionEmoji> {
    let name = emoji_name.unwrap_or_default();
    if emoji_id.is_none() && name.is_empty() {
        return None;
    }
    Some(ReactionEmoji {
        id: emoji_id,
        name: name.to_owned(),
        animated: false,
    })
}

/// A tag of a forum or media channel (`ForumTagResponse`). Both emoji fields are nullable and
/// always written.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ForumTag {
    pub id: Snowflake,
    /// 1–50 characters.
    #[serde(default, deserialize_with = "super::null_to_default")]
    pub name: String,
    /// Only moderators (MANAGE_THREADS) may apply or remove it.
    #[serde(default, deserialize_with = "super::null_to_default")]
    pub moderated: bool,
    /// A custom guild emoji.
    #[serde(default, deserialize_with = "lenient_option")]
    pub emoji_id: Option<Snowflake>,
    /// A Unicode emoji.
    #[serde(default, deserialize_with = "lenient_option")]
    pub emoji_name: Option<String>,
}

impl ForumTag {
    /// The tag's emoji, shown before its name: `id` set for a custom emoji, `name` the
    /// character of a Unicode one; `None` when the tag has none.
    #[must_use]
    pub fn emoji(&self) -> Option<ReactionEmoji> {
        emoji_of(self.emoji_id, self.emoji_name.as_deref())
    }
}

/// The reaction shown on every post of a forum (`DefaultReactionEmojiResponse`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DefaultReaction {
    #[serde(default, deserialize_with = "lenient_option")]
    pub emoji_id: Option<Snowflake>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub emoji_name: Option<String>,
}

impl DefaultReaction {
    /// The reaction to toggle on a post's starter message; `None` when neither field is set.
    #[must_use]
    pub fn as_reaction_emoji(&self) -> Option<ReactionEmoji> {
        emoji_of(self.emoji_id, self.emoji_name.as_deref())
    }
}

/// `POST /channels/{forum}/threads` for a forum or media channel (`StartForumThreadRequest`),
/// as the original sends it (`feat/forum/commands/ForumCommands.ts:58-73`): no `type`, no
/// nonce. With files it travels as multipart `payload_json` + `files[n]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartForumPost {
    /// The post's title, 1–100 characters.
    pub name: String,
    /// Minutes: 60, 1440, 4320 or 10080; the original sends the forum's
    /// `default_auto_archive_duration` when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_archive_duration: Option<u32>,
    /// Slowmode of the post in seconds, 0–21600.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_user: Option<u32>,
    /// At most [`MAX_APPLIED_TAGS`]; left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied_tags: Vec<Snowflake>,
    /// The starter message.
    pub message: ForumPostMessage,
}

/// The starter message of a [`StartForumPost`] (`ForumThreadMessageRequest`: a message request
/// without `message_reference`, `favorite_meme_id`, `tts` and `nonce`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForumPostMessage {
    /// Always sent, empty for a post with only files.
    #[serde(default)]
    pub content: String,
    /// Sent only when not zero (`SUPPRESS_EMBEDS`, `SUPPRESS_NOTIFICATIONS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentPayload>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sticker_ids: Vec<Snowflake>,
}

/// Answer of [`StartForumPost`] (`StartForumThreadResponse`, HTTP 201): the new post, with its
/// starter message beside the thread's fields. The starter's id is the post's id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForumPostCreated {
    #[serde(flatten)]
    pub thread: Channel,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub message: Option<Message>,
}

/// `sort_by` of a thread search (`ThreadSearchSortBySchema`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadSortBy {
    /// The server's default.
    #[default]
    LastMessageTime,
    ArchiveTime,
    /// Best match first; the original uses it with a name.
    Relevance,
    CreationTime,
}

impl ThreadSortBy {
    /// The wire string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LastMessageTime => "last_message_time",
            Self::ArchiveTime => "archive_time",
            Self::Relevance => "relevance",
            Self::CreationTime => "creation_time",
        }
    }
}

/// `sort_order` of a thread search (`ThreadSearchSortOrderSchema`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    Asc,
    /// The server's default, and what the original always sends.
    #[default]
    Desc,
}

impl SortOrder {
    /// The wire string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asc => "asc",
            Self::Desc => "desc",
        }
    }
}

/// Query of `GET /channels/{parent}/threads/search` (`ThreadSearchQuery`,
/// `ForumRequestSchemas.ts:208-240`). The default is the server's: newest activity first, 25
/// threads from offset 0, archived and active alike.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ThreadSearchQuery {
    /// Text to look for in thread names (≤100 characters); left out when empty.
    pub name: Option<String>,
    /// Tag filter; each one is a `tag` parameter.
    pub tags: Vec<Snowflake>,
    /// How several tags combine; sent only with more than one tag, as the original does.
    pub tag_setting: ForumTagSetting,
    /// `Some(true)`: archived threads only; `Some(false)`: active only; `None`: both.
    pub archived: Option<bool>,
    pub sort_by: ThreadSortBy,
    pub sort_order: SortOrder,
    /// 1–[`THREAD_SEARCH_LIMIT_MAX`]; clamped when written.
    pub limit: u8,
    /// 0–[`THREAD_SEARCH_OFFSET_MAX`]; clamped when written.
    pub offset: u32,
}

impl Default for ThreadSearchQuery {
    fn default() -> Self {
        Self {
            name: None,
            tags: Vec::new(),
            tag_setting: ForumTagSetting::MatchSome,
            archived: None,
            sort_by: ThreadSortBy::LastMessageTime,
            sort_order: SortOrder::Desc,
            limit: THREAD_SEARCH_LIMIT_MAX,
            offset: 0,
        }
    }
}

impl ThreadSearchQuery {
    /// The query pairs in the order the original writes them (`feat/forum/state/
    /// ForumPosts.ts:138-159`): `name`, each `tag`, `tag_setting` (with several tags),
    /// `archived`, `sort_by`, `sort_order`, `limit`, `offset`.
    #[must_use]
    pub fn to_query(&self) -> Vec<(&'static str, String)> {
        let mut query = Vec::with_capacity(self.tags.len() + 7);
        if let Some(name) = self.name.as_deref().filter(|name| !name.is_empty()) {
            query.push(("name", name.to_owned()));
        }
        for tag in &self.tags {
            query.push(("tag", tag.to_string()));
        }
        if self.tags.len() > 1 {
            query.push(("tag_setting", self.tag_setting.as_str().to_owned()));
        }
        if let Some(archived) = self.archived {
            query.push(("archived", archived.to_string()));
        }
        query.push(("sort_by", self.sort_by.as_str().to_owned()));
        query.push(("sort_order", self.sort_order.as_str().to_owned()));
        query.push((
            "limit",
            self.limit.clamp(1, THREAD_SEARCH_LIMIT_MAX).to_string(),
        ));
        query.push((
            "offset",
            self.offset.min(THREAD_SEARCH_OFFSET_MAX).to_string(),
        ));
        query
    }
}

/// The `code` of the HTTP 202 answer while the guild's search index is being built.
const SEARCH_INDEX_NOT_READY: &str = "SEARCH_INDEX_NOT_READY";

/// Answer of a thread search (`ThreadSearchResult`): the results, or HTTP 202 `{code:
/// "SEARCH_INDEX_NOT_READY", message, documents_indexed, retry_after}` while the server builds
/// the guild's index (`SearchIndexNotReadyError.ts`). Read from either body by its `code`.
#[derive(Clone, Debug, PartialEq)]
pub enum ThreadSearchResponse {
    Results(ThreadSearchResults),
    /// Search again after `retry_after_s` seconds. A body without `retry_after` reads as one
    /// second, as in the original (`ForumPosts.ts:125-127`).
    NotReady {
        retry_after_s: f64,
    },
}

/// A page of thread search results (`ThreadSearchResponse`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadSearchResults {
    /// In result order. Entries that do not parse are dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub threads: Vec<Channel>,
    /// The viewer's membership of each returned thread they joined.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub members: Vec<ThreadMember>,
    /// More results exist past this page.
    #[serde(default, deserialize_with = "super::null_to_default")]
    pub has_more: bool,
    /// Matches in all.
    #[serde(default, deserialize_with = "super::null_to_default")]
    pub total_results: u32,
    /// The starter of each returned post; forum and media channels only.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub first_messages: Vec<Message>,
}

impl Serialize for ThreadSearchResponse {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Results(results) => results.serialize(serializer),
            Self::NotReady { retry_after_s } => {
                #[derive(Serialize)]
                struct NotReady {
                    code: &'static str,
                    #[serde(serialize_with = "super::seconds::serialize")]
                    retry_after: Option<f64>,
                }
                NotReady {
                    code: SEARCH_INDEX_NOT_READY,
                    retry_after: Some(*retry_after_s),
                }
                .serialize(serializer)
            }
        }
    }
}

impl<'de> Deserialize<'de> for ThreadSearchResponse {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.get("code").and_then(Value::as_str) == Some(SEARCH_INDEX_NOT_READY) {
            let retry_after_s = value
                .get("retry_after")
                .and_then(Value::as_f64)
                .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
                .unwrap_or(1.0);
            return Ok(Self::NotReady { retry_after_s });
        }
        serde_json::from_value(value)
            .map(Self::Results)
            .map_err(serde::de::Error::custom)
    }
}

/// `POST /channels/{forum}/post-data` (`ThreadPostDataRequest`): 1–[`POST_DATA_MAX_IDS`] posts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostDataRequest {
    pub thread_ids: Vec<Snowflake>,
}

/// Answer of [`PostDataRequest`] (`ThreadPostDataResponse`): every requested post, by id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PostData {
    /// Entries whose key is not a post id, or whose value does not parse, are dropped.
    #[serde(default, deserialize_with = "posts_by_id")]
    pub threads: BTreeMap<Snowflake, PostDataEntry>,
}

/// Reads a map keyed by post id, dropping (with a warning) the entries that do not parse.
fn posts_by_id<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<Snowflake, PostDataEntry>, D::Error> {
    Ok(lenient_map::<D, PostDataEntry>(deserializer)?
        .into_iter()
        .filter_map(|(key, entry)| match key.parse() {
            Ok(id) => Some((id, entry)),
            Err(error) => {
                tracing::warn!(%error, "skipping a post-data entry whose key is not an id");
                None
            }
        })
        .collect())
}

/// One post of [`PostData`] (`ThreadPostDataEntryResponse`). Both members are nullable and
/// always written.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PostDataEntry {
    /// Whoever started the post; `None` when they left the guild.
    #[serde(default, deserialize_with = "lenient_option")]
    pub owner: Option<GuildMember>,
    /// The starter; `None` when it was deleted ("Original message was deleted").
    #[serde(default, deserialize_with = "lenient_option")]
    pub first_message: Option<Message>,
}
