//! Stickers sent with a message (`MessageStickerResponse`,
//! `fork:packages/schema/src/domains/message/MessageResponseSchemas.ts`; the wire key on a
//! message is `stickers`).

use serde::{Deserialize, Serialize};

use super::null_to_default;
use crate::Snowflake;

/// A sticker as a message carries it. The image is
/// `{media}/stickers/{id}.webp?size=160|320[&animated=true]`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StickerItem {
    pub id: Snowflake,
    #[serde(default, deserialize_with = "null_to_default")]
    pub name: String,
    /// The server always writes it.
    #[serde(default, deserialize_with = "null_to_default")]
    pub animated: bool,
}
