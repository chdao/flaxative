//! The inline edit box drawn in place of a message's text while it is edited
//! (`EditingMessageInput.{tsx,module.css}`, `textarea/TextareaInput.module.css`
//! `.mainWrapperEditing`): the text box in a bordered `--background-textarea` card, then the
//! footer "Escape to cancel • Enter to save" whose links do what the keys do. A right-click
//! in the box opens the text boxes' context menu (`super::context_menu`).

use flaxative_i18n::{Part, msg, t_rich};
use iced::widget::text_editor::Content;
use iced::widget::{Space, button, column, container, row, stack, text};
use iced::{Center, Fill, Padding, border};

use super::highlighter;
use crate::Element;
use crate::theme::Theme;
use crate::widgets::composer::{EDIT_EDITOR_ID, Key, KeyContext, Message, Metrics};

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

/// The footer's two sentences (`EditingMessageInput.tsx`, two `<Trans>`): the words, then the
/// link inside the tags, which does what the key does. They read "Escape to cancel" and
/// "Enter to save" in English, as `widgets::composer::EDIT_HINT`'s pieces do.
pub const ESCAPE_TO_CANCEL: &str = msg!("Escape to <0><1>cancel</1></0>");
pub const ENTER_TO_SAVE: &str = msg!("Enter to <0><1>save</1></0>");

/// The edit box of `content`, keys bound for `ctx`, with `marks` (the misspelled words'
/// squiggles) over the text.
pub fn view<'a>(
    content: &'a Content,
    ctx: KeyContext,
    highlight: highlighter::Settings,
    marks: Option<Element<'a, Message>>,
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
    // Always a stack, so the text box keeps its place in the widget tree (and the keyboard
    // focus) when words get marked.
    let editor = stack![
        editor,
        marks.unwrap_or_else(|| iced::widget::space().into())
    ];
    // A right-click opens the text box's context menu (i18n spec §8.6).
    let editor =
        super::context_menu::right_press(editor.into(), Metrics::CHAT.padding_y, |anchor, at| {
            Message::Menu { anchor, at }
        });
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
    let footer = row(sentence(ESCAPE_TO_CANCEL, Key::Escape))
        .push(
            container(
                container(Space::new().width(DOT).height(DOT)).style(|theme: &Theme| {
                    container::Style {
                        background: Some(theme.colors().text_chat_muted.into()),
                        border: border::rounded(DOT / 2.0),
                        ..container::Style::default()
                    }
                }),
            )
            .padding([0.0, 4.0]),
        )
        .extend(sentence(ENTER_TO_SAVE, Key::Send))
        .align_y(Center);
    column![card, container(footer).padding([FOOTER_PADDING, 0.0])]
        .width(Fill)
        .into()
}

/// The pieces of one of the footer's sentences in the interface language: its words as
/// [`hint`]s, the text inside its tag as the [`link`] that sends `key`.
fn sentence<'a>(source: &'static str, key: Key) -> Vec<Element<'a, Message>> {
    fn flat(parts: &[Part], out: &mut String) {
        for part in parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Tag(_, inner) => flat(inner, out),
            }
        }
    }
    t_rich(source, &[])
        .into_iter()
        .map(|part| match part {
            Part::Text(words) => hint(words),
            Part::Tag(_, inner) => {
                let mut label = String::new();
                flat(&inner, &mut label);
                link(label, key)
            }
        })
        .collect()
}

fn hint<'a>(label: String) -> Element<'a, Message> {
    text(label)
        .size(FOOTER_SIZE)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_chat),
        })
        .into()
}

fn link<'a>(label: String, key: Key) -> Element<'a, Message> {
    button(text(label).size(FOOTER_SIZE))
        .padding(0)
        .on_press(Message::Key(key))
        .style(|theme: &Theme, _| button::Style {
            text_color: theme.colors().text_link,
            ..button::Style::default()
        })
        .into()
}
