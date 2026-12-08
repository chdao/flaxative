//! The inline edit box drawn in place of a message's text while it is edited
//! (`EditingMessageInput.{tsx,module.css}`, `textarea/TextareaInput.module.css`
//! `.mainWrapperEditing`): the text box in a bordered `--background-textarea` card, then the
//! footer "Escape to cancel • Enter to save" whose links do what the keys do.

use iced::widget::text_editor::Content;
use iced::widget::{Space, button, column, container, row, text};
use iced::{Center, Fill, Padding, border};

use super::highlighter;
use crate::Element;
use crate::theme::Theme;
use crate::widgets::composer::{EDIT_EDITOR_ID, EDIT_HINT, Key, KeyContext, Message, Metrics};

/// `.mainWrapperEditing { padding-block: var(--spacing-2) }`.
const PADDING_Y: f32 = 8.0;
/// `padding-inline-start: var(--spacing-4)`, the end less the button's inset.
const PADDING_LEFT: f32 = 16.0;
const PADDING_RIGHT: f32 = 11.0;
/// `border-radius: var(--radius-md)`.
const RADIUS: f32 = 6.0;
/// `.footer { padding: 0.5rem 0; font-size: 0.75rem }`.
const FOOTER_PADDING: f32 = 8.0;
const FOOTER_SIZE: f32 = 12.0;
/// `.separator`: a 0.25 rem dot with 0.25 rem on each side.
const DOT: f32 = 4.0;

/// The edit box of `content`, keys bound for `ctx`.
pub fn view<'a>(
    content: &'a Content,
    ctx: KeyContext,
    highlight: highlighter::Settings,
) -> Element<'a, Message> {
    let editor = Metrics::CHAT.text_area::<highlighter::Markdown>(
        EDIT_EDITOR_ID,
        content,
        KeyContext {
            inline_edit: true,
            ..ctx
        },
        false,
        (highlight, highlighter::to_format),
    );
    let card = container(editor)
        .width(Fill)
        .padding(Padding {
            top: PADDING_Y,
            right: PADDING_RIGHT,
            bottom: PADDING_Y,
            left: PADDING_LEFT,
        })
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_textarea.into()),
                border: border::rounded(RADIUS)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        });
    let [escape, cancel, _, enter, save] = EDIT_HINT;
    let footer = row![
        hint(escape),
        link(cancel, Key::Escape),
        container(
            container(Space::new().width(DOT).height(DOT)).style(|theme: &Theme| {
                container::Style {
                    background: Some(theme.colors().text_chat_muted.into()),
                    border: border::rounded(DOT / 2.0),
                    ..container::Style::default()
                }
            })
        )
        .padding([0.0, 4.0]),
        hint(enter),
        link(save, Key::Send),
    ]
    .align_y(Center);
    column![card, container(footer).padding([FOOTER_PADDING, 0.0])]
        .width(Fill)
        .into()
}

fn hint<'a>(label: &'static str) -> Element<'a, Message> {
    text(label)
        .size(FOOTER_SIZE)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_chat),
        })
        .into()
}

fn link<'a>(label: &'static str, key: Key) -> Element<'a, Message> {
    button(text(label).size(FOOTER_SIZE))
        .padding(0)
        .on_press(Message::Key(key))
        .style(|theme: &Theme, _| button::Style {
            text_color: theme.colors().text_link,
            ..button::Style::default()
        })
        .into()
}
