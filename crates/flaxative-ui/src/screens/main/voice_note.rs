//! The "Voice message" modal (voice messages spec §5.2; the original's
//! `voice/components/VoiceMessageComposerModal.tsx`): it records at once; Stop goes to review,
//! where the shared trim waveform ([`trim_waveform`]) shows 600 peaks with two handles (also
//! keyboard sliders) and the playhead while the selection plays; Send closes it while the
//! encode and the upload go on. "Send voice message" in the plus menu and Ctrl+Alt+V open it.
//!
//! What it shows comes from `flaxative_core::selectors::voice_note::voice_modal`; the drag of a
//! handle and the playhead's clock are view state ([`State`]); what the user does becomes
//! `UserAction::VoiceNote` ([`update`]).

use std::time::{Duration, Instant};

use flaxative_core::UserAction;
use flaxative_core::chat::voice_note::{Failure, RATE, ReviewError, VoiceNoteAction};
use flaxative_core::selectors::voice_note::VoiceModalModel;
use flaxative_i18n::{msg, t, tf};
use iced::widget::{Row, Space, column, container, row, text};
use iced::{Center, Color, Fill, border};

use crate::Element;
use crate::theme::Theme;
use crate::widgets::button;
use crate::widgets::modal;
use crate::widgets::trim_waveform::{TrimMessage, TrimWaveform, trim_waveform};

/// "Voice message" (`VoiceMessageComposerModal.tsx:530`).
pub const TITLE: &str = msg!("Voice message");
/// "Recording" (`:552`).
pub const RECORDING: &str = msg!("Recording");
/// The recording's hint (`:565`).
pub const RECORDING_HINT: &str =
    msg!("Speak now. Press Stop when you are done — you can trim afterwards.");
/// The review's hint (`:610`).
pub const REVIEW_HINT: &str = msg!("Drag the handles to trim, then press Send.");
/// The denied microphone (`:540`).
pub const PERMISSION_DENIED: &str =
    msg!("Microphone access was denied. Enable it in your system settings and try again.");
/// The permission error's button (`:543`).
pub const START_RECORDING: &str = msg!("Start recording");
pub const STOP: &str = msg!("Stop");
pub const CANCEL: &str = msg!("Cancel");
pub const SEND: &str = msg!("Send");
pub const PLAY: &str = msg!("Play");
pub const PAUSE: &str = msg!("Pause");
pub const RERECORD: &str = msg!("Re-record");
/// The handles' names (`AudioWaveform.tsx`, `role="slider"`).
pub const SELECTION_START: &str = msg!("Selection start");
pub const SELECTION_END: &str = msg!("Selection end");
/// The error modal's title (`:363-371`, `:500-505`).
pub const ERROR_TITLE: &str = msg!("Something went wrong");
/// Nothing was captured.
pub const RECORDING_FAILED: &str = msg!("Recording failed. Try again.");
/// The encode or the send failed.
pub const SEND_FAILED: &str = msg!("Unable to send voice message. Try again.");

/// The live waveform: 3 px bars, 2 px apart, 96 px high (`LiveRecordingWaveform.tsx:9-15`).
pub const LIVE_BAR_WIDTH: f32 = 3.0;
pub const LIVE_BAR_GAP: f32 = 2.0;
pub const LIVE_HEIGHT: f32 = 96.0;
/// The newest bars styled as recent.
pub const RECENT_BARS: usize = 8;
/// The review waveform's size and bar count.
pub const REVIEW_WIDTH: f32 = 408.0;
pub const REVIEW_HEIGHT: f32 = 96.0;
pub const REVIEW_BARS: usize = 600;
/// What an arrow key moves a handle by: 0.1 s.
pub const STEP_MS: u64 = 100;

/// The modal's view state.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// A handle being dragged: the start (`false`) or the end.
    dragging: Option<bool>,
    /// When the selection started to play.
    playing_since: Option<Instant>,
    /// The handle the arrow keys move.
    pub focused: Option<bool>,
}

impl State {
    /// Play or Pause was pressed while the modal shows `model`: the playhead's clock starts
    /// now when the selection starts playing, and stops otherwise.
    pub fn toggled(&mut self, model: Option<&VoiceModalModel>, now: Instant) {
        self.playing_since = match model {
            Some(VoiceModalModel::Reviewing { playing: false, .. }) => Some(now),
            _ => None,
        };
    }

    /// Where the playhead is, as a ratio of the whole recording, at `now`; `None` while the
    /// selection does not play. It stops at the selection's end.
    #[must_use]
    pub fn playhead(&self, model: &VoiceModalModel, now: Instant) -> Option<f32> {
        let VoiceModalModel::Reviewing {
            total_ms,
            start_ms,
            end_ms,
            playing: true,
            ..
        } = model
        else {
            return None;
        };
        let since = self.playing_since?;
        let at = (*start_ms
            + u64::try_from(now.duration_since(since).as_millis()).unwrap_or(u64::MAX))
        .min(*end_ms);
        #[allow(clippy::cast_precision_loss)]
        Some(at as f32 / (*total_ms).max(1) as f32)
    }
}

/// What the user does in the modal.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Stop,
    Cancel,
    Send,
    TogglePlay,
    Rerecord,
    RetryOpen,
    /// The trim waveform's pointer.
    Waveform(TrimMessage),
    /// An arrow key on a handle: the start (`false`) or the end, by `steps` × 0.1 s.
    Nudge {
        end: bool,
        steps: i64,
    },
    /// The error modal closed.
    DismissFailure,
}

/// The actions `message` means, given the modal's `model`.
pub fn update(state: &mut State, message: Message, model: &VoiceModalModel) -> Vec<UserAction> {
    let action = match message {
        Message::Stop => VoiceNoteAction::Stop,
        Message::Cancel => VoiceNoteAction::CloseModal,
        Message::Send => VoiceNoteAction::Send,
        Message::TogglePlay => VoiceNoteAction::TogglePlay,
        Message::Rerecord => VoiceNoteAction::Rerecord,
        Message::RetryOpen => VoiceNoteAction::RetryOpen,
        Message::DismissFailure => VoiceNoteAction::DismissFailure,
        Message::Nudge { end, steps } => {
            let Some((start, stop, total)) = selection(model) else {
                return Vec::new();
            };
            let delta = steps * i64::try_from(STEP_MS).unwrap_or(0);
            let moved =
                |at: u64| u64::try_from(i64::try_from(at).unwrap_or(0) + delta).unwrap_or(0);
            let (start, stop) = if end {
                (start, moved(stop).clamp(start + 1, total))
            } else {
                (moved(start).min(stop.saturating_sub(1)), stop)
            };
            set_selection(start, stop)
        }
        Message::Waveform(TrimMessage::Nudge { end, steps }) => {
            return update(
                state,
                Message::Nudge {
                    end,
                    steps: i64::from(steps),
                },
                model,
            );
        }
        Message::Waveform(TrimMessage::Press) => {
            state.dragging = Some(false);
            return Vec::new();
        }
        Message::Waveform(TrimMessage::Release) => {
            state.dragging = None;
            return Vec::new();
        }
        Message::Waveform(TrimMessage::Pointer(x)) => {
            let Some((start, stop, total)) = selection(model) else {
                return Vec::new();
            };
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let at = ((x / REVIEW_WIDTH).clamp(0.0, 1.0) * total as f32) as u64;
            let Some(end) = state.dragging else {
                return Vec::new();
            };
            // The first move picks the nearer handle.
            let end = if state.dragging == Some(false) && at.abs_diff(stop) < at.abs_diff(start) {
                state.dragging = Some(true);
                true
            } else {
                end
            };
            if end {
                set_selection(start, at.max(start + 1))
            } else {
                set_selection(at.min(stop.saturating_sub(1)), stop)
            }
        }
    };
    vec![UserAction::VoiceNote(action)]
}

fn set_selection(start_ms: u64, end_ms: u64) -> VoiceNoteAction {
    VoiceNoteAction::SetSelection {
        start: start_ms * RATE / 1000,
        end: end_ms * RATE / 1000,
    }
}

/// The review's selection and length, in ms.
fn selection(model: &VoiceModalModel) -> Option<(u64, u64, u64)> {
    match model {
        VoiceModalModel::Reviewing {
            start_ms,
            end_ms,
            total_ms,
            ..
        } => Some((*start_ms, *end_ms, *total_ms)),
        _ => None,
    }
}

/// `m:ss.t` (`formatElapsedMs`, `VoiceMessageComposerModal.tsx:114-120`).
#[must_use]
pub fn format_elapsed(ms: u64) -> String {
    let tenths = ms / 100;
    let seconds = tenths / 10;
    format!("{}:{:02}.{}", seconds / 60, seconds % 60, tenths % 10)
}

/// Seconds with two decimals and an `s`: "1.23s".
#[must_use]
pub fn seconds2(ms: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let seconds = ms as f64 / 1000.0;
    format!("{seconds:.2}s")
}

/// "Selection must be at least {seconds}s." with 0.5.
#[must_use]
pub fn too_short() -> String {
    tf!(
        msg!("Selection must be at least {seconds}s."),
        seconds = 0.5
    )
}

/// The live bar heights of `amplitudes`, in px: `max(3, amp × 0.85 × 96)`.
#[must_use]
pub fn live_bar_height(amplitude: f32) -> f32 {
    (amplitude * 0.85 * LIVE_HEIGHT).max(3.0)
}

/// The modal's card over `base` (a click on the backdrop and Escape cancel).
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &VoiceModalModel,
    playhead: Option<f32>,
    map: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let cancel = map(Message::Cancel);
    modal::over(base, view(model, playhead).map(map), cancel)
}

/// The error modal ("Something went wrong") over `base`.
pub fn failure_over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    failure: Failure,
    close: M,
) -> Element<'a, M> {
    let body = match failure {
        Failure::NothingCaptured => RECORDING_FAILED,
        Failure::SendFailed => SEND_FAILED,
    };
    let card = modal::card(
        t(ERROR_TITLE),
        Some(close.clone()),
        modal::description(t(body).to_owned()),
        vec![
            button::primary(t(msg!("Okay")))
                .on_press(close.clone())
                .into(),
        ],
        modal::SMALL,
    );
    modal::over(base, card, close)
}

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

/// The modal's card.
pub fn view<'a>(model: &VoiceModalModel, playhead: Option<f32>) -> Element<'a, Message> {
    let (content, footer): (Element<'a, Message>, Vec<Element<'a, Message>>) = match model {
        VoiceModalModel::Starting => (
            recording_body(0, &[]),
            vec![
                button::secondary(t(CANCEL))
                    .on_press(Message::Cancel)
                    .into(),
                button::primary(t(STOP)).into(),
            ],
        ),
        VoiceModalModel::Recording {
            elapsed_ms,
            amplitudes,
        } => (
            recording_body(*elapsed_ms, amplitudes),
            vec![
                button::secondary(t(CANCEL))
                    .on_press(Message::Cancel)
                    .into(),
                button::primary(t(STOP)).on_press(Message::Stop).into(),
            ],
        ),
        VoiceModalModel::PermissionError => (
            column![
                text(t(PERMISSION_DENIED)).size(14).style(muted),
                button::primary(t(START_RECORDING)).on_press(Message::RetryOpen),
            ]
            .spacing(12)
            .into(),
            vec![
                button::secondary(t(CANCEL))
                    .on_press(Message::Cancel)
                    .into(),
            ],
        ),
        VoiceModalModel::Reviewing {
            total_ms,
            peaks,
            start_ms,
            end_ms,
            playing,
            error,
            can_send,
            send_blocked,
        } => {
            #[allow(clippy::cast_precision_loss)]
            let ratio = |ms: u64| ms as f32 / (*total_ms).max(1) as f32;
            let waveform = trim_waveform(
                &TrimWaveform {
                    bars: peaks.clone(),
                    bar_count: REVIEW_BARS,
                    start: ratio(*start_ms),
                    end: ratio(*end_ms),
                    playhead,
                    width: REVIEW_WIDTH,
                    height: REVIEW_HEIGHT,
                },
                Message::Waveform,
            );
            let summary = row![
                text(tf!(msg!("Selection: {0}"), 0 = seconds2(end_ms - start_ms))).size(14),
                Space::new().width(Fill),
                text(format!("{} → {}", seconds2(*start_ms), seconds2(*end_ms)))
                    .size(14)
                    .style(muted),
            ];
            let controls = row![
                button::secondary(t(if *playing { PAUSE } else { PLAY }))
                    .on_press(Message::TogglePlay),
                button::secondary(t(RERECORD)).on_press(Message::Rerecord),
            ]
            .spacing(8);
            let mut body = column![waveform, summary, controls].spacing(12);
            if *error == Some(ReviewError::TooShort) {
                body = body.push(
                    text(too_short())
                        .size(14)
                        .style(|theme: &Theme| text::Style {
                            color: Some(theme.colors().status_danger),
                        }),
                );
            }
            body = body.push(text(t(REVIEW_HINT)).size(13).style(muted));
            let mut footer: Vec<Element<'a, Message>> = vec![
                button::secondary(t(CANCEL))
                    .on_press(Message::Cancel)
                    .into(),
            ];
            if let Some(left) = send_blocked {
                footer.push(
                    container(
                        text(tf!(
                            msg!("Slowmode is active ({remaining})"),
                            remaining =
                                crate::screens::main::composer::status_rail::format_time(*left)
                        ))
                        .size(12)
                        .style(muted),
                    )
                    .height(36)
                    .align_y(Center)
                    .into(),
                );
            }
            footer.push(
                button::primary(t(SEND))
                    .on_press_maybe(can_send.then_some(Message::Send))
                    .into(),
            );
            (body.into(), footer)
        }
    };
    modal::card(
        t(TITLE),
        Some(Message::Cancel),
        content,
        footer,
        modal::SMALL,
    )
}

/// "Recording", the timer, the live waveform and the hint.
fn recording_body<'a>(elapsed_ms: u64, amplitudes: &[f32]) -> Element<'a, Message> {
    let status = row![
        container(Space::new().width(8).height(8)).style(|theme: &Theme| container::Style {
            background: Some(theme.colors().status_danger.into()),
            border: border::rounded(4.0),
            ..container::Style::default()
        }),
        text(t(RECORDING)).size(14),
        Space::new().width(Fill),
        text(format_elapsed(elapsed_ms)).size(14).style(muted),
    ]
    .spacing(8)
    .align_y(Center);
    column![
        status,
        live_waveform(amplitudes),
        text(t(RECORDING_HINT)).size(13).style(muted)
    ]
    .spacing(12)
    .into()
}

/// The live bars, newest on the right; as many as fit the card's width.
fn live_waveform<'a>(amplitudes: &[f32]) -> Element<'a, Message> {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let fit = (REVIEW_WIDTH / (LIVE_BAR_WIDTH + LIVE_BAR_GAP)) as usize;
    let shown = &amplitudes[amplitudes.len().saturating_sub(fit)..];
    let mut bars = Row::new()
        .spacing(LIVE_BAR_GAP)
        .align_y(Center)
        .height(LIVE_HEIGHT);
    let recent_from = shown.len().saturating_sub(RECENT_BARS);
    for (index, amplitude) in shown.iter().enumerate() {
        let recent = index >= recent_from;
        bars = bars.push(
            container(
                Space::new()
                    .width(LIVE_BAR_WIDTH)
                    .height(live_bar_height(*amplitude)),
            )
            .style(move |theme: &Theme| container::Style {
                background: Some(
                    if recent {
                        theme.colors().brand_primary
                    } else {
                        Color {
                            a: 0.6,
                            ..theme.colors().text_primary_muted
                        }
                    }
                    .into(),
                ),
                border: border::rounded(LIVE_BAR_WIDTH / 2.0),
                ..container::Style::default()
            }),
        );
    }
    container(bars)
        .width(Fill)
        .height(LIVE_HEIGHT)
        .align_x(iced::alignment::Horizontal::Right)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            border: border::rounded(theme.tokens().radii.md),
            ..container::Style::default()
        })
        .into()
}

/// The playhead's clock, for the shell: a frame every 16 ms while the selection plays.
pub const PLAYHEAD_TICK: Duration = Duration::from_millis(16);
