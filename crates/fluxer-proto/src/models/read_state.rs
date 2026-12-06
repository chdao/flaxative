//! Read states (`ReadStateResponse` in `fork:packages/schema/src/domains/gateway/GatewaySchemas.ts`).

use serde::{Deserialize, Serialize};

use super::{is_false, null_to_default, opt_decimal_u64};
use crate::{Snowflake, Timestamp};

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
