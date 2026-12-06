//! Payloads of the text chat dispatches that are more than a few ids: reactions
//! (`fork:fluxer_api/src/api/channel/services/interaction/MessageReactionService.ts:431-500`,
//! decorated by `fork:fluxer_gateway/src/guild/guild_dispatch*.erl` and batched by
//! `fork:fluxer_gateway/src/session/session_dispatch_voice.erl`).
//!
//! The client identifies with `DEBOUNCE_MESSAGE_REACTIONS` ([`super::IDENTIFY_FLAGS`]), so the
//! gateway holds reaction adds for 650 ms and sends each message's batch as one
//! `MESSAGE_REACTION_ADD_MANY` ([`ReactionAddMany`]), or as a plain `MESSAGE_REACTION_ADD` when
//! the batch has one entry. A remove that arrives while its add is still buffered cancels the
//! add: neither is sent.

use serde::{Deserialize, Deserializer, Serialize};

use crate::lenient::{lenient_option, lenient_vec};
use crate::models::{GuildMember, Message, ReactionEmoji, SavedMessage};
use crate::snowflake::Snowflake;

/// `d` of `MESSAGE_REACTION_ADD` and `MESSAGE_REACTION_REMOVE`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReactionEvent {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// Guild channels only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    /// Who reacted or removed their reaction.
    pub user_id: Snowflake,
    pub emoji: ReactionEmoji,
    /// The session that made the change, in DMs only (the guild process strips it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The reactor as a guild member (with `user`), in guilds. A member that does not parse
    /// reads as `None`.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub member: Option<Box<GuildMember>>,
}

/// `d` of `MESSAGE_REACTION_ADD_MANY`: the reactions added to one message during one buffer
/// window, oldest first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReactionAddMany {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    /// Entries that do not parse are dropped.
    #[serde(deserialize_with = "lenient_vec")]
    pub reactions: Vec<ReactionAddManyEntry>,
}

/// One reaction of a [`ReactionAddMany`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReactionAddManyEntry {
    pub user_id: Snowflake,
    pub emoji: ReactionEmoji,
    /// In guilds, when the guild knew the member.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub member: Option<Box<GuildMember>>,
}

/// Reads the `d` of `SAVED_MESSAGE_CREATE`, which is the saved message itself
/// (`UserContentService.ts:114-123`), as the list entry the server would return for it.
pub(super) fn saved_message_from_message<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Box<SavedMessage>, D::Error> {
    Message::deserialize(deserializer).map(|message| Box::new(SavedMessage::from_message(message)))
}
