//! The chip under a message that started a thread
//! (`fork:fluxer_app/src/features/threads/components/MessageThreadChip.{tsx,module.css}`):
//! the thread's name, "{n} messages" with a caret, and the newest message as "name: text"
//! when it is loaded ("There are no recent messages in this thread." when there is none). A
//! click opens the thread in the side panel.

use flaxative_core::App;
use flaxative_core::selectors::thread_chip;
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::{Message as ProtoMessage, Snowflake};
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, container, row, svg, text};
use iced::{Center, Padding, Pixels, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;

/// `NO_RECENT_MESSAGES_DESCRIPTOR`.
pub const NO_RECENT_MESSAGES: &str = msg!("There are no recent messages in this thread.");
/// `.chip { max-width: 30rem }`.
pub const MAX_WIDTH: f32 = 480.0;
/// `.chip { margin-top: 0.25rem; padding: 0.5rem 0.75rem; border-radius: 0.5rem; gap: 0.25rem }`.
const MARGIN_TOP: f32 = 4.0;
const PADDING: Padding = Padding {
    top: 8.0,
    right: 12.0,
    bottom: 8.0,
    left: 12.0,
};
const RADIUS: f32 = 8.0;
const GAP: f32 = 4.0;
/// `.row { gap: 0.5rem }`; `.count { gap: 0.125rem }`.
const ROW_GAP: f32 = 8.0;
const COUNT_GAP: f32 = 2.0;
/// `.name`, `.count`: 0.875rem, 600.
const NAME_SIZE: f32 = 14.0;
const NAME_LINE: f32 = 20.0;
/// `.preview`: 0.8125rem.
const PREVIEW_SIZE: f32 = 13.0;
const PREVIEW_LINE: f32 = 18.0;
/// `CaretRightIcon size={12} weight="bold"`.
const CARET: f32 = 12.0;
/// The chip with a preview line, for the message list's height estimates.
pub const ESTIMATED_HEIGHT: f32 =
    MARGIN_TOP + PADDING.top + NAME_LINE + GAP + PREVIEW_LINE + PADDING.bottom;

/// What the chip shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipModel {
    /// The thread the click opens.
    pub thread_id: Snowflake,
    pub name: String,
    /// "1 message", "3 messages".
    pub count: String,
    /// The second line, when there is one.
    pub preview: Option<String>,
}

/// `MESSAGE_COUNT_DESCRIPTOR`: "1 message", "{n} messages".
#[must_use]
pub fn count_label(count: u32) -> String {
    tf!(
        msg!("{count, plural, one {# message} other {# messages}}"),
        count = count
    )
}

/// The chip under `message`, when it started a thread the user can see
/// ([`thread_chip`]). The preview is the newest message when it is loaded, the "no recent
/// messages" line when the thread has none, and nothing otherwise (`MessageThreadChip.tsx`).
#[must_use]
pub fn model(app: &App, message: &ProtoMessage) -> Option<ChipModel> {
    let chip = thread_chip(app, message)?;
    let preview = match &chip.last {
        // One line: the text's line breaks become spaces.
        Some((author, content)) => Some(format!(
            "{author}: {}",
            content.split_whitespace().collect::<Vec<_>>().join(" ")
        )),
        None if chip.message_count == 0 => Some(t(NO_RECENT_MESSAGES).to_owned()),
        None => None,
    };
    Some(ChipModel {
        thread_id: chip.thread_id,
        name: chip.name,
        count: count_label(chip.message_count),
        preview,
    })
}

/// Draws the chip; a click publishes `on_press`.
pub fn view<'a, Message: Clone + 'a>(
    model: &ChipModel,
    names: Option<&EmojiImages<'_>>,
    on_press: Message,
) -> Element<'a, Message> {
    let name = container(
        emoji_text::channel_name(&model.name, names)
            .size(NAME_SIZE)
            .line_height(NAME_LINE)
            .font(FONT_SANS_SEMIBOLD),
    )
    .clip(true);
    let count = row![
        text(model.count.clone())
            .size(NAME_SIZE)
            .line_height(Pixels(NAME_LINE))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(crate::theme::palette::brand_accent(theme)),
            }),
        svg(icons::svg(IconName::CaretRight))
            .width(CARET)
            .height(CARET)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(crate::theme::palette::brand_accent(theme)),
            }),
    ]
    .spacing(COUNT_GAP)
    .align_y(Center);
    let mut content = Column::new()
        .spacing(GAP)
        .push(row![name, count].spacing(ROW_GAP).align_y(Center));
    if let Some(preview) = &model.preview {
        content = content.push(
            container(
                text(preview.clone())
                    .size(PREVIEW_SIZE)
                    .line_height(Pixels(PREVIEW_LINE))
                    .wrapping(Wrapping::None)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_primary_muted),
                    }),
            )
            .clip(true),
        );
    }
    let chip =
        button(content)
            .padding(PADDING)
            .on_press(on_press)
            .style(|theme: &Theme, status| {
                let colors = theme.colors();
                button::Style {
                    background: Some(match status {
                        button::Status::Hovered | button::Status::Pressed => {
                            colors.background_modifier_hover.into()
                        }
                        button::Status::Active | button::Status::Disabled => {
                            colors.background_secondary_alt.into()
                        }
                    }),
                    text_color: colors.text_primary,
                    border: border::rounded(RADIUS),
                    ..button::Style::default()
                }
            });
    container(chip)
        .max_width(MAX_WIDTH)
        .padding(Padding {
            top: MARGIN_TOP,
            ..Padding::ZERO
        })
        .into()
}
