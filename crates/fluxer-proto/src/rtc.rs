//! Data messages clients exchange inside a voice room, on the LiveKit data channel.
//!
//! One topic matters to a voice-only client: [`CODEC_NEGOTIATION_TOPIC`]. Every client
//! advertises there which codecs it can encode and decode (op 1, [`SelectProtocol`]), and a
//! client that shares its screen announces the video codec it picked (op 14,
//! [`SessionUpdate`]). A participant that has not advertised within 3000 ms of being seen
//! counts as "unknown" and restricts every sharer to the compatibility codecs, so a client
//! that never shares or watches video still has to send [`SelectProtocol::voice_only`].
//!
//! Hand-written from the fork:
//! `fluxer_app/src/features/voice/engine/ScreenShareCodecNegotiation.ts` (message shapes,
//! limits, `parseMessage` and its validators) and
//! `fluxer_app/src/features/voice/utils/ScreenShareCodecSelection.ts` (the codec table).
//! A screen-sharing client advertises what it really encodes and decodes
//! ([`SelectProtocol::with_capabilities`]). The second topic, [`MIGRATION_TOPIC`], is
//! receive-only in the fork; [`MigrationMessage::parse`] recognises its messages so that they
//! can be dropped without error.
//!
//! Messages are UTF-8 JSON, sent reliably. This module only describes them: when to send
//! one is decided in `flaxative-core`, and sending is `flaxative-voice`.

use serde_json::{Map, Value, json};

/// Topic of the codec-negotiation messages (`PROTOCOL_TOPIC` in the fork).
pub const CODEC_NEGOTIATION_TOPIC: &str = "fluxer.rtc.codec-negotiation.v1";

/// Largest message, in bytes, a client accepts on the topic (16 KiB).
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024;

/// Most codec advertisements in one message.
pub const MAX_CODEC_ADVERTS: usize = 16;

/// Longest `rtc_connection_id` and `media_session_id`, in UTF-16 code units like the fork's
/// `String#length`.
pub const MAX_IDENTIFIER_CHARS: usize = 256;

/// Most entries in `experiments`.
pub const MAX_EXPERIMENTS: usize = 16;

/// Longest experiment name, in UTF-16 code units.
pub const MAX_EXPERIMENT_NAME_CHARS: usize = 128;

const OP_SELECT_PROTOCOL: u64 = 1;
const OP_SESSION_UPDATE: u64 = 14;
const PROTOCOL: &str = "livekit";
const MODE: &str = "livekit-sfu";

/// Why a payload on [`CODEC_NEGOTIATION_TOPIC`] or [`MIGRATION_TOPIC`] was not accepted. The fork drops such a
/// message silently; so does the caller here (log at debug at most). Never a reason to leave
/// the room.
#[derive(Debug, thiserror::Error)]
pub enum RtcError {
    /// A zero-length payload.
    #[error("empty codec-negotiation message")]
    Empty,
    /// Over the topic's size limit ([`MAX_MESSAGE_BYTES`], or
    /// [`MAX_MIGRATION_MESSAGE_BYTES`] on [`MIGRATION_TOPIC`]); the payload was not parsed.
    #[error("data-channel message of {len} bytes is over the size limit of its topic")]
    TooLarge {
        /// Size of the payload.
        len: usize,
    },
    /// Not UTF-8, or not JSON.
    #[error("codec-negotiation message is not JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// JSON that breaks one of the fork's validation rules; the text names the member.
    #[error("invalid codec-negotiation message: {0}")]
    Invalid(&'static str),
}

/// A codec name of the protocol. The spelling on the wire is case-sensitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CodecName {
    /// `opus`, the only audio codec.
    Opus,
    /// `AV1`.
    Av1,
    /// `H265`.
    H265,
    /// `H264`.
    H264,
    /// `VP9`.
    Vp9,
    /// `VP8`.
    Vp8,
}

impl CodecName {
    /// The name as it is written on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Opus => "opus",
            Self::Av1 => "AV1",
            Self::H265 => "H265",
            Self::H264 => "H264",
            Self::Vp9 => "VP9",
            Self::Vp8 => "VP8",
        }
    }

    /// Whether this is an audio or a video codec.
    #[must_use]
    pub const fn kind(self) -> CodecKind {
        match self {
            Self::Opus => CodecKind::Audio,
            Self::Av1 | Self::H265 | Self::H264 | Self::Vp9 | Self::Vp8 => CodecKind::Video,
        }
    }

    fn from_wire(name: &str) -> Option<Self> {
        [
            Self::Opus,
            Self::Av1,
            Self::H265,
            Self::H264,
            Self::Vp9,
            Self::Vp8,
        ]
        .into_iter()
        .find(|codec| codec.as_str() == name)
    }
}

/// `type` of a codec advertisement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CodecKind {
    /// `audio`.
    Audio,
    /// `video`.
    Video,
}

impl CodecKind {
    /// The kind as it is written on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Video => "video",
        }
    }
}

/// One codec a client advertises (`FluxerCodecAdvertisement`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CodecAdvert {
    /// The codec.
    pub name: CodecName,
    /// `type` on the wire. A message whose `type` does not match `name` is rejected, so this
    /// always equals `name.kind()` after [`CodecMessage::parse`].
    pub kind: CodecKind,
    /// RTP payload type.
    pub payload_type: u8,
    /// RTP payload type of the retransmission stream; video codecs only.
    pub rtx_payload_type: Option<u8>,
    /// Preference; higher is preferred.
    pub priority: u16,
    /// Whether the client can send this codec. A message that leaves the member out reads as
    /// `false`, as the fork tests `encode === true`.
    pub encode: bool,
    /// Whether the client can receive this codec; absent reads as `false`.
    pub decode: bool,
}

impl CodecAdvert {
    fn to_json(self) -> Value {
        let mut advert = Map::new();
        advert.insert("name".to_owned(), json!(self.name.as_str()));
        advert.insert("type".to_owned(), json!(self.kind.as_str()));
        advert.insert("payload_type".to_owned(), json!(self.payload_type));
        if let Some(rtx) = self.rtx_payload_type {
            advert.insert("rtx_payload_type".to_owned(), json!(rtx));
        }
        advert.insert("priority".to_owned(), json!(self.priority));
        advert.insert("encode".to_owned(), json!(self.encode));
        advert.insert("decode".to_owned(), json!(self.decode));
        Value::Object(advert)
    }

    /// `isCodecAdvertisement` of the fork.
    fn from_json(value: &Value) -> Result<Self, RtcError> {
        let advert = value
            .as_object()
            .ok_or(RtcError::Invalid("a codec advertisement is not an object"))?;
        let name = advert
            .get("name")
            .and_then(Value::as_str)
            .and_then(CodecName::from_wire)
            .ok_or(RtcError::Invalid("codec name"))?;
        let kind = match advert.get("type").and_then(Value::as_str) {
            Some("audio") => CodecKind::Audio,
            Some("video") => CodecKind::Video,
            _ => return Err(RtcError::Invalid("codec type")),
        };
        if kind != name.kind() {
            return Err(RtcError::Invalid("codec type does not match its name"));
        }
        let payload_type =
            bounded(advert.get("payload_type")).ok_or(RtcError::Invalid("codec payload_type"))?;
        let rtx_payload_type = match advert.get("rtx_payload_type") {
            None => None,
            present => Some(bounded(present).ok_or(RtcError::Invalid("codec rtx_payload_type"))?),
        };
        let priority =
            bounded(advert.get("priority")).ok_or(RtcError::Invalid("codec priority"))?;
        Ok(Self {
            name,
            kind,
            payload_type,
            rtx_payload_type,
            priority,
            encode: optional_bool(advert.get("encode"), "codec encode")?,
            decode: optional_bool(advert.get("decode"), "codec decode")?,
        })
    }
}

/// Op 1 `SELECT_PROTOCOL`: what a client can encode and decode. Sent on connect, for every
/// participant that joins, after a reconnect, and once in answer to the first op 1 of each
/// participant. `protocol` (`livekit`) and `data.mode` (`livekit-sfu`) are fixed and not kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectProtocol {
    /// 1 to [`MAX_CODEC_ADVERTS`] advertisements.
    pub codecs: Vec<CodecAdvert>,
    /// Identifies this client's connection to the room (`rtc_<uuid>`); 1 to
    /// [`MAX_IDENTIFIER_CHARS`] characters when set.
    pub rtc_connection_id: Option<String>,
    /// Experiment names; the fork always sends none.
    pub experiments: Vec<String>,
}

impl SelectProtocol {
    /// The advertisement of a client that sends and receives audio only: opus both ways, and
    /// every video codec of the fork's table with `encode` and `decode` false.
    ///
    /// `rtc_connection_id` is `rtc_<uuid v4>`, generated once per room connection by the
    /// caller. Other clients drop the message unless it is 1 to [`MAX_IDENTIFIER_CHARS`]
    /// characters.
    #[must_use]
    pub fn voice_only(rtc_connection_id: String) -> SelectProtocol {
        Self::with_capabilities(rtc_connection_id, &[], &[])
    }

    /// The advertisement of a client that can encode the video codecs in `encode` and
    /// decode those in `decode` (`buildScreenShareCodecAdvertisements` of the fork): opus both
    /// ways, then every video codec of the fork's table in its order (AV1, H265, H264, VP9,
    /// VP8) with its payload types and priority, `encode` and `decode` set from the
    /// arguments. The order of the arguments and an `Opus` in them do not matter.
    ///
    /// Claim only what this build really decodes: a sharer picks a codec every viewer
    /// advertises (spec §3.4). With both lists empty this is [`SelectProtocol::voice_only`].
    #[must_use]
    pub fn with_capabilities(
        rtc_connection_id: String,
        encode: &[CodecName],
        decode: &[CodecName],
    ) -> SelectProtocol {
        let video = |name, payload_type: u8, priority| CodecAdvert {
            name,
            kind: CodecKind::Video,
            payload_type,
            rtx_payload_type: Some(payload_type + 1),
            priority,
            encode: encode.contains(&name),
            decode: decode.contains(&name),
        };
        SelectProtocol {
            codecs: vec![
                CodecAdvert {
                    name: CodecName::Opus,
                    kind: CodecKind::Audio,
                    payload_type: 120,
                    rtx_payload_type: None,
                    priority: 1000,
                    encode: true,
                    decode: true,
                },
                video(CodecName::Av1, 101, 5000),
                video(CodecName::H265, 105, 4000),
                video(CodecName::H264, 103, 3000),
                video(CodecName::Vp9, 109, 2000),
                video(CodecName::Vp8, 107, 1000),
            ],
            rtc_connection_id: Some(rtc_connection_id),
            experiments: Vec::new(),
        }
    }

    /// The message as the UTF-8 JSON to publish, reliably, on [`CODEC_NEGOTIATION_TOPIC`].
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        json!({
            "op": OP_SELECT_PROTOCOL,
            "d": {
                "protocol": PROTOCOL,
                "data": {"mode": MODE},
                "codecs": adverts_to_json(&self.codecs),
                "rtc_connection_id": self.rtc_connection_id,
                "experiments": self.experiments,
            }
        })
        .to_string()
        .into_bytes()
    }

    /// `isSelectProtocolMessage` of the fork, on the message's `d`.
    fn from_json(d: &Map<String, Value>) -> Result<Self, RtcError> {
        if d.get("protocol").and_then(Value::as_str) != Some(PROTOCOL) {
            return Err(RtcError::Invalid("protocol"));
        }
        let mode = d
            .get("data")
            .and_then(Value::as_object)
            .and_then(|data| data.get("mode"))
            .and_then(Value::as_str);
        if mode != Some(MODE) {
            return Err(RtcError::Invalid("data.mode"));
        }
        let codecs = adverts_from_json(d.get("codecs"))?;
        let rtc_connection_id = match d.get("rtc_connection_id") {
            Some(Value::Null) => None,
            other => Some(
                bounded_string(other, MAX_IDENTIFIER_CHARS)
                    .ok_or(RtcError::Invalid("rtc_connection_id"))?,
            ),
        };
        let experiments = d
            .get("experiments")
            .and_then(Value::as_array)
            .filter(|list| list.len() <= MAX_EXPERIMENTS)
            .ok_or(RtcError::Invalid("experiments"))?
            .iter()
            .map(|name| bounded_string(Some(name), MAX_EXPERIMENT_NAME_CHARS))
            .collect::<Option<Vec<String>>>()
            .ok_or(RtcError::Invalid("experiment name"))?;
        Ok(Self {
            codecs,
            rtc_connection_id,
            experiments,
        })
    }
}

/// `reason` of a [`SessionUpdate`]: what made the sharer evaluate its codec.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NegotiationReason {
    /// `connected`.
    Connected,
    /// `data`: another participant's message arrived.
    Data,
    /// `participant-connected`.
    ParticipantConnected,
    /// `participant-disconnected`.
    ParticipantDisconnected,
    /// `reconnected`.
    Reconnected,
    /// `manual`.
    Manual,
}

impl NegotiationReason {
    const ALL: [Self; 6] = [
        Self::Connected,
        Self::Data,
        Self::ParticipantConnected,
        Self::ParticipantDisconnected,
        Self::Reconnected,
        Self::Manual,
    ];

    /// The reason as it is written on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Data => "data",
            Self::ParticipantConnected => "participant-connected",
            Self::ParticipantDisconnected => "participant-disconnected",
            Self::Reconnected => "reconnected",
            Self::Manual => "manual",
        }
    }
}

/// Op 14 `SESSION_UPDATE`: a participant that shares its screen picked a video codec. Only
/// sharers send it; a voice-only client may ignore it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionUpdate {
    /// The codec the share is (re)published with; always a video codec.
    pub video_codec: CodecName,
    /// Identifies the sharer's media session (`media_<uuid>`).
    pub media_session_id: String,
    /// What triggered the evaluation.
    pub reason: NegotiationReason,
    /// The sharer's own advertisements, as in its op 1.
    pub codecs: Vec<CodecAdvert>,
}

impl SessionUpdate {
    /// The op 14 a sharer sends when its codec selection changes: `video_codec` must be a
    /// video codec, `media_session_id` is `media_<uuid v4>` (one per share) and `codecs` is
    /// the sharer's own op 1 advertisement.
    #[must_use]
    pub fn new(
        video_codec: CodecName,
        media_session_id: String,
        reason: NegotiationReason,
        codecs: Vec<CodecAdvert>,
    ) -> SessionUpdate {
        SessionUpdate {
            video_codec,
            media_session_id,
            reason,
            codecs,
        }
    }

    /// The message as the UTF-8 JSON to publish on [`CODEC_NEGOTIATION_TOPIC`].
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        json!({
            "op": OP_SESSION_UPDATE,
            "d": {
                "video_codec": self.video_codec.as_str(),
                "media_session_id": self.media_session_id,
                "reason": self.reason.as_str(),
                "codecs": adverts_to_json(&self.codecs),
            }
        })
        .to_string()
        .into_bytes()
    }

    /// `isSessionUpdateMessage` of the fork, on the message's `d`.
    fn from_json(d: &Map<String, Value>) -> Result<Self, RtcError> {
        let video_codec = d
            .get("video_codec")
            .and_then(Value::as_str)
            .and_then(CodecName::from_wire)
            .filter(|codec| codec.kind() == CodecKind::Video)
            .ok_or(RtcError::Invalid("video_codec"))?;
        let media_session_id = bounded_string(d.get("media_session_id"), MAX_IDENTIFIER_CHARS)
            .ok_or(RtcError::Invalid("media_session_id"))?;
        let reason = d
            .get("reason")
            .and_then(Value::as_str)
            .and_then(|text| {
                NegotiationReason::ALL
                    .into_iter()
                    .find(|reason| reason.as_str() == text)
            })
            .ok_or(RtcError::Invalid("reason"))?;
        Ok(Self {
            video_codec,
            media_session_id,
            reason,
            codecs: adverts_from_json(d.get("codecs"))?,
        })
    }
}

/// A message received on [`CODEC_NEGOTIATION_TOPIC`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodecMessage {
    /// Op 1.
    SelectProtocol(SelectProtocol),
    /// Op 14.
    SessionUpdate(SessionUpdate),
    /// A well-formed frame (`{"op": <non-negative integer>, ...}`) with an op this client
    /// does not know. Ignore it; its `d` was not looked at.
    Unknown,
}

impl CodecMessage {
    /// Reads one data-channel payload received on [`CODEC_NEGOTIATION_TOPIC`], with the rules
    /// of the fork's `parseMessage`: 1 to [`MAX_MESSAGE_BYTES`] bytes of UTF-8 JSON, and for
    /// ops 1 and 14 every limit the fork validates (codec names and matching types, payload
    /// types at most 255, priority at most 65535, 1 to 16 codecs, identifiers of 1 to 256
    /// characters, at most 16 experiments of 1 to 128 characters). Members the fork does not
    /// look at are ignored.
    ///
    /// An `Err` means "drop this message", as the fork does. It never panics, whatever the
    /// bytes are; the size check comes first, so an oversized payload is never parsed.
    pub fn parse(payload: &[u8]) -> Result<CodecMessage, RtcError> {
        if payload.is_empty() {
            return Err(RtcError::Empty);
        }
        if payload.len() > MAX_MESSAGE_BYTES {
            return Err(RtcError::TooLarge { len: payload.len() });
        }
        let message: Value = serde_json::from_slice(payload)?;
        let message = message
            .as_object()
            .ok_or(RtcError::Invalid("the message is not an object"))?;
        let op = message
            .get("op")
            .and_then(Value::as_u64)
            .ok_or(RtcError::Invalid("op"))?;
        if op != OP_SELECT_PROTOCOL && op != OP_SESSION_UPDATE {
            return Ok(Self::Unknown);
        }
        let d = message
            .get("d")
            .and_then(Value::as_object)
            .ok_or(RtcError::Invalid("d"))?;
        if op == OP_SELECT_PROTOCOL {
            SelectProtocol::from_json(d).map(Self::SelectProtocol)
        } else {
            SessionUpdate::from_json(d).map(Self::SessionUpdate)
        }
    }
}

/// Topic of the screen-share publication migration messages
/// (`SCREEN_SHARE_PUBLICATION_MIGRATION_TOPIC` of the fork's
/// `ScreenSharePublicationMigration.ts`).
///
/// The fork only listens on it: no client sends CANDIDATE or COMMIT, and a codec change is a
/// break-before-make republish (spec §3.4). This client recognises the messages and drops
/// them.
pub const MIGRATION_TOPIC: &str = "fluxer.rtc.screen-share-migration.v1";

/// Largest message, in bytes, a client accepts on [`MIGRATION_TOPIC`].
pub const MAX_MIGRATION_MESSAGE_BYTES: usize = 4096;

/// Longest `migration_id`, in UTF-16 code units.
const MAX_MIGRATION_IDENTIFIER_CHARS: usize = 256;
/// Longest track sid, in UTF-16 code units.
const MAX_TRACK_SID_CHARS: usize = 256;
/// Longest `reason`, in UTF-16 code units.
const MAX_MIGRATION_REASON_CHARS: usize = 512;
/// `Number.MAX_SAFE_INTEGER`: the largest `generation`.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// A message received on [`MIGRATION_TOPIC`], validated as the fork's
/// `parseScreenShareMigrationMessage` does. Track sids are LiveKit's; codecs are spelled in
/// lower case on this topic (`vp9`), and read into [`CodecName`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MigrationMessage {
    /// Op 1: a sharer published a candidate track.
    Candidate {
        /// Identifies the migration.
        migration_id: String,
        /// Increases with each migration of the share.
        generation: u64,
        /// The track being replaced, if any.
        previous_track_sid: Option<String>,
        /// The new track.
        candidate_track_sid: String,
        /// The new track's codec (a video codec).
        codec: CodecName,
        /// Why.
        reason: String,
    },
    /// Op 2: a viewer receives the candidate.
    Ready {
        /// Identifies the migration.
        migration_id: String,
        /// The migration's generation.
        generation: u64,
        /// The candidate track.
        candidate_track_sid: String,
    },
    /// Op 3: the sharer switched to the candidate.
    Commit {
        /// Identifies the migration.
        migration_id: String,
        /// The migration's generation.
        generation: u64,
        /// The track replaced, if any.
        previous_track_sid: Option<String>,
        /// The track now in use.
        candidate_track_sid: String,
    },
    /// Op 4: the migration was given up.
    Abort {
        /// Identifies the migration.
        migration_id: String,
        /// The migration's generation.
        generation: u64,
        /// The candidate dropped, if one was published.
        candidate_track_sid: Option<String>,
        /// Why.
        reason: String,
    },
    /// Op 5: the sharer republishes break-before-make.
    Break {
        /// Identifies the migration.
        migration_id: String,
        /// The migration's generation.
        generation: u64,
        /// The track being replaced, if any.
        previous_track_sid: Option<String>,
        /// The codec of the next publication (a video codec).
        codec: CodecName,
        /// Why.
        reason: String,
    },
    /// A JSON object with an `op` outside 1–5. Ignore it.
    Unknown,
}

impl MigrationMessage {
    /// Reads one data-channel payload received on [`MIGRATION_TOPIC`]: 1 to
    /// [`MAX_MIGRATION_MESSAGE_BYTES`] bytes of UTF-8 JSON, with the fork's limits
    /// (identifiers and track sids of 1 to 256 characters, reasons of 1 to 512, `generation`
    /// a non-negative safe integer, `codec` one of `av1`, `h265`, `h264`, `vp9`, `vp8`).
    ///
    /// An `Err` means "drop this message", as the fork does; so does `Ok`, since this client
    /// takes no part in migrations. It never panics, and an oversized payload is not parsed.
    pub fn parse(payload: &[u8]) -> Result<MigrationMessage, RtcError> {
        if payload.is_empty() {
            return Err(RtcError::Empty);
        }
        if payload.len() > MAX_MIGRATION_MESSAGE_BYTES {
            return Err(RtcError::TooLarge { len: payload.len() });
        }
        let message: Value = serde_json::from_slice(payload)?;
        let message = message
            .as_object()
            .ok_or(RtcError::Invalid("the message is not an object"))?;
        let op = message
            .get("op")
            .and_then(Value::as_u64)
            .ok_or(RtcError::Invalid("op"))?;
        if !(1..=5).contains(&op) {
            return Ok(Self::Unknown);
        }
        let d = message
            .get("d")
            .and_then(Value::as_object)
            .ok_or(RtcError::Invalid("d"))?;
        let migration_id = bounded_string(d.get("migration_id"), MAX_MIGRATION_IDENTIFIER_CHARS)
            .ok_or(RtcError::Invalid("migration_id"))?;
        let generation =
            migration_generation(d.get("generation")).ok_or(RtcError::Invalid("generation"))?;
        let sid = |name: &'static str| {
            bounded_string(d.get(name), MAX_TRACK_SID_CHARS).ok_or(RtcError::Invalid(name))
        };
        let sid_or_null = |name: &'static str| match d.get(name) {
            Some(Value::Null) => Ok(None),
            other => bounded_string(other, MAX_TRACK_SID_CHARS)
                .map(Some)
                .ok_or(RtcError::Invalid(name)),
        };
        let reason = || {
            bounded_string(d.get("reason"), MAX_MIGRATION_REASON_CHARS)
                .ok_or(RtcError::Invalid("reason"))
        };
        let codec = || {
            d.get("codec")
                .and_then(Value::as_str)
                .and_then(migration_codec)
                .ok_or(RtcError::Invalid("codec"))
        };
        Ok(match op {
            1 => Self::Candidate {
                migration_id,
                generation,
                previous_track_sid: sid_or_null("previous_track_sid")?,
                candidate_track_sid: sid("candidate_track_sid")?,
                codec: codec()?,
                reason: reason()?,
            },
            2 => Self::Ready {
                migration_id,
                generation,
                candidate_track_sid: sid("candidate_track_sid")?,
            },
            3 => Self::Commit {
                migration_id,
                generation,
                previous_track_sid: sid_or_null("previous_track_sid")?,
                candidate_track_sid: sid("candidate_track_sid")?,
            },
            4 => Self::Abort {
                migration_id,
                generation,
                candidate_track_sid: sid_or_null("candidate_track_sid")?,
                reason: reason()?,
            },
            _ => Self::Break {
                migration_id,
                generation,
                previous_track_sid: sid_or_null("previous_track_sid")?,
                codec: codec()?,
                reason: reason()?,
            },
        })
    }
}

/// `isMigrationGeneration`: a safe integer ≥ 0. JSON `3.0` is the JavaScript number 3.
fn migration_generation(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    let generation = match value.as_u64() {
        Some(integer) => integer,
        None => {
            let float = value.as_f64()?;
            if float < 0.0 || float.fract() != 0.0 || float > 9_007_199_254_740_991.0 {
                return None;
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a whole number in 0..=2^53-1, checked above"
            )]
            let integer = float as u64;
            integer
        }
    };
    (generation <= MAX_SAFE_INTEGER).then_some(generation)
}

/// `isScreenShareVideoCodecValue`: the lower-case video codec names of LiveKit.
fn migration_codec(name: &str) -> Option<CodecName> {
    match name {
        "av1" => Some(CodecName::Av1),
        "h265" => Some(CodecName::H265),
        "h264" => Some(CodecName::H264),
        "vp9" => Some(CodecName::Vp9),
        "vp8" => Some(CodecName::Vp8),
        _ => None,
    }
}

fn adverts_to_json(codecs: &[CodecAdvert]) -> Value {
    Value::Array(codecs.iter().map(|codec| codec.to_json()).collect())
}

/// `isCodecAdvertisementList` of the fork.
fn adverts_from_json(value: Option<&Value>) -> Result<Vec<CodecAdvert>, RtcError> {
    value
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty() && list.len() <= MAX_CODEC_ADVERTS)
        .ok_or(RtcError::Invalid("codecs"))?
        .iter()
        .map(CodecAdvert::from_json)
        .collect()
}

/// A JSON integer that fits `T` (`isBoundedInteger` with `T::MAX` as the maximum). A float,
/// a negative number, a string or `null` is `None`.
fn bounded<T: TryFrom<u64>>(value: Option<&Value>) -> Option<T> {
    value
        .and_then(Value::as_u64)
        .and_then(|number| T::try_from(number).ok())
}

/// A member that must be a boolean when present (`isBooleanOrUndefined`); absent is `false`.
fn optional_bool(value: Option<&Value>, what: &'static str) -> Result<bool, RtcError> {
    match value {
        None => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(RtcError::Invalid(what)),
    }
}

/// A string of 1 to `max` UTF-16 code units (`isBoundedString`).
fn bounded_string(value: Option<&Value>, max: usize) -> Option<String> {
    let text = value?.as_str()?;
    // A code unit is at most three bytes of UTF-8, so the cheap byte test settles most cases.
    let fits = !text.is_empty() && (text.len() <= max || text.encode_utf16().count() <= max);
    fits.then(|| text.to_owned())
}
