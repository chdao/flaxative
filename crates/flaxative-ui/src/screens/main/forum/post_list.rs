//! The post list (`ForumPostList`, `ForumChannelView.tsx:129-218`; `Forum.module.css`
//! `.postList`, `.postGrid`, `.sectionTitle`, `.skeletonCard`, `.notice`, `.empty`): the
//! pinned and active posts, then "Older posts" and the archived ones, as list or gallery
//! cards; skeleton cards while nothing is loaded, the empty, search-empty, failed and
//! indexing states, and "Load older posts".
//!
//! Beyond the original (#780): under the "Active" filter the list ends with a quiet "Show
//! archived posts", which chooses "All"; "Active" and "Archived" have empty states of their
//! own.

use flaxative_core::App;
use flaxative_core::chat::forums::ListState;
use flaxative_core::selectors::{ForumViewModel, post_card as card_model};
use flaxative_i18n::{msg, t};
use fluxer_proto::{ForumLayout, Snowflake};
use iced::widget::{Column, Row, column, container, row, space, text};
use iced::{Center, Fill, Padding, Pixels, border};

use super::{Message, glyph, post_card, small_button};
use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::IconName;

/// `NO_POSTS_DESCRIPTOR`.
pub const NO_POSTS: &str = msg!("There are no posts yet");
/// `NO_POSTS_HINT_DESCRIPTOR`.
pub const NO_POSTS_HINT: &str = msg!("Be the first to start a conversation here.");
/// `NO_MATCHING_POSTS_DESCRIPTOR`.
pub const NO_MATCHING_POSTS: &str = msg!("No posts match your search");
/// `NO_MATCHING_POSTS_HINT_DESCRIPTOR`.
pub const NO_MATCHING_HINT: &str = msg!("Try different words or clear the tag filter.");
/// `SEARCH_FAILED_DESCRIPTOR`.
pub const SEARCH_FAILED: &str = msg!("Couldn't load posts. Try again later.");
/// `RETRY_SEARCH_DESCRIPTOR`.
pub const RETRY: &str = msg!("Retry");
/// `SEARCH_INDEXING_DESCRIPTOR`.
pub const INDEXING: &str =
    msg!("Search is getting ready for this community. Trying again shortly...");
/// `OLDER_POSTS_DESCRIPTOR`.
pub const OLDER_POSTS: &str = msg!("Older posts");
/// `LOAD_OLDER_POSTS_DESCRIPTOR`.
pub const LOAD_OLDER: &str = msg!("Load older posts");
/// The end of an "Active" list (#780; not in the original).
pub const SHOW_ARCHIVED: &str = msg!("Show archived posts");
/// The "Active" filter without an active post (#780).
pub const NO_ACTIVE_POSTS: &str = msg!("There are no active posts");
pub const NO_ACTIVE_HINT: &str =
    msg!("Archived posts are hidden. Start a new post, or show them below.");
/// The "Archived" filter without an archived post (#780).
pub const NO_ARCHIVED_POSTS: &str = msg!("There are no archived posts");
pub const NO_ARCHIVED_HINT: &str = msg!("Posts show up here once they are archived.");

/// `.postList { gap: 0.5rem }`.
pub const LIST_GAP: f32 = 8.0;
/// `.postGrid { gap: 0.75rem }`.
pub const GALLERY_GAP: f32 = 12.0;
/// `.postGrid { grid-template-columns: repeat(auto-fill, minmax(14rem, 1fr)) }`.
pub const GALLERY_MIN: f32 = 224.0;
/// `SKELETON_CARD_COUNT`.
const SKELETONS: usize = 3;

/// The gallery's columns in `width`: as many [`GALLERY_MIN`] columns as fit with the gaps
/// between them, at least one (`auto-fill`).
#[must_use]
pub fn gallery_columns(width: f32) -> usize {
    let mut columns = 1;
    let mut needed = 2.0 * GALLERY_MIN + GALLERY_GAP;
    // Bounded by the width of a window; `width` may be anything, so is the loop.
    while width >= needed && columns < 64 {
        columns += 1;
        needed += GALLERY_MIN + GALLERY_GAP;
    }
    columns
}

/// The width of a gallery card when `columns` share `width` (`1fr` each).
#[must_use]
pub fn gallery_card_width(width: f32, columns: usize) -> f32 {
    let columns = u16::try_from(columns.max(1)).unwrap_or(u16::MAX);
    let columns = f32::from(columns);
    ((width - GALLERY_GAP * (columns - 1.0)) / columns).max(1.0)
}

/// The strings the list shows for `state` besides its cards, in order: the empty states'
/// title and hint, the failure and its button, the indexing notice.
#[must_use]
pub fn state_strings(state: ListState) -> Vec<&'static str> {
    let strings = match state {
        ListState::Empty => vec![NO_POSTS, NO_POSTS_HINT],
        ListState::EmptyActive => vec![NO_ACTIVE_POSTS, NO_ACTIVE_HINT],
        ListState::EmptyArchived => vec![NO_ARCHIVED_POSTS, NO_ARCHIVED_HINT],
        ListState::EmptySearch => vec![NO_MATCHING_POSTS, NO_MATCHING_HINT],
        ListState::Failed => vec![SEARCH_FAILED, RETRY],
        ListState::Indexing => vec![INDEXING],
        ListState::Ready | ListState::Loading => Vec::new(),
    };
    strings.into_iter().map(t).collect()
}

/// The list of `model` in a content column `width` wide; `clock` (now and the user's
/// offset) dates the cards.
pub fn view<'a>(
    app: &'a App,
    model: &ForumViewModel,
    media: Option<&'a media::State>,
    width: f32,
    clock: (i64, time::UtcOffset),
) -> Element<'a, Message> {
    let grid = model.layout == ForumLayout::Grid;
    let has_posts = model
        .sections
        .iter()
        .any(|section| !section.posts.is_empty());
    let mut list = Column::new().spacing(super::CONTENT_GAP).width(Fill);
    if !has_posts && model.state == ListState::Loading {
        return skeletons(grid, width);
    }
    for section in &model.sections {
        if let Some(title) = &section.title {
            list = list.push(section_title(title));
        }
        list = list.push(cards(app, &section.posts, grid, media, width, clock));
    }
    match model.state {
        ListState::Empty
        | ListState::EmptySearch
        | ListState::EmptyActive
        | ListState::EmptyArchived => {
            list = list.push(empty(model.state));
        }
        ListState::Indexing => {
            list = list.push(notice(
                row![spinner(), muted(t(INDEXING))]
                    .spacing(8)
                    .align_y(Center),
            ));
        }
        ListState::Loading => list = list.push(notice(spinner())),
        ListState::Failed => {
            list = list.push(notice(
                row![
                    muted(t(SEARCH_FAILED)),
                    small_button(None, t(RETRY), None, Some(Message::Retry), false, 4.0)
                ]
                .spacing(8)
                .align_y(Center),
            ));
        }
        ListState::Ready => {}
    }
    if model.can_load_older {
        list = list.push(notice(small_button(
            None,
            t(LOAD_OLDER),
            None,
            Some(Message::LoadOlder),
            false,
            4.0,
        )));
    }
    if model.show_archived {
        list = list.push(show_archived());
    }
    list.into()
}

/// "Show archived posts" (#780): a quiet link-like line, centred, in `--text-tertiary`
/// (`--text-secondary` under the pointer), that chooses the "All" filter.
fn show_archived<'a>() -> Element<'a, Message> {
    let label = iced::widget::button(
        row![
            glyph(IconName::Archive, 14.0, |theme: &Theme| theme
                .colors()
                .text_tertiary),
            text(t(SHOW_ARCHIVED)).size(13).line_height(Pixels(18.0)),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .padding(Padding::from([4, 8]))
    .on_press(Message::ShowArchived)
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        let hovered = matches!(
            status,
            iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed
        );
        iced::widget::button::Style {
            background: None,
            text_color: if hovered {
                colors.text_secondary
            } else {
                colors.text_tertiary
            },
            border: border::rounded(4),
            ..iced::widget::button::Style::default()
        }
    });
    container(label)
        .padding(Padding::from([4, 0]))
        .center_x(Fill)
        .into()
}

/// The cards of `posts`: a column in the list layout, rows of columns in the gallery.
fn cards<'a>(
    app: &'a App,
    posts: &[Snowflake],
    grid: bool,
    media: Option<&'a media::State>,
    width: f32,
    clock: (i64, time::UtcOffset),
) -> Element<'a, Message> {
    let columns = gallery_columns(width);
    let card_width = gallery_card_width(width, columns);
    let card = |post: Snowflake| {
        let grid = grid.then_some(card_width);
        post_card::view(
            app,
            post,
            &card_model(app, post),
            (grid, width),
            media,
            clock,
        )
    };
    if !grid {
        return Column::with_children(posts.iter().map(|post| card(*post)))
            .spacing(LIST_GAP)
            .width(Fill)
            .into();
    }
    let rows = posts.chunks(columns).map(|chunk| {
        let mut cells = Row::new().spacing(GALLERY_GAP);
        for post in chunk {
            cells = cells.push(container(card(*post)).width(card_width));
        }
        cells.into()
    });
    Column::with_children(rows).spacing(GALLERY_GAP).into()
}

/// `.sectionTitle`: 0.75 rem semibold `--text-tertiary`, 0.5 rem above.
fn section_title<'a>(title: &str) -> Element<'a, Message> {
    container(
        text(title.to_owned())
            .size(12)
            .line_height(Pixels(16.0))
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .padding(Padding {
        top: 8.0,
        ..Padding::ZERO
    })
    .into()
}

/// `.notice`: centred, 0.75 rem padding, `--text-secondary`.
fn notice<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding(12)
        .center_x(Fill)
        .style(|theme: &Theme| container::Style {
            text_color: Some(theme.colors().text_secondary),
            ..container::Style::default()
        })
        .into()
}

fn muted<'a>(label: &str) -> Element<'a, Message> {
    text(label.to_owned())
        .size(14)
        .line_height(Pixels(20.0))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_secondary),
        })
        .into()
}

/// `Spinner size="small"`: a ring, drawn still.
fn spinner<'a>() -> Element<'a, Message> {
    container(space())
        .width(20)
        .height(20)
        .style(|theme: &Theme| container::Style {
            border: border::rounded(10)
                .width(3)
                .color(theme.colors().brand_primary),
            ..container::Style::default()
        })
        .into()
}

/// `ForumEmptyState`: `ChatsTeardrop` 48, the title and the hint.
fn empty<'a>(state: ListState) -> Element<'a, Message> {
    let strings = state_strings(state);
    let (title, hint) = (strings[0], strings[1]);
    container(
        column![
            glyph(IconName::ChatsTeardrop, 48.0, |theme: &Theme| theme
                .colors()
                .text_tertiary),
            text(title)
                .size(18)
                .line_height(Pixels(24.0))
                .font(FONT_SANS_SEMIBOLD)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary),
                }),
            text(hint)
                .size(14)
                .line_height(Pixels(20.0))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        ]
        .spacing(8)
        .align_x(Center),
    )
    .padding(Padding::from([48, 16]))
    .center_x(Fill)
    .into()
}

/// `ForumPostSkeletons`: three cards of three lines (40 %/1 rem, 80 %/0.75 rem,
/// 25 %/0.75 rem).
fn skeletons<'a>(grid: bool, width: f32) -> Element<'a, Message> {
    let (columns, card_width) = if grid {
        let columns = gallery_columns(width);
        (columns, gallery_card_width(width, columns))
    } else {
        (1, width)
    };
    let inner = (card_width - 32.0).max(1.0);
    let card = move || -> Element<'a, Message> {
        container(
            column![
                line(inner * 0.4, 16.0),
                line(inner * 0.8, 12.0),
                line(inner * 0.25, 12.0)
            ]
            .spacing(10),
        )
        .padding(16)
        .width(card_width)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            border: border::rounded(8),
            ..container::Style::default()
        })
        .into()
    };
    let cards: Vec<Element<'a, Message>> = (0..SKELETONS).map(|_| card()).collect();
    if grid {
        let mut rows = Column::new().spacing(GALLERY_GAP);
        let mut cards = cards.into_iter().peekable();
        while cards.peek().is_some() {
            let mut cells = Row::new().spacing(GALLERY_GAP);
            for card in cards.by_ref().take(columns) {
                cells = cells.push(card);
            }
            rows = rows.push(cells);
        }
        rows.into()
    } else {
        Column::with_children(cards).spacing(LIST_GAP).into()
    }
}

/// `SkeletonLine`: a rounded bar on `--background-modifier-hover`.
fn line<'a>(width: f32, height: f32) -> Element<'a, Message> {
    container(space())
        .width(width)
        .height(height)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_hover.into()),
            border: border::rounded(4),
            ..container::Style::default()
        })
        .into()
}
