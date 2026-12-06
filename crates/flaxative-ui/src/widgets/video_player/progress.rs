//! The progress bar (`MediaProgressBar.tsx`, `MediaProgressBar.module.css`): a 1.25 rem high
//! strip with a 0.25 rem track (`--background-modifier-accent`), its played part and the
//! thumb in `--brand-primary-light`. A press seeks to where it is, a drag moves the thumb and
//! seeks where it is let go, and the pointer over it shows the time there in a tooltip.

use std::time::Duration;

use flaxative_core::chat::video::VideoPlayerModel;
use flaxative_core::selectors::format_media_time;
use iced::widget::text::LineHeight;
use iced::widget::{container, mouse_area, pin, space, stack, text};
use iced::{Length, Padding, Pixels, Point, border, mouse};

use super::{Message, PlayerLocal};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;

/// `.container`: 1.25 rem.
pub const HEIGHT: f32 = 20.0;
/// `.track`: 0.25 rem.
const TRACK: f32 = 4.0;
/// `.thumb`: 0.75 rem.
const THUMB: f32 = 12.0;
/// The time tooltip: its width, for placing it over the pointer.
const TOOLTIP_WIDTH: f32 = 48.0;
const TOOLTIP_HEIGHT: f32 = 24.0;

/// The time at `x` of a bar `width` wide for a video `duration` long, clamped to the bar;
/// nothing without a duration or a width.
#[must_use]
pub fn time_at(x: f32, width: f32, duration: Option<Duration>) -> Option<Duration> {
    let duration = duration?;
    if width.is_nan() || width <= 0.0 || x.is_nan() {
        return None;
    }
    let fraction = f64::from((x / width).clamp(0.0, 1.0));
    Some(duration.mul_f64(fraction))
}

/// How much of the bar is played: 0 to 1, 0 without a duration.
#[must_use]
pub fn fraction(position: Duration, duration: Option<Duration>) -> f32 {
    match duration {
        Some(duration) if !duration.is_zero() => {
            // A share of the bar: `f32` is plenty.
            #[expect(clippy::cast_possible_truncation, reason = "a fraction from 0 to 1")]
            let fraction = (position.as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0) as f32;
            fraction
        }
        _ => 0.0,
    }
}

/// "1:40": a time as the time display writes it.
#[must_use]
pub fn time_text(time: Duration) -> String {
    let both = format_media_time(time, None);
    both.split(" / ").next().unwrap_or_default().to_owned()
}

/// The tooltip's text while the pointer is over the bar.
#[must_use]
pub fn hover_text(local: &PlayerLocal) -> Option<String> {
    local.seek_hover.map(|(_, time)| time_text(time))
}

/// The tooltip over the bar at the pointer, `width` being the bar's.
pub(super) fn hover_label<'a>(local: &PlayerLocal, width: f32) -> Option<Element<'a, Message>> {
    let (x, _) = local.seek_hover?;
    let label = hover_text(local)?;
    let tip = container(
        text(label)
            .size(12)
            .line_height(LineHeight::Absolute(Pixels(16.0)))
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .padding([4.0, 8.0])
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_tertiary.into()),
        border: border::rounded(4),
        ..container::Style::default()
    });
    let left = (x - TOOLTIP_WIDTH / 2.0).clamp(0.0, (width - TOOLTIP_WIDTH).max(0.0));
    Some(
        pin(tip)
            .position(Point::new(left, 0.0))
            .width(width)
            .height(TOOLTIP_HEIGHT)
            .into(),
    )
}

/// The bar of `model`, `width` wide.
pub(super) fn view<'a>(
    model: &VideoPlayerModel,
    local: &PlayerLocal,
    width: f32,
) -> Element<'a, Message> {
    let id = model.id;
    let duration = model.duration;
    let shown = local.seek_drag.unwrap_or(model.position);
    let played = fraction(shown, duration) * width;
    let track = container(space().width(Length::Fill).height(TRACK))
        .width(width)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            border: border::rounded(TRACK),
            ..container::Style::default()
        });
    let fill = container(space().width(played.max(0.0)).height(TRACK)).style(|theme: &Theme| {
        container::Style {
            background: Some(crate::theme::palette::brand_accent(theme).into()),
            border: border::rounded(TRACK),
            ..container::Style::default()
        }
    });
    let mut layers: Vec<Element<'a, Message>> = vec![
        container(track)
            .height(HEIGHT)
            .align_y(iced::Alignment::Center)
            .into(),
        container(fill)
            .height(HEIGHT)
            .align_y(iced::Alignment::Center)
            .into(),
    ];
    // The thumb shows while the pointer is over the bar or it is dragged.
    if local.seek_hover.is_some() || local.seek_drag.is_some() {
        let thumb =
            container(space().width(THUMB).height(THUMB)).style(|theme: &Theme| container::Style {
                background: Some(crate::theme::palette::brand_accent(theme).into()),
                border: border::rounded(THUMB / 2.0),
                ..container::Style::default()
            });
        layers.push(
            container(thumb)
                .padding(Padding {
                    left: (played - THUMB / 2.0).clamp(0.0, (width - THUMB).max(0.0)),
                    top: (HEIGHT - THUMB) / 2.0,
                    ..Padding::ZERO
                })
                .into(),
        );
    }
    let dragging = local.seek_drag.is_some();
    let press_at = local
        .seek_hover
        .map(|(_, time)| time)
        .or_else(|| time_at(0.0, width, duration));
    let mut area = mouse_area(stack(layers).width(width).height(HEIGHT))
        .on_move(move |point| {
            let to = time_at(point.x, width, duration).unwrap_or_default();
            if dragging {
                Message::SeekDrag { id, to }
            } else {
                Message::SeekHover {
                    id,
                    hover: duration.map(|_| (point.x, to)),
                }
            }
        })
        .on_exit(Message::SeekHover { id, hover: None })
        .on_release(Message::SeekRelease(id))
        .interaction(mouse::Interaction::Pointer);
    if duration.is_some()
        && let Some(to) = press_at
    {
        area = area.on_press(Message::SeekPress { id, to });
    }
    area.into()
}
