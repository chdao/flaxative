//! Voice messages (sub-project 15): who may record, the slowmode the recorder obeys and the
//! longest recording.

use fluxer_proto::{ChannelType, Permissions, Snowflake};

use crate::app::App;
use crate::chat::state::resolve_limits;
use crate::chat::voice_note::{Failure, MIN_SEND, RATE, ReviewError, Samples, VoiceNote};

/// Whether a voice message may be recorded for `channel` (voice messages spec §5.6): the
/// user may send messages and attach files there (a DM always passes), the channel's
/// composer is not a post draft (a forum or media channel), and no recorder runs anywhere
/// (one recorder app-wide: another account's included).
#[must_use]
pub fn voice_message_allowed(app: &App, channel: Snowflake) -> bool {
    can_record(app, channel) && !app.machine.voice.voice_note_busy
}

/// [`voice_message_allowed`] without the "nothing records" rule: the gates of the channel.
fn can_record(app: &App, channel: Snowflake) -> bool {
    let Some(record) = app.channels.by_id.get(&channel) else {
        return false;
    };
    if matches!(
        record.r#type,
        ChannelType::GuildForum | ChannelType::GuildMedia
    ) {
        return false;
    }
    if record.guild_id.is_none() {
        return true;
    }
    let Some(me) = app.session.user() else {
        return false;
    };
    let permissions = app.guilds.permissions_in(me.id, record);
    permissions.contains(Permissions::SEND_MESSAGES | Permissions::ATTACH_FILES)
}

/// The seconds left of `channel`'s slowmode while it holds this user back: the composer's
/// countdown (`selectors::composer`'s `Slowmode`), `None` when it is over or the user bypasses
/// it (`BYPASS_SLOWMODE`).
#[must_use]
pub fn voice_send_blocked(app: &App, channel: Snowflake) -> Option<u32> {
    let left = app
        .chat
        .composer
        .slowmode
        .get(&channel)
        .copied()
        .unwrap_or(0);
    if left == 0 {
        return None;
    }
    let record = app.channels.by_id.get(&channel)?;
    let bypass = app.session.user().is_some_and(|me| {
        app.guilds
            .permissions_in(me.id, record)
            .contains(Permissions::BYPASS_SLOWMODE)
    });
    (!bypass).then_some(left)
}

/// The longest voice message, in samples at [`RATE`]: `max_voice_message_duration` × 48 000.
#[must_use]
pub fn max_voice_samples(app: &App, channel: Snowflake) -> Samples {
    let limits = resolve_limits(&app.session, &app.guilds, &app.channels, Some(channel));
    Samples::from(limits.max_voice_message_duration) * RATE
}

/// Samples to whole ms.
fn ms(samples: Samples) -> u64 {
    samples * 1000 / RATE
}

/// The "Voice message" modal (voice messages spec §5.2), while it is open.
#[derive(Clone, Debug, PartialEq)]
pub enum VoiceModalModel {
    /// The microphone is being opened.
    Starting,
    /// "Microphone access was denied. …" with "Start recording".
    PermissionError,
    Recording {
        /// The timer (`m:ss.t`).
        elapsed_ms: u64,
        /// The live bars, oldest first, at most 600.
        amplitudes: Vec<f32>,
    },
    Reviewing {
        total_ms: u64,
        /// 600 peaks (empty until the outline arrives).
        peaks: Vec<f32>,
        start_ms: u64,
        end_ms: u64,
        playing: bool,
        error: Option<ReviewError>,
        /// Send is enabled: a selection of 0.5 s or more, and no slowmode.
        can_send: bool,
        /// The slowmode countdown, while it disables Send.
        send_blocked: Option<u32>,
    },
}

/// The modal, while it is open (it closes at Send: the encode and the upload go on).
#[must_use]
pub fn voice_modal(app: &App) -> Option<VoiceModalModel> {
    match &app.chat.voice_note.note {
        VoiceNote::Opening { .. } => Some(VoiceModalModel::Starting),
        VoiceNote::OpenFailed { .. } => Some(VoiceModalModel::PermissionError),
        VoiceNote::Recording {
            elapsed,
            amplitudes,
            ..
        } => Some(VoiceModalModel::Recording {
            elapsed_ms: ms(*elapsed),
            amplitudes: amplitudes.iter().copied().collect(),
        }),
        VoiceNote::Reviewing {
            channel,
            total,
            peaks,
            selection,
            playing,
            error,
            ..
        } => {
            let send_blocked = voice_send_blocked(app, *channel);
            Some(VoiceModalModel::Reviewing {
                total_ms: ms(*total),
                peaks: peaks.clone(),
                start_ms: ms(selection.0),
                end_ms: ms(selection.1),
                playing: *playing,
                error: *error,
                can_send: error.is_none()
                    && selection.1.saturating_sub(selection.0) >= MIN_SEND
                    && send_blocked.is_none(),
                send_blocked,
            })
        }
        _ => None,
    }
}

/// The modal's error modal ("Something went wrong"), while it shows.
#[must_use]
pub fn voice_failure(app: &App) -> Option<Failure> {
    app.chat.voice_note.failure
}

/// "Muted while recording" under the voice panel's connection line (spec §6.1): a voice
/// message records and holds the call this account owns muted. The mute buttons keep
/// showing the user's own choice.
#[must_use]
pub fn muted_while_recording(app: &App) -> bool {
    app.machine.voice.recording_hold && app.voice.in_voice() && app.owns_call()
}
