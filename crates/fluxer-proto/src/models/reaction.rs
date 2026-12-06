//! Reactions on a message (`MessageReactionResponse`,
//! `fork:packages/schema/src/domains/message/MessageResponseSchemas.ts`; written by
//! `fork:fluxer_messages/src/types.rs`, `ApiMessageReactionResponse`).

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::{is_false, null_to_default};
use crate::Snowflake;

/// One emoji's reactions on a message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    pub emoji: ReactionEmoji,
    #[serde(default, deserialize_with = "null_to_default")]
    pub count: u32,
    /// The current user reacted with this emoji.
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub me: bool,
}

/// The emoji of a reaction: a Unicode emoji (`id` is `None`, `name` is the emoji itself) or a
/// custom emoji (`id` and its `name`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ReactionEmoji {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Snowflake>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub animated: bool,
}

impl ReactionEmoji {
    /// What identifies the emoji in a reaction route: the Unicode emoji, or `name:id` for a
    /// custom one.
    #[must_use]
    pub fn key(&self) -> String {
        match self.id {
            Some(id) => format!("{}:{id}", self.name),
            None => self.name.clone(),
        }
    }

    /// [`key`](Self::key) encoded as one URL path segment, byte for byte as the original's
    /// `encodeURIComponent` (`feat/messaging/commands/ReactionCommands.tsx:163`): everything but
    /// `A-Z a-z 0-9 - _ . ! ~ * ' ( )` becomes `%XX` of its UTF-8 bytes.
    #[must_use]
    pub fn path_segment(&self) -> String {
        let key = self.key();
        let mut out = String::with_capacity(key.len() * 3);
        for byte in key.bytes() {
            if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
                out.push(char::from(byte));
            } else {
                // Writing to a String cannot fail.
                let _ = write!(out, "%{byte:02X}");
            }
        }
        out
    }
}
