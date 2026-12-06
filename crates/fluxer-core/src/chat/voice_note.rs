//! Voice messages (sub-project 15): the recorder's state, its ports and its reducer.
//!
//! One recorder per account (`Chat::voice_note`), for the "Voice message" modal (plus menu,
//! Ctrl+Alt+V; there is no mic button on desktop, as in the original). It has no I/O and no
//! clock: the runtime records, encodes and plays ([`VoiceNoteCommand`], carried by
//! [`Effect::VoiceNote`](crate::Effect::VoiceNote)) and answers with [`VoiceNoteEvent`]s
//! ([`CoreEvent::VoiceNote`](crate::CoreEvent::VoiceNote)), whose sample counts are the
//! recorder's clock. Every command and event carries the session's [`NoteId`]; an event of
//! another session is ignored, so a late meter after Re-record or Cancel never touches the
//! new recording.
//!
//! Once the encoded file is handed to the uploads reducer
//! ([`Composers::send_voice_message`](super::composer::Composers::send_voice_message)), the
//! recorder is [`VoiceNote::Idle`] again: the job is the uploads reducer's (spec §9.2).

use std::collections::VecDeque;
use std::fmt;
use std::ops::Range;

use fluxer_proto::{ChannelType, Permissions, Snowflake};

use super::composer::Composers;
use super::port::FileRef;
use super::state::resolve_limits;
use super::{ChatCtx, Effects};
use crate::effect::Effect;
use crate::event::{CoreEvent, UserAction};
use crate::voice::port::CaptureConfig;

/// A count of samples at [`RATE`]: the recorder's clock.
pub type Samples = u64;

/// The rate every voice message records at, the audio engine's.
pub const RATE: Samples = 48_000;

/// The session of one recording, counted up by the recorder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NoteId(pub u64);

/// Why the modal's Send is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewError {
    /// The selection is under 0.5 s: "Selection must be at least 0.5s."
    TooShort,
}

/// The modal's error modal ("Something went wrong").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// "Recording failed. Try again."
    NothingCaptured,
    /// "Unable to send voice message. Try again."
    SendFailed,
}

/// Where the recorder is (spec §9.1).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum VoiceNote {
    /// Nothing is recorded.
    #[default]
    Idle,
    /// The tap was asked for; no frame yet.
    Opening { channel: Snowflake, session: NoteId },
    /// Frames come in.
    Recording {
        channel: Snowflake,
        session: NoteId,
        /// Recorded so far, at [`RATE`].
        elapsed: Samples,
        /// The live amplitudes, at most 600, oldest first.
        amplitudes: VecDeque<f32>,
    },
    /// The recording stopped; the user trims it.
    Reviewing {
        channel: Snowflake,
        session: NoteId,
        /// The whole recording, at [`RATE`].
        total: Samples,
        /// 600 peaks, 0..=1 (empty until the outline arrives).
        peaks: Vec<f32>,
        /// The selection: `start < end <= total`.
        selection: (Samples, Samples),
        /// The selection plays.
        playing: bool,
        error: Option<ReviewError>,
    },
    /// The microphone could not be opened.
    OpenFailed { channel: Snowflake },
    /// The runtime encodes `range`; the modal is already closed.
    Encoding {
        channel: Snowflake,
        session: NoteId,
        range: (Samples, Samples),
    },
    /// Appended: encoded while slowmode began to hold the channel back (review finding 9):
    /// the file waits instead of being sent into a refusal, and is sent as soon as slowmode
    /// ends (the modal is closed).
    Waiting {
        channel: Snowflake,
        session: NoteId,
        file: VoiceNoteFile,
        duration_s: f64,
        waveform: String,
    },
}

/// The recorder of an account.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoiceNoteState {
    pub note: VoiceNote,
    /// The modal's error modal.
    pub failure: Option<Failure>,
    /// The last session handed out.
    pub(crate) next: u64,
    /// What this account last wrote to `MachineVoice::voice_note_busy` and
    /// `MachineVoice::recording_hold`: it writes only its own changes, so an idle account
    /// never clears another's recording.
    pub(crate) wrote_busy: bool,
    pub(crate) wrote_hold: bool,
}

/// The encoded file of a voice message's upload job (spec §9.2): deleted when the message
/// is sent, the upload cancelled or the failed message dismissed; kept for "Try again".
/// `Debug` shows its size only.
#[derive(Clone, PartialEq, Eq)]
pub struct VoiceNoteFile {
    pub file: FileRef,
}

impl fmt::Debug for VoiceNoteFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VoiceNoteFile(<{} bytes>)", self.file.size)
    }
}

/// What the user does with the recorder: [`UserAction::VoiceNote`](crate::UserAction).
#[derive(Clone, Debug, PartialEq)]
pub enum VoiceNoteAction {
    /// "Send voice message" (plus menu, Ctrl+Alt+V): the modal records in `channel`.
    OpenModal { channel: Snowflake },
    /// The modal's Stop.
    Stop,
    /// The modal's handles.
    SetSelection { start: Samples, end: Samples },
    /// The modal's Play / Pause.
    TogglePlay,
    /// The modal's Send.
    Send,
    /// The modal's Re-record.
    Rerecord,
    /// The modal's Cancel, × or Escape.
    CloseModal,
    /// The modal's "Start recording" after a permission error.
    RetryOpen,
    /// The error modal closed.
    DismissFailure,
    /// Appended: the account leaves the front (another account is shown, spec §5.7 "session
    /// switch"): the recording is discarded, the modal closed.
    LeaveFront,
}

/// What the runtime reports: [`CoreEvent::VoiceNote`](crate::CoreEvent).
#[derive(Clone, PartialEq)]
pub enum VoiceNoteEvent {
    /// The first frame arrived.
    Opened { session: NoteId },
    /// The microphone could not be opened, or the spool not created.
    OpenFailed { session: NoteId },
    /// The live amplitude, every 60 ms of recorded time; `elapsed` is the samples recorded
    /// so far.
    Meter {
        session: NoteId,
        elapsed: Samples,
        amplitude: f32,
    },
    /// The recording stopped (`Close`) or was outlined (`Outline`): its length and, for an
    /// outline, its peaks.
    Stopped {
        session: NoteId,
        total: Samples,
        peaks: Vec<f32>,
    },
    /// The range was encoded into `file`.
    Encoded {
        session: NoteId,
        file: FileRef,
        duration_s: f64,
        waveform: String,
    },
    /// The encode failed.
    EncodeFailed { session: NoteId },
    /// The preview reached the end of its range.
    PreviewEnded { session: NoteId },
}

impl fmt::Debug for VoiceNoteEvent {
    /// No path, no file name, no waveform.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Opened { session } => write!(f, "Opened({})", session.0),
            Self::OpenFailed { session } => write!(f, "OpenFailed({})", session.0),
            Self::Meter {
                session, elapsed, ..
            } => write!(f, "Meter({}, {elapsed})", session.0),
            Self::Stopped {
                session,
                total,
                peaks,
            } => write!(f, "Stopped({}, {total}, {} peaks)", session.0, peaks.len()),
            Self::Encoded {
                session,
                file,
                duration_s,
                waveform,
            } => write!(
                f,
                "Encoded({}, <{} bytes>, {duration_s:.2} s, <{} waveform bytes>)",
                session.0,
                file.size,
                waveform.len()
            ),
            Self::EncodeFailed { session } => write!(f, "EncodeFailed({})", session.0),
            Self::PreviewEnded { session } => write!(f, "PreviewEnded({})", session.0),
        }
    }
}

/// What the recorder asks of the runtime: [`Effect::VoiceNote`](crate::Effect).
#[derive(Clone, PartialEq)]
pub enum VoiceNoteCommand {
    /// Create the spool and start the tap with `config` (the call's capture settings; the
    /// runtime drops the gate). `Opened` or `OpenFailed` follows, then `Meter`s.
    Open {
        session: NoteId,
        config: CaptureConfig,
    },
    /// Stop the tap; `keep` keeps the spool for review or encode, else it is deleted.
    /// `Stopped { peaks: [] }` follows.
    Close { session: NoteId, keep: bool },
    /// `Stopped` with `bins` peaks of the spool.
    Outline { session: NoteId, bins: usize },
    /// Encode `range` of the spool into a `.m4a`, then delete the spool. `Encoded` or
    /// `EncodeFailed` follows.
    Encode {
        session: NoteId,
        range: Range<Samples>,
    },
    /// Play `range` of the spool. `PreviewEnded` follows at its end.
    Preview {
        session: NoteId,
        range: Range<Samples>,
    },
    /// Stop the preview.
    StopPreview { session: NoteId },
    /// Stop everything of the session and delete its spool.
    Discard { session: NoteId },
    /// Delete an encoded voice message (only inside the runtime's voice message folder).
    DeleteFile(FileRef),
}

impl fmt::Debug for VoiceNoteCommand {
    /// No path, no file name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open { session, .. } => write!(f, "Open({})", session.0),
            Self::Close { session, keep } => write!(f, "Close({}, keep: {keep})", session.0),
            Self::Outline { session, bins } => write!(f, "Outline({}, {bins})", session.0),
            Self::Encode { session, range } => write!(f, "Encode({}, {range:?})", session.0),
            Self::Preview { session, range } => write!(f, "Preview({}, {range:?})", session.0),
            Self::StopPreview { session } => write!(f, "StopPreview({})", session.0),
            Self::Discard { session } => write!(f, "Discard({})", session.0),
            Self::DeleteFile(file) => write!(f, "DeleteFile(<{} bytes>)", file.size),
        }
    }
}

/// The modal's shortest selection (`VOICE_MESSAGE_MIN_SEND_DURATION_MS` = 500,
/// `MIN_DURATION_SECONDS` = 0.5).
pub const MIN_SEND: Samples = 24_000;
/// The modal's review peaks (`PEAK_BIN_COUNT`).
pub const REVIEW_PEAKS: usize = 600;
/// The modal's live bars (`MAX_LIVE_BARS`).
pub const MAX_LIVE_BARS: usize = 600;

/// Whether the recorder may start for `channel`: the user may send and attach there (a DM
/// always passes) and its composer is not a post draft (spec §5.6). The "one recorder"
/// rule is the caller's.
pub(crate) fn may_record(ctx: &ChatCtx<'_>, channel: Snowflake) -> bool {
    let Some(record) = ctx.channels.by_id.get(&channel) else {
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
    ctx.guilds
        .permissions_in(ctx.me.id, record)
        .contains(Permissions::SEND_MESSAGES | Permissions::ATTACH_FILES)
}

/// Whether `channel`'s slowmode holds the user back now (the composer's countdown runs and
/// the user does not bypass it).
pub(crate) fn send_blocked(ctx: &ChatCtx<'_>, composers: &Composers, channel: Snowflake) -> bool {
    if composers
        .slowmode
        .get(&channel)
        .is_none_or(|left| *left == 0)
    {
        return false;
    }
    ctx.channels.by_id.get(&channel).is_none_or(|record| {
        !ctx.guilds
            .permissions_in(ctx.me.id, record)
            .contains(Permissions::BYPASS_SLOWMODE)
    })
}

/// The longest recording for `channel`, in samples.
pub(crate) fn max_samples(ctx: &ChatCtx<'_>, channel: Snowflake) -> Samples {
    let limits = resolve_limits(ctx.session, ctx.guilds, ctx.channels, Some(channel));
    Samples::from(limits.max_voice_message_duration) * RATE
}

impl VoiceNoteState {
    /// The session being recorded, reviewed or encoded, if any.
    #[must_use]
    pub fn session(&self) -> Option<NoteId> {
        match &self.note {
            VoiceNote::Idle | VoiceNote::OpenFailed { .. } => None,
            VoiceNote::Opening { session, .. }
            | VoiceNote::Recording { session, .. }
            | VoiceNote::Reviewing { session, .. }
            | VoiceNote::Encoding { session, .. }
            | VoiceNote::Waiting { session, .. } => Some(*session),
        }
    }

    /// The channel the recorder works for, if any.
    #[must_use]
    pub fn channel(&self) -> Option<Snowflake> {
        match &self.note {
            VoiceNote::Idle => None,
            VoiceNote::Opening { channel, .. }
            | VoiceNote::Recording { channel, .. }
            | VoiceNote::Reviewing { channel, .. }
            | VoiceNote::OpenFailed { channel }
            | VoiceNote::Encoding { channel, .. }
            | VoiceNote::Waiting { channel, .. } => Some(*channel),
        }
    }

    /// Whether the recorder is not idle: it counts for the one-recorder rule (spec §5.6).
    #[must_use]
    pub fn busy(&self) -> bool {
        !matches!(self.note, VoiceNote::Idle)
    }

    /// Whether the microphone tap is open: from `Open` to the end of the recording (spec
    /// §6.1 "When the hold is on"). Review and the encode are not.
    #[must_use]
    pub fn tap_open(&self) -> bool {
        matches!(
            self.note,
            VoiceNote::Opening { .. } | VoiceNote::Recording { .. }
        )
    }

    fn new_session(&mut self) -> NoteId {
        self.next = self.next.wrapping_add(1);
        NoteId(self.next)
    }

    fn open(&mut self, channel: Snowflake, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        let session = self.new_session();
        self.note = VoiceNote::Opening { channel, session };
        effects.push(Effect::VoiceNote(VoiceNoteCommand::Open {
            session,
            config: ctx.voice_capture,
        }));
    }

    /// Stops and deletes the current session (preview, tap and spool) and goes idle.
    fn discard(&mut self, effects: &mut Effects<'_>) {
        if let VoiceNote::Reviewing {
            playing: true,
            session,
            ..
        } = self.note
        {
            effects.push(Effect::VoiceNote(VoiceNoteCommand::StopPreview { session }));
        }
        match std::mem::take(&mut self.note) {
            // The encoded file waiting for slowmode goes.
            VoiceNote::Waiting { file, .. } => {
                effects.push(Effect::VoiceNote(VoiceNoteCommand::DeleteFile(file.file)));
            }
            // An encode under way deletes its spool itself. Its file is abandoned: the runtime
            // deletes the output of a discarded session (review finding 5: after a logout no
            // `Encoded` reaches the store), and `on_encoded` deletes one that still comes.
            VoiceNote::Opening { session, .. }
            | VoiceNote::Recording { session, .. }
            | VoiceNote::Reviewing { session, .. }
            | VoiceNote::Encoding { session, .. } => {
                effects.push(Effect::VoiceNote(VoiceNoteCommand::Discard { session }));
            }
            VoiceNote::Idle | VoiceNote::OpenFailed { .. } => {}
        }
    }

    /// The modal's Stop (or its limit): the tap closes, the spool is outlined and the review
    /// shows the whole recording.
    fn stop_into_review(
        &mut self,
        channel: Snowflake,
        session: NoteId,
        total: Samples,
        effects: &mut Effects<'_>,
    ) {
        effects.push(Effect::VoiceNote(VoiceNoteCommand::Close {
            session,
            keep: true,
        }));
        effects.push(Effect::VoiceNote(VoiceNoteCommand::Outline {
            session,
            bins: REVIEW_PEAKS,
        }));
        self.note = VoiceNote::Reviewing {
            channel,
            session,
            total,
            peaks: Vec::new(),
            selection: (0, total),
            playing: false,
            error: None,
        };
    }

    /// The recorder's reducer, run by the chat reducers after the composer and before the
    /// uploads (a voice message's job joins the ones this event started).
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        composers: &mut Composers,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::VoiceNote(action)) => {
                self.on_action(action, ctx, composers, effects);
            }
            CoreEvent::VoiceNote(event) => self.on_event(event, ctx, composers, effects),
            _ => {}
        }
        self.send_waiting(ctx, composers, effects);
    }

    /// The file waiting for slowmode (`Waiting`): sent by itself once slowmode ends.
    fn send_waiting(
        &mut self,
        ctx: &ChatCtx<'_>,
        composers: &mut Composers,
        effects: &mut Effects<'_>,
    ) {
        let VoiceNote::Waiting { channel, .. } = &self.note else {
            return;
        };
        if send_blocked(ctx, composers, *channel) {
            return;
        }
        let VoiceNote::Waiting {
            channel,
            file,
            duration_s,
            waveform,
            ..
        } = std::mem::take(&mut self.note)
        else {
            return;
        };
        if !may_record(ctx, channel)
            || !composers.send_voice_message(
                channel,
                file.file.clone(),
                duration_s,
                waveform,
                ctx,
                effects,
            )
        {
            effects.push(Effect::VoiceNote(VoiceNoteCommand::DeleteFile(file.file)));
            self.failure = Some(Failure::SendFailed);
        }
    }

    /// The account is logging out (spec §5.7): the recording is discarded; an encode under
    /// way is dropped too, its file deleted when it comes (the session is gone).
    pub(crate) fn logout(&mut self, effects: &mut Effects<'_>) {
        self.discard(effects);
        self.failure = None;
    }

    fn on_action(
        &mut self,
        action: &VoiceNoteAction,
        ctx: &ChatCtx<'_>,
        composers: &Composers,
        effects: &mut Effects<'_>,
    ) {
        match action {
            VoiceNoteAction::OpenModal { channel } => {
                if self.busy() || ctx.voice_note_busy || !may_record(ctx, *channel) {
                    return;
                }
                self.failure = None;
                self.open(*channel, ctx, effects);
            }
            VoiceNoteAction::Stop => {
                if let VoiceNote::Recording {
                    channel,
                    session,
                    elapsed,
                    ..
                } = self.note
                {
                    self.stop_into_review(channel, session, elapsed, effects);
                }
            }
            VoiceNoteAction::SetSelection { start, end } => {
                if let VoiceNote::Reviewing {
                    total,
                    selection,
                    playing,
                    error,
                    session,
                    ..
                } = &mut self.note
                {
                    let end = (*end).min(*total);
                    let start = (*start).min(end.saturating_sub(1));
                    if end == 0 {
                        return;
                    }
                    *selection = (start, end);
                    *error = (end - start < MIN_SEND).then_some(ReviewError::TooShort);
                    if *playing {
                        *playing = false;
                        effects.push(Effect::VoiceNote(VoiceNoteCommand::StopPreview {
                            session: *session,
                        }));
                    }
                }
            }
            VoiceNoteAction::TogglePlay => {
                if let VoiceNote::Reviewing {
                    session,
                    selection,
                    playing,
                    ..
                } = &mut self.note
                {
                    *playing = !*playing;
                    let command = if *playing {
                        VoiceNoteCommand::Preview {
                            session: *session,
                            range: selection.0..selection.1,
                        }
                    } else {
                        VoiceNoteCommand::StopPreview { session: *session }
                    };
                    effects.push(Effect::VoiceNote(command));
                }
            }
            VoiceNoteAction::Send => self.send(ctx, composers, effects),
            VoiceNoteAction::Rerecord => {
                let channel = match self.note {
                    VoiceNote::Reviewing { channel, .. } | VoiceNote::Recording { channel, .. } => {
                        channel
                    }
                    _ => return,
                };
                self.discard(effects);
                self.open(channel, ctx, effects);
            }
            VoiceNoteAction::CloseModal => {
                // The modal is closed from the encode on: Cancel no longer reaches it.
                if !matches!(self.note, VoiceNote::Idle | VoiceNote::Encoding { .. }) {
                    self.discard(effects);
                }
            }
            VoiceNoteAction::RetryOpen => {
                if let VoiceNote::OpenFailed { channel } = self.note {
                    self.note = VoiceNote::Idle;
                    if may_record(ctx, channel) {
                        self.open(channel, ctx, effects);
                    }
                }
            }
            VoiceNoteAction::DismissFailure => self.failure = None,
            VoiceNoteAction::LeaveFront => self.logout(effects),
        }
    }

    /// The modal's Send: refused while the selection is under 0.5 s or slowmode holds; gives
    /// up with "Unable to send voice message. Try again." when the permission went; else the
    /// selection is encoded and the modal closes.
    fn send(&mut self, ctx: &ChatCtx<'_>, composers: &Composers, effects: &mut Effects<'_>) {
        let VoiceNote::Reviewing {
            channel,
            session,
            selection: (start, end),
            playing,
            ref mut error,
            ..
        } = self.note
        else {
            return;
        };
        if end.saturating_sub(start) < MIN_SEND {
            *error = Some(ReviewError::TooShort);
            return;
        }
        if send_blocked(ctx, composers, channel) {
            return;
        }
        if !may_record(ctx, channel) {
            self.discard(effects);
            self.failure = Some(Failure::SendFailed);
            return;
        }
        if playing {
            effects.push(Effect::VoiceNote(VoiceNoteCommand::StopPreview { session }));
        }
        effects.push(Effect::VoiceNote(VoiceNoteCommand::Encode {
            session,
            range: start..end,
        }));
        self.note = VoiceNote::Encoding {
            channel,
            session,
            range: (start, end),
        };
    }

    fn on_event(
        &mut self,
        event: &VoiceNoteEvent,
        ctx: &ChatCtx<'_>,
        composers: &mut Composers,
        effects: &mut Effects<'_>,
    ) {
        match event {
            VoiceNoteEvent::Opened { session } => self.opened(*session),
            VoiceNoteEvent::OpenFailed { session } => {
                let VoiceNote::Opening {
                    channel,
                    session: opening,
                } = self.note
                else {
                    return;
                };
                if opening != *session {
                    return;
                }
                self.discard(effects);
                self.note = VoiceNote::OpenFailed { channel };
            }
            VoiceNoteEvent::Meter {
                session,
                elapsed,
                amplitude,
            } => {
                self.opened(*session);
                let VoiceNote::Recording {
                    channel,
                    session: recording,
                    elapsed: now,
                    amplitudes,
                } = &mut self.note
                else {
                    return;
                };
                if *recording != *session {
                    return;
                }
                *now = (*elapsed).max(*now);
                amplitudes.push_back(*amplitude);
                while amplitudes.len() > MAX_LIVE_BARS {
                    amplitudes.pop_front();
                }
                // The limit (spec §5.4): the modal stops into review.
                let (channel, session, total) = (*channel, *recording, *now);
                if total >= max_samples(ctx, channel) {
                    self.stop_into_review(channel, session, total, effects);
                }
            }
            VoiceNoteEvent::Stopped {
                session,
                total,
                peaks,
            } => self.stopped(*session, *total, peaks, effects),
            VoiceNoteEvent::Encoded {
                session,
                file,
                duration_s,
                waveform,
            } => self.on_encoded(
                *session,
                file,
                *duration_s,
                waveform,
                ctx,
                composers,
                effects,
            ),
            VoiceNoteEvent::EncodeFailed { session } => {
                let VoiceNote::Encoding {
                    session: encoding, ..
                } = self.note
                else {
                    return;
                };
                if encoding != *session {
                    return;
                }
                // The runtime deleted the spool with the failed encode.
                self.note = VoiceNote::Idle;
                self.failure = Some(Failure::SendFailed);
            }
            VoiceNoteEvent::PreviewEnded { session } => {
                if let VoiceNote::Reviewing {
                    session: reviewing,
                    playing,
                    ..
                } = &mut self.note
                    && reviewing == session
                {
                    *playing = false;
                }
            }
        }
    }

    /// The first frame (or meter) of the session being opened: it records.
    fn opened(&mut self, session: NoteId) {
        if let VoiceNote::Opening {
            channel,
            session: opening,
        } = self.note
            && opening == session
        {
            self.note = VoiceNote::Recording {
                channel,
                session,
                elapsed: 0,
                amplitudes: VecDeque::new(),
            };
        }
    }

    /// The tap stopped (`total` samples were kept) or the spool was outlined (`peaks`).
    fn stopped(
        &mut self,
        session: NoteId,
        total: Samples,
        peaks: &[f32],
        effects: &mut Effects<'_>,
    ) {
        if self.session() != Some(session) {
            return;
        }
        // While it records, a stop is the runtime's: the microphone went (spec §5.7 "Input
        // device unplugged"). What was captured is kept for review; nothing is "Recording
        // failed".
        if total > 0
            && let VoiceNote::Recording { channel, .. } = self.note
        {
            self.stop_into_review(channel, session, total, effects);
            return;
        }
        if total == 0 {
            // Nothing was captured: "Recording failed. Try again." (`:363-371`).
            self.discard(effects);
            self.failure = Some(Failure::NothingCaptured);
            return;
        }
        match &mut self.note {
            VoiceNote::Reviewing {
                total: shown,
                peaks: shown_peaks,
                selection,
                ..
            } => {
                if selection.1 == *shown {
                    selection.1 = total;
                }
                selection.1 = selection.1.min(total);
                selection.0 = selection.0.min(selection.1.saturating_sub(1));
                *shown = total;
                if !peaks.is_empty() {
                    *shown_peaks = peaks.to_vec();
                }
            }
            VoiceNote::Encoding { range, .. } => range.1 = range.1.min(total),
            _ => {}
        }
    }

    /// The encoded file of the session being encoded: handed to the uploads reducer as a
    /// voice message, and the recorder is idle again (spec §9.2). A file of another session
    /// (cancelled meanwhile) is deleted.
    #[allow(
        clippy::too_many_arguments,
        reason = "the event's fields and the reducer's context"
    )]
    fn on_encoded(
        &mut self,
        session: NoteId,
        file: &FileRef,
        duration_s: f64,
        waveform: &str,
        ctx: &ChatCtx<'_>,
        composers: &mut Composers,
        effects: &mut Effects<'_>,
    ) {
        let delete = Effect::VoiceNote(VoiceNoteCommand::DeleteFile(file.clone()));
        let VoiceNote::Encoding {
            channel,
            session: encoding,
            ..
        } = self.note
        else {
            effects.push(delete);
            return;
        };
        if encoding != session {
            effects.push(delete);
            return;
        }
        // Slowmode began while it encoded (review finding 9): the file waits for it to end.
        if send_blocked(ctx, composers, channel) {
            self.note = VoiceNote::Waiting {
                channel,
                session,
                file: VoiceNoteFile { file: file.clone() },
                duration_s,
                waveform: waveform.to_owned(),
            };
            return;
        }
        self.note = VoiceNote::Idle;
        if !may_record(ctx, channel)
            || !composers.send_voice_message(
                channel,
                file.clone(),
                duration_s,
                waveform.to_owned(),
                ctx,
                effects,
            )
        {
            effects.push(delete);
            self.failure = Some(Failure::SendFailed);
        }
    }
}
