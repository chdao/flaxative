//! The toolbar above the table (`MembersTableToolbar.tsx`; `GuildMembersPage.module.css`
//! `.toolbar`, `.toolbarLeft`, `.toolbarRight`, `.searchInput`, `.sortButton`): "Recent
//! members" and, while the footer shows, "Showing N of M total members"; the search field
//! (14 rem, the glass at its start) and "Sort", both disabled while the server indexes.

use flaxative_core::admin::members::MembersPageModel;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{button, container, row, stack, svg, text};
use iced::{Bottom, Center, Fill, Padding, Pixels};

use super::Message;
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::popout;
use crate::widgets::text_input::{LINE_HEIGHT, synced};

/// `.toolbarTitle { font-size: 1rem; line-height: 1.5rem; font-weight: 600 }`.
const TITLE_SIZE: f32 = 16.0;
const TITLE_LINE: f32 = 24.0;
/// `.toolbarSubtitle { font-size: 0.8125rem }`.
const SUBTITLE_SIZE: f32 = 13.0;
/// `.toolbarLeft { gap: 0.5rem }`, `.toolbarRight { gap: 0.5rem }`, `.toolbar { gap: 0.75rem }`.
const GAP: f32 = 8.0;
const TOOLBAR_GAP: f32 = 12.0;
/// `.searchInput { width: 14rem }`.
const SEARCH_WIDTH: f32 = 224.0;
/// The glass and the sort icon (`size={16} weight="bold"`).
const ICON: f32 = 16.0;
/// The input's height (`padding: 0.625rem 1rem` around a 1.25 rem line): the sort button
/// stretches to it (`.toolbarRight { align-items: stretch }`).
const HEIGHT: f32 = LINE_HEIGHT + 20.0;
/// `Button` `variant="secondary"`: `padding: 0 1rem`, its icon `gap: 0.5rem`, 14 px medium.
const BUTTON_PADDING: f32 = 16.0;
const BUTTON_TEXT: f32 = 14.0;

/// The toolbar.
pub(super) fn view<'a>(model: &MembersPageModel) -> Element<'a, Message> {
    let toolbar = &model.toolbar;
    let title = text(toolbar.title)
        .size(TITLE_SIZE)
        .line_height(Pixels(TITLE_LINE))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(Wrapping::None)
        .style(palette::text::default);
    let subtitle = toolbar.subtitle.clone().map(|subtitle| {
        container(
            text(subtitle)
                .size(SUBTITLE_SIZE)
                .wrapping(Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        )
        .clip(true)
    });
    let left = row![title]
        .push(subtitle)
        .spacing(GAP)
        .align_y(Bottom)
        .width(Fill);

    let field = synced(toolbar.placeholder, &toolbar.query)
        .padding(Padding {
            top: 10.0,
            right: 16.0,
            bottom: 10.0,
            left: 16.0 + ICON + 8.0,
        })
        .style(palette::text_input::default);
    let field = if toolbar.disabled {
        field
    } else {
        field.on_input(Message::Query)
    };
    let search = stack![
        field,
        container(
            svg(icons::svg(IconName::MagnifyingGlass))
                .width(ICON)
                .height(ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_secondary),
                }),
        )
        .padding(Padding {
            left: 12.0,
            ..Padding::ZERO
        })
        .height(Fill)
        .center_y(Fill),
    ]
    .width(SEARCH_WIDTH);

    let sort = button(
        row![
            svg(icons::svg(IconName::SortAscending))
                .width(ICON)
                .height(ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().button_secondary_text),
                }),
            text(toolbar.sort_label)
                .size(BUTTON_TEXT)
                .line_height(LineHeight::Absolute(Pixels(LINE_HEIGHT)))
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None),
        ]
        .spacing(GAP)
        // The button's content is centred in its height (`align-items: center`): the row
        // fills it, else it sits at the top.
        .height(Fill)
        .align_y(Center),
    )
    .height(HEIGHT)
    .padding([0.0, BUTTON_PADDING])
    // The trigger takes the press, so the button has none: it is drawn enabled unless the
    // server indexes.
    .style({
        let disabled = toolbar.disabled;
        move |theme: &Theme, status| {
            let status = match status {
                button::Status::Disabled if !disabled => button::Status::Active,
                status => status,
            };
            palette::button::secondary(theme, status)
        }
    });
    let sort: Element<'a, Message> = if toolbar.disabled {
        sort.into()
    } else {
        popout::trigger(sort, Message::OpenSort)
    };
    row![left, search, sort]
        .spacing(TOOLBAR_GAP)
        .align_y(Center)
        .width(Fill)
        .into()
}
