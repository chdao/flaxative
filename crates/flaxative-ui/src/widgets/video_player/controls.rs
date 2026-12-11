//! The player's control bar (`VideoPlayer.tsx`, `.controlsOverlay`): the progress bar on
//! top, then a row on `--background-primary` with play/pause (`MediaPlayButton`), the
//! vertical volume (`MediaVerticalVolumeControl`), the time (`MediaTimeDisplay`), and on the
//! right the playback rate (`MediaPlaybackRate`) and fullscreen (`MediaFullscreenButton`).
//! The time and the rate are left out below `VIDEO_BREAKPOINTS.SMALL`. There is no
//! picture-in-picture button (spec §19.5).
//!
//! [`controls`] lists what the bar shows, in order and with the original's words; [`view`]
//! draws it; [`visible`] is `selectMediaControlsVisible` with the idle delay of
//! `useControlsVisibility.ts`.

use flaxative_core::chat::video::{VideoPlayerModel, VideoState};
use flaxative_i18n::{msg, t, tc};
use iced::widget::text::LineHeight;
use iced::widget::tooltip::Position;
use iced::widget::{Column, Row, button, center, container, space, svg, text};
use iced::{Alignment, Length, Padding, Pixels, border};

use super::{
    CONTROLS_AUTOHIDE_DELAY, CONTROLS_AUTOHIDE_FULLSCREEN_DELAY, Message, PlayerLocal, progress,
    volume,
};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_MONO;
use crate::theme::icons::{self, IconName};
use crate::widgets::tooltip::tooltip_for;

/// `PLAY_DESCRIPTOR`.
pub const PLAY: &str = msg!("Play");
/// `PAUSE_DESCRIPTOR`.
pub const PAUSE: &str = msg!("Pause");
/// `MUTE_DESCRIPTOR` (in the [`PLAYBACK_CONTEXT`], as the media player's).
pub const MUTE: &str = msg!(ctx: "playback-control-action", "Mute");
/// `UNMUTE_DESCRIPTOR` (in the [`PLAYBACK_CONTEXT`]).
pub const UNMUTE: &str = msg!(ctx: "playback-control-action", "Unmute");
/// The context of [`MUTE`] and [`UNMUTE`].
const PLAYBACK_CONTEXT: &str = "playback-control-action";
/// `PLAYBACK_SPEED_2_DESCRIPTOR`: the rate button's tooltip.
pub const PLAYBACK_SPEED: &str = msg!("Playback speed");
/// `ENTER_FULLSCREEN_DESCRIPTOR`.
pub const ENTER_FULLSCREEN: &str = msg!("Enter fullscreen");
/// `EXIT_FULLSCREEN_DESCRIPTOR`.
pub const EXIT_FULLSCREEN: &str = msg!("Exit fullscreen");
/// `VIDEO_BREAKPOINTS.SMALL`: narrower, no time and no rate.
pub const SMALL_BREAKPOINT: f32 = 240.0;
/// `.button.small` of the play and fullscreen buttons: 1.5 rem.
pub const BUTTON: f32 = 24.0;
/// The play icon (`SIZE_MAP.small`) and the others' `iconSize={18}`.
const PLAY_ICON: f32 = 16.0;
const ICON: f32 = 18.0;
/// `.controlsRow`: padding 0.5 rem 0.5 rem 0.25 rem, gap 0.25 rem, pulled up 0.5 rem under
/// the progress bar; the groups' gap 0.125 rem.
pub const ROW_PADDING: Padding = Padding {
    top: 8.0,
    right: 8.0,
    bottom: 4.0,
    left: 8.0,
};
const ROW_GAP: f32 = 4.0;
const GROUP_GAP: f32 = 2.0;
/// `.small` of `MediaPlaybackRate.module.css`: 2.375 × 1.375 rem, 0.6875 rem text.
const RATE_WIDTH: f32 = 38.0;
const RATE_HEIGHT: f32 = 22.0;
const SMALL_TEXT: f32 = 11.0;

/// One part of the bar, with what it says.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Progress,
    /// Play/pause and its label ("Play", "Pause").
    PlayPause {
        label: &'static str,
    },
    /// The mute button and its label ("Mute", "Unmute").
    Volume {
        label: &'static str,
    },
    /// "1:05 / 3:20".
    Time {
        text: String,
    },
    /// "1.5x", with the tooltip "Playback speed".
    Rate {
        text: String,
        tooltip: &'static str,
    },
    /// "Enter fullscreen" or "Exit fullscreen".
    Fullscreen {
        label: &'static str,
    },
}

/// The player plays (or is about to): its button pauses.
fn transport_playing(model: &VideoPlayerModel) -> bool {
    matches!(
        model.state,
        VideoState::Loading | VideoState::Playing | VideoState::Buffering
    )
}

/// `formatRate`: "1x", "1.5x", "2x", "0.75x".
#[must_use]
pub fn rate_text(rate: f32) -> String {
    format!("{rate}x")
}

/// What the bar of `model` shows at `width`, in order; its labels in the interface language.
#[must_use]
pub fn controls(model: &VideoPlayerModel, width: f32) -> Vec<Control> {
    let small = width < SMALL_BREAKPOINT;
    let mut parts = vec![
        Control::Progress,
        Control::PlayPause {
            label: t(if transport_playing(model) {
                PAUSE
            } else {
                PLAY
            }),
        },
        Control::Volume {
            label: tc(PLAYBACK_CONTEXT, if model.muted { UNMUTE } else { MUTE }),
        },
    ];
    if !small {
        parts.push(Control::Time {
            text: model.time_text.clone(),
        });
        parts.push(Control::Rate {
            text: rate_text(model.rate),
            tooltip: t(PLAYBACK_SPEED),
        });
    }
    parts.push(Control::Fullscreen {
        label: t(if model.fullscreen {
            EXIT_FULLSCREEN
        } else {
            ENTER_FULLSCREEN
        }),
    });
    parts
}

/// Whether the controls show: always unless the video plays; while it plays, during a seek
/// or a volume drag, and until the pointer has been still (or gone) for the idle delay
/// (one second in fullscreen).
#[must_use]
pub fn visible(model: &VideoPlayerModel, local: &PlayerLocal) -> bool {
    if model.state != VideoState::Playing
        || local.seek_drag.is_some()
        || local.volume_draft.is_some()
    {
        return true;
    }
    let delay = if model.fullscreen {
        CONTROLS_AUTOHIDE_FULLSCREEN_DELAY
    } else {
        CONTROLS_AUTOHIDE_DELAY
    };
    !local.left && local.now.saturating_sub(local.last_activity) < delay
}

/// A 24 px icon button of the bar (`.button`: `--text-secondary`, dimmed while hovered) with
/// its tooltip.
pub(super) fn icon_button<'a>(
    icon: IconName,
    icon_size: f32,
    label: &str,
    on_press: Message,
) -> Element<'a, Message> {
    let glyph = svg(icons::svg(icon))
        .width(icon_size)
        .height(icon_size)
        .style(|theme: &Theme, status| svg::Style {
            color: Some(match status {
                svg::Status::Hovered => theme.colors().text_secondary.scale_alpha(0.8),
                svg::Status::Idle => theme.colors().text_secondary,
            }),
        });
    let button = button(center(glyph))
        .width(BUTTON)
        .height(BUTTON)
        .padding(0)
        .style(|_theme: &Theme, _| button::Style::default())
        .on_press(on_press);
    tooltip_for(button, label, Position::Top).into()
}

/// The bar: the progress bar over the row of buttons.
pub fn view<'a>(model: &VideoPlayerModel, local: &PlayerLocal, width: f32) -> Element<'a, Message> {
    let id = model.id;
    let mut left = Row::new().spacing(GROUP_GAP).align_y(Alignment::Center);
    let mut right = Row::new().spacing(GROUP_GAP).align_y(Alignment::Center);
    for control in controls(model, width) {
        match control {
            // Drawn over the row below.
            Control::Progress => {}
            Control::PlayPause { label } => {
                let icon = if transport_playing(model) {
                    IconName::Pause
                } else {
                    IconName::Play
                };
                left = left.push(icon_button(icon, PLAY_ICON, label, Message::TogglePlay(id)));
            }
            Control::Volume { label } => {
                left = left.push(volume::button(model, local, label));
            }
            Control::Time { text: time } => {
                left = left.push(
                    container(
                        text(time)
                            .size(SMALL_TEXT)
                            .line_height(LineHeight::Absolute(Pixels(BUTTON)))
                            .font(FONT_MONO)
                            .wrapping(text::Wrapping::None)
                            .style(|theme: &Theme| text::Style {
                                color: Some(theme.colors().text_secondary),
                            }),
                    )
                    .padding([0.0, 4.0]),
                );
            }
            Control::Rate {
                text: rate,
                tooltip,
            } => {
                let active = (model.rate - 1.0).abs() > f32::EPSILON;
                let label = text(rate)
                    .size(SMALL_TEXT)
                    .line_height(LineHeight::Absolute(Pixels(RATE_HEIGHT)))
                    .font(iced::Font {
                        weight: iced::font::Weight::Semibold,
                        ..FONT_MONO
                    })
                    .align_x(Alignment::Center)
                    .width(Length::Fill);
                let button = button(label)
                    .width(RATE_WIDTH)
                    .height(RATE_HEIGHT)
                    .padding(0)
                    .style(move |theme: &Theme, status| button::Style {
                        background: match status {
                            button::Status::Hovered => {
                                Some(theme.colors().background_modifier_hover.into())
                            }
                            button::Status::Pressed => {
                                Some(theme.colors().background_modifier_selected.into())
                            }
                            button::Status::Active | button::Status::Disabled => None,
                        },
                        text_color: match status {
                            button::Status::Hovered | button::Status::Pressed => {
                                theme.colors().text_primary
                            }
                            _ if active => crate::theme::palette::brand_accent(theme),
                            _ => theme.colors().text_secondary,
                        },
                        border: border::rounded(4),
                        ..button::Style::default()
                    })
                    .on_press(Message::CycleRate(id));
                right = right.push(tooltip_for(button, tooltip, Position::Top));
            }
            Control::Fullscreen { label } => {
                let icon = if model.fullscreen {
                    IconName::CornersIn
                } else {
                    IconName::CornersOut
                };
                right = right.push(icon_button(
                    icon,
                    ICON,
                    label,
                    Message::ToggleFullscreen(id),
                ));
            }
        }
    }
    let row = container(
        Row::new()
            .spacing(ROW_GAP)
            .align_y(Alignment::Center)
            .push(left)
            .push(space().width(Length::Fill))
            .push(right),
    )
    .width(Length::Fill)
    .padding(ROW_PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_primary.into()),
        ..container::Style::default()
    });
    // The bar overlaps the row by 0.5 rem (`margin-top: -0.5rem`): its lower half is on the
    // row's background.
    let progress_and_row = iced::widget::stack![
        container(row).padding(Padding {
            top: progress::HEIGHT - ROW_OVERLAP,
            ..Padding::ZERO
        }),
        progress::view(model, local, width),
    ];
    let mut column = Column::new().width(width);
    if let Some(label) = progress::hover_label(local, width) {
        column = column.push(label);
    }
    column.push(progress_and_row).into()
}

/// How far the row reaches up under the progress bar.
const ROW_OVERLAP: f32 = 8.0;

/// The height of the row of buttons under the progress bar.
#[must_use]
pub fn row_height() -> f32 {
    ROW_PADDING.top + BUTTON + ROW_PADDING.bottom
}
