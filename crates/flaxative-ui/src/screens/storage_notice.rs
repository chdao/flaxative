//! The banner of a session whose local storage keeps nothing (review of #1278, F4): a strip
//! across the top of the window, over every screen, with the text of
//! [`flaxative_core::selectors::storage_notice`]. No button: it lasts the session, and the next
//! start tries again. Drawn only while the runtime reports a problem, so no screen changes
//! otherwise.

use flaxative_core::App;
use iced::widget::{column, container, text};
use iced::{Fill, border};

use crate::Element;
use crate::theme::Theme;

/// `screen` with the banner above it while storage is read-only; `screen` itself otherwise.
pub fn over<'a, M: 'a>(screen: Element<'a, M>, app: &App) -> Element<'a, M> {
    // A column either way, the screen second, so that the notice coming or going leaves
    // the screen's widget state alone (#552).
    let banner: Element<'a, M> = match flaxative_core::selectors::storage_notice(app) {
        Some(notice) => banner(flaxative_i18n::t(notice)),
        None => iced::widget::space().height(0).into(),
    };
    column![banner, screen].into()
}

/// The strip: the warning colour, faint behind the text, as the large-community notice.
fn banner<'a, M: 'a>(notice: &'static str) -> Element<'a, M> {
    container(text(notice).size(14).width(Fill))
        .padding([8, 16])
        .width(Fill)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(
                    iced::Color {
                        a: 0.15,
                        ..colors.status_warning
                    }
                    .into(),
                ),
                border: border::width(0),
                text_color: Some(colors.text_primary),
                ..container::Style::default()
            }
        })
        .into()
}
