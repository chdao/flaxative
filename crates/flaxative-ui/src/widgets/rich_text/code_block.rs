//! A fenced code block: a mono block on `--bg-code-block` with its language label, its code
//! syntax-highlighted by language ([`super::highlight`], Text chat 9). In a message, its code
//! (not the label) is a block of the text selection ([`code_block_selectable`], #946).

use std::ops::Range;

use iced::font::{Style as FontStyle, Weight};
use iced::widget::text::{Shaping, Span};
use iced::widget::{column, container, rich_text, text};
use iced::{Color, Element, Font, Length, border};

use super::highlight::{TokenClass, TokenStyle, highlight_cached, styled_runs};
use crate::theme::fonts::FONT_MONO;
use crate::theme::{TEXT_WRAPPING, Theme};
use crate::widgets::text_selection::{self, Leaf};

/// `.markup pre`: 0.75em of the 16 px message text.
const CODE_SIZE: f32 = 12.0;
/// `.markup pre`: line height 1.333333.
const CODE_LINE_HEIGHT: f32 = 16.0;
/// `.markup .codeContainer`: padding 0.875rem.
const PADDING: f32 = 14.0;

/// The code block. With `hidden` (inside a spoiler that is not revealed) the box is drawn
/// but its text is not.
///
/// The code is in `--text-code` (`.markup .hljs`), with the colours and styles of its
/// tokens on top when the fence names a language this build highlights. Highlighting is
/// cached per (language, code), so drawing a block again costs a lookup.
pub fn code_block<'a, Message: 'a>(
    language: Option<&str>,
    content: &str,
    hidden: bool,
) -> Element<'a, Message, Theme> {
    code_block_with(language, content, hidden, None, 1.0)
}

/// What makes a code block's code selectable: its block of the message, and what it reports.
pub type Select<'a, Message> = (Leaf, Box<dyn Fn(text_selection::Event) -> Message + 'a>);

/// [`code_block`] whose code is block `leaf.block` of a message's selection: what it
/// reports goes through `on_select`. A hidden block is never selectable. Its text is `scale`
/// times its size at the default chat font size (`.markup pre`: 0.75 em).
pub fn code_block_selectable<'a, Message: 'a>(
    language: Option<&str>,
    content: &str,
    hidden: bool,
    select: Option<Select<'a, Message>>,
    scale: f32,
) -> Element<'a, Message, Theme> {
    code_block_with(language, content, hidden, select.filter(|_| !hidden), scale)
}

fn code_block_with<'a, Message: 'a>(
    language: Option<&str>,
    content: &str,
    hidden: bool,
    select: Option<Select<'a, Message>>,
    scale: f32,
) -> Element<'a, Message, Theme> {
    let (code_size, code_line_height) = (CODE_SIZE * scale, CODE_LINE_HEIGHT * scale);
    let visible = move |color: Color| if hidden { Color::TRANSPARENT } else { color };

    let tokens = if hidden {
        None
    } else {
        language.and_then(|language| highlight_cached(language, content))
    };
    let runs = || -> Vec<text_selection::Run> {
        match &tokens {
            Some(tokens) => styled_runs(content, tokens)
                .into_iter()
                .map(|(range, style)| text_selection::Run {
                    text: content[range].to_owned(),
                    font: font_of(style),
                    size: None,
                })
                .collect(),
            None => vec![text_selection::Run {
                text: content.to_owned(),
                font: None,
                size: None,
            }],
        }
    };
    let shaping = if tokens.is_some() {
        // `rich_text` always shapes with `Advanced`.
        Shaping::Advanced
    } else {
        Shaping::default()
    };
    let code: Element<'a, Message, Theme> = match &tokens {
        Some(tokens) => highlighted(content, tokens, code_size, code_line_height, TEXT_WRAPPING),
        None => text(content.to_owned())
            .wrapping(TEXT_WRAPPING)
            .font(FONT_MONO)
            .size(code_size)
            .line_height(iced::Pixels(code_line_height))
            .style(move |theme: &Theme| text::Style {
                color: Some(visible(theme.colors().text_code)),
            })
            .into(),
    };
    let code = match select {
        Some((leaf, on_select)) => text_selection::selectable(
            code,
            runs(),
            text_selection::Metrics {
                font: FONT_MONO,
                size: code_size,
                line_height: code_line_height,
                wrapping: TEXT_WRAPPING,
                shaping,
            },
            leaf,
            on_select,
        ),
        None => code,
    };

    let body: Element<'a, Message, Theme> = match language {
        Some(language) => column![
            text(language.to_owned())
                .font(FONT_MONO)
                .size(code_size)
                .style(move |theme: &Theme| text::Style {
                    color: Some(visible(theme.colors().code_muted)),
                }),
            code,
        ]
        .spacing(4)
        .into(),
        None => code,
    };

    container(body)
        .width(Length::Fill)
        .padding(PADDING)
        .style(|theme: &Theme| {
            let tokens = theme.tokens();
            container::Style {
                background: Some(tokens.colors.bg_code_block.into()),
                border: border::rounded(tokens.radii.md)
                    .color(tokens.colors.code_block_border)
                    .width(1),
                ..container::Style::default()
            }
        })
        .into()
}

/// `content` as code of `language` (highlighted once its tokens are in, else in
/// `--text-code`), `size` on `line_height` lines, without a box: a text attachment's preview
/// (#377). Its long lines wrap with `wrap` ("Wrap text"), else run on.
pub fn code_text<'a, Message: 'a>(
    language: Option<&str>,
    content: &str,
    size: f32,
    line_height: f32,
    wrap: bool,
) -> Element<'a, Message, Theme> {
    let wrapping = if wrap {
        TEXT_WRAPPING
    } else {
        iced::widget::text::Wrapping::None
    };
    match language.and_then(|language| highlight_cached(language, content)) {
        Some(tokens) => highlighted(content, &tokens, size, line_height, wrapping),
        None => text(content.to_owned())
            .wrapping(wrapping)
            .font(FONT_MONO)
            .size(size)
            .line_height(iced::Pixels(line_height))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_code),
            })
            .into(),
    }
}

/// The code as rich text, one span per run of one style.
fn highlighted<'a, Message: 'a>(
    content: &str,
    tokens: &[(Range<usize>, TokenClass)],
    size: f32,
    line_height: f32,
    wrapping: iced::widget::text::Wrapping,
) -> Element<'a, Message, Theme> {
    let spans: Vec<Span<'static, ()>> = styled_runs(content, tokens)
        .into_iter()
        .map(|(range, style)| span(&content[range], style))
        .collect();
    rich_text(spans)
        .wrapping(wrapping)
        .font(FONT_MONO)
        .size(size)
        .line_height(iced::Pixels(line_height))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_code),
        })
        .into()
}

/// One run of code in its token style. A run without a colour keeps the block's
/// `--text-code`.
fn span(text: &str, style: TokenStyle) -> Span<'static, ()> {
    let span = Span::new(text.to_owned())
        .underline(style.underline)
        .strikethrough(style.strikethrough)
        .color_maybe(style.color);
    match font_of(style) {
        Some(font) => span.font(font),
        None => span,
    }
}

/// The font of a run in its token style, when it is not the block's.
fn font_of(style: TokenStyle) -> Option<Font> {
    (style.bold || style.italic).then_some(Font {
        // The theme's `font-weight: bold`.
        weight: if style.bold {
            Weight::Bold
        } else {
            Weight::Normal
        },
        style: if style.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..FONT_MONO
    })
}
