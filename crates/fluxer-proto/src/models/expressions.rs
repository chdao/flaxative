//! Guild emoji and stickers (`GuildEmojiResponse`, `GuildStickerResponse` in the fork's
//! `packages/schema/src/domains/guild/GuildEmojiSchemas.ts:9-33`). They arrive with the guild
//! (`READY`, `GUILD_CREATE`, `GET /guilds/{id}`), as full lists in `GUILD_EMOJIS_UPDATE` /
//! `GUILD_STICKERS_UPDATE`, and from `GET /guilds/{id}/emojis|stickers` (with the uploader as
//! `user`, not read). The deprecated, always-false `nsfw` is not read either.

use serde::{Deserialize, Serialize};

use super::null_to_default;
use crate::Snowflake;

/// A guild's custom emoji. Shown from `{media}/emojis/{id}.webp`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildEmoji {
    pub id: Snowflake,
    pub name: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub animated: bool,
}

/// A guild's sticker. Shown from `{media}/stickers/{id}.webp`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildSticker {
    pub id: Snowflake,
    pub name: String,
    /// Empty when the sticker has none.
    #[serde(default, deserialize_with = "null_to_default")]
    pub description: String,
    /// Autocomplete and search terms.
    #[serde(default, deserialize_with = "null_to_default")]
    pub tags: Vec<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub animated: bool,
}
