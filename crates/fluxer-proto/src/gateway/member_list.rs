//! The member list of a guild channel, which the server sends only to a session that asks for
//! it: op 14 ([`LazyRequest`]) and its answer, the `GUILD_MEMBER_LIST_UPDATE` dispatch
//! ([`GuildMemberListUpdate`]).
//!
//! `READY` and `GUILD_CREATE` carry only the session's own member and the members in voice;
//! everyone else, with their presence, arrives in the member list. In the fork:
//!
//! - the web app sends op 14 from `GatewayGuildSubscriptionSynchronizer.ts` (`{active, sync}`
//!   when a guild is selected) and `MemberSidebar.ts` / `useMemberListSubscription.ts`
//!   (`member_list_channels` for the channel whose member list is shown, first `[[0, 99]]`);
//! - the server answers in `guild_subscription_handler.erl` (`dispatch_lazy_subscribe_sync`)
//!   and resends the subscribed ranges on every change (`guild_member_list_sync_batch.erl`),
//!   built by `guild_member_list_read.erl` (`build_sync_response`, `sync_op`,
//!   `member_item`) and `guild_member_list_connected.erl` (`add_presence_to_member`).

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use super::envelope::Envelope;
use super::opcodes::Opcode;
use crate::lenient::{lenient_option, lenient_vec};
use crate::models::{Activity, CustomStatus, GuildMember, UserRef, null_to_default};
use crate::{Snowflake, UserStatus};

/// Rows in one range: a range is `[start, start + 99]` (`MEMBER_LIST_RANGE_MAX_SPAN` = 99 in
/// the fork's `GatewayConstants.ts`).
pub const MEMBER_LIST_RANGE_ROWS: u64 = 100;
/// Ranges the server keeps per channel; it drops the rest (`limit_lazy_subscribe_ranges`).
pub const MEMBER_LIST_MAX_RANGES: usize = 10;
/// The highest `end` of a range the server accepts (`MEMBER_LIST_RANGE_MAX_END`).
pub const MEMBER_LIST_RANGE_MAX_END: u64 = 100_000;

/// `d` of op 14: the subscription options of each guild, keyed by guild id. The server merges
/// what one request says into what earlier ones said, guild by guild and option by option.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LazyRequest {
    pub subscriptions: BTreeMap<Snowflake, GuildSubscription>,
}

impl LazyRequest {
    /// A request about one guild.
    #[must_use]
    pub fn guild(guild_id: Snowflake, subscription: GuildSubscription) -> Self {
        Self {
            subscriptions: BTreeMap::from([(guild_id, subscription)]),
        }
    }

    /// The op 14 frame.
    #[must_use]
    pub fn into_envelope(&self) -> Envelope {
        Envelope::new(Opcode::LazyRequest, serde_json::to_value(self).ok())
    }
}

/// One guild's options in a [`LazyRequest`] (`GatewayGuildSubscription` in the fork's
/// `GatewaySubscriptionLedger.ts`). `None` leaves an option as it was; it is not written.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GuildSubscription {
    /// Active: the session gets the guild's messages, typing and member events even when the
    /// guild has more than 250 members (smaller guilds are always active).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    /// Asks for a `GUILD_SYNC` of the guild, unless the session already had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<bool>,
    /// Whether `TYPING_START` is delivered, overriding `active`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typing: Option<bool>,
    /// The member list windows, by channel. A non-empty list subscribes that channel's list
    /// and drops the session's other member lists (in this guild and in any other); an empty
    /// one unsubscribes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_list_channels: Option<BTreeMap<Snowflake, Vec<MemberListRange>>>,
    /// Users whose `PRESENCE_UPDATE`s the session wants (at most 1,000); replaces the
    /// previous set. The web app fills it only for open profiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<Snowflake>>,
    /// Subscribe to every thread of the guild the session can see (`true`, answered by a
    /// `THREAD_LIST_SYNC`) or only to the joined ones (`false`). The original sends `true` for
    /// the selected thread-enabled guild (`feat/threads/state/ThreadSubscriptions.ts:38-125`,
    /// `guild_unified_subscriptions.erl:140-165`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<bool>,
    /// The threads whose member lists the session wants (at most 10), answered by
    /// `THREAD_MEMBER_LIST_UPDATE`; replaces the previous set, empty unsubscribes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_member_lists: Option<Vec<Snowflake>>,
}

/// An inclusive window of list rows, `[start, end]`, with `end - start` at most 99. Rows count
/// group headers as well as members.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MemberListRange(pub u64, pub u64);

impl MemberListRange {
    /// The `index`-th window of [`MEMBER_LIST_RANGE_ROWS`] rows: `[0, 99]`, `[100, 199]`, ….
    #[must_use]
    pub fn window(index: u64) -> Self {
        let start = index.saturating_mul(MEMBER_LIST_RANGE_ROWS);
        Self(start, start.saturating_add(MEMBER_LIST_RANGE_ROWS - 1))
    }

    /// What the web app accepts in an update (`isValidRange` in `GuildMemberListUpdate.ts`):
    /// `start <= end <= MEMBER_LIST_RANGE_MAX_END` and at most 100 rows.
    #[must_use]
    pub fn is_valid(self) -> bool {
        let Self(start, end) = self;
        start <= end && end <= MEMBER_LIST_RANGE_MAX_END && end - start < MEMBER_LIST_RANGE_ROWS
    }
}

/// `d` of `GUILD_MEMBER_LIST_UPDATE`: the subscribed ranges of a channel's member list, sent
/// once after the subscription and again whenever the list changes (a presence, a member, a
/// role or the channel's permissions).
///
/// The rows are group headers and members in display order: hoisted roles (highest first),
/// then `online`, then `offline`, each header followed by its members. The `groups` give the
/// layout of the whole list, also of the rows outside the subscribed ranges.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuildMemberListUpdate {
    pub guild_id: Snowflake,
    /// The list id: the channel id as a string (`"0"` for the guild-wide list).
    pub id: String,
    /// The channel, when the server says it (it does on every update of a channel list).
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub channel_id: Option<Snowflake>,
    /// Members who can view the channel.
    #[serde(default, deserialize_with = "null_to_default")]
    pub member_count: u64,
    /// Of those, the ones online.
    #[serde(default, deserialize_with = "null_to_default")]
    pub online_count: u64,
    /// The groups with members, in list order. The `offline` group is left out when it has
    /// more than 1,000 members, and its members with it.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub groups: Vec<MemberListGroup>,
    /// What changed: today always [`MemberListOp::Sync`]s, one per subscribed range.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub ops: Vec<MemberListOp>,
}

impl GuildMemberListUpdate {
    /// The channel the list belongs to: `channel_id`, else the list id read as a channel id.
    #[must_use]
    pub fn channel(&self) -> Option<Snowflake> {
        self.channel_id
            .or_else(|| self.id.parse().ok().filter(|id| *id != Snowflake(0)))
    }
}

/// A group header: a hoisted role id, `online` or `offline`, and how many members it has.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberListGroup {
    pub id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub count: u64,
}

/// What a [`MemberListGroup`] collects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemberListGroupId {
    /// Online members whose highest hoisted role is this one.
    Role(Snowflake),
    /// Online members without a hoisted role.
    Online,
    /// Everyone offline.
    Offline,
    /// An id this client does not understand.
    Unknown,
}

impl MemberListGroup {
    /// What the group collects.
    #[must_use]
    pub fn kind(&self) -> MemberListGroupId {
        match self.id.as_str() {
            "online" => MemberListGroupId::Online,
            "offline" => MemberListGroupId::Offline,
            id => id
                .parse()
                .map_or(MemberListGroupId::Unknown, MemberListGroupId::Role),
        }
    }
}

/// One operation of a [`GuildMemberListUpdate`]. The fork's server only sends `SYNC`, and its
/// client ignores any other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MemberListOp {
    /// The rows of `range` are `items`, from `range.0` on; the rows of the range that the
    /// items do not reach are empty.
    Sync {
        range: MemberListRange,
        items: Vec<MemberListItem>,
    },
    /// Any other `op`.
    #[serde(other)]
    Unknown,
}

/// One row of a `SYNC`. An entry that is neither a readable group nor a readable member is
/// [`MemberListItem::Unreadable`] rather than an error: it still takes its row, so the rows
/// after it stay where the server put them, and the rest of the list is kept.
#[derive(Clone, Debug, PartialEq)]
pub enum MemberListItem {
    Group(MemberListGroup),
    Member(Box<MemberListMember>),
    Unreadable,
}

impl<'de> Deserialize<'de> for MemberListItem {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let Value::Object(mut item) = Value::deserialize(deserializer)? else {
            tracing::warn!("member list item is not an object; keeping its row empty");
            return Ok(Self::Unreadable);
        };
        let parsed = if let Some(group) = item.remove("group") {
            serde_json::from_value(group).map(Self::Group)
        } else if let Some(member) = item.remove("member") {
            serde_json::from_value(member).map(|member| Self::Member(Box::new(member)))
        } else {
            tracing::warn!("member list item has neither group nor member; keeping its row empty");
            return Ok(Self::Unreadable);
        };
        Ok(parsed.unwrap_or_else(|error| {
            tracing::warn!(%error, "skipping a malformed member list item");
            Self::Unreadable
        }))
    }
}

impl Serialize for MemberListItem {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut item = Map::new();
        let value =
            |inner: Result<Value, serde_json::Error>| inner.map_err(serde::ser::Error::custom);
        match self {
            Self::Group(group) => {
                item.insert("group".to_owned(), value(serde_json::to_value(group))?);
            }
            Self::Member(member) => {
                item.insert("member".to_owned(), value(serde_json::to_value(member))?);
            }
            Self::Unreadable => {}
        }
        item.serialize(serializer)
    }
}

/// A member row: the guild member (with the full user) and their presence in the guild.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemberListMember {
    #[serde(flatten)]
    pub member: GuildMember,
    /// `None` when the server sent none or it does not parse.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub presence: Option<MemberListPresence>,
}

/// The presence on a member row. The server's offline presence (anyone who is offline,
/// invisible or has no session in the guild) is `{"status": "offline", "mobile": false,
/// "afk": false}` with no `user`; an online one is the full presence object, user included.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemberListPresence {
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub user: Option<UserRef>,
    /// A missing or `null` status reads as [`UserStatus::Offline`].
    #[serde(default = "offline", deserialize_with = "status_or_offline")]
    pub status: UserStatus,
    #[serde(default, deserialize_with = "null_to_default")]
    pub mobile: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub afk: bool,
    /// `null`, absent and unreadable read the same ([`CustomStatus::from_json`]).
    #[serde(
        default,
        deserialize_with = "crate::models::presence::custom_status",
        skip_serializing_if = "Option::is_none"
    )]
    pub custom_status: Option<CustomStatus>,
    /// What the user is playing, read as [`Presence::activities`](crate::models::Presence::activities).
    /// The offline row of a member whose presence the guild does not hold has no key: none.
    #[serde(
        default,
        deserialize_with = "crate::models::activity::activities",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub activities: Vec<Activity>,
}

fn offline() -> UserStatus {
    UserStatus::Offline
}

fn status_or_offline<'de, D: Deserializer<'de>>(deserializer: D) -> Result<UserStatus, D::Error> {
    Ok(Option::<UserStatus>::deserialize(deserializer)?.unwrap_or_else(offline))
}
