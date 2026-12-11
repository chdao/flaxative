//! "Post guidelines" (`ForumGuidelines`, `ForumChannelView.tsx:29-70`): the forum's topic,
//! collapsed under a toggle at first; expanded, its Markdown under the toggle.

use flaxative_core::App;
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::{button, column, container, row, text};
use iced::{Center, Fill, Padding, Pixels, border};

use super::{Message, glyph};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::IconName;
use crate::widgets::rich_text;

/// `GUIDELINES_DESCRIPTOR`.
pub const TITLE: &str = msg!("Post guidelines");
/// `SHOW_GUIDELINES_DESCRIPTOR`, the toggle's label while collapsed.
pub const SHOW: &str = msg!("Show guidelines");
/// `HIDE_GUIDELINES_DESCRIPTOR`, while expanded.
pub const HIDE: &str = msg!("Hide guidelines");

/// `.guidelines { border-radius: 0.5rem }`.
const RADIUS: f32 = 8.0;
/// `.guidelinesToggle { padding: 0.625rem 0.75rem; gap: 0.5rem }`.
const TOGGLE_PADDING: Padding = Padding {
    top: 10.0,
    right: 12.0,
    bottom: 10.0,
    left: 12.0,
};
const GAP: f32 = 8.0;
/// The body text (`MarkdownContext.STANDARD_WITHOUT_JUMBO`, the message size).
const BODY_SIZE: f32 = 16.0;
const BODY_LINE: f32 = 22.0;

/// The toggle's accessible label: what a click does.
#[must_use]
pub fn toggle_label(expanded: bool) -> &'static str {
    t(if expanded { HIDE } else { SHOW })
}

/// The guidelines card of a forum whose topic is `topic`.
pub fn view<'a>(app: &'a App, topic: &str, expanded: bool) -> Element<'a, Message> {
    let muted = |theme: &Theme| theme.colors().text_secondary;
    let toggle = button(
        row![
            glyph(IconName::Info, 18.0, muted),
            text(t(TITLE))
                .size(16)
                .line_height(Pixels(20.0))
                .font(FONT_SANS_SEMIBOLD)
                .width(Fill)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary),
                }),
            glyph(
                if expanded {
                    IconName::CaretUp
                } else {
                    IconName::CaretDown
                },
                16.0,
                muted,
            ),
        ]
        .spacing(GAP)
        .align_y(Center),
    )
    .width(Fill)
    .padding(TOGGLE_PADDING)
    .on_press(Message::ToggleGuidelines)
    .style(|_: &Theme, _| button::Style::default());
    let toggle = crate::widgets::tooltip::tooltip_for(
        toggle,
        toggle_label(expanded),
        iced::widget::tooltip::Position::Top,
    );
    let mut card = column![toggle];
    if expanded {
        card = card.push(container(body(app, topic)).padding(Padding {
            top: 0.0,
            right: 12.0,
            bottom: 12.0,
            left: 12.0,
        }));
    }
    container(card)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            text_color: Some(theme.colors().text_secondary),
            border: border::rounded(RADIUS),
            ..container::Style::default()
        })
        .into()
}

/// The topic as Markdown (`SafeMarkdown`), mentions and channels resolved from the store.
fn body<'a>(app: &'a App, topic: &str) -> Element<'a, Message> {
    let nodes = rich_text::parse_message(topic);
    let resolve_user =
        |id: Snowflake| flaxative_core::selectors::members::display_name(app, id, None);
    let resolve_channel = |id: Snowflake| {
        app.channels
            .by_id
            .get(&id)
            .and_then(|channel| channel.name.clone())
            .unwrap_or_else(|| "unknown".to_owned())
    };
    let resolve_role = |_: Snowflake| String::new();
    let resolve_role_color = |_: Snowflake| None;
    let revealed = std::collections::BTreeSet::new();
    let ctx = rich_text::RenderCtx {
        resolve_user: &resolve_user,
        resolve_channel: &resolve_channel,
        resolve_role: &resolve_role,
        resolve_role_color: &resolve_role_color,
        revealed_spoilers: &revealed,
        utc_offset: app.utc_offset(),
        // The store's clock, for relative `<t:…:R>` timestamps.
        now_unix: app.notif_settings.now().unix_millis() / 1000,
        // Emoji in the guidelines are drawn as the system font's glyphs.
        emoji: None,
        animate_emoji: false,
        // Not message text: the default size, the account's time formats and Visual
        // switches.
        display: rich_text::TextDisplay::markup(app),
    };
    rich_text::rich_text_sized(&nodes, &ctx, BODY_SIZE, BODY_LINE).map(|message| match message {
        rich_text::Message::LinkClicked(url) => Message::Link(url),
        rich_text::Message::SpoilerToggled(_)
        | rich_text::Message::UserMenu { .. }
        | rich_text::Message::UserPopout { .. }
        | rich_text::Message::Select(_) => Message::Spoiler,
    })
}
