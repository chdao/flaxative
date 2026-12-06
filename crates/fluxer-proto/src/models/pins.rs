//! Pinned messages (`GET /channels/{id}/messages/pins`; `ChannelPinsQuerySchema` and
//! `ChannelPinsResponse`, `fork:packages/schema/src/domains/message/
//! {MessageRequestSchemas.ts:461-470, MessageResponseSchemas.ts:177-194}`).

use serde::{Deserialize, Serialize};

use super::Message;
use crate::Timestamp;
use crate::lenient::lenient_vec;

/// Query of `GET /channels/{id}/messages/pins`. The cursor is a time, not a message id: the
/// `pinned_at` of the oldest pin already shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinsQuery {
    /// 1–50.
    pub limit: u8,
    /// Pins made before this instant (an ISO 8601 timestamp on the wire).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Timestamp>,
}

/// A page of pins, newest first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinsPage {
    /// Entries that do not parse are dropped.
    #[serde(deserialize_with = "lenient_vec")]
    pub items: Vec<PinnedMessage>,
    pub has_more: bool,
}

/// One pin (`ChannelPinResponse`). The message comes without `referenced_message` and
/// `reactions`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinnedMessage {
    pub message: Message,
    pub pinned_at: Timestamp,
}
