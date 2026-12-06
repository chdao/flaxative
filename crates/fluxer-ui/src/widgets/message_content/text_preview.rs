//! The inline preview of a text or code attachment (#377;
//! `fork:fluxer_app/src/features/channel/components/embeds/attachments/TextualAttachmentPreview.tsx`,
//! `TextualAttachmentCodePanel.tsx`, `TextualAttachmentPreviewFooter.tsx`,
//! `TextualAttachmentPreview.module.css`): the file's first 6 lines on the code block's
//! surface, highlighted in the language of its extension or type
//! (`fluxer_core::chat::text_previews::language_of`), and under them the footer: the expand
//! button (up to 100 lines, "… (n lines left)" after them) when the file has more than 6, the
//! name and the size, and the download button.
//!
//! The store fetches the text once per attachment ([`wanted`] lists the previews to ask for);
//! meanwhile the surface is empty, and a file over 128 KiB or a failed download says so.
//!
//! Not built yet (#377): the language picker, "View whole file" (the full-screen modal), the
//! "More options" menu (wrap text), the copy button over the code and the table of a CSV file.

use fluxer_core::chat::text_previews::{self, TextPreview};
use fluxer_core::{App, UserAction};
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, button, center, column, container, row, scrollable, svg, text};
use iced::{Alignment, Color, Fill, Length, Padding, Pixels, border};

use super::attachments::{Download, Message};
use super::spoiler;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::widgets::rich_text;

/// `DEFAULT_PREVIEW_LINES`, `MAX_EXPANDED_PREVIEW_LINES`.
pub const DEFAULT_LINES: usize = 6;
pub const MAX_EXPANDED_LINES: usize = 100;
/// `TEXT_PREVIEW_COLLAPSED_BYTES`: what is highlighted of a collapsed preview.
const COLLAPSED_BYTES: usize = 16 * 1024;
/// The preview's width (`max-width: 50vw`; here the mosaic's 550 px at most).
pub const MAX_WIDTH: f32 = 550.0;
/// `.previewSurface`: 1 rem lines, 0.625 rem padding, 0.5 rem for the scrollbar, at most
/// 31.25 rem high; `.previewCode` at 0.75 rem.
const LINE: f32 = 16.0;
const CODE_SIZE: f32 = 12.0;
const SURFACE_PADDING: f32 = 10.0;
const SCROLLBAR: f32 = 8.0;
const MAX_SURFACE: f32 = 500.0;
/// `.footer { gap: 0.5rem; padding: 0.5rem 0.625rem }`; the buttons 2 rem.
const FOOTER_GAP: f32 = 8.0;
const FOOTER_PADDING: Padding = Padding {
    top: 8.0,
    right: 10.0,
    bottom: 8.0,
    left: 10.0,
};
const BUTTON: f32 = 32.0;
/// `TextualAttachmentCodePanel`'s errors.
pub const TOO_LARGE_TEXT: &str = "File is too large for inline preview (limit 128 KB).";
pub const UNABLE_TO_LOAD_TEXT: &str = "Unable to load preview.";

/// What a text preview shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub attachment_id: Snowflake,
    /// The name as the footer shows it, and the size ("37.3kB").
    pub filename: String,
    pub size: String,
    /// What the store has of the text; `None` before it was asked for.
    pub text: Option<TextPreview>,
    /// The highlighting language (`plaintext` and unknown ones stay plain).
    pub language: Option<&'static str>,
    pub expanded: bool,
    /// Under a spoiler cover.
    pub hidden: bool,
    /// What the download button saves.
    pub download: Option<Download>,
}

/// `getLineCount`: lines split on `\r\n`, `\r` or `\n`; 0 for no text.
#[must_use]
pub fn line_count(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    lines(text).count()
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let current = rest?;
        match current.find(['\r', '\n']) {
            Some(at) => {
                let skip = if current[at..].starts_with("\r\n") {
                    2
                } else {
                    1
                };
                rest = Some(&current[at + skip..]);
                Some(&current[..at])
            }
            None => {
                rest = None;
                Some(current)
            }
        }
    })
}

/// The text the panel shows: all of it collapsed (the surface shows its first 6 lines; the
/// highlighting is of its first 16 KiB), else its first 100 lines and "... (n lines left)"
/// (`inlinePreviewTextContent`).
#[must_use]
pub fn shown_text(text: &str, expanded: bool) -> String {
    if !expanded {
        let mut end = text.len().min(COLLAPSED_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        return text[..end].to_owned();
    }
    let count = line_count(text);
    if count <= MAX_EXPANDED_LINES {
        return text.to_owned();
    }
    let left = count - MAX_EXPANDED_LINES;
    let label = if left == 1 {
        "... (1 line left)".to_owned()
    } else {
        format!("... ({left} lines left)")
    };
    lines(text)
        .take(MAX_EXPANDED_LINES)
        .chain(std::iter::once(label.as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The expand button's label: "Expand (n lines)" / "Collapse (n lines)".
#[must_use]
pub fn expand_label(lines: usize, expanded: bool) -> String {
    let verb = if expanded { "Collapse" } else { "Expand" };
    if lines == 1 {
        format!("{verb} (1 line)")
    } else {
        format!("{verb} ({lines} lines)")
    }
}

/// [`UserAction::LoadTextPreview`] for each previewed attachment of the shown channels'
/// messages the store has not asked for (`useNearViewport` loads the ones near the view;
/// here those of the loaded messages). Sent after every snapshot.
#[must_use]
pub fn wanted(app: &App) -> Vec<UserAction> {
    let mut actions = Vec::new();
    for channel in crate::screens::main::messages::shown_channels(app) {
        let Some(messages) = app.messages.by_channel.get(&channel) else {
            continue;
        };
        for record in messages.items.values() {
            for attachment in &record.message.attachments {
                if attachment.is_spoiler()
                    || !text_previews::should_preview(attachment)
                    || app.chat.text_previews.get(attachment.id).is_some()
                {
                    continue;
                }
                let url = if attachment.url.is_empty() {
                    &attachment.proxy_url
                } else {
                    &attachment.url
                };
                actions.push(UserAction::LoadTextPreview {
                    attachment_id: attachment.id,
                    url: url.clone(),
                });
            }
        }
    }
    actions
}

/// The preview; under a spoiler, its cover.
pub fn view<'a>(model: &Model) -> Element<'a, Message> {
    let preview = preview(model);
    if model.hidden {
        let id = model.attachment_id;
        iced::widget::stack![
            spoiler::invisible(preview),
            spoiler::cover(Fill, Fill, Message::RevealSpoiler(id))
        ]
        .into()
    } else {
        preview
    }
}

/// The height of a collapsed preview, for rows not laid out yet: the 6-line surface and the
/// footer.
pub const COLLAPSED_HEIGHT: f32 =
    DEFAULT_LINES as f32 * LINE + 2.0 * SURFACE_PADDING + SCROLLBAR + 1.0 + BUTTON + 16.0 + 2.0;

/// The height of the surface showing `lines` lines.
#[expect(clippy::cast_precision_loss, reason = "at most 100 lines")]
fn surface_height(lines: usize) -> f32 {
    (lines.max(1) as f32 * LINE + 2.0 * SURFACE_PADDING + SCROLLBAR).min(MAX_SURFACE)
}

fn glyph<'a>(name: IconName, size: f32, color: fn(&Theme) -> Color) -> Element<'a, Message> {
    svg(icons::svg(name))
        .width(size)
        .height(size)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(color(theme)),
        })
        .into()
}

fn preview<'a>(model: &Model) -> Element<'a, Message> {
    let total = match &model.text {
        Some(TextPreview::Loaded(text)) => line_count(text),
        _ => 0,
    };
    let can_expand = total > DEFAULT_LINES;
    let expanded = model.expanded && can_expand;
    let visible = if expanded {
        line_count(&match &model.text {
            Some(TextPreview::Loaded(text)) => shown_text(text, true),
            _ => String::new(),
        })
    } else {
        DEFAULT_LINES
    };
    let height = surface_height(visible);
    let inner: Element<'a, Message> = match &model.text {
        Some(TextPreview::Loaded(text)) => {
            let shown = shown_text(text, expanded);
            // `MAX_CODE_HIGHLIGHT_SOURCE_LENGTH`: a long file stays plain.
            let language = model
                .language
                .filter(|_| text.len() < rich_text::highlight::MAX_CODE_HIGHLIGHT_SOURCE_LENGTH);
            let code = rich_text::code_text(language, &shown, CODE_SIZE, LINE);
            let code = container(code).padding(SURFACE_PADDING);
            if expanded {
                scrollable(code)
                    .direction(scrollable::Direction::Both {
                        vertical: scrollable::Scrollbar::default(),
                        horizontal: scrollable::Scrollbar::default(),
                    })
                    .width(Fill)
                    .height(Fill)
                    .into()
            } else {
                container(code).width(Fill).height(Fill).clip(true).into()
            }
        }
        Some(TextPreview::TooLarge | TextPreview::Failed) => {
            let message = if model.text == Some(TextPreview::TooLarge) {
                TOO_LARGE_TEXT
            } else {
                UNABLE_TO_LOAD_TEXT
            };
            center(
                row![
                    glyph(IconName::WarningCircle, 16.0, |theme| theme
                        .colors()
                        .text_tertiary),
                    text(message).size(13).style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_tertiary),
                    }),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .into()
        }
        Some(TextPreview::Loading) | None => iced::widget::space().into(),
    };
    let surface = container(inner)
        .width(Fill)
        .height(height)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.tokens().colors.bg_code_block.into()),
            ..container::Style::default()
        });
    let rule = container(iced::widget::space().width(Fill).height(1)).style(|theme: &Theme| {
        container::Style {
            background: Some(theme.colors().border_color.into()),
            ..container::Style::default()
        }
    });
    // `.textualPreview`: radius `--radius-md`, a 1 px `--code-block-border`, clipped.
    container(column![
        surface,
        rule,
        footer(model, can_expand, expanded, total)
    ])
    .width(Length::Fill)
    .max_width(MAX_WIDTH)
    .clip(true)
    .style(|theme: &Theme| {
        let tokens = theme.tokens();
        container::Style {
            background: Some(tokens.colors.background_secondary.into()),
            border: border::rounded(tokens.radii.md)
                .width(1)
                .color(tokens.colors.code_block_border),
            ..container::Style::default()
        }
    })
    .into()
}

/// `TextualAttachmentPreviewFooter`.
fn footer<'a>(
    model: &Model,
    can_expand: bool,
    expanded: bool,
    total: usize,
) -> Element<'a, Message> {
    let mut line = row![].spacing(FOOTER_GAP).align_y(Alignment::Center);
    if can_expand {
        let label = expand_label(total, expanded);
        let caret = glyph(
            if expanded {
                IconName::CaretUp
            } else {
                IconName::CaretDown
            },
            18.0,
            |theme| theme.colors().text_secondary,
        );
        line = line.push(crate::widgets::tooltip::tooltip_for(
            button(center(caret))
                .width(BUTTON)
                .height(BUTTON)
                .padding(0)
                .style(|theme: &Theme, status| {
                    let colors = theme.colors();
                    button::Style {
                        background: Some(
                            match status {
                                button::Status::Hovered | button::Status::Pressed => {
                                    colors.background_modifier_selected
                                }
                                button::Status::Active | button::Status::Disabled => {
                                    colors.background_modifier_hover
                                }
                            }
                            .into(),
                        ),
                        border: border::rounded(10),
                        ..button::Style::default()
                    }
                })
                .on_press(Message::ToggleTextPreview(model.attachment_id)),
            &label,
            iced::widget::tooltip::Position::Top,
        ));
    }
    let meta = Column::new()
        .push(
            container(
                text(model.filename.clone())
                    .size(13)
                    .line_height(LineHeight::Absolute(Pixels(16.25)))
                    .font(FONT_SANS_MEDIUM)
                    .wrapping(Wrapping::None)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_primary),
                    }),
            )
            .clip(true),
        )
        .push(
            text(model.size.clone())
                .size(12)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        )
        .spacing(2.8)
        .width(Fill);
    line = line.push(meta);
    if let Some(download) = &model.download {
        line = line.push(crate::widgets::tooltip::tooltip_for(
            button(center(glyph(IconName::DownloadSimple, 18.0, |theme| {
                theme.colors().text_secondary
            })))
            .width(BUTTON)
            .height(BUTTON)
            .padding(0)
            .style(|theme: &Theme, status| button::Style {
                background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                    .then(|| theme.colors().background_modifier_hover.into()),
                border: border::rounded(8),
                ..button::Style::default()
            })
            .on_press(Message::Download {
                url: download.url.clone(),
                filename: download.filename.clone(),
            }),
            super::file_card::DOWNLOAD_TEXT,
            iced::widget::tooltip::Position::Top,
        ));
    }
    container(line)
        .width(Fill)
        .padding(FOOTER_PADDING)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            ..container::Style::default()
        })
        .into()
}
