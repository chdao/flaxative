//! The "Sort & view" popout (`ForumSortViewPanel`, `ForumToolbar.tsx:34-74`; `.sortPanel`):
//! "Sort by" — "Recently active" or "Date posted" — and, except in media channels, "View as"
//! — "List" or "Gallery". A choice applies at once and the popout stays open; a click
//! outside closes it.
//!
//! Beyond the original (#780): a third group, "Show" — "Active", "Archived" or "All" — the
//! forum's archived-post filter, in media channels too. The "Sort & view" pill names it
//! ([`pill_label`]) when it is not the default, as the original's mobile "Tags" pill names
//! its count (the original marks no sort choice on the pill).

use flaxative_core::UserAction;
use flaxative_core::chat::{ArchivedFilter, ForumAction};
use flaxative_core::selectors::ForumViewModel;
use flaxative_i18n::{msg, t};
use fluxer_proto::{ForumLayout, ForumSortOrder};
use iced::widget::{Column, button, column, container, row, text};
use iced::{Center, Fill, Padding, Pixels, border};

use super::State;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::palette;

/// `SORT_BY_DESCRIPTOR`.
pub const SORT_BY: &str = msg!("Sort by");
/// `SORT_RECENT_ACTIVITY_DESCRIPTOR` (`LATEST_ACTIVITY`).
pub const RECENTLY_ACTIVE: &str = msg!("Recently active");
/// `SORT_CREATION_DATE_DESCRIPTOR` (`CREATION_TIME`).
pub const DATE_POSTED: &str = msg!("Date posted");
/// `VIEW_AS_DESCRIPTOR`.
pub const VIEW_AS: &str = msg!("View as");
/// `LAYOUT_LIST_DESCRIPTOR`.
pub const LIST: &str = msg!("List");
/// `LAYOUT_GALLERY_DESCRIPTOR` (`GRID`).
pub const GALLERY: &str = msg!("Gallery");
/// The archived-post filter's group (#780).
pub const SHOW: &str = msg!("Show");
/// The pinned and active posts.
pub const ACTIVE: &str = msg!("Active");
/// Only the archived posts.
pub const ARCHIVED: &str = msg!("Archived");
/// Every post, as the original lists them.
pub const ALL: &str = msg!("All");

/// `.sortPanel { min-width: 14rem; padding: 0.75rem 1rem; gap: 1rem }`.
pub const MIN_WIDTH: f32 = 224.0;
const PADDING: Padding = Padding {
    top: 12.0,
    right: 16.0,
    bottom: 12.0,
    left: 16.0,
};
const SECTION_GAP: f32 = 16.0;
/// `.sortSection { gap: 0.25rem }`.
const ROW_GAP: f32 = 4.0;
/// `RadioGroup`'s indicator.
const RADIO: f32 = 18.0;

/// What the user did in the popout.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    SetSort(ForumSortOrder),
    SetLayout(ForumLayout),
    /// The archived-post filter (#780).
    SetArchivedFilter(ArchivedFilter),
    /// A click outside it.
    Close,
}

/// An option of the popout: its label, whether it is chosen, and what a click sends.
pub type Choice = (&'static str, bool, Message);

/// The popout's sections: a heading and its options.
#[must_use]
pub fn sections(model: &ForumViewModel) -> Vec<(&'static str, Vec<Choice>)> {
    let mut sections = vec![(
        t(SORT_BY),
        vec![
            (
                t(RECENTLY_ACTIVE),
                model.sort == ForumSortOrder::LatestActivity,
                Message::SetSort(ForumSortOrder::LatestActivity),
            ),
            (
                t(DATE_POSTED),
                model.sort == ForumSortOrder::CreationTime,
                Message::SetSort(ForumSortOrder::CreationTime),
            ),
        ],
    )];
    if model.layout_choice_visible {
        sections.push((
            t(VIEW_AS),
            vec![
                (
                    t(LIST),
                    model.layout != ForumLayout::Grid,
                    Message::SetLayout(ForumLayout::List),
                ),
                (
                    t(GALLERY),
                    model.layout == ForumLayout::Grid,
                    Message::SetLayout(ForumLayout::Grid),
                ),
            ],
        ));
    }
    let filter = model.archived_filter;
    sections.push((
        t(SHOW),
        vec![
            (
                t(ACTIVE),
                filter == ArchivedFilter::Active,
                Message::SetArchivedFilter(ArchivedFilter::Active),
            ),
            (
                t(ARCHIVED),
                filter == ArchivedFilter::Archived,
                Message::SetArchivedFilter(ArchivedFilter::Archived),
            ),
            (
                t(ALL),
                filter == ArchivedFilter::All,
                Message::SetArchivedFilter(ArchivedFilter::All),
            ),
        ],
    ));
    sections
}

/// The "Sort & view" pill's label: with the archived-post filter after it, as "Sort & view
/// (Archived)", when the filter is not the default "Active" (#780).
#[must_use]
pub fn pill_label(model: &ForumViewModel) -> String {
    let base = super::toolbar::SORT_AND_VIEW;
    match model.archived_filter {
        ArchivedFilter::Active => t(base).to_owned(),
        ArchivedFilter::Archived => format!("{} ({})", t(base), t(ARCHIVED)),
        ArchivedFilter::All => format!("{} ({})", t(base), t(ALL)),
    }
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message) -> Vec<UserAction> {
    match message {
        Message::SetSort(sort) => vec![UserAction::Forum(ForumAction::SetSort(sort))],
        Message::SetLayout(layout) => vec![UserAction::Forum(ForumAction::SetLayout(layout))],
        Message::SetArchivedFilter(filter) => {
            vec![UserAction::Forum(ForumAction::SetArchivedFilter(filter))]
        }
        Message::Close => {
            state.sort_open = None;
            Vec::new()
        }
    }
}

/// The popout's card.
pub fn view<'a>(model: &ForumViewModel) -> Element<'a, Message> {
    let mut panel = Column::new().spacing(SECTION_GAP);
    for (heading, options) in sections(model) {
        let mut section = column![
            text(heading)
                .size(12)
                .line_height(Pixels(16.0))
                .font(FONT_SANS_SEMIBOLD)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                })
        ]
        .spacing(ROW_GAP);
        for (label, chosen, message) in options {
            section = section.push(radio_row(label, chosen, message));
        }
        panel = panel.push(section);
    }
    container(panel)
        .width(MIN_WIDTH)
        .padding(PADDING)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            text_color: Some(theme.colors().text_primary),
            border: border::rounded(8)
                .width(1)
                .color(theme.colors().background_modifier_accent),
            shadow: iced::Shadow {
                color: palette::shadow(0.25),
                offset: iced::Vector::new(0.0, 4.0),
                blur_radius: 12.0,
            },
            ..container::Style::default()
        })
        .into()
}

/// A `RadioGroup` option: the label and the round indicator, filled when chosen.
fn radio_row<'a>(label: &'static str, chosen: bool, message: Message) -> Element<'a, Message> {
    let indicator = container(container(iced::widget::space()).width(8).height(8).style(
        move |theme: &Theme| container::Style {
            background: chosen.then(|| theme.colors().text_on_brand_primary.into()),
            border: border::rounded(4),
            ..container::Style::default()
        },
    ))
    .center(RADIO)
    .style(move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: chosen.then(|| colors.brand_primary.into()),
            // The light theme's rings (`RadioGroup.module.css:16-21`).
            border: border::rounded(RADIO / 2.0)
                .width(2)
                .color(crate::theme::palette::radio_ring(
                    theme,
                    chosen,
                    if chosen {
                        colors.brand_primary
                    } else {
                        colors.interactive_muted
                    },
                )),
            ..container::Style::default()
        }
    });
    button(
        row![
            text(label)
                .size(14)
                .line_height(Pixels(20.0))
                .font(FONT_SANS_MEDIUM)
                .width(Fill),
            indicator
        ]
        .spacing(8)
        .align_y(Center),
    )
    .width(Fill)
    .padding(Padding::from([6, 8]))
    .on_press(message)
    .style(crate::theme::palette::button::ghost)
    .into()
}
