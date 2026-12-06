//! The header's update button (Text chat 73, update §6.1): `UpdaterIcon.tsx` and
//! `ChannelHeader.module.css`'s `.updateIconButton`. It sits in the header's tool row after
//! the search bar and before the inbox (`ChannelHeader.tsx:1152`) and shows only while
//! `flaxative_core::selectors::update_button` has a model.
//!
//! | Model                       | Glyph                     | Click                       |
//! |-----------------------------|---------------------------|-----------------------------|
//! | `Download` (update there)   | `DownloadSimple`          | `UpdateAction::ButtonClicked` |
//! | `Spinning` (downloading)    | `ArrowClockwise`, 1 turn/s | disabled                   |
//! | `Error` (user-started fail) | `DownloadSimple`, danger  | opens the error modal       |
//!
//! The glyph is `--channel-header-update-icon-color` (`#22c55e`), white in the call view's
//! header (`VoiceCallView.module.css:1006`), `--status-danger` for the error. The spinner
//! turns with the shell's animation clock, which runs only while it spins ([`spinning`]);
//! with reduced motion it stands still at 60 % opacity (`prefers-reduced-motion`).

use std::f32::consts::TAU;
use std::time::Duration;

use flaxative_core::App;
use flaxative_core::selectors::{UpdateButtonModel, UpdateIcon, update_button};
use flaxative_core::update::UpdateAction;
use iced::widget::tooltip::Position;
use iced::widget::{button, container, svg};
use iced::{Color, Fill, Radians, Rotation};

use super::Message;
use crate::Element;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::tooltip::tooltip_for;

/// `.iconButton`: 2 rem square.
pub const SIZE: f32 = 32.0;
/// `.updateIcon { height: 1.5rem; width: 1.5rem }`.
pub const GLYPH: f32 = 24.0;
/// `@media (prefers-reduced-motion: reduce) { .updateIconSpinning { opacity: 0.6 } }`.
const REDUCED_MOTION_OPACITY: f32 = 0.6;
/// `animation: updateIconSpin 1s linear infinite`.
const TURN: Duration = Duration::from_secs(1);

/// Where the spinner is in its turn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spin {
    /// The shell's animation clock.
    pub elapsed: Duration,
    /// The user asked for less motion: the glyph stands still, dimmed.
    pub reduced_motion: bool,
}

/// Whether the button spins, so the shell runs its animation clock.
#[must_use]
pub fn spinning(app: &App) -> bool {
    update_button(app).is_some_and(|model| model.icon == UpdateIcon::Spinning)
}

/// The glyph's colour: green, white in the call view's header, red for an error.
#[must_use]
pub fn icon_color(model: &UpdateButtonModel, call_header: bool, theme: &Theme) -> Color {
    glyph_color(model.icon, call_header, theme)
}

fn glyph_color(icon: UpdateIcon, call_header: bool, theme: &Theme) -> Color {
    match icon {
        UpdateIcon::Error => theme.colors().status_danger,
        _ if call_header => palette::UPDATE_ICON_CALL,
        _ => palette::UPDATE_ICON,
    }
}

/// The button, drawn at the start of the spinner's turn.
pub fn view<'a>(model: &UpdateButtonModel, call_header: bool) -> Element<'a, Message> {
    view_with(model, call_header, Spin::default())
}

/// The button with the spinner at `spin`.
pub fn view_with<'a>(
    model: &UpdateButtonModel,
    call_header: bool,
    spin: Spin,
) -> Element<'a, Message> {
    let glyph = glyph(model, call_header, spin, GLYPH);
    let button = button(container(glyph).center(Fill))
        .width(SIZE)
        .height(SIZE)
        .padding(0)
        .on_press_maybe(
            model
                .enabled
                .then_some(Message::Update(UpdateAction::ButtonClicked)),
        )
        // Transparent, hovered as the other tools; a disabled one keeps its colour.
        .style(|theme: &Theme, status| {
            let status = match status {
                button::Status::Disabled => button::Status::Active,
                other => other,
            };
            palette::button::ghost(theme, status)
        });
    tooltip_for(button, &model.tooltip, Position::Bottom).into()
}

/// The button's glyph at `size`: the download arrow, or the spinner at `spin`, in
/// [`icon_color`]. The title bar draws it in its own button (#1500).
pub fn glyph<'a, M: 'a>(
    model: &UpdateButtonModel,
    call_header: bool,
    spin: Spin,
    size: f32,
) -> Element<'a, M> {
    let icon = model.icon;
    let (glyph, rotation, opacity) = match model.icon {
        UpdateIcon::Spinning if spin.reduced_motion => {
            (IconName::ArrowClockwise, 0.0, REDUCED_MOTION_OPACITY)
        }
        UpdateIcon::Spinning => (IconName::ArrowClockwise, turn(spin.elapsed), 1.0),
        UpdateIcon::Download | UpdateIcon::Error => (IconName::DownloadSimple, 0.0, 1.0),
    };
    svg(icons::svg(glyph))
        .width(size)
        .height(size)
        .rotation(Rotation::Solid(Radians(rotation)))
        .opacity(opacity)
        .style(move |theme: &Theme, _| svg::Style {
            // The active theme's danger colour, resolved at draw time.
            color: Some(glyph_color(icon, call_header, theme)),
        })
        .into()
}

/// The spinner's angle after `elapsed`: one turn a second.
fn turn(elapsed: Duration) -> f32 {
    let into_turn = elapsed.as_nanos() % TURN.as_nanos();
    #[expect(
        clippy::cast_precision_loss,
        reason = "less than a second of nanoseconds fits an f32's precision for an angle"
    )]
    let fraction = into_turn as f32 / TURN.as_nanos() as f32;
    fraction * TAU
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_turn_a_second() {
        assert!(turn(Duration::ZERO).abs() < f32::EPSILON);
        assert!((turn(Duration::from_millis(250)) - TAU / 4.0).abs() < 1e-4);
        assert!(turn(Duration::from_millis(1000)).abs() < f32::EPSILON);
    }
}
