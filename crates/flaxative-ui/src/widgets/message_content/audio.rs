//! The audio player of an audio attachment (`fork:fluxer_app/src/features/voice/components/media_player/components/InlineAudioPlayer.tsx`,
//! `InlineAudioPlayer.module.css`, inside `embeds/media/EmbedAudio.tsx`; Daily use 37a, #378):
//!
//! ```text
//! +----------------------------------------------------+
//! | ( > )  song.ogg                                    |  36 px round play button, the name
//! |        2.9MB · 3:00                                |  `size · M:SS`
//! | [=========o-------------------------]  0:45 / 3:00 |  the progress bar, the time
//! | (vol) ---                           1x  *  [v]     |  volume; rate, favourite, download
//! +----------------------------------------------------+
//! ```
//!
//! The store plays it through the media player (`UserAction::PlayAttachment`, Daily use 25:
//! any length, one attachment at a time) and reports where it is
//! ([`flaxative_core::selectors::audio_player`]). A press on the play button while it plays
//! pauses it (`UserAction::PauseAttachment`) and a press while paused resumes it where it was
//! (#576). A press or a drag on the bar seeks
//! where it is let go (`UserAction::SeekAttachment`); with the pointer over the card, ← and →
//! seek 5 % back or on (`handleProgressKeyDown`: the original's bar takes them when focused,
//! the native client gives them to the card under the pointer, as its video players do). The
//! rate button cycles `[1, 1.5, 2, 0.75]` (`AUDIO_PLAYBACK_RATES`; voice messages
//! `[0.75, 1, 1.5, 2]`), its tooltip "Playback speed: 1.5x". The volume and mute are the
//! video players' (`UserAction::SetMediaVolume`, `ToggleMediaMute`); the volume slider shows
//! while the pointer is on the card (`expandable`). The star adds the file to saved media or
//! removes it (`attachments::Message::Favorite`).

use std::time::Duration;

use flaxative_core::App;
use flaxative_core::UserAction;
use flaxative_core::chat::media::AudioPlayerModel;
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::tooltip::Position;
use iced::widget::{Column, Row, button, center, container, mouse_area, row, slider, svg, text};
use iced::{Alignment, Fill, Pixels, border};

use super::attachments::{Download, Message as AttachmentMessage};
use super::spoiler;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM};
use crate::theme::icons::{self, IconName};
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::video_player::{controls, progress, volume};

/// The card is as wide as a file card (`.container { max-width: 25rem }`).
pub const WIDTH: f32 = super::file_card::WIDTH;
/// `.playButton`: 2.25 rem, round; its icon 20 px.
const PLAY: f32 = 36.0;
const PLAY_ICON: f32 = 20.0;
/// `.container { padding: var(--spacing-3); gap: var(--spacing-2) }`, `--radius-lg`.
const PADDING: f32 = 12.0;
const GAP: f32 = 8.0;
const RADIUS: f32 = 8.0;
/// `.header { gap: var(--spacing-3) }`.
const HEADER_GAP: f32 = 12.0;
/// The progress bar: a 1.25 rem strip with a 0.25 rem track, the thumb 0.75 rem
/// (`MediaProgressBar.module.css`).
const BAR: f32 = 20.0;
const TRACK: f32 = 4.0;
const THUMB: f32 = 12.0;
/// `.time { min-width: 4.375rem; font-size: 0.6875rem }`.
const TIME_WIDTH: f32 = 70.0;
/// `.actionButton`: 2 rem, its icon 18 px.
const ACTION: f32 = 32.0;
const ACTION_ICON: f32 = 18.0;
/// The compact volume control: a 1.75 rem mute button, a 3.125 rem slider.
const MUTE: f32 = 28.0;
const VOLUME_SLIDER: f32 = 50.0;
/// The rate button (`.small`): 2.375 × 1.375 rem, 0.6875 rem.
const RATE_WIDTH: f32 = 38.0;
const RATE_HEIGHT: f32 = 22.0;
/// A voice message's bars: 3 px wide, 2 px apart, in a 24 px box.
pub const VOICE_BAR_WIDTH: f32 = 3.0;
pub const VOICE_BAR_GAP: f32 = 2.0;
pub const VOICE_BARS_HEIGHT: f32 = 24.0;
/// ← and → move by 5 % of the length.
pub const SEEK_STEP: f32 = 0.05;
/// The card's height: header, progress, controls, gaps and padding.
pub const HEIGHT: f32 = PLAY + BAR + ACTION + 2.0 * GAP + 2.0 * PADDING + 2.0;

/// `ADD_TO_FAVORITES_DESCRIPTOR`, `REMOVE_FROM_FAVORITES_DESCRIPTOR`.
pub const ADD_TO_FAVORITES: &str = msg!("Add to favorites");
pub const REMOVE_FROM_FAVORITES: &str = msg!("Remove from favorites");
/// `DOWNLOAD_DESCRIPTOR`.
pub const DOWNLOAD_TEXT: &str = msg!("Download");

/// What the user did on the card.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Play this attachment.
    Play(Snowflake),
    /// Pause what plays (#576).
    Pause,
    /// Seek to a share of its length, 0 to 1.
    Seek {
        attachment_id: Snowflake,
        fraction: f32,
    },
    /// The rate button.
    CycleRate(Snowflake),
    /// The mute button.
    ToggleMute,
    /// The bar is dragged to this share (view state until it is let go).
    SeekDraft {
        attachment_id: Snowflake,
        fraction: f32,
    },
    /// The bar was let go: seek where it was dragged.
    SeekRelease,
    /// The volume slider is dragged (view state until it is let go).
    VolumeDraft(f32),
    /// The volume slider was let go: the store saves it.
    VolumeRelease,
    /// The pointer came onto the card, or left it.
    Hover {
        attachment_id: Snowflake,
        entered: bool,
    },
}

/// What the card shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub message_id: Snowflake,
    pub attachment_id: Snowflake,
    /// The title or file name without its extension.
    pub name: String,
    pub extension: String,
    /// "37.3kB".
    pub size: String,
    /// "0:01"; "0:00" when the server gave none.
    pub duration: String,
    /// This attachment is the one the store plays or loads.
    pub active: bool,
    /// It is audible (loaded and not paused).
    pub playing: bool,
    pub hidden: bool,
    pub expired: bool,
    pub download: Option<Download>,
    /// Where it is (0 unless it plays) and how long it is.
    pub position: Duration,
    pub length: Option<Duration>,
    /// Its playback rate.
    pub rate: f32,
    /// The media volume and mute, shared with the video players.
    pub volume: f32,
    pub muted: bool,
    /// The star: `Some(saved)` when it is drawn ("Show the favourite button", a sent message).
    pub favorite: Option<bool>,
    /// A voice message's 32 bars (#635, voice messages spec §5.8), drawn in the progress
    /// bar's place with the time left; `None` for any other audio.
    pub voice: Option<Vec<f32>>,
}

impl Model {
    /// What a press on the play button asks: pause the one playing or loading, else play (or
    /// resume) it (`handlePlayToggle`, #576).
    #[must_use]
    pub fn press(&self) -> Message {
        if self.playing {
            Message::Pause
        } else {
            Message::Play(self.attachment_id)
        }
    }

    /// The model with the store's player of this attachment applied.
    #[must_use]
    pub fn with_player(mut self, player: &AudioPlayerModel) -> Self {
        self.position = player.position;
        if player.duration.is_some() {
            self.length = player.duration;
        }
        self.rate = player.rate;
        self.volume = player.volume;
        self.muted = player.muted;
        self
    }

    /// How much is played: 0 to 1.
    #[must_use]
    pub fn progress(&self) -> f32 {
        progress::fraction(self.position, self.length)
    }

    /// "0:45 / 3:00" (`formatDuration(currentTime) / formatDuration(duration)`).
    #[must_use]
    pub fn time_text(&self) -> String {
        format!(
            "{} / {}",
            format_duration(Some(self.position.as_secs_f64())),
            self.length_text()
        )
    }

    /// A voice message's time left, `M:SS` (`VoiceMessagePlayer.tsx`'s remaining time).
    #[must_use]
    pub fn remaining_text(&self) -> String {
        match self.length {
            Some(length) => {
                format_duration(Some(length.saturating_sub(self.position).as_secs_f64()))
            }
            None => self.duration.clone(),
        }
    }

    fn length_text(&self) -> String {
        match self.length {
            Some(length) => format_duration(Some(length.as_secs_f64())),
            None => self.duration.clone(),
        }
    }

    /// "37.3kB · 0:01": the size, then the length when there is one (`.fileMeta`).
    #[must_use]
    pub fn meta(&self) -> String {
        let has_length = self.length.is_some_and(|length| !length.is_zero());
        match (self.size.is_empty(), has_length) {
            (false, true) => format!("{} · {}", self.size, self.length_text()),
            (false, false) => self.size.clone(),
            (true, true) => self.length_text(),
            (true, false) => String::new(),
        }
    }

    /// "1x", "1.5x" (`formatRate`).
    #[must_use]
    pub fn rate_text(&self) -> String {
        controls::rate_text(self.rate)
    }

    /// "Playback speed: 1.5x" (`PLAYBACK_SPEED_DESCRIPTOR`), in the interface language.
    #[must_use]
    pub fn rate_tooltip(&self) -> String {
        tf!(
            "Playback speed: {formattedRate}",
            formattedRate = self.rate_text()
        )
    }

    /// A seek `delta` (a share of the length) from where it is, kept within 0 and 1.
    #[must_use]
    pub fn seek_by(&self, delta: f32) -> Message {
        Message::Seek {
            attachment_id: self.attachment_id,
            fraction: (self.progress() + delta).clamp(0.0, 1.0),
        }
    }

    /// What a key does with the pointer on the card: ← and → seek 5 % (`handleProgressKeyDown`).
    #[must_use]
    pub fn key(&self, code: iced::keyboard::key::Code) -> Option<Message> {
        use iced::keyboard::key::Code;
        match code {
            Code::ArrowLeft => Some(self.seek_by(-SEEK_STEP)),
            Code::ArrowRight => Some(self.seek_by(SEEK_STEP)),
            _ => None,
        }
    }
}

/// The store action of a card message that needs no view state; `None` for the others.
#[must_use]
pub fn action(message_id: Snowflake, message: &Message) -> Option<UserAction> {
    Some(match *message {
        Message::Play(attachment_id) => UserAction::PlayAttachment {
            message_id,
            attachment_id,
        },
        Message::Pause => UserAction::PauseAttachment,
        Message::Seek {
            attachment_id,
            fraction,
        } => UserAction::SeekAttachment {
            message_id,
            attachment_id,
            fraction: fraction.clamp(0.0, 1.0),
        },
        Message::CycleRate(attachment_id) => UserAction::CycleAttachmentRate {
            message_id,
            attachment_id,
        },
        Message::ToggleMute => UserAction::ToggleMediaMute,
        _ => return None,
    })
}

/// Whether a card message is view state ([`Local::update`] takes it), not a store action.
#[must_use]
pub fn is_local(message: &Message) -> bool {
    matches!(
        message,
        Message::SeekDraft { .. }
            | Message::SeekRelease
            | Message::VolumeDraft(_)
            | Message::VolumeRelease
            | Message::Hover { .. }
    )
}

/// The cards' view state (in `main::media::State`): the card under the pointer, a drag of a
/// bar or of the volume slider.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Local {
    /// The card under the pointer: its message and attachment.
    pub hovered: Option<(Snowflake, Snowflake)>,
    /// A bar being dragged: its message, attachment and share.
    pub seek: Option<(Snowflake, Snowflake, f32)>,
    /// The volume slider being dragged.
    pub volume: Option<f32>,
}

impl Local {
    /// Applies `message` (of a card of `message_id`) and says what the store is told.
    pub fn update(&mut self, message_id: Snowflake, message: Message) -> Vec<UserAction> {
        if let Some(action) = action(message_id, &message) {
            return vec![action];
        }
        match message {
            Message::SeekDraft {
                attachment_id,
                fraction,
            } => {
                self.seek = Some((message_id, attachment_id, fraction.clamp(0.0, 1.0)));
                Vec::new()
            }
            Message::SeekRelease => self
                .seek
                .take()
                .map(
                    |(message_id, attachment_id, fraction)| UserAction::SeekAttachment {
                        message_id,
                        attachment_id,
                        fraction,
                    },
                )
                .into_iter()
                .collect(),
            Message::VolumeDraft(volume) => {
                self.volume = Some(volume.clamp(0.0, 1.0));
                Vec::new()
            }
            Message::VolumeRelease => self
                .volume
                .take()
                .map(UserAction::SetMediaVolume)
                .into_iter()
                .collect(),
            Message::Hover {
                attachment_id,
                entered,
            } => {
                if entered {
                    self.hovered = Some((message_id, attachment_id));
                } else if self.hovered == Some((message_id, attachment_id)) {
                    self.hovered = None;
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// What a key does: the card under the pointer takes ← and →.
    #[must_use]
    pub fn key(&self, app: &App, code: iced::keyboard::key::Code) -> Option<UserAction> {
        let (message_id, attachment_id) = self.hovered?;
        let player = flaxative_core::selectors::audio_player(app, message_id, attachment_id);
        let model = blank(message_id, attachment_id).with_player(&player);
        action(message_id, &model.key(code)?)
    }

    /// `model` as drawn: a bar or a volume slider being dragged shows where it is.
    #[must_use]
    pub fn shown(&self, model: &Model) -> Model {
        let mut shown = model.clone();
        if let Some((message_id, attachment_id, fraction)) = self.seek
            && message_id == model.message_id
            && attachment_id == model.attachment_id
            && let Some(length) = model.length
        {
            shown.position = length.mul_f64(f64::from(fraction));
        }
        if let Some(volume) = self.volume {
            shown.volume = volume;
            shown.muted = volume <= 0.0;
        }
        shown
    }

    /// The card is under the pointer: its volume slider shows.
    #[must_use]
    pub fn hovers(&self, model: &Model) -> bool {
        self.hovered == Some((model.message_id, model.attachment_id))
    }
}

/// A card with nothing but its ids, for the keyboard.
fn blank(message_id: Snowflake, attachment_id: Snowflake) -> Model {
    Model {
        message_id,
        attachment_id,
        name: String::new(),
        extension: String::new(),
        size: String::new(),
        duration: String::new(),
        active: false,
        playing: false,
        hidden: false,
        expired: false,
        download: None,
        position: Duration::ZERO,
        length: None,
        rate: 1.0,
        volume: 1.0,
        muted: false,
        favorite: None,
        voice: None,
    }
}

/// `formatTime`: "m:ss", or "h:mm:ss" from an hour.
#[must_use]
pub fn format_duration(seconds: Option<f64>) -> String {
    let total = seconds
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map_or(0, |seconds| {
            // Clamped to a day: far within u64.
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "positive, finite and clamped"
            )]
            let whole = seconds.min(86_400.0).floor() as u64;
            whole
        });
    let (hours, minutes, seconds) = (total / 3600, (total / 60) % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// The card; under a spoiler, its cover; expired, dimmed under the expired text. `local` is
/// the cards' view state (none where it is not kept, as in search results).
pub fn view<'a>(model: &Model, local: Option<&Local>) -> Element<'a, AttachmentMessage> {
    let (shown, hovered) = match local {
        Some(local) => (local.shown(model), local.hovers(model)),
        None => (model.clone(), false),
    };
    let card = card(&shown, hovered);
    if model.hidden {
        let id = model.attachment_id;
        iced::widget::stack![
            card,
            spoiler::cover(Fill, Fill, AttachmentMessage::RevealSpoiler(id))
        ]
        .into()
    } else if model.expired {
        super::attachments::expired_over(card)
    } else {
        let id = model.attachment_id;
        mouse_area(card)
            .on_enter(AttachmentMessage::Audio(Message::Hover {
                attachment_id: id,
                entered: true,
            }))
            .on_exit(AttachmentMessage::Audio(Message::Hover {
                attachment_id: id,
                entered: false,
            }))
            .into()
    }
}

/// `.actionButton`: a 2 rem square, `--text-secondary`, `--background-tertiary` when hovered.
fn action_button<'a>(
    icon: IconName,
    label: &str,
    on_press: AttachmentMessage,
) -> Element<'a, AttachmentMessage> {
    let glyph = svg(icons::svg(icon))
        .width(ACTION_ICON)
        .height(ACTION_ICON)
        .style(|theme: &Theme, status| svg::Style {
            color: Some(match status {
                svg::Status::Hovered => theme.colors().text_primary,
                svg::Status::Idle => theme.colors().text_secondary,
            }),
        });
    let button = button(center(glyph))
        .width(ACTION)
        .height(ACTION)
        .padding(0)
        .style(|theme: &Theme, status| button::Style {
            background: match status {
                button::Status::Hovered | button::Status::Pressed => {
                    Some(theme.colors().background_tertiary.into())
                }
                button::Status::Active | button::Status::Disabled => None,
            },
            border: border::rounded(4),
            ..button::Style::default()
        })
        .on_press(on_press);
    tooltip_for(button, label, Position::Top).into()
}

fn play_button<'a>(model: &Model) -> Element<'a, AttachmentMessage> {
    let glyph = if model.playing {
        IconName::Pause
    } else {
        IconName::Play
    };
    let play = button(center(
        svg(icons::svg(glyph))
            .width(PLAY_ICON)
            .height(PLAY_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_on_brand_primary),
            }),
    ))
    .width(PLAY)
    .height(PLAY)
    .padding(0)
    .style(|theme: &Theme, status| button::Style {
        background: Some(
            match status {
                button::Status::Hovered | button::Status::Pressed => theme.colors().brand_secondary,
                button::Status::Active | button::Status::Disabled => theme.colors().brand_primary,
            }
            .into(),
        ),
        border: border::rounded(PLAY / 2.0),
        ..button::Style::default()
    });
    if model.expired {
        play.into()
    } else {
        play.on_press(AttachmentMessage::Audio(model.press()))
            .into()
    }
}

/// The rail and thumb colours of the bars: `--brand-primary-light` over
/// `--background-modifier-accent`; the fill and thumb are `--brand-primary-foreground` in
/// the light theme (`MediaProgressBar.module.css:145-148`,
/// `MediaVolumeControl.module.css:118-121`).
fn bar_style(theme: &Theme, track: f32, thumb: f32) -> slider::Style {
    let colors = theme.colors();
    let fill = crate::theme::palette::brand_accent(theme);
    slider::Style {
        rail: slider::Rail {
            backgrounds: (fill.into(), colors.background_modifier_accent.into()),
            width: track,
            border: border::rounded(track / 2.0),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle {
                radius: thumb / 2.0,
            },
            background: fill.into(),
            border_width: 0.0,
            border_color: iced::Color::TRANSPARENT,
        },
    }
}

/// The progress bar; the thumb shows while the pointer is on it.
/// A voice message's bars: played ones in the brand colour, a press on a bar seeks there
/// (`VoiceMessagePlayer.tsx:37-100`).
fn voice_bars<'a>(model: &Model, bars: &[f32]) -> Element<'a, AttachmentMessage> {
    use super::voice_message::{BAR_COUNT, bar_height, played_bars, seek_fraction};
    let played = played_bars(model.progress(), BAR_COUNT);
    let mut row = Row::new()
        .spacing(VOICE_BAR_GAP)
        .align_y(Alignment::Center)
        .height(VOICE_BARS_HEIGHT);
    for (index, value) in bars.iter().take(BAR_COUNT).enumerate() {
        let lit = index < played;
        let bar = container(
            iced::widget::space()
                .width(VOICE_BAR_WIDTH)
                .height(bar_height(*value) * VOICE_BARS_HEIGHT),
        )
        .style(move |theme: &Theme| container::Style {
            background: Some(
                if lit {
                    crate::theme::palette::voice_bar_played(theme)
                } else {
                    theme.colors().background_modifier_accent
                }
                .into(),
            ),
            border: border::rounded(VOICE_BAR_WIDTH / 2.0),
            ..container::Style::default()
        });
        let bar: Element<'a, AttachmentMessage> = if model.length.is_some() && !model.expired {
            mouse_area(
                container(bar)
                    .height(VOICE_BARS_HEIGHT)
                    .align_y(Alignment::Center),
            )
            .on_press(AttachmentMessage::Audio(Message::Seek {
                attachment_id: model.attachment_id,
                fraction: seek_fraction(index, BAR_COUNT),
            }))
            .interaction(iced::mouse::Interaction::Pointer)
            .into()
        } else {
            bar.into()
        };
        row = row.push(bar);
    }
    container(row).width(Fill).into()
}

/// The time left of a voice message, `M:SS`.
fn remaining<'a>(model: &Model) -> Element<'a, AttachmentMessage> {
    container(
        text(model.remaining_text())
            .size(11)
            .font(FONT_MONO)
            .line_height(LineHeight::Absolute(Pixels(11.0)))
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .width(TIME_WIDTH)
    .align_x(Alignment::End)
    .into()
}

fn progress_bar<'a>(model: &Model) -> Element<'a, AttachmentMessage> {
    if model.length.is_none() || model.expired {
        // Nothing to seek in: the track alone.
        return container(
            container(iced::widget::space().width(Fill).height(TRACK)).style(|theme: &Theme| {
                container::Style {
                    background: Some(theme.colors().background_modifier_accent.into()),
                    border: border::rounded(TRACK / 2.0),
                    ..container::Style::default()
                }
            }),
        )
        .height(BAR)
        .width(Fill)
        .align_y(Alignment::Center)
        .into();
    }
    let attachment_id = model.attachment_id;
    slider(0.0..=1.0_f32, model.progress(), move |fraction| {
        AttachmentMessage::Audio(Message::SeekDraft {
            attachment_id,
            fraction,
        })
    })
    .step(0.001_f32)
    .height(BAR)
    .width(Fill)
    .on_release(AttachmentMessage::Audio(Message::SeekRelease))
    .style(|theme: &Theme, status| {
        let thumb = match status {
            slider::Status::Hovered | slider::Status::Dragged => THUMB,
            slider::Status::Active => 0.0,
        };
        bar_style(theme, TRACK, thumb)
    })
    .into()
}

/// The compact volume control: the mute button, and the slider while the card is hovered.
fn volume_control<'a>(model: &Model, expanded: bool) -> Element<'a, AttachmentMessage> {
    let label = if model.muted {
        controls::UNMUTE
    } else {
        controls::MUTE
    };
    let glyph = svg(icons::svg(volume::icon(model.volume, model.muted)))
        .width(ACTION_ICON)
        .height(ACTION_ICON)
        .style(|theme: &Theme, status| svg::Style {
            color: Some(match status {
                svg::Status::Hovered => theme.colors().text_primary,
                svg::Status::Idle => theme.colors().text_secondary,
            }),
        });
    let mute = button(center(glyph))
        .width(MUTE)
        .height(MUTE)
        .padding(0)
        .style(|theme: &Theme, status| button::Style {
            background: match status {
                button::Status::Hovered | button::Status::Pressed => {
                    Some(theme.colors().background_modifier_hover.into())
                }
                button::Status::Active | button::Status::Disabled => None,
            },
            border: border::rounded(4),
            ..button::Style::default()
        })
        .on_press(AttachmentMessage::Audio(Message::ToggleMute));
    let mut parts = Row::new()
        .push(tooltip_for(mute, label, Position::Top))
        .spacing(2)
        .align_y(Alignment::Center);
    if expanded {
        let value = if model.muted { 0.0 } else { model.volume };
        parts = parts.push(
            container(
                slider(0.0..=1.0_f32, value, |volume| {
                    AttachmentMessage::Audio(Message::VolumeDraft(volume))
                })
                .step(0.01_f32)
                .width(VOLUME_SLIDER)
                .height(BAR)
                .on_release(AttachmentMessage::Audio(Message::VolumeRelease))
                .style(|theme: &Theme, _| bar_style(theme, 3.0, 10.0)),
            )
            .padding([0.0, 6.0]),
        );
    }
    parts.into()
}

/// The rate button (`MediaPlaybackRate.tsx`, `size="small"`): `--brand-primary-light` when
/// it is not 1.
fn rate_button<'a>(model: &Model) -> Element<'a, AttachmentMessage> {
    let active = (model.rate - 1.0).abs() > 1e-3;
    let label = text(model.rate_text())
        .size(11)
        .font(FONT_MONO)
        .line_height(LineHeight::Absolute(Pixels(11.0)))
        .style(move |theme: &Theme| text::Style {
            color: Some(if active {
                crate::theme::palette::brand_accent(theme)
            } else {
                theme.colors().text_secondary
            }),
        });
    let button = button(center(label))
        .width(RATE_WIDTH)
        .height(RATE_HEIGHT)
        .padding(0)
        .style(|theme: &Theme, status| button::Style {
            background: match status {
                button::Status::Hovered => Some(theme.colors().background_modifier_hover.into()),
                button::Status::Pressed => Some(theme.colors().background_modifier_selected.into()),
                button::Status::Active | button::Status::Disabled => None,
            },
            border: border::rounded(4),
            ..button::Style::default()
        })
        .on_press(AttachmentMessage::Audio(Message::CycleRate(
            model.attachment_id,
        )));
    tooltip_for(button, &model.rate_tooltip(), Position::Top).into()
}

fn card<'a>(model: &Model, hovered: bool) -> Element<'a, AttachmentMessage> {
    let name = row![
        text(model.name.clone())
            .size(14)
            .line_height(LineHeight::Absolute(Pixels(18.0)))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(model.extension.clone())
            .size(14)
            .line_height(LineHeight::Absolute(Pixels(18.0)))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    ];
    let meta = text(model.meta())
        .size(12)
        .line_height(LineHeight::Absolute(Pixels(16.0)))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let info = Column::new()
        .push(container(name).clip(true))
        .push(meta)
        .spacing(2)
        .width(Fill);
    let header = row![play_button(model), info]
        .spacing(HEADER_GAP)
        .align_y(Alignment::Center);
    let time = container(
        text(model.time_text())
            .size(11)
            .font(FONT_MONO)
            .line_height(LineHeight::Absolute(Pixels(11.0)))
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .width(TIME_WIDTH)
    .align_x(Alignment::End);
    let progress = match &model.voice {
        Some(bars) => row![voice_bars(model, bars), remaining(model)]
            .spacing(GAP)
            .align_y(Alignment::Center),
        None => row![progress_bar(model), time]
            .spacing(GAP)
            .align_y(Alignment::Center),
    };
    let mut right = Row::new()
        .push(rate_button(model))
        .spacing(4)
        .align_y(Alignment::Center);
    if let Some(saved) = model.favorite {
        let (icon, label) = if saved {
            (IconName::StarFill, t(REMOVE_FROM_FAVORITES))
        } else {
            (IconName::StarRegular, t(ADD_TO_FAVORITES))
        };
        right = right.push(action_button(
            icon,
            label,
            AttachmentMessage::Favorite(model.attachment_id),
        ));
    }
    if let Some(download) = &model.download {
        right = right.push(action_button(
            IconName::DownloadSimple,
            t(DOWNLOAD_TEXT),
            AttachmentMessage::Download {
                url: download.url.clone(),
                filename: download.filename.clone(),
            },
        ));
    }
    let controls = row![
        volume_control(model, hovered),
        iced::widget::space().width(Fill),
        right
    ]
    .height(ACTION)
    .align_y(Alignment::Center);
    container(
        Column::new()
            .push(header)
            .push(progress)
            .push(controls)
            .spacing(GAP),
    )
    .padding(PADDING)
    .width(WIDTH)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary.into()),
            border: border::rounded(RADIUS)
                .width(1)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    })
    .into()
}
