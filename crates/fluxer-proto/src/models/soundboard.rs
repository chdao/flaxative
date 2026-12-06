//! Soundboard sounds, entrance sounds and the small REST models of DM calls, with the
//! dispatches that carry them.
//!
//! Sources in the fork: `packages/schema/src/domains/guild/GuildSoundboardSchemas.ts`,
//! `packages/schema/src/domains/user/EntranceSoundSchemas.ts`,
//! `packages/schema/src/domains/channel/ChannelSchemas.ts` (`RtcRegionResponse`,
//! `CallEligibilityResponse`), `ChannelRequestSchemas.ts` (`CallRingBodySchema`), and the
//! handlers `fluxer_app/src/features/voice/events/{VoiceChannelEffectSend,EntranceSoundPlay}.ts`.
//!
//! Neither a soundboard sound nor an entrance sound is mixed into a voice track: the server
//! fans out a dispatch with the file's URL and every client downloads and plays it locally.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{null_to_default, present};
use crate::{Snowflake, Timestamp};

fn full_volume() -> f64 {
    1.0
}

fn yes() -> bool {
    true
}

/// A soundboard sound (`SoundboardSoundResponse`): the element of the REST lists and the
/// payload of `GUILD_SOUNDBOARD_SOUND_CREATE` / `_UPDATE`.
///
/// A default (built-in) sound has a small integer `sound_id` and no guild, uploader, content
/// type or URL: clients play the copy bundled with the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundboardSound {
    pub sound_id: Snowflake,
    /// `None` for a default sound.
    #[serde(default)]
    pub guild_id: Option<Snowflake>,
    pub name: String,
    /// Playback volume, 0 to 1. The server validates the range; a consumer clamps before use.
    #[serde(default = "full_volume")]
    pub volume: f64,
    /// The custom emoji shown with the sound.
    #[serde(default)]
    pub emoji_id: Option<Snowflake>,
    /// The Unicode emoji shown with the sound.
    #[serde(default)]
    pub emoji_name: Option<String>,
    /// Who uploaded it; `None` for a default sound.
    #[serde(default)]
    pub user_id: Option<Snowflake>,
    /// Whether the sound can currently be played.
    #[serde(default = "yes")]
    pub available: bool,
    #[serde(default)]
    pub duration_ms: u64,
    /// MIME type of the file; `None` for a default sound.
    #[serde(default)]
    pub content_type: Option<String>,
    /// Where the file is, on the instance's media endpoint; `None` for a default sound.
    #[serde(default)]
    pub url: Option<String>,
}

/// Body of `GET /guilds/{id}/soundboard-sounds` (`SoundboardSoundListResponse`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundboardSoundList {
    #[serde(default, deserialize_with = "null_to_default")]
    pub items: Vec<SoundboardSound>,
}

/// `d` of `GUILD_SOUNDBOARD_SOUND_DELETE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoundboardSoundDelete {
    pub guild_id: Snowflake,
    pub sound_id: Snowflake,
}

/// Body of `POST /guilds/{id}/soundboard-sounds` (`GuildSoundboardSoundCreateRequest`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreateSoundboardSoundRequest {
    /// 2 to 32 characters.
    pub name: String,
    /// The MP3, OGG, M4A or WAV file (at most 20 MiB, 100 ms to 30 s) as base64, bare or as a
    /// `data:<mime>;base64,` URI.
    pub sound: String,
    /// 0 to 1; the server defaults to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_name: Option<String>,
}

/// Body of `PATCH /guilds/{gid}/soundboard-sounds/{sid}` (`GuildSoundboardSoundUpdateRequest`).
/// `None` leaves a member as it is; for the emoji members `Some(None)` writes the `null` that
/// clears it. The audio itself cannot be changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateSoundboardSoundRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub emoji_id: Option<Option<Snowflake>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub emoji_name: Option<Option<String>>,
}

/// Body of `POST /channels/{id}/send-soundboard-sound` (`SendSoundboardSoundRequest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendSoundboardSoundRequest {
    pub sound_id: Snowflake,
    /// The guild the sound belongs to; left out for default sounds (and optional for sounds
    /// of the channel's own guild).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_guild_id: Option<Snowflake>,
}

/// `d` of `VOICE_CHANNEL_EFFECT_SEND`: someone played a soundboard sound in a voice channel.
/// Sent to every user in the channel, the sender included. Everything but the three ids may
/// be absent or `null`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceChannelEffectSend {
    pub channel_id: Snowflake,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    /// Who played it.
    pub user_id: Snowflake,
    pub sound_id: Snowflake,
    /// The guild the sound belongs to; `None` for a default sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_guild_id: Option<Snowflake>,
    /// The sound's own volume, 0 to 1; the app reads a missing one as 1 and clamps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_volume: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_name: Option<String>,
    /// The file to download and play; `None` for a default sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

/// One uploaded entrance sound of the current user (`EntranceSoundResponse`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntranceSound {
    pub id: Snowflake,
    pub name: String,
    /// Content hash of the file; the playback cache key.
    pub hash: String,
    /// `mp3`, `ogg`, `m4a` or `wav`.
    pub extension: String,
    pub content_type: String,
    pub duration_ms: u64,
    pub size_bytes: u64,
    pub url: String,
    pub created_at: Timestamp,
}

/// Which entrance sound plays in which scope (an element of
/// `EntranceSoundLibraryResponse.selections`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntranceSoundSelection {
    /// `global`, `guilds`, `dms` or `guild:<id>`.
    pub scope_id: String,
    pub sound_id: Snowflake,
}

/// Body of `GET /users/@me/entrance-sounds` (`EntranceSoundLibraryResponse`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EntranceSoundLibrary {
    #[serde(default, deserialize_with = "null_to_default")]
    pub sounds: Vec<EntranceSound>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub selections: Vec<EntranceSoundSelection>,
}

/// Body of `POST /voice/channels/{id}/entrance-sound` (`EntranceSoundPlayRequest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntranceSoundPlayRequest {
    pub sound_id: Snowflake,
}

/// `d` of `ENTRANCE_SOUND_PLAY`: a user who joined the voice channel asked for their entrance
/// sound. Sent to everyone else in the channel, not to the user themselves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntranceSoundPlay {
    /// Who joined.
    pub user_id: Snowflake,
    pub channel_id: Snowflake,
    /// `None` in a DM call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    pub sound_id: Snowflake,
    /// Content hash of the file; the playback cache key.
    pub hash: String,
    pub url: String,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub content_type: String,
}

/// A voice region a DM call can be moved to (`RtcRegionResponse`), from
/// `GET /channels/{id}/rtc-regions`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RtcRegion {
    pub id: String,
    pub name: String,
    pub emoji: String,
}

/// Body of `GET /channels/{id}/call` (`CallEligibilityResponse`). A missing member reads as
/// `false`, like the app's `?? {ringable: false}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallEligibility {
    /// Whether the current user may ring the other recipients.
    #[serde(default, deserialize_with = "null_to_default")]
    pub ringable: bool,
    /// Whether the call should be joined without ringing.
    #[serde(default, deserialize_with = "null_to_default")]
    pub silent: bool,
}

/// Body of `POST /channels/{id}/call/ring` and `/call/stop-ringing` (`CallRingBodySchema`).
/// The location members of the schema are never sent by this client.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallRingRequest {
    /// Who to ring (or stop ringing); `None` means every recipient of the channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipients: Option<Vec<Snowflake>>,
}

/// How many entrance sounds a user may keep (`ENTRANCE_SOUND_MAX_PER_USER` of
/// `packages/constants/src/EntranceSoundConstants.ts`).
pub const ENTRANCE_SOUND_MAX_PER_USER: usize = 8;

/// Largest entrance-sound file, in bytes (`ENTRANCE_SOUND_MAX_BYTES`, 1 MiB).
pub const ENTRANCE_SOUND_MAX_BYTES: usize = 1_048_576;

/// Longest entrance sound (`ENTRANCE_SOUND_MAX_DURATION_MS`).
pub const ENTRANCE_SOUND_MAX_DURATION: Duration = Duration::from_millis(5200);

/// Shortest entrance sound (`ENTRANCE_SOUND_MIN_DURATION_MS`).
pub const ENTRANCE_SOUND_MIN_DURATION: Duration = Duration::from_millis(100);

/// Longest entrance-sound name, in characters (`ENTRANCE_SOUND_NAME_MAX_LENGTH`).
pub const ENTRANCE_SOUND_NAME_MAX_CHARS: usize = 32;

/// Longest soundboard sound (`SOUNDBOARD_SOUND_MAX_DURATION_MS` of
/// `packages/constants/src/SoundboardConstants.ts`).
pub const SOUNDBOARD_SOUND_MAX_DURATION: Duration = Duration::from_secs(30);

/// Shortest soundboard sound (`SOUNDBOARD_SOUND_MIN_DURATION_MS`).
pub const SOUNDBOARD_SOUND_MIN_DURATION: Duration = Duration::from_millis(100);

/// Body of `POST /users/@me/entrance-sounds` (`EntranceSoundUploadRequest`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntranceSoundUploadRequest {
    /// 1 to [`ENTRANCE_SOUND_NAME_MAX_CHARS`] characters.
    pub name: String,
    /// The file as standard base64 without a `data:` prefix (the app's
    /// `readBlobAsBase64NoPrefix`).
    pub audio: String,
}

/// `Debug` leaves the audio out: it is the user's file.
impl std::fmt::Debug for EntranceSoundUploadRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EntranceSoundUploadRequest")
            .field("name", &self.name)
            .field(
                "audio",
                &format_args!("<{} base64 chars>", self.audio.len()),
            )
            .finish()
    }
}

/// Body of `PATCH /users/@me/entrance-sounds/{id}` (`EntranceSoundRenameRequest`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntranceSoundRenameRequest {
    /// 1 to [`ENTRANCE_SOUND_NAME_MAX_CHARS`] characters.
    pub name: String,
}

/// Body of `PUT /users/@me/entrance-sound-selections` (`EntranceSoundSelectionRequest`).
/// The server requires both keys: `sound_id: None` is written as `null`, which clears the
/// scope's selection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntranceSoundSelectionRequest {
    /// [`EntranceSoundScope::id`].
    pub scope_id: String,
    pub sound_id: Option<Snowflake>,
}

/// Where an entrance sound applies (`EntranceSoundScope` of the app's
/// `notification/utils/EntranceSoundScopes.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntranceSoundScope {
    /// Everywhere, unless a narrower scope has a sound.
    Global,
    /// Every guild voice channel.
    Guilds,
    /// DM and group-DM calls.
    Dms,
    /// One guild.
    Guild(Snowflake),
}

impl EntranceSoundScope {
    /// The wire id (`getEntranceSoundScopeId`): `global`, `guilds`, `dms` or `guild:<id>`.
    #[must_use]
    pub fn id(&self) -> String {
        match self {
            Self::Global => "global".to_owned(),
            Self::Guilds => "guilds".to_owned(),
            Self::Dms => "dms".to_owned(),
            Self::Guild(guild) => format!("guild:{guild}"),
        }
    }

    /// Reads a wire id (`parseEntranceSoundScopeId`); `None` for anything else, including
    /// `guild:` without a valid snowflake.
    #[must_use]
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "global" => Some(Self::Global),
            "guilds" => Some(Self::Guilds),
            "dms" => Some(Self::Dms),
            _ => id
                .strip_prefix("guild:")
                .and_then(|guild| guild.parse().ok())
                .map(Self::Guild),
        }
    }

    /// The scopes whose selection applies here, most specific first
    /// (`getEntranceSoundFallbackScopes`, `EntranceSoundScopes.ts:65-74`).
    #[must_use]
    pub fn fallbacks(&self) -> Vec<Self> {
        match self {
            Self::Global => vec![Self::Global],
            Self::Guilds => vec![Self::Guilds, Self::Global],
            Self::Dms => vec![Self::Dms, Self::Global],
            Self::Guild(_) => vec![*self, Self::Guilds, Self::Global],
        }
    }

    /// The scope of a voice channel (`getVoiceContextEntranceSoundScope`): its guild, or
    /// [`Self::Dms`] for a call without one.
    #[must_use]
    pub fn for_voice(guild_id: Option<Snowflake>) -> Self {
        guild_id.map_or(Self::Dms, Self::Guild)
    }
}
