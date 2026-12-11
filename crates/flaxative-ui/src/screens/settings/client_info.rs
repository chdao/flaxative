//! The settings sidebar's footer (Text chat 73, update §6.2): the build this is, as the
//! original's `ClientInfo.tsx` (`ClientInfo.module.css`): "Nightly Flaxative 2026.1113.412
//! (5817ae6c0d1e)" over the OS line, 11 px in `--text-primary-muted`, brighter when
//! hovered. A click copies it (through iced's clipboard, [`super::Outcome::Copy`]) and the
//! hint under it says "Copied" until the tab changes.
//!
//! The line is `flaxative_core::selectors::client_info`; the product word is the window's
//! title ([`crate::app::TITLE`]), the OS line `std::env::consts` (no I/O). Until the
//! updater runtime said what this build is (`UpdateEvent::Started`), there is no footer.

use flaxative_core::App;
use flaxative_core::selectors::client_info;
use flaxative_i18n::{msg, t};
use iced::widget::{Column, button, container, text};
use iced::{Padding, Pixels};

use super::Message;
use crate::Element;
use crate::app::TITLE as PRODUCT;
use crate::theme::Theme;

/// `.button { font-size: 0.6875rem; line-height: 0.875rem }`.
const SIZE: f32 = 11.0;
const LINE_HEIGHT: f32 = 14.0;
/// `.button { gap: 0.125rem }`.
const GAP: f32 = 2.0;
/// The tooltip of the original, shown here as the last line.
pub const CLICK_TO_COPY: &str = msg!("Click to copy");
/// What the hint says once the build info is on the clipboard.
pub const COPIED: &str = msg!("Copied");

/// The OS line: "Linux (x86_64)".
#[must_use]
pub fn os_line() -> String {
    let os = match std::env::consts::OS {
        "linux" => "Linux",
        "windows" => "Windows",
        "macos" => "macOS",
        other => other,
    };
    format!("{os} ({})", std::env::consts::ARCH)
}

/// The footer's text, which is also what a click copies; `None` before the runtime told
/// the store what this build is.
#[must_use]
pub fn model(app: &App) -> Option<String> {
    app.machine
        .update
        .build()
        .map(|_| client_info(app, PRODUCT, &os_line()))
}

/// The footer: `line`'s lines, then the hint ("Copied" once `copied`).
pub fn view<'a>(line: &str, copied: bool) -> Element<'a, Message> {
    let hint = t(if copied { COPIED } else { CLICK_TO_COPY });
    let lines = line
        .lines()
        .chain([hint])
        .fold(Column::new().spacing(GAP), |lines, line| {
            lines.push(
                text(line.to_owned())
                    .size(SIZE)
                    .line_height(Pixels(LINE_HEIGHT)),
            )
        });
    container(
        button(lines)
            .padding(0)
            .on_press(Message::CopyClientInfo)
            .style(style),
    )
    // `.desktopSidebarInner`'s inline padding, and room under the last tab group.
    .padding(Padding {
        top: 8.0,
        right: 22.0,
        bottom: 16.0,
        left: 22.0,
    })
    .into()
}

/// Transparent, `--text-primary-muted`, `--text-primary` when hovered.
fn style(theme: &Theme, status: button::Status) -> button::Style {
    let colors = theme.colors();
    button::Style {
        background: None,
        text_color: match status {
            button::Status::Hovered | button::Status::Pressed => colors.text_primary,
            _ => colors.text_primary_muted,
        },
        ..button::Style::default()
    }
}
