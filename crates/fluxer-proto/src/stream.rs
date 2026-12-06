//! Screen-share streams: the stream key that names one share, and the preview upload URL of
//! `POST /streams/{key}/preview/upload-url`.
//!
//! Hand-written from the fork: `fluxer_app/src/features/voice/components/StreamKeys.ts`
//! (`getStreamKey`, `parseStreamKey`) and `StreamPreviewUploadUrlResponseSchema`
//! (`fluxer_api/src/api/channel/controllers/StreamController.ts`).

use std::fmt;
use std::str::FromStr;

use secrecy::SecretString;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::snowflake::Snowflake;
use crate::timestamp::Timestamp;

/// The fork's alias for "no guild" (`ME`); a key starting with it reads as a DM key.
const ME: &str = "@me";

/// Where a stream is: the first part of its [`StreamKey`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StreamScope {
    /// A guild voice channel: `<guild>:<channel>:<connection>`.
    Guild(Snowflake),
    /// A DM or group-DM call: `dm:<channel>:<connection>`.
    Dm,
    /// No channel known: `stream:<connection>`. The gateway and the API only accept keys of
    /// three parts, so such a key parses but is never sent ([`StreamKey::is_sendable`]).
    Orphan,
}

/// Names one screen share: the connection that shares and where it is. Written as
/// `<guild>:<channel>:<connection>`, `dm:<channel>:<connection>` or `stream:<connection>`
/// (spec §3.2). Viewers list the keys they watch in `viewer_stream_keys`, and the preview
/// endpoints take one in their path.
///
/// `channel_id` is `Some` exactly when `scope` is not [`StreamScope::Orphan`]. Serialized as
/// its text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StreamKey {
    /// Guild, DM or orphan.
    pub scope: StreamScope,
    /// The voice channel or DM; `None` only for an orphan key.
    pub channel_id: Option<Snowflake>,
    /// The sharing connection (`VoiceState::connection_id`).
    pub connection_id: String,
}

impl StreamKey {
    /// The key of `connection_id`'s share in `channel_id` (`getStreamKey` in the fork): a
    /// guild key when both a guild and a channel are given, a DM key with only a channel, and
    /// an orphan key without a channel.
    #[must_use]
    pub fn new(
        guild_id: Option<Snowflake>,
        channel_id: Option<Snowflake>,
        connection_id: impl Into<String>,
    ) -> Self {
        let scope = match (guild_id, channel_id) {
            (_, None) => StreamScope::Orphan,
            (Some(guild), Some(_)) => StreamScope::Guild(guild),
            (None, Some(_)) => StreamScope::Dm,
        };
        Self {
            scope,
            channel_id,
            connection_id: connection_id.into(),
        }
    }

    /// The guild of a guild key.
    #[must_use]
    pub fn guild_id(&self) -> Option<Snowflake> {
        match self.scope {
            StreamScope::Guild(guild) => Some(guild),
            StreamScope::Dm | StreamScope::Orphan => None,
        }
    }

    /// `stream:<connection>`: no channel is known.
    #[must_use]
    pub fn is_orphan(&self) -> bool {
        self.scope == StreamScope::Orphan
    }

    /// Whether the gateway and the API accept this key: it has three parts. An orphan key
    /// in op 4 would fail the whole op 4 (spec §3.2).
    #[must_use]
    pub fn is_sendable(&self) -> bool {
        !self.is_orphan() && self.channel_id.is_some()
    }
}

impl fmt::Display for StreamKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.scope, self.channel_id) {
            (StreamScope::Guild(guild), Some(channel)) => {
                write!(f, "{guild}:{channel}:{}", self.connection_id)
            }
            (StreamScope::Dm, Some(channel)) => write!(f, "dm:{channel}:{}", self.connection_id),
            // An orphan, or a hand-built key that broke the invariant: there is no channel
            // to write.
            _ => write!(f, "stream:{}", self.connection_id),
        }
    }
}

/// Text that is not a stream key.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not a stream key: {0:?}")]
pub struct ParseStreamKeyError(String);

impl FromStr for StreamKey {
    type Err = ParseStreamKeyError;

    /// `parseStreamKey` of the fork, stricter where this type needs it: the guild and the
    /// channel must be snowflakes and the connection id must not be empty.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || ParseStreamKeyError(text.to_owned());
        let parts: Vec<&str> = text.split(':').collect();
        let (scope, channel, connection) = match parts.as_slice() {
            ["stream", connection] => (StreamScope::Orphan, None, *connection),
            [first, channel, connection] => {
                let channel: Snowflake = channel.parse().map_err(|_| error())?;
                let scope = match *first {
                    "dm" | ME => StreamScope::Dm,
                    guild => StreamScope::Guild(guild.parse().map_err(|_| error())?),
                };
                (scope, Some(channel), *connection)
            }
            _ => return Err(error()),
        };
        if connection.is_empty() {
            return Err(error());
        }
        Ok(Self {
            scope,
            channel_id: channel,
            connection_id: connection.to_owned(),
        })
    }
}

impl Serialize for StreamKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for StreamKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// `StreamPreviewUploadUrlResponseSchema`: where to `PUT` the sharer's preview JPEG.
///
/// The URL is presigned: it is the credential, so it is a [`SecretString`], `Debug` does not
/// print it and the type has no `Serialize`. Cache it until 60 s before `expires_at`.
#[derive(Clone)]
pub struct StreamPreviewUploadUrl {
    /// Presigned URL; the upload carries no `Authorization` header.
    pub upload_url: SecretString,
    /// HTTP method of the upload; always `PUT` today.
    pub method: String,
    /// `Content-Type` the upload must carry (`image/jpeg`).
    pub content_type: String,
    /// When the URL stops working.
    pub expires_at: Timestamp,
    /// Seconds the URL was valid for when issued.
    pub expires_in: u32,
    /// Largest preview, in bytes, the URL accepts.
    pub max_bytes: u32,
}

impl fmt::Debug for StreamPreviewUploadUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamPreviewUploadUrl")
            .field("upload_url", &"<redacted>")
            .field("method", &self.method)
            .field("content_type", &self.content_type)
            .field("expires_at", &self.expires_at)
            .field("expires_in", &self.expires_in)
            .field("max_bytes", &self.max_bytes)
            .finish()
    }
}

impl<'de> Deserialize<'de> for StreamPreviewUploadUrl {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// The wire form. Deliberately without `Debug`: it holds the URL in the clear until
        /// it is wrapped below.
        #[derive(Deserialize)]
        #[serde(rename = "StreamPreviewUploadUrl")]
        struct Wire {
            upload_url: String,
            method: String,
            content_type: String,
            expires_at: Timestamp,
            expires_in: u32,
            max_bytes: u32,
        }

        let wire = Wire::deserialize(deserializer)?;
        Ok(Self {
            upload_url: SecretString::from(wire.upload_url),
            method: wire.method,
            content_type: wire.content_type,
            expires_at: wire.expires_at,
            expires_in: wire.expires_in,
            max_bytes: wire.max_bytes,
        })
    }
}

/// Body of `POST /streams/{key}/preview/upload-url` (`StreamPreviewUploadUrlBodySchema`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamPreviewUploadUrlRequest {
    /// The channel the stream is in.
    pub channel_id: Snowflake,
    /// MIME type of the preview; the client sends `image/jpeg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

/// Body of `POST /streams/{key}/preview` (`StreamPreviewUploadBodySchema`): the preview
/// inline, for when the presigned upload is not available.
///
/// `Debug` prints the size of the thumbnail, not its content.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamPreviewUploadRequest {
    /// The channel the stream is in.
    pub channel_id: Snowflake,
    /// The JPEG, base64-encoded.
    pub thumbnail: String,
    /// MIME type of the preview; the client sends `image/jpeg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

impl fmt::Debug for StreamPreviewUploadRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamPreviewUploadRequest")
            .field("channel_id", &self.channel_id)
            .field("thumbnail_len", &self.thumbnail.len())
            .field("content_type", &self.content_type)
            .finish()
    }
}
