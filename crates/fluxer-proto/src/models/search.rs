//! Message search (`POST /search/messages`; `GlobalSearchMessagesRequest` and
//! `MessageSearchResponse`, `fork:packages/schema/src/domains/message/
//! {MessageRequestSchemas.ts:214-307, MessageResponseSchemas.ts:208-233}`).

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::{Channel, Message};
use crate::Snowflake;
use crate::lenient::lenient_vec;

/// Body of `POST /search/messages`. Every field is optional and left off the wire while unset
/// or empty; the server's defaults apply (25 hits, page 1, newest first, no NSFW).
///
/// `author_type` (`user`, `bot`, `webhook`) and `embed_type` (`image`, `video`, `sound`,
/// `article`) filters are plain strings: the search UI only passes through what the user typed.
/// The `cursor` form of paging (`search_after`) is not used: the original pages by number.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchRequest {
    /// 1–25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hits_per_page: Option<u8>,
    /// 1–400.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contents: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exact_phrases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channel_id: Vec<Snowflake>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_channel_id: Vec<Snowflake>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub author_type: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_author_type: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub author_id: Vec<Snowflake>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_author_id: Vec<Snowflake>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<Snowflake>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_mentions: Vec<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_everyone: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub has: Vec<SearchHas>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_has: Vec<SearchHas>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub embed_type: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_embed_type: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub embed_provider: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_embed_provider: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub link_hostname: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_link_hostname: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachment_filename: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_attachment_filename: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachment_extension: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_attachment_extension: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_by: Option<SearchSortBy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_order: Option<SearchSortOrder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_nsfw: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<SearchScope>,
    /// The channel the search was started from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_channel_id: Option<Snowflake>,
    /// The guild the search was started from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_guild_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channel_ids: Vec<Snowflake>,
}

/// A content filter of [`SearchRequest::has`] (`MessageContentType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchHas {
    /// An uploaded image.
    Image,
    /// An uploaded audio file.
    Sound,
    /// An uploaded video.
    Video,
    /// Any upload.
    File,
    Sticker,
    /// A link preview or rich embed.
    Embed,
    /// A URL typed in the text.
    Link,
    Poll,
    /// A forward.
    Snapshot,
}

/// `sort_by` (`MessageSortField`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchSortBy {
    #[default]
    Timestamp,
    Relevance,
}

/// `sort_order` (`MessageSortOrder`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchSortOrder {
    Asc,
    #[default]
    Desc,
}

/// `scope` (`MessageSearchScope`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchScope {
    /// The current channel or community.
    #[default]
    Current,
    OpenDms,
    AllDms,
    AllGuilds,
    All,
    OpenDmsAndAllGuilds,
}

/// Answer of `POST /search/messages`: the results, or `{indexing: true}` with HTTP 200 while
/// the server indexes a channel for the first time (try again shortly).
#[derive(Clone, Debug, PartialEq)]
pub enum SearchResponse {
    Results(SearchResults),
    Indexing,
}

/// A page of search results (`MessageSearchResultsResponse`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchResults {
    /// Without `referenced_message`. Entries that do not parse are dropped.
    #[serde(deserialize_with = "lenient_vec")]
    pub messages: Vec<Message>,
    /// The channels the messages are in.
    #[serde(deserialize_with = "lenient_vec")]
    pub channels: Vec<Channel>,
    /// Matches in all.
    pub total: u32,
    pub hits_per_page: u32,
    pub page: u32,
    /// The viewer's thread memberships of [`threads`](Self::threads); typed with threads.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub members: Vec<Value>,
    /// The threads that hold returned messages, when the viewer can see threads.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub threads: Vec<Channel>,
}

impl Serialize for SearchResponse {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Results(results) => results.serialize(serializer),
            Self::Indexing => {
                #[derive(Serialize)]
                struct Indexing {
                    indexing: bool,
                }
                Indexing { indexing: true }.serialize(serializer)
            }
        }
    }
}

impl<'de> Deserialize<'de> for SearchResponse {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.get("indexing").and_then(Value::as_bool) == Some(true) {
            return Ok(Self::Indexing);
        }
        serde_json::from_value(value)
            .map(Self::Results)
            .map_err(serde::de::Error::custom)
    }
}
