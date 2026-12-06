//! Attachment metadata of a send and the presigned upload flow
//! (`fork:packages/schema/src/domains/message/{AttachmentSchemas,AttachmentUploadSchemas}.ts`,
//! `fork:fluxer_api/src/api/channel/services/AttachmentUploadService.ts`).
//!
//! The two upload paths, chosen by the discovery document's
//! `features.presigned_attachment_uploads`:
//!
//! - multipart: `POST /channels/{id}/messages` as `multipart/form-data` with `payload_json`
//!   (the [`SendMessageRequest`](super::SendMessageRequest)) and `files[n]`; each
//!   [`AttachmentPayload`] has `id: n`.
//! - presigned: [`PresignRequest`] → [`PresignResponse`]; `PUT` each URL (no auth header);
//!   [`CompleteUploadsRequest`] for multipart uploads; then the send, whose attachments carry
//!   `upload_filename`, `file_size` and `content_type`.
//!
//! Presigned URLs are credentials: they are [`SecretString`]s, `Debug` does not print them and
//! the types that hold them have no `Serialize`.

use std::fmt;

use secrecy::SecretString;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::null_to_default;
use crate::Snowflake;

/// One attachment of a send or an edit (`ClientAttachmentRequest`,
/// `ClientUploadedAttachmentRequest`, `ClientAttachmentReferenceRequest`), as the original
/// builds it (`fork:fluxer_app/src/features/messaging/utils/MessageAttachmentUtils.ts:29-38`,
/// `state/MessageQueue.tsx:691-699`): `title` is the file name, `flags` is always sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentPayload {
    pub id: AttachmentPayloadId,
    pub filename: String,
    /// The presigned upload's key; presigned path only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_filename: Option<String>,
    /// Bytes; presigned path only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size: Option<u64>,
    /// MIME type; required with `upload_filename`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Alt text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// [`AttachmentFlags`](super::AttachmentFlags) bits (`IS_SPOILER` 8).
    #[serde(default, deserialize_with = "null_to_default")]
    pub flags: u32,
    /// A voice message's length in whole seconds, rounded up (`Math.ceil(att.duration)`,
    /// `MessageAttachmentUtils.ts:36`); not sent when `None` (#298).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<u32>,
    /// A voice message's waveform, base64 (`MessageAttachmentUtils.ts:37`); not sent when `None`
    /// (#298).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform: Option<String>,
}

/// What an [`AttachmentPayload`] refers to: a new file by its index (the multipart part
/// `files[n]`, or the presigned upload's `id`), or, in an edit, an attachment the message
/// already has.
///
/// Both travel as decimal strings, as the original sends them (`id: String(index)`,
/// `MessageAttachmentUtils.ts:31`); the server coerces either (`coerceNumberFromString`).
/// On input a JSON number or a string that fits in an `i32` is an index, a larger one a
/// snowflake.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AttachmentPayloadId {
    Index(u32),
    Snowflake(Snowflake),
}

impl Serialize for AttachmentPayloadId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Index(index) => serializer.collect_str(index),
            Self::Snowflake(id) => id.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for AttachmentPayloadId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct IdVisitor;

        impl Visitor<'_> for IdVisitor {
            type Value = AttachmentPayloadId;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an attachment index or snowflake, as a number or decimal string")
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(match u32::try_from(value) {
                    Ok(index) if index <= INDEX_MAX => AttachmentPayloadId::Index(index),
                    _ => AttachmentPayloadId::Snowflake(Snowflake(value)),
                })
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
                u64::try_from(value)
                    .map_err(|_| E::custom("negative attachment id"))
                    .and_then(|value| self.visit_u64(value))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                value
                    .parse::<u64>()
                    .map_err(|_| E::invalid_value(de::Unexpected::Str(value), &self))
                    .and_then(|value| self.visit_u64(value))
            }
        }

        deserializer.deserialize_any(IdVisitor)
    }
}

/// The largest index (`Int32Type` on the server).
const INDEX_MAX: u32 = i32::MAX.unsigned_abs();

/// An index that travels as a decimal string and is read from a number or a string.
mod index_string {
    use serde::{Deserialize, Deserializer, Serializer};

    use super::AttachmentPayloadId;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde calls serialize_with with a reference"
    )]
    pub(super) fn serialize<S: Serializer>(value: &u32, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
        match AttachmentPayloadId::deserialize(deserializer)? {
            AttachmentPayloadId::Index(index) => Ok(index),
            AttachmentPayloadId::Snowflake(_) => {
                Err(serde::de::Error::custom("attachment index out of range"))
            }
        }
    }
}

/// Body of `POST /channels/{id}/attachments` (`PresignedAttachmentUploadRequest`, 1–10 items),
/// as the original builds it (`fork:fluxer_app/src/features/messaging/upload/
/// AttachmentUploadPlan.ts:81-88`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresignRequest {
    pub attachments: Vec<PresignItem>,
}

/// One file of a [`PresignRequest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresignItem {
    /// The index the send will use for this file; a decimal string on the wire.
    #[serde(with = "index_string")]
    pub id: u32,
    pub filename: String,
    pub file_size: u64,
    pub content_type: String,
}

/// Answer of `POST /channels/{id}/attachments` (`PresignedAttachmentUploadResponse`): one plan
/// per requested file. No `Serialize`: it holds presigned URLs.
#[derive(Clone, Debug, Deserialize)]
pub struct PresignResponse {
    pub attachments: Vec<PresignedUpload>,
}

/// How to upload one file (`PresignedAttachmentUploadResponseItem`,
/// `AttachmentUploadService.ts:228-285`). The echo of the request (`filename`, `file_size`)
/// is not kept.
#[derive(Clone)]
pub struct PresignedUpload {
    /// The [`PresignItem::id`] it answers.
    pub id: u32,
    /// The key the send's [`AttachmentPayload::upload_filename`] names.
    pub upload_filename: String,
    /// The MIME type the server derived from the file name (not the one requested). A
    /// singlepart URL signs it, so the `PUT` must send exactly this `Content-Type`, as the
    /// original does (`fork:fluxer_app/src/features/messaging/upload/AttachmentUploadPlan.ts:121-126`).
    /// Empty when the server leaves it out.
    pub content_type: String,
    pub upload_mode: UploadMode,
}

/// The two upload modes (`upload_mode` on the wire).
#[derive(Clone)]
pub enum UploadMode {
    /// One `PUT` of the whole file (at most 10 MiB).
    Singlepart { upload_url: SecretString },
    /// One `PUT` per part, then `POST /channels/{id}/attachments/complete`.
    Multipart {
        /// Names the upload in [`CompleteUpload`].
        upload_id: String,
        /// Bytes of every part but the last.
        part_size: u64,
        parts: Vec<UploadPart>,
    },
}

/// One part of a multipart upload.
#[derive(Clone)]
pub struct UploadPart {
    /// 1-based; the parts are completed in this order.
    pub part_number: u32,
    pub upload_url: SecretString,
}

impl fmt::Debug for PresignedUpload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PresignedUpload")
            .field("id", &self.id)
            .field("upload_filename", &self.upload_filename)
            .field("content_type", &self.content_type)
            .field("upload_mode", &self.upload_mode)
            .finish()
    }
}

impl fmt::Debug for UploadMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Singlepart { .. } => f
                .debug_struct("Singlepart")
                .field("upload_url", &"<redacted>")
                .finish(),
            Self::Multipart {
                upload_id,
                part_size,
                parts,
            } => f
                .debug_struct("Multipart")
                .field("upload_id", upload_id)
                .field("part_size", part_size)
                .field("parts", parts)
                .finish(),
        }
    }
}

impl fmt::Debug for UploadPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadPart")
            .field("part_number", &self.part_number)
            .field("upload_url", &"<redacted>")
            .finish()
    }
}

impl<'de> Deserialize<'de> for PresignedUpload {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// The wire form. Deliberately without `Debug`: it holds the URLs in the clear until
        /// they are wrapped below.
        #[derive(Deserialize)]
        #[serde(rename = "PresignedUpload")]
        struct Wire {
            #[serde(with = "index_string")]
            id: u32,
            upload_filename: String,
            #[serde(default)]
            content_type: String,
            #[serde(flatten)]
            mode: WireMode,
        }

        #[derive(Deserialize)]
        #[serde(tag = "upload_mode", rename_all = "lowercase")]
        enum WireMode {
            Singlepart {
                upload_url: String,
            },
            Multipart {
                upload_id: String,
                part_size: u64,
                parts: Vec<WirePart>,
            },
        }

        #[derive(Deserialize)]
        struct WirePart {
            part_number: u32,
            upload_url: String,
        }

        let wire = Wire::deserialize(deserializer)?;
        let upload_mode = match wire.mode {
            WireMode::Singlepart { upload_url } => UploadMode::Singlepart {
                upload_url: SecretString::from(upload_url),
            },
            WireMode::Multipart {
                upload_id,
                part_size,
                parts,
            } => UploadMode::Multipart {
                upload_id,
                part_size,
                parts: parts
                    .into_iter()
                    .map(|part| UploadPart {
                        part_number: part.part_number,
                        upload_url: SecretString::from(part.upload_url),
                    })
                    .collect(),
            },
        };
        Ok(Self {
            id: wire.id,
            upload_filename: wire.upload_filename,
            content_type: wire.content_type,
            upload_mode,
        })
    }
}

/// Body of `POST /channels/{id}/attachments/complete` (`CompleteMultipartAttachmentUploadRequest`):
/// the multipart uploads to finalise before the send.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompleteUploadsRequest {
    pub uploads: Vec<CompleteUpload>,
}

/// One finished multipart upload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompleteUpload {
    pub upload_filename: String,
    pub upload_id: String,
}

/// Answer of `POST /channels/{id}/attachments/complete`
/// (`CompleteMultipartAttachmentUploadResponse`, `AttachmentUploadSchemas.ts:93-101`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompleteUploadsResponse {
    pub uploads: Vec<CompletedUpload>,
}

/// One finalised multipart upload: the key the send names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletedUpload {
    pub upload_filename: String,
}

/// Body of `POST /attachments/refresh-urls` (`RefreshAttachmentUrlsRequest`,
/// `fork:packages/schema/src/domains/message/AttachmentSchemas.ts:58-64`): 1 to
/// [`RefreshUrlsRequest::MAX_URLS`] URLs of at most 2048 characters.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshUrlsRequest {
    pub attachment_urls: Vec<String>,
}

impl RefreshUrlsRequest {
    /// The most URLs one request may carry.
    pub const MAX_URLS: usize = 50;
}

/// Answer of `POST /attachments/refresh-urls` (`RefreshAttachmentUrlsResponse`,
/// `AttachmentSchemas.ts:68-83`, `fork:fluxer_api/src/api/attachment/AttachmentController.ts:31-35`):
/// one entry per requested URL, in the order requested.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshUrlsResponse {
    pub refreshed_urls: Vec<RefreshedUrl>,
}

/// One re-signed attachment URL. A URL that is not an attachment URL of the instance comes
/// back unchanged. Signed URLs are credentials: `Debug` does not print them.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshedUrl {
    /// The URL exactly as it was sent.
    pub original: String,
    /// The same URL with a fresh signature.
    pub refreshed: String,
}

impl fmt::Debug for RefreshUrlsRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshUrlsRequest")
            .field("attachment_urls", &self.attachment_urls.len())
            .finish()
    }
}

impl fmt::Debug for RefreshUrlsResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshUrlsResponse")
            .field("refreshed_urls", &self.refreshed_urls)
            .finish()
    }
}

impl fmt::Debug for RefreshedUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshedUrl")
            .field("original", &"<redacted>")
            .field("refreshed", &"<redacted>")
            .finish()
    }
}
