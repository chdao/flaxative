//! Read states (`ReadStateResponse` in `fork:packages/schema/src/domains/gateway/GatewaySchemas.ts`).

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::{is_false, null_to_default, opt_decimal_u64};
use crate::lenient::lenient_vec;
use crate::{Snowflake, Timestamp};

/// The most an unread count says: `100` means "100 or more" (unread counts spec §5.3,
/// `UNREAD_COUNT_CAP` in the fork's `UnreadCountConstants.ts`). A larger value reads as this.
pub const UNREAD_COUNT_CAP: u32 = 100;

/// How far the current user has read one channel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReadState {
    /// The channel id.
    pub id: Snowflake,
    #[serde(default, deserialize_with = "null_to_default")]
    pub mention_count: u32,
    /// The last message read; `None` if the channel was never read.
    #[serde(default)]
    pub last_message_id: Option<Snowflake>,
    #[serde(default)]
    pub last_pin_timestamp: Option<Timestamp>,
    /// Orders updates to the same read state; a decimal string on the wire.
    #[serde(
        default,
        with = "opt_decimal_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub version: Option<u64>,
    /// How many messages of the channel are newer than
    /// [`last_message_id`](Self::last_message_id), up to [`UNREAD_COUNT_CAP`] ("that many or
    /// more"). Only a server with the `unread_counts` capability sends it, only in `READY`, and
    /// only on the rows it counted: `None` means "not counted", never zero (unread counts spec
    /// §5.3). Read leniently: a value that is not a non-negative integer is `None`, a larger
    /// one is [`UNREAD_COUNT_CAP`]. Left out when `None`.
    #[serde(
        default,
        deserialize_with = "lenient_unread_count",
        skip_serializing_if = "Option::is_none"
    )]
    pub unread_count: Option<u32>,
    /// The horizon of [`unread_count`](Self::unread_count): every message up to this id is in
    /// the count, so a live message with a larger id is one to add. Read leniently: what is not
    /// an id (`0` included) is `None`. Left out when `None`.
    #[serde(
        default,
        deserialize_with = "lenient_snowflake",
        skip_serializing_if = "Option::is_none"
    )]
    pub unread_through: Option<Snowflake>,
}

/// Reads an unread count: a non-negative JSON integer, capped at [`UNREAD_COUNT_CAP`];
/// anything else is `None`.
fn lenient_unread_count<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u32>, D::Error> {
    Ok(unread_count_of(&Value::deserialize(deserializer)?))
}

fn unread_count_of(value: &Value) -> Option<u32> {
    let count = value.as_u64()?;
    Some(u32::try_from(count).map_or(UNREAD_COUNT_CAP, |count| count.min(UNREAD_COUNT_CAP)))
}

/// Reads an unread count that must be there: as [`lenient_unread_count`], but what is not a
/// count fails, so that [`UnreadCountsResponse`] drops the entry.
fn required_unread_count<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    unread_count_of(&Value::deserialize(deserializer)?)
        .ok_or_else(|| serde::de::Error::custom("unread_count is not a non-negative integer"))
}

/// Reads an id leniently: what is not a snowflake, and `0`, is `None`.
fn lenient_snowflake<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Snowflake>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value::<Snowflake>(value)
        .ok()
        .filter(|id| id.0 != 0))
}

/// Body of `POST /read-states/unread-counts` (unread counts spec §5.4, the fork only): 1 to
/// [`UnreadCountsRequest::MAX_CHANNELS`] community channels to count. Build several with
/// [`UnreadCountsRequest::batches`]. Sent only to a server whose live `READY` listed
/// `unread_counts`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadCountsRequest {
    pub channel_ids: Vec<Snowflake>,
}

impl UnreadCountsRequest {
    /// The most channels one request may carry (`UNREAD_COUNT_MAX_CHANNELS`).
    pub const MAX_CHANNELS: usize = 100;

    /// Splits channel ids into requests of at most [`UnreadCountsRequest::MAX_CHANNELS`], in
    /// order; none gives no request (the server refuses an empty list).
    #[must_use]
    pub fn batches(channel_ids: impl IntoIterator<Item = Snowflake>) -> Vec<UnreadCountsRequest> {
        let mut batches: Vec<UnreadCountsRequest> = Vec::new();
        for channel_id in channel_ids {
            match batches.last_mut() {
                Some(batch) if batch.channel_ids.len() < Self::MAX_CHANNELS => {
                    batch.channel_ids.push(channel_id);
                }
                _ => batches.push(UnreadCountsRequest {
                    channel_ids: vec![channel_id],
                }),
            }
        }
        batches
    }
}

/// Answer of `POST /read-states/unread-counts`: one entry per channel the server counted. A
/// channel that was asked for and is missing is unknown, not viewable, a DM or a thread; the
/// answer never says which. An entry that does not parse is dropped, the others are kept.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadCountsResponse {
    #[serde(default, deserialize_with = "lenient_vec")]
    pub unread_counts: Vec<UnreadCountEntry>,
}

/// One entry of [`UnreadCountsResponse`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadCountEntry {
    pub channel_id: Snowflake,
    /// The read marker the server counted from; `None` when the user has no read state for the
    /// channel (then every message counts, up to [`UNREAD_COUNT_CAP`]).
    #[serde(default)]
    pub last_message_id: Option<Snowflake>,
    /// Messages newer than the marker, capped at [`UNREAD_COUNT_CAP`] (a larger value reads as
    /// the cap; one that is not a non-negative integer drops the entry).
    #[serde(deserialize_with = "required_unread_count")]
    pub unread_count: u32,
    /// As [`ReadState::unread_through`]; `None` for a channel without messages.
    #[serde(default)]
    pub unread_through: Option<Snowflake>,
}

/// Body of `POST /read-states/ack` (`ReadStateAckRequest`,
/// `fork:packages/schema/src/domains/channel/ChannelRequestSchemas.ts:440-452`): 1 to
/// [`ReadStatesAck::MAX_ENTRIES`] acknowledgements. Build several with
/// [`ReadStatesAck::batches`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadStatesAck {
    pub read_states: Vec<ReadStateAckEntry>,
}

impl ReadStatesAck {
    /// The most entries one request may carry.
    pub const MAX_ENTRIES: usize = 100;

    /// Splits acknowledgements into requests of at most [`ReadStatesAck::MAX_ENTRIES`], in
    /// order; none gives no request (the server refuses an empty list).
    #[must_use]
    pub fn batches(entries: impl IntoIterator<Item = ReadStateAckEntry>) -> Vec<ReadStatesAck> {
        let mut batches: Vec<ReadStatesAck> = Vec::new();
        for entry in entries {
            match batches.last_mut() {
                Some(batch) if batch.read_states.len() < Self::MAX_ENTRIES => {
                    batch.read_states.push(entry);
                }
                _ => batches.push(ReadStatesAck {
                    read_states: vec![entry],
                }),
            }
        }
        batches
    }
}

/// One entry of [`ReadStatesAck`]. An automatic ack sends the two ids; "Mark as unread" sends
/// `manual: true` and the mentions left after the marker (`ReadStateCommands.ts:19-68`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadStateAckEntry {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_count: Option<u32>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub manual: bool,
}

/// Body of `POST /read-states/ack-bulk` (`ReadStateAckBulkRequest`, 204), the fallback for
/// the automatic entries when `/read-states/ack` answers 404 or 405: one request for all of
/// them (`ReadStates.ts` `postLegacyAckEntries`). At most [`ReadStatesAck::MAX_ENTRIES`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadStatesAckBulk {
    pub read_states: Vec<ReadStateAckBulkEntry>,
}

impl ReadStatesAckBulk {
    /// The automatic entries of `acks` (not `manual`), in order; empty when all are manual.
    #[must_use]
    pub fn automatic(acks: &ReadStatesAck) -> Self {
        ReadStatesAckBulk {
            read_states: acks
                .read_states
                .iter()
                .filter(|entry| !entry.manual)
                .map(|entry| ReadStateAckBulkEntry {
                    channel_id: entry.channel_id,
                    message_id: entry.message_id,
                })
                .collect(),
        }
    }
}

/// One entry of [`ReadStatesAckBulk`]: the channel and its last read message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadStateAckBulkEntry {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
}

/// Body of `POST /channels/{c}/messages/{m}/ack` (`MessageAckRequest`), the fallback when
/// `/read-states/ack` answers 404 or 405, for the manual entries (`ReadStates.ts`
/// `postLegacyAckEntries`). The default is the automatic ack's `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AckBody {
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub manual: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_count: Option<u32>,
}
