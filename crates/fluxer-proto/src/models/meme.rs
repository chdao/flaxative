//! Saved media ("memes"): `FavoriteMemeResponse` in the fork's
//! `packages/schema/src/domains/meme/MemeSchemas.ts:67-104`, as `fluxer_api`'s
//! `favorite_meme/FavoriteMemeModel.ts:9-32` writes it (every nullable field spelled out as
//! `null`). From `GET /users/@me/memes` and `FAVORITE_MEME_CREATE|UPDATE`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::gif::GifMedia;
use super::null_to_default;
use crate::Snowflake;
use crate::lenient::lenient_opt_map;

/// One saved media item. Sent with a message as `favorite_meme_id`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FavoriteMeme {
    pub id: Snowflake,
    pub user_id: Snowflake,
    pub name: String,
    #[serde(default)]
    pub alt_text: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub tags: Vec<String>,
    /// The attachment that stores the file.
    pub attachment_id: Snowflake,
    pub filename: String,
    pub content_type: String,
    #[serde(default)]
    pub content_hash: Option<String>,
    /// Bytes.
    #[serde(default, deserialize_with = "null_to_default")]
    pub size: u64,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// Seconds, for video.
    #[serde(default, serialize_with = "super::seconds::serialize")]
    pub duration: Option<f64>,
    /// Signed CDN URL; it expires.
    pub url: String,
    /// A video converted from a GIF: shown looping and muted.
    #[serde(default, deserialize_with = "null_to_default")]
    pub is_gifv: bool,
    /// The provider slug, for media saved from the GIF picker.
    #[serde(default)]
    pub gif_slug: Option<String>,
    #[serde(default)]
    pub gif_provider: Option<String>,
    /// The provider's formats, for media saved from the GIF picker. A format that does not
    /// parse is dropped.
    #[serde(default, deserialize_with = "lenient_opt_map")]
    pub media: Option<BTreeMap<String, GifMedia>>,
    /// Thumbhash, base64.
    #[serde(default)]
    pub placeholder: Option<String>,
}

/// Body of `POST /channels/{c}/messages/{m}/memes` (`CreateFavoriteMemeBodySchema`,
/// `fork:packages/schema/src/domains/meme/MemeSchemas.ts:20-25`): saves one attachment or one
/// embed's media of a message. Exactly one of `attachment_id` and `embed_index` is set.
/// The answer is the new [`FavoriteMeme`] (201).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveMemeRequest {
    /// 1–100 characters.
    pub name: String,
    /// At most 500 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_text: Option<String>,
    /// Each 1–30 characters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed_index: Option<u32>,
}
