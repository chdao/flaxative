//! A percent slider for menus and settings: the web app's mini `Slider`
//! (`fork:fluxer_app/src/features/ui/components/Slider.tsx` with `mini`, as
//! `features/ui/action_menu/MenuItemSlider.tsx` uses it), whose factory default is 100 %.
//!
//! The web app marks the factory default and offers a reset button; here the value snaps
//! to 100 % when it comes within [`DETENT_RANGE`] of it, so the default is easy to hit
//! again by dragging.
//!
//! [`stops`] is the slider of the channel settings (Server administration 8): equidistant
//! stops such as slowmode's (`fork:…/channel_tabs/channel_overview_tab/SlowmodeControl.tsx`,
//! `<Slider equidistant markers={SLOWMODE_STOP_SECONDS}>`), the value it shows on the right.
//!
//! [`marks`] and [`reset_button`] are the original `Slider`'s markers and its
//! `SliderResetIconButton` (`ui/components/Slider.{tsx,module.css}`,
//! `ui/components/slider/SliderResetIconButton.tsx`), shared by the channel's voice sliders
//! and Settings → Appearance.

use iced::widget::{button, column, container, responsive, row, slider as iced_slider, space};
use iced::widget::{stack, svg, text};
use iced::{Fill, Padding, Pixels, alignment, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::widgets::tooltip::tooltip_for;

/// The factory default the slider snaps to.
pub const DETENT: u8 = 100;
/// How close to [`DETENT`] (in percent, either side) snaps to it.
pub const DETENT_RANGE: u8 = 5;
/// The mini slider's height: the 16 px handle.
pub const HEIGHT: f32 = 16.0;

/// `value`, or [`DETENT`] when it is within [`DETENT_RANGE`] of it.
#[must_use]
pub fn detent(value: u8) -> u8 {
    if value.abs_diff(DETENT) <= DETENT_RANGE {
        DETENT
    } else {
        value
    }
}

/// A slider from 0 to `max` percent, in steps of 1, showing `value`. Every change goes
/// through [`detent`] before `on_change` sees it.
pub fn percent<'a, Message: Clone + 'a>(
    value: u8,
    max: u8,
    on_change: impl Fn(u8) -> Message + 'a,
) -> Element<'a, Message> {
    iced_slider(0..=max, value.min(max), move |value| {
        on_change(detent(value))
    })
    .step(1u8)
    .width(Fill)
    .height(HEIGHT)
    .into()
}

/// The width of the value shown right of a [`stops`] slider.
pub const VALUE_WIDTH: f32 = 120.0;
/// The gap between a [`stops`] slider's track and its value.
pub const VALUE_GAP: f32 = 12.0;
/// The value's size: `.sliderValue`'s 0.875 rem.
const VALUE_SIZE: f32 = 14.0;

/// The index of the stop nearest to `value` (the lower one on a tie); 0 without stops.
#[must_use]
pub fn nearest_stop(value: u32, stops: &[u32]) -> usize {
    stops
        .iter()
        .enumerate()
        .min_by_key(|(_, stop)| stop.abs_diff(value))
        .map_or(0, |(index, _)| index)
}

/// A slider over `stops`, evenly spaced whatever their values, at the stop nearest to
/// `value`, with `value` itself shown through `format` on its right (a value off the stops,
/// set elsewhere, reads as it is). Moving it sends `on_change` with the stop it lands on.
pub fn stops<'a, Message: Clone + 'a>(
    value: u32,
    stops: &[u32],
    format: impl Fn(u32) -> String,
    on_change: impl Fn(u32) -> Message + 'a,
) -> Element<'a, Message> {
    let stops = stops.to_vec();
    let index = nearest_stop(value, &stops);
    let last = u16::try_from(stops.len().saturating_sub(1)).unwrap_or(u16::MAX);
    let current = u16::try_from(index).unwrap_or(last);
    let track = iced_slider(0..=last, current, move |index| {
        on_change(stops.get(usize::from(index)).copied().unwrap_or(0))
    })
    .step(1u16)
    .width(Fill)
    .height(HEIGHT);
    row![
        track,
        // Right-aligned without the text's own alignment in a right-to-left language, where
        // it draws nothing (`fonts::align_right`).
        container(crate::theme::fonts::align_right(
            text(format(value))
                .size(VALUE_SIZE)
                .line_height(Pixels(HEIGHT))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        ))
        .width(VALUE_WIDTH),
    ]
    .spacing(VALUE_GAP)
    .width(Fill)
    .into()
}

/// `.slider { --slider-thumb-size: 1rem; --slider-mark-space: 1.5rem }`.
pub const THUMB: f32 = 16.0;
pub const MARK_SPACE: f32 = 24.0;
/// `.mark { min-width: 1.5rem; gap: 0.1875rem }`, `.markValue { font-size: 0.6875rem;
/// line-height: 0.875rem; max-width: 4rem }`, `.markDash { 0.125rem × 0.5rem }`.
const MARK_WIDTH: f32 = 64.0;
const MARK_GAP: f32 = 3.0;
const MARK_SIZE: f32 = 11.0;
const MARK_LINE: f32 = 14.0;
const DASH_WIDTH: f32 = 2.0;
const DASH_HEIGHT: f32 = 8.0;
/// `.resetButton { height: 1.5rem; width: 1.5rem }`, its 14 px icon.
pub const RESET_SLOT: f32 = 24.0;
const RESET_ICON: f32 = 14.0;

/// `.marks`: each `(value, label)` over (or, `below`, under: `.marksBelow`) its place on a
/// track from `min` to `max` (`inset-inline: thumb / 2`), the first aligned to its start, the
/// last to its end, the others centred; the label and dash of `factory_default` in
/// `--accent-success` (`.defaultValue`). [`MARK_SPACE`] high, as wide as it is given.
pub fn marks<'a, M: 'a>(
    marks: Vec<(u32, String)>,
    min: u32,
    max: u32,
    factory_default: u32,
    below: bool,
) -> Element<'a, M> {
    container(responsive(move |size| {
        marks_layer(&marks, min, max, factory_default, below, size.width)
    }))
    .width(Fill)
    .height(MARK_SPACE)
    .into()
}

fn marks_layer<'a, M: 'a>(
    marks: &[(u32, String)],
    min: u32,
    max: u32,
    factory_default: u32,
    below: bool,
    width: f32,
) -> Element<'a, M> {
    let inner = (width - THUMB).max(0.0);
    let span = max.saturating_sub(min).max(1) as f32;
    let last = marks.len().saturating_sub(1);
    let layers = marks
        .iter()
        .enumerate()
        .map(|(index, (marker, label))| {
            let at = THUMB / 2.0 + (marker.saturating_sub(min) as f32 / span) * inner;
            let default = *marker == factory_default;
            let (left, align) = if index == 0 {
                (at, alignment::Horizontal::Left)
            } else if index == last {
                (at - MARK_WIDTH, alignment::Horizontal::Right)
            } else {
                (at - MARK_WIDTH / 2.0, alignment::Horizontal::Center)
            };
            let value: Element<'a, M> = text(label.clone())
                .size(MARK_SIZE)
                .line_height(Pixels(MARK_LINE))
                .font(FONT_SANS_SEMIBOLD)
                .style(move |theme: &Theme| text::Style {
                    color: Some(if default {
                        theme.colors().accent_success
                    } else {
                        theme.colors().text_secondary
                    }),
                })
                .into();
            let dash: Element<'a, M> = container(space().width(DASH_WIDTH).height(DASH_HEIGHT))
                .width(DASH_WIDTH)
                .height(DASH_HEIGHT)
                .style(move |theme: &Theme| container::Style {
                    background: Some(
                        if default {
                            theme.colors().accent_success
                        } else {
                            theme.colors().interactive_muted
                        }
                        .into(),
                    ),
                    border: border::rounded(1),
                    ..container::Style::default()
                })
                .into();
            // `.marksBelow .mark { flex-direction: column-reverse }`: the dash nearer the
            // track.
            let mark = if below {
                column![dash, value]
            } else {
                column![value, dash]
            }
            .spacing(MARK_GAP)
            .align_x(align);
            container(container(mark).width(MARK_WIDTH).align_x(align))
                .padding(Padding {
                    left: left.max(0.0),
                    ..Padding::ZERO
                })
                .into()
        })
        .collect::<Vec<Element<'a, M>>>();
    stack(layers).width(Fill).height(MARK_SPACE).into()
}

/// `SliderResetIconButton`: the 14 px counter-clockwise arrow in `--text-primary-muted`
/// (`--text-primary` and `--background-modifier-hover` on hover) in a 24 px button, `label`
/// (its `aria-label`) as its tooltip.
pub fn reset_button<'a, M: Clone + 'a>(on_press: M, label: &str) -> Element<'a, M> {
    tooltip_for(
        button(
            svg(icons::svg(IconName::ArrowCounterClockwise))
                .width(RESET_ICON)
                .height(RESET_ICON)
                .style(|theme: &Theme, status| svg::Style {
                    color: Some(match status {
                        svg::Status::Hovered => theme.colors().text_primary,
                        svg::Status::Idle => theme.colors().text_primary_muted,
                    }),
                }),
        )
        .width(RESET_SLOT)
        .height(RESET_SLOT)
        .padding((RESET_SLOT - RESET_ICON) / 2.0)
        .on_press(on_press)
        .style(|theme: &Theme, status| button::Style {
            background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                .then(|| theme.colors().background_modifier_hover.into()),
            border: border::rounded(4),
            ..button::Style::default()
        }),
        label,
        iced::widget::tooltip::Position::Top,
    )
    .into()
}

#[cfg(test)]
mod tests {
    use super::{DETENT, detent};

    #[test]
    fn snaps_within_five_percent_of_100() {
        for value in 95..=105 {
            assert_eq!(detent(value), DETENT, "{value}");
        }
        for value in [0, 50, 94, 106, 150, 200] {
            assert_eq!(detent(value), value);
        }
    }
}
