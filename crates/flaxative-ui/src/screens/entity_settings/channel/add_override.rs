//! The "Add override" popout of the channel Permissions tab (Server administration spec
//! §3.7; `DLG/shared/AddOverridePopout.{tsx,module.css}` over
//! `ui/popover/searchable_list_popout/SearchableListPopout.{tsx,module.css}`):
//!
//! ```text
//! +------------------------------+
//! | [ (glass) Search roles or…  ] |   the store's query
//! | ROLES                         |
//! | (o) Admins                    |   roles without an override, by position
//! | (o) Moderators                |
//! | MEMBERS                       |
//! | (a) ada                       |   members without one, at most ten
//! +------------------------------+
//! ```
//!
//! It floats under "Add override", as wide as the button. What it lists is the store's
//! [`AddOverrideModel`]: the cached members at once, those the server finds for the typed
//! name when they come. A row picks its role or member ([`Message::Pick`]); a click
//! anywhere else or Escape closes it. A search that matches nothing says "No matches", or
//! "Searching..." while the server is still being asked: the original shows "No matches"
//! then too, the native client says that it is not done looking (the plan's "Searching…").

use flaxative_core::admin::OverwriteTarget;
use flaxative_core::admin::overwrites::{
    AddMemberRow, AddOverrideModel, AddRoleRow, MEMBERS, NO_MATCHES, ROLES, SEARCH_ROLES_OR_MEMBERS,
};
use flaxative_core::{App, user_avatar};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, column, container, row, scrollable, space, svg, text};
use iced::{Center, Fill, Padding, border};

use crate::Element;
use crate::screens::entity_settings::guild::roles::{DEFAULT_ROLE_COLOR, rgb};
use crate::screens::entity_settings::permission_list;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::avatar;

/// `SEARCHING_DESCRIPTOR` of the fork (`Searching...`): the empty list while the server
/// search is on its way.
pub const SEARCHING: &str = msg!("Searching...");
/// The popout's search field, focused when it opens (`autoFocus`).
pub const SEARCH_ID: &str = "add-override-search";

/// `.popoutContainer { border-radius: 0.5rem; padding: 0.5rem }`, `.searchContainer
/// { margin-bottom: 0.5rem }`, `.scroller { max-height: 24rem }`.
const RADIUS: f32 = 8.0;
const PADDING: f32 = 8.0;
const SEARCH_MARGIN: f32 = 8.0;
const MAX_LIST_HEIGHT: f32 = 384.0;
/// `.list { gap: 0.25rem }`, `.section { gap: 0.125rem; margin-bottom: 0.5rem }`.
const LIST_GAP: f32 = 4.0;
const SECTION_GAP: f32 = 2.0;
const SECTION_MARGIN: f32 = 8.0;
/// `.sectionHeader { padding: 0.25rem 0.5rem; font-size: 0.6875rem; line-height: 1rem }`.
const HEADING_SIZE: f32 = 11.0;
const HEADING_LINE_HEIGHT: f32 = 16.0;
/// `.itemButton { gap: 0.5rem; border-radius: 0.375rem; padding: 0.3125rem 0.5rem;
/// font-size: 0.8125rem; line-height: 1.125rem }` (its transparent 1 px border included).
const ITEM_GAP: f32 = 8.0;
const ITEM_RADIUS: f32 = 6.0;
const ITEM_PADDING: Padding = Padding {
    top: 6.0,
    right: 9.0,
    bottom: 6.0,
    left: 9.0,
};
const ITEM_SIZE: f32 = 13.0;
const ITEM_LINE_HEIGHT: f32 = 18.0;
/// `.roleIndicator { 0.75rem }`, the member's `Avatar size={12}`.
const DOT: f32 = 12.0;
/// `.emptyState { padding: 1rem 0.5rem; font-size: 0.875rem; line-height: 1.25rem }`.
const EMPTY_PADDING: Padding = Padding {
    top: 16.0,
    right: 8.0,
    bottom: 16.0,
    left: 8.0,
};
const EMPTY_SIZE: f32 = 14.0;

/// What the user did in the popout.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A key in the search field: the whole query.
    Search(String),
    /// A row: its role or member.
    Pick(OverwriteTarget),
    /// A click outside the popout.
    Close,
}

/// The popout over `model`, `width` wide (the button's); members' avatars come from
/// `media`.
pub fn view<'a>(
    app: &'a App,
    guild_id: Snowflake,
    model: &AddOverrideModel,
    media: &'a media::State,
    width: f32,
) -> Element<'a, Message> {
    let search = container(permission_list::search_with_id(
        t(SEARCH_ROLES_OR_MEMBERS),
        &model.query,
        Some(SEARCH_ID),
        Message::Search,
    ))
    .padding(Padding {
        bottom: SEARCH_MARGIN,
        ..Padding::ZERO
    });
    let mut sections = Column::new().spacing(LIST_GAP).width(Fill);
    if !model.roles.is_empty() {
        sections = sections.push(section(
            t(ROLES),
            model.roles.iter().map(role_item).collect(),
        ));
    }
    if !model.members.is_empty() {
        sections = sections.push(section(
            t(MEMBERS),
            model
                .members
                .iter()
                .map(|member| member_item(app, guild_id, member, media))
                .collect(),
        ));
    }
    let list: Element<'a, Message> = if model.roles.is_empty() && model.members.is_empty() {
        empty(t(if model.searching {
            SEARCHING
        } else {
            NO_MATCHES
        }))
    } else {
        scrollable(sections)
            .height(iced::Length::Shrink)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ))
            .into()
    };
    container(column![search, container(list).max_height(MAX_LIST_HEIGHT)])
        .width(width)
        .padding(PADDING)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                // `--settings-surface-background` (`--form-surface-background`).
                background: Some(palette::form_surface(theme).into()),
                border: border::rounded(RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                // `box-shadow: 0 0.5rem 1rem rgb(0 0 0 / 0.24)`, 0.14 in the light theme.
                shadow: palette::popout_shadow(theme),
                ..container::Style::default()
            }
        })
        .into()
}

/// One section: its heading (uppercase) and its rows.
fn section<'a>(heading: &str, items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let heading = container(
        text(heading.to_uppercase())
            .size(HEADING_SIZE)
            .line_height(iced::Pixels(HEADING_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .padding([4.0, 8.0]);
    container(
        Column::with_children(std::iter::once(heading.into()).chain(items))
            .spacing(SECTION_GAP)
            .width(Fill),
    )
    .padding(Padding {
        bottom: SECTION_MARGIN,
        ..Padding::ZERO
    })
    .into()
}

/// A role: its colour dot and its name.
fn role_item<'a>(role: &AddRoleRow) -> Element<'a, Message> {
    let color = if role.color == 0 {
        DEFAULT_ROLE_COLOR
    } else {
        role.color
    };
    let dot = container(space().width(DOT).height(DOT)).style(move |_: &Theme| container::Style {
        background: Some(rgb(color).into()),
        border: border::rounded(DOT / 2.0),
        ..container::Style::default()
    });
    item(
        dot.into(),
        &role.name,
        Message::Pick(OverwriteTarget::Role(role.id)),
    )
}

/// A member: their avatar and their name.
fn member_item<'a>(
    app: &'a App,
    guild_id: Snowflake,
    member: &AddMemberRow,
    media: &'a media::State,
) -> Element<'a, Message> {
    item(
        picture(app, guild_id, member.user_id, media),
        &member.name,
        Message::Pick(OverwriteTarget::Member(member.user_id)),
    )
}

/// A member's 12 px avatar, or the `UsersIcon` of a user the client does not know
/// (`OverwriteItem.tsx`).
pub(super) fn picture<'a, M: 'a>(
    app: &'a App,
    guild_id: Snowflake,
    user_id: Snowflake,
    media: &'a media::State,
) -> Element<'a, M> {
    let user = app.users.get(user_id).or_else(|| {
        app.guilds
            .by_id
            .get(&guild_id)
            .and_then(|record| record.members.get(&user_id))
            .and_then(|member| member.user.full())
    });
    match (user, app.session.endpoints.as_ref()) {
        (Some(user), Some(endpoints)) => {
            let picture = user_avatar(endpoints, user, DOT as u16);
            avatar::view(
                avatar::source(&media.images, &picture, false, media.elapsed),
                DOT,
                None,
            )
        }
        _ => svg(icons::svg(IconName::Users))
            .width(DOT)
            .height(DOT)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            })
            .into(),
    }
}

/// `.itemButton`: the icon, the label; `--background-modifier-hover` under the pointer.
fn item<'a>(icon: Element<'a, Message>, label: &str, on_press: Message) -> Element<'a, Message> {
    let label = text(label.to_owned())
        .size(ITEM_SIZE)
        .line_height(iced::Pixels(ITEM_LINE_HEIGHT))
        .wrapping(Wrapping::None)
        .width(Fill);
    button(row![icon, label].spacing(ITEM_GAP).align_y(Center))
        .width(Fill)
        .padding(ITEM_PADDING)
        .on_press(on_press)
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then(|| colors.background_modifier_hover.into()),
                text_color: colors.text_primary,
                border: border::rounded(ITEM_RADIUS),
                ..button::Style::default()
            }
        })
        .into()
}

/// `.emptyState`: centred, `--text-primary-muted`.
fn empty<'a>(label: &'static str) -> Element<'a, Message> {
    container(
        text(label)
            .size(EMPTY_SIZE)
            .line_height(iced::Pixels(20.0))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .center_x(Fill)
    .padding(EMPTY_PADDING)
    .into()
}
