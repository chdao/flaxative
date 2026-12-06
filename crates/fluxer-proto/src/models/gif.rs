//! GIFs, which the client fetches through the server (`GifResponse` and friends in the fork's
//! `packages/schema/src/domains/gif/GifSchemas.ts:36-88`; the server's own types are
//! `fluxer_gifs/src/types.rs:70-100`): `GET /gifs/featured`, `/gifs/trending`,
//! `/gifs/search`. The provider is named by the discovery document ([`GifConfig`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::null_to_default;
use crate::lenient::{lenient_map, lenient_option, lenient_vec};

/// One GIF (`GifResponse`). `id` and `slug` are the provider's, not snowflakes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gif {
    pub id: String,
    /// What `POST /gifs/register-share` and favourites refer to.
    pub slug: String,
    pub provider: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub title: String,
    /// The provider's page for the GIF.
    #[serde(default, deserialize_with = "null_to_default")]
    pub url: String,
    /// The best format the server chose.
    pub src: String,
    pub proxy_src: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub width: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub height: u32,
    /// Every format by name (`mp4`, `tinywebp`, `mediumgif`, ...); any may be missing. A
    /// format that does not parse is dropped.
    #[serde(default, deserialize_with = "lenient_map")]
    pub media: BTreeMap<String, GifMedia>,
    /// Thumbhash, base64, when the media proxy made one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

/// One format of a [`Gif`] (`GifMediaFormat`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GifMedia {
    pub src: String,
    pub proxy_src: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub width: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub height: u32,
}

/// `GET /gifs/featured` (`GifFeaturedResponse`). Read leniently: a GIF or category that does
/// not parse costs that entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GifFeatured {
    #[serde(default, deserialize_with = "lenient_vec")]
    pub gifs: Vec<Gif>,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub categories: Vec<GifCategory>,
}

/// A featured search term with a preview (`GifCategoryTagResponse`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GifCategory {
    /// The search term, translated for display.
    pub name: String,
    pub src: String,
    pub proxy_src: String,
    /// The top result for the term; `null` when there was none.
    #[serde(default, deserialize_with = "lenient_option")]
    pub gif: Option<Gif>,
}

/// The discovery document's `gif` (`InstanceGifSchema`,
/// `packages/schema/src/domains/instance/InstanceSchemas.ts:267-275`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GifConfig {
    /// Machine name (`klipy`).
    pub provider: String,
    /// Shown in the picker (`Klipy`).
    pub display_name: String,
    /// Whether a "Powered by …" mark must be shown.
    #[serde(default, deserialize_with = "null_to_default")]
    pub attribution_required: bool,
}
