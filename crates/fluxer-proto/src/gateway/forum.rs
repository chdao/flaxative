//! The gateway side of forums and threads (spec §18.3): op 28 `REQUEST_FORUM_UNREADS` and its
//! answer `FORUM_UNREADS` (`fluxer_gateway/src/guild/guild_request_forum_unreads.erl`), and
//! `THREAD_MEMBER_LIST_UPDATE`, the member list of a thread the session asked for with op 14
//! `thread_member_lists` (`guild_thread_subscriptions.erl:535-578`).

use serde::{Deserialize, Serialize};

use super::envelope::Envelope;
use super::member_list::MemberListPresence;
use super::opcodes::Opcode;
use crate::Timestamp;
use crate::lenient::{lenient_default, lenient_option, lenient_vec};
use crate::models::{GuildMember, is_false};
use crate::snowflake::Snowflake;

/// `d` of op 28: the unread counts of some posts of a forum or media channel. The server reads
/// the first [`FORUM_UNREADS_MAX_THREADS`](crate::models::forum::FORUM_UNREADS_MAX_THREADS)
/// distinct threads and answers with one `FORUM_UNREADS`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestForumUnreads {
    pub guild_id: Snowflake,
    /// The forum or media channel.
    pub channel_id: Snowflake,
    pub threads: Vec<ForumUnreadRequest>,
}

impl RequestForumUnreads {
    /// The op 28 frame.
    #[must_use]
    pub fn into_envelope(&self) -> Envelope {
        Envelope::new(Opcode::RequestForumUnreads, serde_json::to_value(self).ok())
    }
}

/// One post of a [`RequestForumUnreads`]: the last message the user read in it, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForumUnreadRequest {
    pub thread_id: Snowflake,
    /// Left out when the user never read the post.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ack_message_id: Option<Snowflake>,
}

/// `d` of `FORUM_UNREADS`: the answer to op 28 (`guild_request_forum_unreads.erl:279-285`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForumUnreads {
    pub guild_id: Snowflake,
    pub channel_id: Snowflake,
    /// One entry per post the server could answer for; entries that do not parse are dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub threads: Vec<ForumUnreadEntry>,
}

/// One post of [`ForumUnreads`]: `{thread_id, count}` with `count` capped at
/// [`FORUM_UNREAD_COUNT_CAP`](crate::models::forum::FORUM_UNREAD_COUNT_CAP), or `{thread_id,
/// missing: true}` when the user never read it and the server cannot count it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForumUnreadEntry {
    pub thread_id: Snowflake,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub count: Option<u32>,
    #[serde(
        default,
        deserialize_with = "lenient_default",
        skip_serializing_if = "is_false"
    )]
    pub missing: bool,
}

/// `d` of `THREAD_MEMBER_LIST_UPDATE`: the members of a thread (at most 1,000), sent after op
/// 14 named the thread in `thread_member_lists` and again when they change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadMemberListUpdate {
    pub guild_id: Snowflake,
    pub thread_id: Snowflake,
    /// Entries that do not parse are dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub members: Vec<ThreadMemberListEntry>,
}

/// One member of a [`ThreadMemberListUpdate`] (`list_member`, `guild_thread_subscriptions.erl:
/// 562-578`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadMemberListEntry {
    pub user_id: Snowflake,
    /// When they joined the thread; the server may send `null`.
    #[serde(default, deserialize_with = "lenient_option")]
    pub join_timestamp: Option<Timestamp>,
    /// [`ThreadMemberFlags`](crate::models::ThreadMemberFlags) bits.
    #[serde(default, deserialize_with = "lenient_default")]
    pub flags: u32,
    /// The guild member; `None` when they are no longer in the guild.
    #[serde(default, deserialize_with = "lenient_option")]
    pub member: Option<GuildMember>,
    /// Their presence, offline when they have none.
    #[serde(default, deserialize_with = "lenient_option")]
    pub presence: Option<MemberListPresence>,
}
