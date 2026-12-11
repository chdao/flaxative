//! Desktop app → Companion apps: the local status API that stream deck plugins and overlays
//! read (`fork:fluxer_app/src/features/user/components/modals/tabs/DesktopStatusApiSection.tsx`).
//! A switch, the connection URL with a copy button, and token regeneration; while the API is
//! on, the original's port warning and this client's control switch (Desktop shell spec §11,
//! from `flaxative_core::shell::companion::companion_section`).
//!
//! The URL carries the access token (`?token=`), so the panel shows it masked and only the
//! copy button hands out the real one; nothing here prints the token.

use std::fmt;

use flaxative_core::App;
use flaxative_core::shell::companion::{CONTROL_SWITCH, companion_section};
use flaxative_i18n::{msg, t};
use iced::widget::{column, container, row, text};
use iced::{Center, Fill, Pixels};
use url::Url;

use super::{BODY_LINE_HEIGHT, BODY_SIZE, Message, body_text, section, switch};
use crate::Element;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::button;

/// Where the status API listens (Foundation spec §6); companion apps have it hard-coded.
pub const STATUS_ENDPOINT: &str = "ws://127.0.0.1:21863/status";
/// The panel's heading, its description, its switch and the URL's label (the fork's local
/// status API); the settings search finds them by these too (#1252).
pub const TITLE: &str = msg!("Companion apps");
pub const DESCRIPTION: &str = msg!(
    "Lets apps on this computer, such as stream deck plugins, see your voice status: who is in your channel and who is talking."
);
pub const ENABLE: &str = msg!("Enable local status API");
pub const CONNECTION_URL: &str = msg!("Connection URL");
/// The buttons next to the URL, and the sentence under it.
pub const COPY: &str = msg!("Copy");
pub const REGENERATE: &str = msg!("Regenerate");
pub const TOKEN_NOTE: &str = msg!(
    "The URL includes your access token. Regenerating the token disconnects apps that use the current one."
);
/// What stands in for the token on screen.
const MASK: &str = "••••••••";

/// What the companion apps panel shows.
#[derive(Clone, PartialEq, Eq)]
pub struct CompanionAppsModel {
    /// Whether the status API is switched on.
    pub enabled: bool,
    /// The connection URL, token included. Not printed by `Debug`.
    pub url: String,
    /// Whether companion apps may control voice ("Let companion apps control your voice").
    pub control: bool,
    /// "The status API can't start because another program is using port {port}.", while
    /// the API is on and another program holds its port.
    pub port_warning: Option<String>,
}

impl fmt::Debug for CompanionAppsModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompanionAppsModel")
            .field("enabled", &self.enabled)
            .field("url", &"[redacted]")
            .field("control", &self.control)
            .field("port_warning", &self.port_warning)
            .finish()
    }
}

/// The status API settings; `None` until the local settings are loaded.
#[must_use]
pub fn model(app: &App) -> Option<CompanionAppsModel> {
    let status_api = &app.machine.settings.as_ref()?.status_api;
    let section = companion_section(app)?;
    Some(CompanionAppsModel {
        enabled: status_api.enabled,
        url: connection_url(&status_api.token),
        control: section.control,
        port_warning: section.port_warning,
    })
}

/// The URL a companion app connects to: the endpoint with `token` as its query.
#[must_use]
pub fn connection_url(token: &str) -> String {
    match Url::parse_with_params(STATUS_ENDPOINT, [("token", token)]) {
        Ok(url) => url.into(),
        // `STATUS_ENDPOINT` is a constant that parses (`endpoint_is_a_url` tests it).
        Err(_) => format!("{STATUS_ENDPOINT}?token={token}"),
    }
}

/// Draws the companion apps panel.
pub fn view<'a>(model: &CompanionAppsModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let mut content = column![switch(t(ENABLE), model.enabled, Message::StatusApiToggled,)]
        .spacing(spacing.s4)
        .width(Fill);
    if model.enabled {
        // `.warning`: first in the field stack, in `--status-warning`.
        if let Some(warning) = &model.port_warning {
            content = content.push(
                text(warning.clone())
                    .size(BODY_SIZE)
                    .line_height(Pixels(BODY_LINE_HEIGHT))
                    .style(warning_style),
            );
        }
        content = content.push(switch(
            t(CONTROL_SWITCH),
            model.control,
            Message::StatusApiControlToggled,
        ));
        let url = container(
            text(format!("{STATUS_ENDPOINT}?token={MASK}"))
                .size(BODY_SIZE)
                .line_height(Pixels(BODY_LINE_HEIGHT))
                .font(FONT_MONO),
        )
        .width(Fill)
        .padding([10, 16])
        .style(field_style);
        let label = text(t(CONNECTION_URL))
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM);
        content = content
            .push(
                column![
                    label,
                    row![
                        url,
                        button::secondary(t(COPY)).on_press(Message::CopyStatusUrl),
                        button::secondary(t(REGENERATE))
                            .style(palette::button::danger)
                            .width(112)
                            .on_press(Message::RegenerateStatusToken),
                    ]
                    .spacing(spacing.s2)
                    .align_y(Center),
                ]
                .spacing(spacing.s2),
            )
            .push(body_text(t(TOKEN_NOTE)));
    }
    section(t(TITLE), Some(t(DESCRIPTION)), Some(content.into()))
}

/// The port warning's colour (`.warning { color: var(--status-warning) }`).
fn warning_style(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().status_warning),
    }
}

/// A read-only field: the surface and border of the form inputs.
fn field_style(theme: &Theme) -> container::Style {
    let colors = theme.colors();
    container::Style {
        border: iced::Border {
            color: colors.background_modifier_accent,
            width: 1.0,
            radius: theme.tokens().radii.md.into(),
        },
        ..palette::container::tertiary(theme)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_is_a_url() {
        let url = Url::parse(STATUS_ENDPOINT).expect("a URL");
        assert_eq!(url.port(), Some(21863));
        assert_eq!(
            connection_url("abc-DEF_123"),
            "ws://127.0.0.1:21863/status?token=abc-DEF_123"
        );
    }
}
