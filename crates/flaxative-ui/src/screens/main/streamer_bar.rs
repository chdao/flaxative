//! The bar across the top of the main screen while streaming privacy is on (Settings plan
//! Task 22; spec §11): the original's nagbar
//! (`fork:fluxer_app/src/features/app/components/layout/app_layout/nagbars/StreamerModeNagbar.tsx`,
//! `layout/{Nagbar,NagbarContent,NagbarButton}.{tsx,module.css}`, the `STREAMER` tone of
//! `NagbarTones.ts:48`).
//!
//! ```text
//! +----------------------------------------------------------------------------+
//! |                 Streaming privacy is on.  [ Turn off ]                     |   2.25 rem, brand
//! +----------------------------------------------------------------------------+
//! ```
//!
//! It shows whenever the store says streaming privacy is active
//! (`flaxative_core::settings::streamer::active`), turned on by hand or by the detector;
//! "Turn off" is `StreamerAction::TurnOff`, which turns off both the switch and "Turn on
//! automatically", as the original's `disable()`. The original's message goes on with "Names
//! are shortened.": this client does not shorten names (spec §15 D11), so the bar says the
//! first sentence only. It has no dismiss button: the original's dismissal is a per-session
//! flag the store does not keep.

use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::streamer::{self, StreamerAction};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use iced::widget::{button, container, row, text};
use iced::{Center, Fill, Pixels, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;

/// The first sentence of `STREAMER_MODE_ENABLED_USERNAMES_TRUNCATED_DESCRIPTOR`
/// (`StreamerModeNagbar.tsx:12-15`, "Streaming privacy is on. Names are shortened."): this
/// client does not shorten names (spec §15 D11).
pub const MESSAGE: &str = msg!("Streaming privacy is on.");
/// `DISABLE_DESCRIPTOR` (`StreamerModeNagbar.tsx:16-19`).
pub const TURN_OFF: &str = msg!("Turn off");

/// `.nagbarDesktop { min-height: 2.25rem; padding: 0.25rem 0.5rem; font-size: 0.875rem;
/// font-weight: 600 }`.
const HEIGHT: f32 = 36.0;
const SIZE: f32 = 14.0;
const LINE: f32 = 20.0;
/// `NagbarContent .container { gap: 0.75rem }`.
const GAP: f32 = 12.0;
/// `Button superCompact`: 1.5 rem high, `padding: 0 0.75rem`, 0.75 rem text.
const BUTTON_HEIGHT: f32 = 24.0;
const BUTTON_PADDING: f32 = 12.0;
const BUTTON_TEXT: f32 = 12.0;

/// The bar's "Turn off".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnOff;

/// Whether the bar shows.
#[must_use]
pub fn shown(app: &App) -> bool {
    streamer::active(app)
}

/// What "Turn off" tells the store.
#[must_use]
pub fn turn_off() -> UserAction {
    UserAction::Settings(SettingsAction::Streamer(StreamerAction::TurnOff))
}

/// The bar, while streaming privacy is on.
pub fn view<'a>(app: &App) -> Option<Element<'a, TurnOff>> {
    if !shown(app) {
        return None;
    }
    // `Button variant="inverted"`: the bar's text colour as its fill, the bar's colour as
    // its text (`--button-inverted-text: var(--nagbar-background-color)`).
    let turn_off = button(
        container(
            text(t(TURN_OFF))
                .size(BUTTON_TEXT)
                .font(FONT_SANS_SEMIBOLD)
                .line_height(Pixels(BUTTON_HEIGHT)),
        )
        .center_y(BUTTON_HEIGHT),
    )
    .height(BUTTON_HEIGHT)
    .padding([0.0, BUTTON_PADDING])
    .on_press(TurnOff)
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(
                colors
                    .brand_primary_fill
                    .scale_alpha(if hovered { 0.9 } else { 1.0 })
                    .into(),
            ),
            text_color: colors.brand_primary,
            border: border::rounded(theme.tokens().radii.lg),
            ..button::Style::default()
        }
    });
    let content = row![
        text(t(MESSAGE))
            .size(SIZE)
            .line_height(Pixels(LINE))
            .font(FONT_SANS_SEMIBOLD),
        turn_off,
    ]
    .spacing(GAP)
    .align_y(Center);
    // The `STREAMER` tone: `#5865f2` with white text, the brand and its text here.
    Some(
        container(content)
            .center_x(Fill)
            .center_y(HEIGHT)
            .padding([4.0, 8.0])
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().brand_primary.into()),
                text_color: Some(theme.colors().brand_primary_fill),
                ..container::Style::default()
            })
            .into(),
    )
}
