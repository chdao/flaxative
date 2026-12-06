//! The client's own sounds for voice events (Voice spec §5.2 "Chimes"): someone joins or
//! leaves, mute, deafen, disconnect, an incoming call, a screen share starting or stopping,
//! the camera turned on or off.
//!
//! The files are the Electron client's (`fluxer_app/src/media/sounds/` in the fork, named in
//! `features/notification/utils/SoundUtils.ts`), compiled into the binary and decoded on
//! first use.

use std::sync::OnceLock;

use crate::clip::{self, Clip, ClipError};

/// A bundled sound. Which one plays when is `flaxative-core`'s decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Chime {
    /// Someone joined my voice channel (`user-join`).
    UserJoin,
    /// Someone left my voice channel (`user-leave`).
    UserLeave,
    /// I moved myself to another voice channel (`user-move`).
    UserMove,
    /// I muted my microphone (`mute`).
    Mute,
    /// I unmuted my microphone (`unmute`).
    Unmute,
    /// I deafened myself (`deaf`).
    Deafen,
    /// I undeafened myself (`undeaf`).
    Undeafen,
    /// I left or lost the voice channel (`voice-disconnect`).
    VoiceDisconnect,
    /// Someone started watching my stream (`viewer-join`).
    ViewerJoin,
    /// Someone stopped watching my stream (`viewer-leave`).
    ViewerLeave,
    /// Someone is calling me (`incoming-ring`). One ring of 4.5 s: the caller repeats it for
    /// as long as the call rings.
    IncomingCall,
    /// I started sharing my screen (`stream-start`).
    StreamStart,
    /// I stopped sharing my screen (`stream-stop`).
    StreamStop,
    /// I turned my camera on (`camera-on`).
    CameraOn,
    /// I turned my camera off, or it was disconnected (`camera-off`).
    CameraOff,
}

/// One decoded clip per chime, in the order of [`Chime::ALL`].
static CLIPS: [OnceLock<Result<Clip, ClipError>>; Chime::ALL.len()] =
    [const { OnceLock::new() }; Chime::ALL.len()];

impl Chime {
    /// Every chime.
    pub const ALL: [Chime; 15] = [
        Chime::UserJoin,
        Chime::UserLeave,
        Chime::UserMove,
        Chime::Mute,
        Chime::Unmute,
        Chime::Deafen,
        Chime::Undeafen,
        Chime::VoiceDisconnect,
        Chime::ViewerJoin,
        Chime::ViewerLeave,
        Chime::IncomingCall,
        Chime::StreamStart,
        Chime::StreamStop,
        Chime::CameraOn,
        Chime::CameraOff,
    ];

    /// The sound's name in the original client: its `SoundType` value and the stem of its
    /// file under `assets/sounds/`.
    pub fn name(self) -> &'static str {
        match self {
            Chime::UserJoin => "user-join",
            Chime::UserLeave => "user-leave",
            Chime::UserMove => "user-move",
            Chime::Mute => "mute",
            Chime::Unmute => "unmute",
            Chime::Deafen => "deaf",
            Chime::Undeafen => "undeaf",
            Chime::VoiceDisconnect => "voice-disconnect",
            Chime::ViewerJoin => "viewer-join",
            Chime::ViewerLeave => "viewer-leave",
            Chime::IncomingCall => "incoming-ring",
            Chime::StreamStart => "stream-start",
            Chime::StreamStop => "stream-stop",
            Chime::CameraOn => "camera-on",
            Chime::CameraOff => "camera-off",
        }
    }

    /// The bundled mp3 file.
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Chime::UserJoin => include_bytes!("../assets/sounds/user-join.mp3"),
            Chime::UserLeave => include_bytes!("../assets/sounds/user-leave.mp3"),
            Chime::UserMove => include_bytes!("../assets/sounds/user-move.mp3"),
            Chime::Mute => include_bytes!("../assets/sounds/mute.mp3"),
            Chime::Unmute => include_bytes!("../assets/sounds/unmute.mp3"),
            Chime::Deafen => include_bytes!("../assets/sounds/deaf.mp3"),
            Chime::Undeafen => include_bytes!("../assets/sounds/undeaf.mp3"),
            Chime::VoiceDisconnect => include_bytes!("../assets/sounds/voice-disconnect.mp3"),
            Chime::ViewerJoin => include_bytes!("../assets/sounds/viewer-join.mp3"),
            Chime::ViewerLeave => include_bytes!("../assets/sounds/viewer-leave.mp3"),
            Chime::IncomingCall => include_bytes!("../assets/sounds/incoming-ring.mp3"),
            Chime::StreamStart => include_bytes!("../assets/sounds/stream-start.mp3"),
            Chime::StreamStop => include_bytes!("../assets/sounds/stream-stop.mp3"),
            Chime::CameraOn => include_bytes!("../assets/sounds/camera-on.mp3"),
            Chime::CameraOff => include_bytes!("../assets/sounds/camera-off.mp3"),
        }
    }

    /// The decoded sound. Decoded on first use and kept for the life of the process, outside
    /// the [`ClipCache`](crate::ClipCache): a chime is never evicted by soundboard sounds.
    pub fn clip(self) -> Result<Clip, ClipError> {
        // `ALL` lists the variants in declaration order, so the discriminant is the index.
        let slot = CLIPS.get(self as usize).ok_or(ClipError::Empty)?;
        slot.get_or_init(|| clip::decode(self.bytes(), Some("audio/mpeg")))
            .clone()
    }
}
