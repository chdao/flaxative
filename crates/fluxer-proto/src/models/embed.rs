//! Message embeds (`MessageEmbedResponse`,
//! `fork:packages/schema/src/domains/message/EmbedSchemas.ts`; written by
//! `fork:fluxer_messages/src/types.rs`, `ApiMessageEmbedResponse`).
//!
//! Everything but `type` is optional and every nested object is read leniently: a member that
//! does not parse (a negative width, a timestamp that is not one, a media object without its
//! `url`) costs that member, never the embed or the message.

use serde::{Deserialize, Serialize};

use super::{is_false, null_to_default, seconds};
use crate::lenient::{lenient_option, lenient_vec};
use crate::{EmbedType, Timestamp};

/// An embed: a link unfurl, a bot's rich embed, an image or video preview.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Embed {
    #[serde(rename = "type", default)]
    pub r#type: EmbedType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Sidebar colour, `0xRRGGBB`.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub color: Option<u32>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub timestamp: Option<Timestamp>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub author: Option<EmbedAuthor>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub provider: Option<EmbedProvider>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub thumbnail: Option<EmbedMedia>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub image: Option<EmbedMedia>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub video: Option<EmbedMedia>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub audio: Option<EmbedMedia>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub footer: Option<EmbedFooter>,
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub fields: Vec<EmbedField>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub nsfw: bool,
    /// Nested embeds an unfurler generated (a quoted post); at most one, never nested further.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub children: Vec<Embed>,
}

/// An image, video, audio clip or thumbnail of an embed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EmbedMedia {
    /// The original URL.
    pub url: String,
    /// The media proxy's URL; load this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub width: Option<u32>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub height: Option<u32>,
    /// Alt text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Thumbhash, base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// Seconds.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        serialize_with = "seconds::serialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub duration: Option<f64>,
    /// `EmbedMediaFlags`: the [`AttachmentFlags`](super::AttachmentFlags) bits
    /// `CONTAINS_EXPLICIT_MEDIA` and `IS_ANIMATED`.
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_zero"
    )]
    pub flags: u32,
    /// The hash of the content (`content_hash`, nullish; `EmbedSchemas.ts:33`): how saved
    /// media recognises a file it already has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls skip_serializing_if with a reference"
)]
fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbedAuthor {
    #[serde(default, deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_icon_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbedProvider {
    #[serde(default, deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbedFooter {
    #[serde(default, deserialize_with = "null_to_default")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_icon_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbedField {
    #[serde(default, deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub value: String,
    /// The server always writes it.
    #[serde(default, deserialize_with = "null_to_default")]
    pub inline: bool,
}
