//! Threads (`packages/schema/src/domains/channel/ThreadSchemas.ts`,
//! `ThreadRequestSchemas.ts`): a thread is a [`Channel`] of type 10, 11 or 12 with the thread
//! fields of `ThreadChannelFields`; the user's membership is a [`ThreadMember`]. The gateway
//! payloads are shaped by `fluxer_api/src/api/channel/services/thread/ThreadDispatch.ts` and
//! `fluxer_gateway/src/guild/guild_thread_view.erl`.

use serde::{Deserialize, Serialize};

use super::{Channel, null_to_default};
use crate::lenient::{lenient_option, lenient_vec};
use crate::{ChannelType, Snowflake, Timestamp};

pub use super::message::MessageThreadMetadata as ThreadMetadata;

/// A user's membership in a thread (`ThreadMemberResponse`). On a thread channel or a
/// message's `thread` it is the viewer's own, with `muted` and `mute_config`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadMember {
    /// The thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<Snowflake>,
    /// When the user last joined.
    pub join_timestamp: Timestamp,
    #[serde(default, deserialize_with = "null_to_default")]
    pub flags: u32,
    /// The viewer has muted the thread.
    #[serde(default, deserialize_with = "null_to_default")]
    pub muted: bool,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub mute_config: Option<ThreadMuteConfig>,
    /// Set on `THREAD_MEMBER_UPDATE` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
}

/// How long a thread is muted (`ThreadMuteConfig`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMuteConfig {
    /// `None`: until unmuted.
    #[serde(default, deserialize_with = "lenient_option")]
    pub end_time: Option<Timestamp>,
    /// Seconds.
    #[serde(default, deserialize_with = "null_to_default")]
    pub selected_time_window: u32,
}

/// `d` of `THREAD_LIST_SYNC`: the threads of a guild the user can see (all of them, the joined
/// ones, or those of `channel_ids`) and the user's memberships in them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadListSync {
    pub guild_id: Snowflake,
    /// Entries that do not parse are dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub threads: Vec<Channel>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub members: Vec<ThreadMember>,
    /// The parent channels synced, when the sync covers only some.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_ids: Option<Vec<Snowflake>>,
}

/// `d` of `THREAD_MEMBERS_UPDATE`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadMembersUpdate {
    /// The thread.
    pub id: Snowflake,
    pub guild_id: Snowflake,
    /// Approximate, capped at 50.
    #[serde(default, deserialize_with = "null_to_default")]
    pub member_count: u32,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub added_members: Vec<ThreadMember>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub removed_member_ids: Vec<Snowflake>,
}

/// `POST /channels/{c}/messages/{m}/threads` (`StartThreadFromMessageRequest`). The thread
/// gets the message's id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadCreateFromMessage {
    /// 1–100 characters.
    pub name: String,
    /// Minutes: 60, 1440, 4320 (the server's default) or 10080.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_archive_duration: Option<u32>,
}

/// `POST /channels/{c}/threads` (`StartThreadRequest`), a thread without a starter message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadCreate {
    /// 1–100 characters.
    pub name: String,
    /// `PublicThread`, `PrivateThread` or `AnnouncementThread`.
    #[serde(rename = "type")]
    pub r#type: ChannelType,
    /// Private threads: whether members may add others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invitable: Option<bool>,
    /// Minutes: 60, 1440, 4320 or 10080.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_archive_duration: Option<u32>,
}

/// Answer of `GET /guilds/{g}/threads/active` (`ActiveThreadsResponse`,
/// `S/channel/ThreadRequestSchemas.ts:109-112`): the guild's active threads the user can see,
/// and the user's membership of each one they joined.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActiveThreads {
    /// Entries that do not parse are dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub threads: Vec<Channel>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub members: Vec<ThreadMember>,
}

/// Answer of `GET /channels/{parent}/threads/archived/public`, `…/archived/private` and
/// `GET /channels/{parent}/users/@me/threads/archived/private` (`ArchivedThreadsResponse`,
/// `S/channel/ThreadRequestSchemas.ts:114-118`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArchivedThreads {
    /// Newest archived first. Entries that do not parse are dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub threads: Vec<Channel>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub members: Vec<ThreadMember>,
    /// Another page exists.
    #[serde(default, deserialize_with = "null_to_default")]
    pub has_more: bool,
}

/// Query of the public and private archived-thread lists (`ArchivedThreadsQuery`,
/// `ThreadRequestSchemas.ts:93-96`): threads archived before `before`, newest first. (The
/// user's own private list pages by thread id instead, `JoinedArchivedThreadsQuery`.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ArchivedThreadsQuery {
    /// The `archive_timestamp` of the last thread of the previous page; `None` for the first.
    pub before: Option<Timestamp>,
    /// 2–100 (the server's default is 50); clamped when written.
    pub limit: u8,
}

impl ArchivedThreadsQuery {
    /// The query pairs: `before` as an ISO 8601 timestamp, then `limit`.
    #[must_use]
    pub fn to_query(&self) -> Vec<(&'static str, String)> {
        let mut query = Vec::with_capacity(2);
        if let Some(before) = self.before {
            query.push(("before", before.to_string()));
        }
        query.push((
            "limit",
            self.limit
                .clamp(
                    super::forum::THREAD_ARCHIVED_LIMIT_MIN,
                    super::forum::THREAD_ARCHIVED_LIMIT_MAX,
                )
                .to_string(),
        ));
        query
    }
}

/// `PATCH /channels/{thread}` (`ChannelUpdatePublicThreadRequestBody` /
/// `ChannelUpdatePrivateThreadRequestBody`, `S/channel/ChannelRequestSchemas.ts:370-378`): only
/// the fields that are set are written. `invitable` is for private threads only,
/// `applied_tags` for forum and media posts only; `flags` carries a post's `PINNED`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditThreadRequest {
    /// 1–100 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Close (`true`) or open again (`false`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    /// Lock (MANAGE_THREADS) or unlock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
    /// Private threads: whether members may add others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invitable: Option<bool>,
    /// Minutes: 60, 1440, 4320 or 10080.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_archive_duration: Option<u32>,
    /// Slowmode in seconds, 0–21600.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_user: Option<u32>,
    /// Forum and media posts: the full new set of tags (at most 5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_tags: Option<Vec<Snowflake>>,
    /// Channel flags; only `PINNED` on a forum or media post is settable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<u32>,
}

/// `PATCH /channels/{thread}/thread-members/@me/settings` (`ThreadMemberSettingsRequest`,
/// `S/user/UserRequestSchemas.ts:455-461`): only the fields that are set are written.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMemberSettingsPatch {
    /// The notification level: exactly one of `ThreadMemberFlags::{ALL_MESSAGES,
    /// ONLY_MENTIONS, NO_MESSAGES}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    /// `None`: unchanged (left out). `Some(None)`: cleared (`null`). `Some(Some(_))`: set.
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub mute_config: Option<Option<ThreadMuteConfig>>,
}
