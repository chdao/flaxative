//! The trimmer opened before every soundboard and entrance-sound upload
//! (`fork:fluxer_app/src/features/voice/components/{EntranceSoundTrimmerModal.tsx,AudioWaveform.tsx}`):
//! the sound's waveform, two handles that choose the part to keep, "Play selection" and
//! "Use selection".
//!
//! ```text
//! +----------------------------------------------+
//! | Trim sound                                   |
//! | long take.mp3                                |
//! | |  .|||.  .||[|||||.||||.|||]|.  .|||.  |    |
//! | Selection: 30.00s (max 30.00s)  0.00s → 30.00s|
//! | [> Play selection]                           |
//! |                       [Cancel] [Use selection]|
//! +----------------------------------------------+
//! ```
//!
//! The UI decodes nothing. Opening asks for the outline ([`Outcome::Outline`]; the shell runs
//! the injected `files::SoundFileReader::outline` and answers with [`OutlineRequest::answer`]);
//! playing and using the selection ask for it as a WAV file ([`Outcome::Trim`]; the shell
//! runs `SoundFileReader::trim` and answers with [`TrimRequest::answer`]). The played
//! selection goes to the store as `UserAction::PreviewLocalSound`; the used one comes back to
//! the caller as [`Outcome::Done`]. [`SOUNDBOARD`] and [`ENTRANCE`] are the two ways the
//! original opens it.
//!
//! Left out: the playhead moving over the waveform while the selection plays (the store
//! does not say where a clip is).

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use flaxative_core::UserAction;
use flaxative_core::voice::SoundBytes;
use flaxative_i18n::{msg, t, tf};
use iced::widget::{Column, Space, container, row, svg, text};
use iced::{Center, Fill, Pixels, border};

use crate::Element;
use crate::files::{FileError, SoundOutline};
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::trim_waveform::{TrimMessage, TrimWaveform, trim_waveform};

/// How a trimmer is opened: its title, the longest selection, the largest file and whether
/// the result is mixed down to one channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub title: &'static str,
    pub max: Duration,
    pub max_bytes: usize,
    pub mono: bool,
}

/// `GuildSoundboardTab.tsx`: "Trim sound", `SOUNDBOARD_SOUND_MAX_DURATION_MS`,
/// `SOUNDBOARD_SOUND_MAX_BYTES`, stereo kept.
pub const SOUNDBOARD: Config = Config {
    title: msg!("Trim sound"),
    max: Duration::from_secs(30),
    max_bytes: 20 * 1024 * 1024,
    mono: false,
};

/// The trimmer's defaults: `ENTRANCE_SOUND_MAX_DURATION_MS`, `ENTRANCE_SOUND_MAX_BYTES`,
/// downmixed to mono.
pub const ENTRANCE: Config = Config {
    title: msg!("Trim entrance sound"),
    max: Duration::from_millis(5200),
    max_bytes: 1024 * 1024,
    mono: true,
};

/// `ENTRANCE_SOUND_MIN_DURATION_MS` (and `SOUNDBOARD_SOUND_MIN_DURATION_MS`).
pub const MIN_SELECTION: Duration = Duration::from_millis(100);
/// How many bars the waveform has (the original computes 600 bins for a canvas).
pub const BUCKETS: usize = 136;
/// The waveform's width: the dialog's content width.
pub const WAVEFORM_WIDTH: f32 = WIDTH - 2.0 * PADDING;
/// `.waveform { height: 6rem }`.
const WAVEFORM_HEIGHT: f32 = 96.0;
/// How far an arrow key moves a handle (the voice message modal's step too).
pub const KEY_STEP: Duration = Duration::from_millis(100);
/// The handles are grabbed this close (in pixels).
const GRAB: f32 = 12.0;
/// `.modal`-sized card.
const WIDTH: f32 = 440.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 12.0;
const TITLE_SIZE: f32 = 18.0;
const SMALL_SIZE: f32 = 13.0;

/// Shown only with the entrance-sound limits.
pub const ENTRANCE_HELP: &str = msg!(
    "Drag the handles to choose up to 5.2 seconds of audio. The selected region is what gets uploaded."
);
pub const USE_SELECTION: &str = msg!("Use selection");
pub const PLAY_SELECTION: &str = msg!("Play selection");
/// `PAUSE_DESCRIPTOR`: the label of the play button while the selection plays.
pub const PAUSE: &str = msg!("Pause");
pub const CANCEL: &str = msg!("Cancel");
pub const COULD_NOT_DECODE: &str = msg!("Could not decode this audio file.");
/// Under the file name when the sound is longer than what is decoded of it (#410; the
/// original has no such cap).
pub const FIRST_TEN_MINUTES: &str =
    msg!("This file is longer than 10 minutes. Only its first 10 minutes can be trimmed.");
pub const LOADING: &str = msg!("Loading...");

/// The content type of what the trimmer makes.
const WAV: &str = "audio/wav";

/// Every trimmer has its own id, so an answer for another one (or an earlier one) is
/// recognised and dropped.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// `formatFileSize`: bytes in the largest unit that keeps at least one, at most one decimal,
/// the unit narrow ("1MB", "20MB").
#[must_use]
pub fn size_limit(bytes: usize) -> String {
    const UNITS: [&str; 4] = ["byte", "kB", "MB", "GB"];
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let rounded = (value * 10.0).round() / 10.0;
    let number = if rounded.fract() == 0.0 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.1}")
    };
    format!("{number}{}", UNITS[unit])
}

/// The original's narrow seconds with two decimals: "5.20s".
fn seconds(duration: Duration) -> String {
    format!("{:.2}s", duration.as_secs_f64())
}

/// "Selection must be at least {seconds, plural, one {# second} other {# seconds}}."
#[must_use]
pub fn too_short() -> String {
    tf!(
        msg!("Selection must be at least {seconds, plural, one {# second} other {# seconds}}."),
        seconds = MIN_SELECTION.as_secs_f64()
    )
}

fn over_size(max_bytes: usize) -> String {
    tf!(
        msg!("Trimmed clip is over the {limit} size limit. Try a shorter selection."),
        limit = size_limit(max_bytes)
    )
}

/// What a trim is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// "Play selection".
    Play,
    /// "Use selection".
    Use,
}

/// Where the outline is.
#[derive(Clone, Debug, PartialEq)]
enum Outline {
    Loading,
    Ready(SoundOutline),
    Failed,
}

/// Which handle (or the region between them) is being dragged, and from where.
#[derive(Clone, Debug, PartialEq)]
struct Drag {
    grip: Grip,
    origin: f32,
    selection: Range<Duration>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grip {
    Start,
    End,
    Region,
}

/// The trimmer of one file.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    config: Config,
    id: u64,
    /// The file's name, shown under the title.
    pub file_name: String,
    bytes: SoundBytes,
    content_type: Option<String>,
    outline: Outline,
    start: Duration,
    end: Duration,
    /// Where the pointer is over the waveform, in pixels from its left edge.
    pointer: Option<f32>,
    drag: Option<Drag>,
    /// The selection was handed to the store to play, and not stopped since.
    playing: bool,
    /// A trim is on its way.
    pending: Option<Purpose>,
    error: Option<String>,
}

/// The outline the trimmer waits for: the shell outlines `bytes` and answers with
/// [`Self::answer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineRequest {
    trimmer: u64,
    pub bytes: SoundBytes,
    pub content_type: Option<String>,
}

impl OutlineRequest {
    /// The message that hands the outline (or why there is none) to the trimmer that asked.
    #[must_use]
    pub fn answer(&self, result: Result<SoundOutline, FileError>) -> Message {
        Message::Outlined {
            trimmer: self.trimmer,
            result,
        }
    }
}

/// The trim the trimmer waits for: the shell cuts `range` out of `bytes` as a WAV file
/// (one channel when `mono`) and answers with [`Self::answer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrimRequest {
    trimmer: u64,
    pub purpose: Purpose,
    pub bytes: SoundBytes,
    pub content_type: Option<String>,
    pub range: Range<Duration>,
    pub mono: bool,
}

impl TrimRequest {
    /// The message that hands the trimmed sound (or why there is none) to the trimmer that
    /// asked.
    #[must_use]
    pub fn answer(&self, result: Result<SoundBytes, FileError>) -> Message {
        Message::Trimmed {
            trimmer: self.trimmer,
            purpose: self.purpose,
            result,
        }
    }
}

/// What the user did in the trimmer, or what the shell answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Built by [`OutlineRequest::answer`].
    Outlined {
        trimmer: u64,
        result: Result<SoundOutline, FileError>,
    },
    /// Built by [`TrimRequest::answer`].
    Trimmed {
        trimmer: u64,
        purpose: Purpose,
        result: Result<SoundBytes, FileError>,
    },
    /// Put the start handle at this point of the sound (as far as the limits allow).
    MoveStart(Duration),
    /// Put the end handle at this point of the sound (as far as the limits allow).
    MoveEnd(Duration),
    /// The pointer moved over the waveform: pixels from its left edge.
    Pointer(f32),
    /// The button went down over the waveform: the nearer handle, or the region, is grabbed.
    Press,
    /// The button of the press went up.
    Release,
    /// An arrow key on a handle: the start (`end: false`) or the end handle, by `steps` ×
    /// [`KEY_STEP`] (negative to the left).
    Nudge {
        end: bool,
        steps: i32,
    },
    /// "Play selection".
    Play,
    /// The play button while the selection plays.
    Stop,
    /// "Use selection".
    Use,
    Cancel,
}

/// What the trimmer wants after a message.
#[derive(Debug)]
pub enum Outcome {
    None,
    /// Outline this sound and answer with [`OutlineRequest::answer`].
    Outline(OutlineRequest),
    /// Trim this sound and answer with [`TrimRequest::answer`].
    Trim(TrimRequest),
    /// Tell the store (the selection's preview, or stopping it).
    Action(UserAction),
    /// The selection, as a WAV file within the limits: close the trimmer and use it.
    Done(SoundBytes),
    /// Close the trimmer without using anything.
    Cancel,
}

impl State {
    /// A trimmer with `config` for the file `file_name`, and the outline it asks for.
    #[must_use]
    pub fn new(
        config: Config,
        file_name: String,
        bytes: SoundBytes,
        content_type: Option<String>,
    ) -> (Self, OutlineRequest) {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let request = OutlineRequest {
            trimmer: id,
            bytes: bytes.clone(),
            content_type: content_type.clone(),
        };
        let state = Self {
            config,
            id,
            file_name,
            bytes,
            content_type,
            outline: Outline::Loading,
            start: Duration::ZERO,
            end: config.max,
            pointer: None,
            drag: None,
            playing: false,
            pending: None,
            error: None,
        };
        (state, request)
    }

    #[must_use]
    pub fn config(&self) -> Config {
        self.config
    }

    /// The part of the sound that is chosen.
    #[must_use]
    pub fn selection(&self) -> Range<Duration> {
        self.start..self.end
    }

    /// The selection was handed to the store to play and was not stopped since.
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    fn duration(&self) -> Option<Duration> {
        match &self.outline {
            Outline::Ready(outline) => Some(outline.duration),
            Outline::Loading | Outline::Failed => None,
        }
    }

    /// `handlePointerMove`, mode `start`: the start between 0 and the shortest selection
    /// before the end, and no further from the end than the longest.
    fn move_start(&mut self, from: &Range<Duration>, to: Duration) {
        let floor = from.end.saturating_sub(MIN_SELECTION);
        let start = to.min(floor);
        let start = if from.end.saturating_sub(start) > self.config.max {
            from.end.saturating_sub(self.config.max)
        } else {
            start
        };
        self.set_selection(start, from.end);
    }

    /// Mode `end`: the end between the shortest selection after the start and the sound's
    /// end, and no further from the start than the longest.
    fn move_end(&mut self, from: &Range<Duration>, to: Duration, duration: Duration) {
        // `clamp` would panic on a sound shorter than the shortest selection: the sound's
        // end wins.
        let end = to.max(from.start + MIN_SELECTION).min(duration);
        let end = end.min(from.start + self.config.max);
        self.set_selection(from.start, end);
    }

    /// Mode `region`: both handles by `delta`, kept inside the sound.
    fn move_region(&mut self, from: &Range<Duration>, delta: f64, duration: Duration) {
        let span = from.end.saturating_sub(from.start);
        let start = (from.start.as_secs_f64() + delta)
            .clamp(0.0, duration.saturating_sub(span).as_secs_f64());
        let start = Duration::from_secs_f64(start);
        self.set_selection(start, start + span);
    }

    /// A new selection: what plays is stopped and the last error is gone
    /// (`handleSelectionChange`).
    fn set_selection(&mut self, start: Duration, end: Duration) {
        self.start = start;
        self.end = end;
        self.error = None;
    }

    /// The point of the sound under `x` pixels of the waveform.
    fn at(&self, x: f32, duration: Duration) -> Duration {
        let ratio = f64::from((x / WAVEFORM_WIDTH).clamp(0.0, 1.0));
        Duration::from_secs_f64(duration.as_secs_f64() * ratio)
    }

    /// Where `at` is drawn, in pixels from the waveform's left edge.
    fn x_of(at: Duration, duration: Duration) -> f32 {
        if duration.is_zero() {
            return 0.0;
        }
        #[allow(clippy::cast_possible_truncation)]
        let ratio = (at.as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0) as f32;
        ratio * WAVEFORM_WIDTH
    }

    fn trim(&mut self, purpose: Purpose) -> Outcome {
        self.pending = Some(purpose);
        Outcome::Trim(TrimRequest {
            trimmer: self.id,
            purpose,
            bytes: self.bytes.clone(),
            content_type: self.content_type.clone(),
            range: self.selection(),
            mono: self.config.mono,
        })
    }

    /// Stops the selection if it plays: the action for the store.
    fn stop(&mut self) -> Option<UserAction> {
        std::mem::take(&mut self.playing).then_some(UserAction::StopPreview)
    }
}

/// Applies `message` to `state`.
pub fn update(state: &mut State, message: Message) -> Outcome {
    match message {
        Message::Outlined { trimmer, .. } | Message::Trimmed { trimmer, .. }
            if trimmer != state.id =>
        {
            Outcome::None
        }
        Message::Outlined { result, .. } => {
            match result {
                Ok(outline) => {
                    state.start = Duration::ZERO;
                    state.end = outline.duration.min(state.config.max);
                    state.outline = Outline::Ready(outline);
                }
                Err(_) => state.outline = Outline::Failed,
            }
            Outcome::None
        }
        Message::Trimmed {
            purpose, result, ..
        } => {
            if state.pending != Some(purpose) {
                return Outcome::None;
            }
            state.pending = None;
            match (purpose, result) {
                (_, Err(_)) => {
                    state.error = Some(t(COULD_NOT_DECODE).to_owned());
                    Outcome::None
                }
                (Purpose::Play, Ok(bytes)) => {
                    state.playing = true;
                    Outcome::Action(UserAction::PreviewLocalSound {
                        bytes,
                        content_type: WAV.to_owned(),
                        volume: 1.0,
                    })
                }
                (Purpose::Use, Ok(bytes)) if bytes.len() > state.config.max_bytes => {
                    state.error = Some(over_size(state.config.max_bytes));
                    Outcome::None
                }
                (Purpose::Use, Ok(bytes)) => Outcome::Done(bytes),
            }
        }
        Message::MoveStart(to) => {
            if state.duration().is_none() {
                return Outcome::None;
            }
            let from = state.selection();
            state.move_start(&from, to);
            stop_outcome(state)
        }
        Message::MoveEnd(to) => {
            let Some(duration) = state.duration() else {
                return Outcome::None;
            };
            let from = state.selection();
            state.move_end(&from, to, duration);
            stop_outcome(state)
        }
        Message::Pointer(x) => {
            state.pointer = Some(x);
            let (Some(drag), Some(duration)) = (state.drag.clone(), state.duration()) else {
                return Outcome::None;
            };
            let to_secs = |pixels: f32| f64::from(pixels / WAVEFORM_WIDTH) * duration.as_secs_f64();
            let delta = to_secs(x) - to_secs(drag.origin);
            let shifted =
                |at: Duration| Duration::from_secs_f64((at.as_secs_f64() + delta).max(0.0));
            match drag.grip {
                Grip::Start => state.move_start(&drag.selection, shifted(drag.selection.start)),
                Grip::End => {
                    state.move_end(&drag.selection, shifted(drag.selection.end), duration);
                }
                Grip::Region => state.move_region(&drag.selection, delta, duration),
            }
            stop_outcome(state)
        }
        Message::Press => {
            let (Some(x), Some(duration)) = (state.pointer, state.duration()) else {
                return Outcome::None;
            };
            let start = State::x_of(state.start, duration);
            let end = State::x_of(state.end, duration);
            let grip = if (x - start).abs() <= GRAB && (x - start).abs() <= (x - end).abs() {
                Grip::Start
            } else if (x - end).abs() <= GRAB {
                Grip::End
            } else if x > start && x < end {
                Grip::Region
            } else if x <= start {
                // A press beside the selection moves the nearer handle there.
                let from = state.selection();
                state.move_start(&from, state.at(x, duration));
                Grip::Start
            } else {
                let from = state.selection();
                state.move_end(&from, state.at(x, duration), duration);
                Grip::End
            };
            state.drag = Some(Drag {
                grip,
                origin: x,
                selection: state.selection(),
            });
            stop_outcome(state)
        }
        Message::Release => {
            state.drag = None;
            Outcome::None
        }
        Message::Nudge { end, steps } => {
            let Some(duration) = state.duration() else {
                return Outcome::None;
            };
            let from = state.selection();
            let by = KEY_STEP * steps.unsigned_abs();
            let shifted = |at: Duration| {
                if steps < 0 {
                    at.saturating_sub(by)
                } else {
                    at + by
                }
            };
            if end {
                state.move_end(&from, shifted(from.end), duration);
            } else {
                state.move_start(&from, shifted(from.start));
            }
            stop_outcome(state)
        }
        Message::Play => {
            if state.duration().is_none() || state.pending.is_some() {
                return Outcome::None;
            }
            state.error = None;
            state.trim(Purpose::Play)
        }
        Message::Stop => state.stop().map_or(Outcome::None, Outcome::Action),
        Message::Use => {
            let Some(duration) = state.duration() else {
                return Outcome::None;
            };
            if state.pending == Some(Purpose::Use) {
                return Outcome::None;
            }
            let length = state.end.min(duration).saturating_sub(state.start);
            if length < MIN_SELECTION {
                state.error = Some(too_short());
                return Outcome::None;
            }
            state.error = None;
            state.trim(Purpose::Use)
        }
        Message::Cancel => Outcome::Cancel,
    }
}

/// A selection change stops what plays.
fn stop_outcome(state: &mut State) -> Outcome {
    state.stop().map_or(Outcome::None, Outcome::Action)
}

/// What the trimmer shows.
#[derive(Clone, Debug, PartialEq)]
pub struct TrimmerModel {
    pub title: &'static str,
    /// The entrance-sound help line, only with those limits.
    pub help: Option<&'static str>,
    pub file_name: String,
    /// [`FIRST_TEN_MINUTES`], when only the start of the sound was read.
    pub notice: Option<&'static str>,
    /// The outline is on its way.
    pub loading: bool,
    /// The bars of the waveform, 0 to 1, scaled so the loudest is 1.
    pub bars: Vec<f32>,
    /// Where the handles are, 0 to 1 of the waveform.
    pub start: f32,
    pub end: f32,
    /// "Selection: 5.20s (max 5.20s)".
    pub readout: String,
    /// The selection is too short or too long (the readout is a warning).
    pub readout_warning: bool,
    /// "0.00s → 5.20s".
    pub range: String,
    /// The play button stops: the selection plays.
    pub playing: bool,
    /// "Use selection" can be pressed.
    pub can_use: bool,
    pub error: Option<String>,
}

/// The trimmer for `state`; `previewing` is the store's `voice.soundboard.previewing`.
#[must_use]
pub fn model(state: &State, previewing: bool) -> TrimmerModel {
    let config = state.config;
    let (loading, bars, duration) = match &state.outline {
        Outline::Loading => (true, Vec::new(), None),
        Outline::Failed => (false, Vec::new(), None),
        Outline::Ready(outline) => (false, bars(&outline.peaks), Some(outline.duration)),
    };
    let length = state.end.saturating_sub(state.start);
    let too_short = length < MIN_SELECTION;
    let too_long = length > config.max + Duration::from_millis(1);
    let error = state.error.clone().or_else(|| {
        matches!(state.outline, Outline::Failed).then(|| t(COULD_NOT_DECODE).to_owned())
    });
    let ratio =
        |at: Duration| duration.map_or(0.0, |total| State::x_of(at, total) / WAVEFORM_WIDTH);
    TrimmerModel {
        title: t(config.title),
        help: (config.max == ENTRANCE.max).then_some(t(ENTRANCE_HELP)),
        file_name: state.file_name.clone(),
        notice: matches!(&state.outline, Outline::Ready(outline) if outline.truncated)
            .then_some(t(FIRST_TEN_MINUTES)),
        loading,
        bars,
        start: ratio(state.start),
        end: ratio(state.end),
        readout: tf!(
            msg!("Selection: {0} (max {1})"),
            0 = seconds(length),
            1 = seconds(config.max)
        ),
        readout_warning: too_short || too_long,
        range: format!("{} → {}", seconds(state.start), seconds(state.end)),
        playing: state.playing && previewing,
        can_use: duration.is_some() && !too_short && !too_long && state.pending.is_none(),
        error,
    }
}

/// [`BUCKETS`] bars from `peaks`, the loudest at 1 (`computePeaks` and its normaliser).
fn bars(peaks: &[f32]) -> Vec<f32> {
    if peaks.is_empty() {
        return vec![0.0; BUCKETS];
    }
    let loudest = peaks
        .iter()
        .copied()
        .filter(|peak| peak.is_finite())
        .fold(0.0_f32, f32::max);
    let normaliser = if loudest > 0.0 { loudest } else { 1.0 };
    (0..BUCKETS)
        .map(|bar| {
            let from = bar * peaks.len() / BUCKETS;
            let to = ((bar + 1) * peaks.len() / BUCKETS)
                .max(from + 1)
                .min(peaks.len());
            peaks[from.min(peaks.len() - 1)..to]
                .iter()
                .copied()
                .filter(|peak| peak.is_finite())
                .fold(0.0_f32, f32::max)
                / normaliser
        })
        .map(|bar| bar.clamp(0.0, 1.0))
        .collect()
}

/// The trimmer's card.
pub fn view<'a>(model: &TrimmerModel) -> Element<'a, Message> {
    let mut body = Column::new().spacing(GAP).push(
        text(model.title)
            .size(TITLE_SIZE)
            .line_height(Pixels(24.0))
            .font(FONT_SANS_SEMIBOLD),
    );
    body = body.push(
        text(model.file_name.clone())
            .size(SMALL_SIZE)
            .style(palette::text::muted),
    );
    if let Some(help) = model.help {
        body = body.push(text(help).size(SMALL_SIZE).style(palette::text::muted));
    }
    if let Some(notice) = model.notice {
        body = body.push(text(notice).size(SMALL_SIZE).style(palette::text::muted));
    }
    if model.loading {
        body = body.push(
            container(
                text(t(LOADING))
                    .size(SMALL_SIZE)
                    .style(palette::text::muted),
            )
            .height(WAVEFORM_HEIGHT)
            .center(Fill),
        );
    } else if !model.bars.is_empty() {
        body = body.push(waveform(model));
        body = body.push(
            row![
                text(model.readout.clone())
                    .size(SMALL_SIZE)
                    .width(Fill)
                    .style(if model.readout_warning {
                        warning
                    } else {
                        palette::text::muted
                    }),
                text(model.range.clone())
                    .size(SMALL_SIZE)
                    .style(palette::text::muted),
            ]
            .align_y(Center),
        );
        let (icon, label, message) = if model.playing {
            (IconName::Pause, t(PAUSE), Message::Stop)
        } else {
            (IconName::Play, t(PLAY_SELECTION), Message::Play)
        };
        body = body.push(
            iced::widget::button(
                row![
                    svg(icons::svg(icon))
                        .width(14)
                        .height(14)
                        .style(|theme: &Theme, _| svg::Style {
                            color: Some(theme.colors().text_primary),
                        }),
                    text(label).size(SMALL_SIZE).font(FONT_SANS_SEMIBOLD),
                ]
                .spacing(6)
                .align_y(Center),
            )
            .padding([6, 12])
            .on_press(message)
            .style(palette::button::secondary),
        );
    }
    if let Some(error) = &model.error {
        body = body.push(crate::widgets::text_input::error_text(error.clone()));
    }
    body = body.push(
        row![
            Space::new().width(Fill),
            crate::widgets::button::secondary(t(CANCEL)).on_press(Message::Cancel),
            crate::widgets::button::primary(t(USE_SELECTION))
                .width(iced::Shrink)
                .on_press_maybe(model.can_use.then_some(Message::Use)),
        ]
        .spacing(8)
        .align_y(Center),
    );
    container(body)
        .width(WIDTH)
        .padding(PADDING)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                text_color: Some(colors.text_primary),
                border: border::rounded(8.0)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

/// The bars, the dimmed parts outside the selection, the two handles; dragging anywhere
/// moves the nearer handle or the selection, and ← → move a focused handle (the shared
/// [`trim_waveform`], with no playhead: the trimmer draws none).
fn waveform<'a>(model: &TrimmerModel) -> Element<'a, Message> {
    trim_waveform(
        &TrimWaveform {
            bars: model.bars.clone(),
            bar_count: BUCKETS,
            start: model.start,
            end: model.end,
            playhead: None,
            width: WAVEFORM_WIDTH,
            height: WAVEFORM_HEIGHT,
        },
        |message| match message {
            TrimMessage::Pointer(x) => Message::Pointer(x),
            TrimMessage::Press => Message::Press,
            TrimMessage::Release => Message::Release,
            TrimMessage::Nudge { end, steps } => Message::Nudge { end, steps },
        },
    )
}

fn warning(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().status_warning),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_formatted_as_the_original() {
        assert_eq!(size_limit(1024 * 1024), "1MB");
        assert_eq!(size_limit(20 * 1024 * 1024), "20MB");
        assert_eq!(size_limit(1536 * 1024), "1.5MB");
        assert_eq!(size_limit(512), "512byte");
    }

    #[test]
    fn bars_are_normalised() {
        let bars = bars(&[0.0, 0.25, 0.5]);
        assert_eq!(bars.len(), BUCKETS);
        assert!(bars.iter().all(|bar| (0.0..=1.0).contains(bar)));
        assert!((bars[BUCKETS - 1] - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_sound_cut_at_ten_minutes_says_so() {
        for truncated in [false, true] {
            let (mut state, request) = State::new(
                SOUNDBOARD,
                "audiobook.mp3".to_owned(),
                b"ID3".to_vec().into(),
                None,
            );
            assert_eq!(model(&state, false).notice, None, "nothing while loading");
            update(
                &mut state,
                request.answer(Ok(SoundOutline {
                    duration: Duration::from_secs(600),
                    channels: 2,
                    peaks: vec![0.5; 300],
                    truncated,
                })),
            );
            let model = model(&state, false);
            assert_eq!(model.notice, truncated.then_some(FIRST_TEN_MINUTES));
            assert!(model.can_use, "the first 10 minutes can be trimmed");
        }
    }
}
