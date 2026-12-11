//! The inline preview of a text or code attachment (#377;
//! `fork:fluxer_app/src/features/channel/components/embeds/attachments/TextualAttachmentPreview.tsx`,
//! `TextualAttachmentCodePanel.tsx`, `TextualAttachmentPreviewFooter.tsx`,
//! `TextualAttachmentPreview.module.css`, `CsvAttachmentTablePanel.tsx`): the file's first 6
//! lines on the code block's surface, highlighted in the language of its extension or type
//! (`flaxative_core::chat::text_previews::language_of`), with the copy button ("Copy text") at
//! its top right while the pointer is over it; a CSV file's first rows as a table instead.
//! Under them the footer: the expand button (up to 100 lines or rows, "… (n lines left)"
//! after them) when the file has more than 6, the name and the size, and "More options"
//! (its menu: "Download" and the "Wrap text" checkbox, `flaxative_core::menus::text_preview`).
//!
//! The store fetches the text once per attachment ([`wanted`] lists the previews to ask for);
//! meanwhile the surface is empty, and a file over 128 KiB or a failed download says so.
//!
//! Not built yet (#377): the language picker and "View whole file" (the full-screen modal).

use flaxative_core::chat::text_previews::{self, TextPreview};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, button, center, column, container, row, scrollable, svg, text};
use iced::{Alignment, Color, Fill, Length, Padding, Pixels, Point, border};

use super::attachments::Message;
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
/// `TextualAttachmentCodePanel`'s errors: the first with [`PREVIEW_LIMIT_KB`].
pub const TOO_LARGE_TEXT: &str =
    msg!("File is too large for inline preview (limit {previewLimitKb} KB).");
pub const UNABLE_TO_LOAD_TEXT: &str = msg!("Unable to load preview.");
/// The largest file previewed inline, in KB, as [`TOO_LARGE_TEXT`] says.
const PREVIEW_LIMIT_KB: u32 = 128;
/// The copy button's tooltip (`COPY_TEXT_DESCRIPTOR`) and the footer's menu button's
/// (`MORE_OPTIONS_DESCRIPTOR`).
pub const COPY_TEXT: &str = msg!("Copy text");
pub const MORE_OPTIONS_TEXT: &str = msg!("More options");
/// `.previewActions`: 0.25 rem from the corner; `.previewActionButton`: 1.5 rem, the 1 rem
/// icon.
const COPY_INSET: f32 = 4.0;
const COPY_BUTTON: f32 = 24.0;
/// A table row of a CSV file: a line and the cell's padding.
const CSV_CELL_PADDING: f32 = 4.0;
const CSV_ROW: f32 = LINE + 2.0 * CSV_CELL_PADDING + 1.0;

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
    /// Long lines wrap ("Wrap text", `app.chat.text_previews.wrap`).
    pub wrap: bool,
    /// A CSV file: drawn as a table (`flaxative_core::chat::text_previews::is_csv`).
    pub csv: bool,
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
    let label = tf!(
        "{count, plural, one {... (# line left)} other {... (# lines left)}}",
        count = count - MAX_EXPANDED_LINES
    );
    lines(text)
        .take(MAX_EXPANDED_LINES)
        .chain(std::iter::once(label.as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The expand button's label: "Expand (n lines)" / "Collapse (n lines)", in the interface
/// language.
#[must_use]
pub fn expand_label(lines: usize, expanded: bool) -> String {
    if expanded {
        tf!(
            "{count, plural, one {Collapse (# line)} other {Collapse (# lines)}}",
            count = lines
        )
    } else {
        tf!(
            "{count, plural, one {Expand (# line)} other {Expand (# lines)}}",
            count = lines
        )
    }
}

/// The expand button's label of a CSV file: "Expand (n rows)" / "Collapse (n rows)", in the
/// interface language.
#[must_use]
pub fn expand_rows_label(rows: usize, expanded: bool) -> String {
    if expanded {
        tf!(
            "{count, plural, one {Collapse (# row)} other {Collapse (# rows)}}",
            count = rows
        )
    } else {
        tf!(
            "{count, plural, one {Expand (# row)} other {Expand (# rows)}}",
            count = rows
        )
    }
}

/// The rows a CSV preview shows (`inlineCsvRows`): all of them collapsed (the surface shows
/// the first 6), else the first 100 and a row "... (n rows left)".
#[must_use]
pub fn shown_rows(rows: &[Vec<String>], expanded: bool) -> Vec<Vec<String>> {
    if !expanded || rows.len() <= MAX_EXPANDED_LINES {
        return rows.to_vec();
    }
    let label = tf!(
        "{count, plural, one {... (# row left)} other {... (# rows left)}}",
        count = rows.len() - MAX_EXPANDED_LINES
    );
    rows[..MAX_EXPANDED_LINES]
        .iter()
        .cloned()
        .chain(std::iter::once(vec![label]))
        .collect()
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
    let loaded = match &model.text {
        Some(TextPreview::Loaded(text)) => Some(text.as_ref()),
        _ => None,
    };
    let rows = loaded.filter(|_| model.csv).map(text_previews::csv_rows);
    // Lines, or a CSV file's rows.
    let total = match (&rows, loaded) {
        (Some(rows), _) => rows.len(),
        (None, Some(text)) => line_count(text),
        (None, None) => 0,
    };
    let can_expand = total > DEFAULT_LINES;
    let expanded = model.expanded && can_expand;
    let inner: Element<'a, Message> = match (rows, loaded) {
        (Some(rows), _) => csv_table(&shown_rows(&rows, expanded), expanded),
        (None, Some(text)) => code(model, text, expanded),
        (None, None) => match &model.text {
            Some(TextPreview::TooLarge | TextPreview::Failed) => {
                let message = if model.text == Some(TextPreview::TooLarge) {
                    tf!(TOO_LARGE_TEXT, previewLimitKb = PREVIEW_LIMIT_KB)
                } else {
                    t(UNABLE_TO_LOAD_TEXT).to_owned()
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
            _ => iced::widget::space().into(),
        },
    };
    let height = if model.csv {
        let visible = if expanded {
            total.min(MAX_EXPANDED_LINES) + usize::from(total > MAX_EXPANDED_LINES)
        } else {
            DEFAULT_LINES
        };
        csv_surface_height(visible)
    } else {
        let visible = match loaded {
            Some(text) if expanded => line_count(&shown_text(text, true)),
            _ => DEFAULT_LINES,
        };
        surface_height(visible)
    };
    let surface = container(inner)
        .width(Fill)
        .height(height)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.tokens().colors.bg_code_block.into()),
            ..container::Style::default()
        });
    // The copy button over the surface's corner while the pointer is over it.
    let surface: Element<'a, Message> = if loaded.is_some() {
        iced::widget::hover(
            surface,
            container(copy_button(model.attachment_id))
                .width(Fill)
                .padding(COPY_INSET)
                .align_x(Alignment::End),
        )
    } else {
        surface.into()
    };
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

/// The text of a loaded preview, highlighted; it scrolls once expanded (sideways too unless
/// its lines wrap).
fn code<'a>(model: &Model, text: &str, expanded: bool) -> Element<'a, Message> {
    let shown = shown_text(text, expanded);
    // `MAX_CODE_HIGHLIGHT_SOURCE_LENGTH`: a long file stays plain.
    let language = model
        .language
        .filter(|_| text.len() < rich_text::highlight::MAX_CODE_HIGHLIGHT_SOURCE_LENGTH);
    let code = rich_text::code_text(language, &shown, CODE_SIZE, LINE, model.wrap);
    let code = container(code).padding(SURFACE_PADDING);
    if !expanded {
        return container(code).width(Fill).height(Fill).clip(true).into();
    }
    let direction = if model.wrap {
        scrollable::Direction::Vertical(scrollable::Scrollbar::default())
    } else {
        scrollable::Direction::Both {
            vertical: scrollable::Scrollbar::default(),
            horizontal: scrollable::Scrollbar::default(),
        }
    };
    scrollable(code)
        .direction(direction)
        .width(Fill)
        .height(Fill)
        .into()
}

/// The height of the surface showing `rows` rows of a CSV table.
#[expect(clippy::cast_precision_loss, reason = "at most 101 rows")]
fn csv_surface_height(rows: usize) -> f32 {
    (rows.max(1) as f32 * CSV_ROW + 2.0 * SURFACE_PADDING + SCROLLBAR).min(MAX_SURFACE)
}

/// A CSV file's rows as a table (`buildCsvTableNode`: the first row is the header, every
/// row as wide as the widest); it scrolls both ways once expanded.
fn csv_table<'a>(rows: &[Vec<String>], expanded: bool) -> Element<'a, Message> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let (header, body) = match rows.split_first() {
        Some((header, body)) => (header.clone(), body.to_vec()),
        None => (Vec::new(), Vec::new()),
    };
    let cell = |value: String, bold: bool| -> Element<'a, Message> {
        text(value)
            .size(CODE_SIZE)
            .line_height(LineHeight::Absolute(Pixels(LINE)))
            .wrapping(Wrapping::None)
            .font(if bold {
                FONT_SANS_MEDIUM
            } else {
                crate::theme::fonts::FONT_SANS
            })
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            })
            .into()
    };
    let table = iced::widget::table::table(
        (0..columns).map(|at| {
            iced::widget::table::column(
                cell(header.get(at).cloned().unwrap_or_default(), true),
                move |row: Vec<String>| cell(row.get(at).cloned().unwrap_or_default(), false),
            )
        }),
        body,
    )
    .padding_x(8.0)
    .padding_y(CSV_CELL_PADDING)
    .separator(1.0);
    let table = container(table).padding(SURFACE_PADDING);
    if expanded {
        scrollable(table)
            .direction(scrollable::Direction::Both {
                vertical: scrollable::Scrollbar::default(),
                horizontal: scrollable::Scrollbar::default(),
            })
            .width(Fill)
            .height(Fill)
            .into()
    } else {
        container(table).width(Fill).height(Fill).clip(true).into()
    }
}

/// The copy button (`CopyButton`, `.previewActionButton`): 1.5 rem on `--bg-secondary`,
/// `--bg-hover` while hovered.
fn copy_button<'a>(attachment_id: Snowflake) -> Element<'a, Message> {
    crate::widgets::tooltip::tooltip_for(
        button(center(glyph(IconName::CopySimpleBold, 16.0, |theme| {
            theme.colors().text_secondary
        })))
        .width(COPY_BUTTON)
        .height(COPY_BUTTON)
        .padding(0)
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            button::Style {
                background: Some(
                    match status {
                        button::Status::Hovered | button::Status::Pressed => {
                            colors.background_modifier_hover
                        }
                        button::Status::Active | button::Status::Disabled => {
                            colors.background_secondary
                        }
                    }
                    .into(),
                ),
                border: border::rounded(theme.tokens().radii.sm),
                ..button::Style::default()
            }
        })
        .on_press(Message::CopyTextPreview(attachment_id)),
        t(COPY_TEXT),
        iced::widget::tooltip::Position::Top,
    )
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
        let label = if model.csv {
            expand_rows_label(total, expanded)
        } else {
            expand_label(total, expanded)
        };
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
    // "More options" (`DotsThreeIcon`): its menu opens under the button, right-aligned. The
    // press is the trigger's, which knows where the button is.
    let id = model.attachment_id;
    let more = container(glyph(IconName::DotsThree, 18.0, |theme| {
        theme.colors().text_secondary
    }))
    .center(BUTTON);
    line = line.push(crate::widgets::tooltip::tooltip_for(
        crate::widgets::popout::trigger(more, move |bounds| Message::TextPreviewMenu {
            attachment_id: id,
            position: Point::new(bounds.x + bounds.width, bounds.y + bounds.height),
        }),
        t(MORE_OPTIONS_TEXT),
        iced::widget::tooltip::Position::Top,
    ));
    container(line)
        .width(Fill)
        .padding(FOOTER_PADDING)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            ..container::Style::default()
        })
        .into()
}
