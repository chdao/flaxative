//! Message attachments (`MessageAttachmentResponse`,
//! `fork:packages/schema/src/domains/message/MessageResponseSchemas.ts:23-47`).

use serde::{Deserialize, Serialize};

use super::{is_false, null_to_default, seconds};
use crate::{Snowflake, Timestamp};

bitflags::bitflags! {
    /// Attachment flags (`MessageAttachmentFlags`, `fork:packages/constants/src/ChannelConstants.ts`).
    ///
    /// [`Attachment::flags`] holds the raw `u32`; compare with [`AttachmentFlags::bits`].
    /// Embed media use the same bits for explicit content and animation.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct AttachmentFlags: u32 {
        const IS_SPOILER = 1 << 3;
        const CONTAINS_EXPLICIT_MEDIA = 1 << 4;
        const IS_ANIMATED = 1 << 5;

        // Keep bits this client does not model instead of truncating them.
        const _ = !0;
    }
}

/// A file attached to a message.
///
/// `url` is signed and expires (`expires_at`); `POST /attachments/refresh-urls` re-signs it. Treat
/// it as a credential: never log it. An attachment without a URL (the server may send `null`)
/// reads as an empty string.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: Snowflake,
    #[serde(default, deserialize_with = "null_to_default")]
    pub filename: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Alt text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// Size in bytes.
    #[serde(default, deserialize_with = "null_to_default")]
    pub size: u64,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub url: String,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub proxy_url: String,
    /// Pixels; absent for audio and for files that are not images or videos.
    #[serde(
        default,
        deserialize_with = "crate::lenient::lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub width: Option<u32>,
    #[serde(
        default,
        deserialize_with = "crate::lenient::lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub height: Option<u32>,
    /// Thumbhash of the image, base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// [`AttachmentFlags`] bits.
    #[serde(default, deserialize_with = "null_to_default")]
    pub flags: u32,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub nsfw: bool,
    /// Seconds, for audio and video.
    #[serde(
        default,
        deserialize_with = "crate::lenient::lenient_option",
        serialize_with = "seconds::serialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub duration: Option<f64>,
    /// Audio waveform of a voice message, base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform: Option<String>,
    /// When `url` stops working.
    #[serde(
        default,
        deserialize_with = "crate::lenient::lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub expires_at: Option<Timestamp>,
    /// The file is gone from storage; only its metadata is left.
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "is_false"
    )]
    pub expired: bool,
    /// The hash of the content (`content_hash`, nullish; `MessageResponseSchemas.ts:29`):
    /// how saved media recognises a file it already has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
}

impl Attachment {
    /// Shown blurred until clicked (`IS_SPOILER`).
    #[must_use]
    pub fn is_spoiler(&self) -> bool {
        AttachmentFlags::from_bits_retain(self.flags).contains(AttachmentFlags::IS_SPOILER)
    }

    /// An animated image (`IS_ANIMATED`), as the original decides it
    /// (`feat/channel/components/embeds/attachments/Attachment.tsx:68`).
    #[must_use]
    pub fn is_animated(&self) -> bool {
        AttachmentFlags::from_bits_retain(self.flags).contains(AttachmentFlags::IS_ANIMATED)
    }
}

/// Leaves out the signed URLs.
impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attachment")
            .field("id", &self.id)
            .field("filename", &self.filename)
            .field("content_type", &self.content_type)
            .field("size", &self.size)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("flags", &self.flags)
            .field("duration", &self.duration)
            .field("expired", &self.expired)
            .finish_non_exhaustive()
    }
}
