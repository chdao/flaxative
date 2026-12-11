//! `ThreadWelcomeSection`
//! (`fork:fluxer_app/src/features/threads/components/ThreadWelcomeSection.{tsx,module.css}`): the
//! top of a thread's messages, in the full view and in the side panel, once the history
//! reaches its start: a 3.5 rem disc on `--guild-list-foreground` with the `Chats` glyph (a
//! forum post: its forum's icon) at 2 rem, the name at 1.5 rem / 600 and "Started by {name}"
//! (never for a post).

use flaxative_core::App;
use flaxative_core::chat::thread_admin::WelcomeModel;
use flaxative_core::selectors::thread_welcome;
use flaxative_i18n::{msg, tf};
use fluxer_proto::Snowflake;
use iced::widget::{column, container, svg, text};
use iced::{Center, Fill, Padding, Pixels, border};

use super::crumb;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons;
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;

/// `.container { padding-top: 4rem; margin: auto 1rem 1.5rem; gap: 0.25rem }`.
const PADDING: Padding = Padding {
    top: 64.0,
    right: 16.0,
    bottom: 24.0,
    left: 16.0,
};
const GAP: f32 = 4.0;
/// `.icon { width: 3.5rem; height: 3.5rem }`.
pub const DISC: f32 = 56.0;
/// `.iconGlyph { width: 2rem }`.
const GLYPH: f32 = 32.0;
/// `.heading { margin-top: 0.5rem; font-size: 1.5rem; line-height: 2rem }`.
const HEADING_TOP: f32 = 8.0;
const HEADING_SIZE: f32 = 24.0;
const HEADING_LINE: f32 = 32.0;
/// `.description { font-size: 0.9375rem; line-height: 1.25rem }`.
const DESCRIPTION_SIZE: f32 = 15.0;
const DESCRIPTION_LINE: f32 = 20.0;
/// The section's height with a one-line name and the "Started by" line, for the list's
/// estimate.
pub const HEIGHT: f32 =
    PADDING.top + DISC + GAP + HEADING_TOP + HEADING_LINE + GAP + DESCRIPTION_LINE + PADDING.bottom;

/// `THREAD_STARTED_BY_DESCRIPTOR`.
#[must_use]
pub fn started_by(name: &str) -> String {
    tf!(msg!("Started by {name}"), name = name)
}

/// The welcome section of `channel` when it is a thread the store knows.
#[must_use]
pub fn model(app: &App, channel: Snowflake) -> Option<WelcomeModel> {
    thread_welcome(app, channel)
}

/// Draws the section.
/// Its name's emoji are drawn from `names` (#622).
pub fn view<'a, M: Clone + 'a>(
    model: &WelcomeModel,
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, M> {
    let disc = container(
        svg(icons::svg(crumb::icon_of(model.icon)))
            .width(GLYPH)
            .height(GLYPH)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .width(DISC)
    .height(DISC)
    .align_x(Center)
    .align_y(Center)
    .style(|theme: &Theme| container::Style {
        background: Some(crate::theme::palette::welcome_icon(theme).into()),
        border: border::rounded(DISC / 2.0),
        ..container::Style::default()
    });
    let heading = container(emoji_text::flow_pieces(
        emoji_text::channel_pieces(&model.name, names),
        FONT_SANS_SEMIBOLD,
        HEADING_SIZE,
        HEADING_LINE,
        Some(crate::theme::view_color(|colors| colors.text_primary)),
    ))
    .padding(Padding {
        top: HEADING_TOP,
        ..Padding::ZERO
    });
    let description = model.started_by.as_ref().map(|name| {
        text(started_by(name))
            .size(DESCRIPTION_SIZE)
            .line_height(Pixels(DESCRIPTION_LINE))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            })
    });
    container(column![disc, heading].push(description).spacing(GAP))
        .width(Fill)
        .padding(PADDING)
        .into()
}
