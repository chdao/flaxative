//! The settings navigation: every tab, under its group's heading
//! (`SettingsModalLayout.module.css`, `.desktopSidebar` and `.sidebar*`), and under the
//! list, the client info footer ([`super::client_info`], `.sidebarFooter`) when there is one.
//!
//! The settings search's field ([`super::search`]) is its header.
//!
//! Its pieces are shared with the community and channel settings
//! ([`crate::screens::entity_settings`]), which draw the same column: [`panel`] (the
//! column, an optional header above the scrolling list, an optional footer), [`group`] (a
//! heading, or none, over its rows), [`row`] (one row: an optional icon, the label, an
//! optional trailing icon; selected, or a danger row).

use flaxative_core::SettingsTab;
use flaxative_core::settings_tabs::{GROUPS, TABS};
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, container, row as row_of, scrollable, svg, text};
use iced::{Center, Color, Fill, Padding, Pixels, border};

use super::Message;
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};

/// `.desktopSidebar { flex: 0 0 clamp(15.75rem, 24svw, 20rem) }`: the lower bound.
pub const WIDTH: f32 = 252.0;
/// `.sidebarCategoryTitle { font-size: 0.6875rem; line-height: 1rem }`.
const GROUP_SIZE: f32 = 11.0;
const GROUP_LINE_HEIGHT: f32 = 16.0;
/// `.sidebarCategoryTitle { padding: 0.25rem 0.625rem 0.1875rem; margin-bottom: 0.0625rem }`.
const GROUP_PADDING: Padding = Padding {
    top: 4.0,
    right: 10.0,
    bottom: 4.0,
    left: 10.0,
};
/// `.sidebarCategory { margin-bottom: 0.5rem }`.
const GROUP_MARGIN: f32 = 8.0;
/// `.sidebarItem { font-size: 0.8125rem; line-height: 1.125rem; min-height: 2.125rem }`.
const ITEM_SIZE: f32 = 13.0;
const ITEM_LINE_HEIGHT: f32 = 18.0;
const ITEM_HEIGHT: f32 = 34.0;
/// `--settings-sidebar-item-padding-inline: 0.625rem`.
const ITEM_PADDING_X: f32 = 10.0;
/// `--settings-control-radius: 0.5rem`.
const ITEM_RADIUS: f32 = 8.0;
/// `.sidebarNavList { gap: 0.1875rem }`.
const ITEM_GAP: f32 = 3.0;
/// `--settings-sidebar-item-icon-size: 1.25rem`.
const ICON_SIZE: f32 = 20.0;
/// `--settings-sidebar-item-icon-gap: 0.5rem`.
const ICON_GAP: f32 = 8.0;
/// `.externalTabIcon`: 16 px (`ArrowSquareOutIcon size={remFromPx(16)}`), 6 px after the
/// label (`.externalTabLabel { gap: 0.375rem }`).
const TRAILING_SIZE: f32 = 16.0;
const TRAILING_GAP: f32 = 6.0;
/// `.desktopSidebarInner { padding: 1rem 0.75rem 0 }`.
const INNER_PADDING: Padding = Padding {
    top: 16.0,
    right: 12.0,
    bottom: 0.0,
    left: 12.0,
};

/// How a [`row`] is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowLook {
    /// The open tab (`.sidebarItemSelected`).
    pub selected: bool,
    /// A destructive row (`.sidebarItemDanger`): "Delete community", "Delete channel".
    pub danger: bool,
    /// A row that leaves the settings (the community's "Members"): the
    /// `ArrowSquareOutIcon` after the label (`.externalTabIcon`).
    pub external: bool,
}

/// A group of the navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavGroup {
    /// The group's heading.
    pub label: &'static str,
    pub items: Vec<NavItem>,
}

/// A tab in the navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavItem {
    pub tab: SettingsTab,
    pub label: &'static str,
    /// The open tab.
    pub selected: bool,
}

/// The navigation with `selected` marked: the groups in display order, each with its tabs
/// in display order.
#[must_use]
pub fn model(selected: SettingsTab) -> Vec<NavGroup> {
    GROUPS
        .into_iter()
        .map(|group| NavGroup {
            label: group.label(),
            items: TABS
                .into_iter()
                .filter(|tab| tab.group() == group)
                .map(|tab| NavItem {
                    tab,
                    label: tab.label(),
                    selected: tab == selected,
                })
                .collect(),
        })
        .collect()
}

/// [`model`] with only the tabs `flaxative_core`'s rule lists
/// ([`SettingsTab::listed_with`]): the Billing group where the instance offers premium
/// features (Settings spec §4.3), "Embed debugger" and "Design system" in developer mode
/// (`UserSettingsModal.tsx:51`, `SettingsContextMenu.tsx:93-100`; spec §12). A group left
/// without a tab loses its heading too.
#[must_use]
pub fn model_for(
    selected: SettingsTab,
    premium_features: bool,
    developer_mode: bool,
) -> Vec<NavGroup> {
    let mut groups = model(selected);
    for group in &mut groups {
        group
            .items
            .retain(|item| item.tab.listed_with(premium_features, developer_mode));
    }
    groups.retain(|group| !group.items.is_empty());
    groups
}

/// A tab listed only in developer mode ([`SettingsTab::developer_only`]).
#[must_use]
pub const fn developer_only(tab: SettingsTab) -> bool {
    tab.developer_only()
}

/// Draws the navigation, the settings search's field at its top, empty.
pub fn view<'a>(groups: &[NavGroup]) -> Element<'a, Message> {
    view_with_footer(groups, None)
}

/// Draws the navigation with `footer` under the scrolling list of tabs.
pub fn view_with_footer<'a>(
    groups: &[NavGroup],
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    view_with_search(groups, &super::search::State::default(), footer)
}

/// Draws the navigation with the settings search's field holding `search`'s query at its top
/// (`DesktopSettingsView.tsx:501-510`), and `footer` under the list. The caller gives the
/// `groups` a search leaves ([`super::search::filter_nav`]); a query with none says "No
/// settings found" in their place.
pub fn view_with_search<'a>(
    groups: &[NavGroup],
    search: &super::search::State,
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    view_with_account(groups, search, None, footer)
}

/// [`view_with_search`] with `account` named over the search's field: the account the
/// settings are of, when the client has several (multi-instance spec §6.5, plan Task 22),
/// in the groups' heading style. With `None` the column is [`view_with_search`]'s.
pub fn view_with_account<'a>(
    groups: &[NavGroup],
    search: &super::search::State,
    account: Option<&str>,
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut list = Column::new();
    for nav_group in groups {
        list = list.push(group(
            Some(nav_group.label),
            nav_group.items.iter().map(|nav_item| item(*nav_item)),
        ));
    }
    if groups.is_empty() && search.active() {
        list = list.push(super::search::nav_no_results());
    }
    let field = super::search::field(search);
    let header = match account {
        Some(account) => Column::new()
            .push(account_title(account))
            .push(field)
            .spacing(ITEM_GAP)
            .into(),
        None => field,
    };
    panel(Some(header), list.into(), footer)
}

/// The space around a [`panel`]'s list under its header (`.desktopSidebarInner` without its
/// top, which is the header's): a list that scrolls itself ([`panel_self_scrolled`]) puts
/// it inside its scrollable.
pub const LIST_PADDING: Padding = Padding {
    top: 0.0,
    ..INNER_PADDING
};

/// [`panel`] for a `list` that is its own scrollable (the Roles tab's list of roles, which
/// scrolls itself while a role is dragged near its edges): `header` above `list`, which
/// fills the rest of the column and puts [`LIST_PADDING`] around its rows itself.
pub fn panel_self_scrolled<'a, M: 'a>(
    header: Element<'a, M>,
    list: Element<'a, M>,
) -> Element<'a, M> {
    container(
        Column::new()
            .push(container(header).padding(INNER_PADDING))
            .push(container(list).width(Fill).height(Fill)),
    )
    .width(WIDTH)
    .height(Fill)
    .style(palette::container::tertiary)
    .into()
}

/// The navigation column (`.desktopSidebar`): `header` above the scrolling `list`, then
/// `footer` under it.
pub fn panel<'a, M: 'a>(
    header: Option<Element<'a, M>>,
    list: Element<'a, M>,
    footer: Option<Element<'a, M>>,
) -> Element<'a, M> {
    // `.desktopSidebarInner { padding: 1rem 0.75rem 0 }`: around the header when there is
    // one, else around the list.
    let (header, list_padding) = match header {
        Some(header) => (
            Some(container(header).padding(INNER_PADDING)),
            Padding {
                top: 0.0,
                ..INNER_PADDING
            },
        ),
        None => (None, INNER_PADDING),
    };
    container(
        Column::new()
            .push(header)
            .push(scrollable(container(list).padding(list_padding)).height(Fill))
            .push(footer),
    )
    .width(WIDTH)
    .height(Fill)
    // `--settings-surface-background: var(--form-surface-background)`, which is
    // `--background-tertiary` in the dark theme; the 1 px `border-inline-end` is left out.
    .style(palette::container::form_surface)
    .into()
}

/// A group of rows (`.sidebarCategory`): its heading when it has one, then `rows`.
pub fn group<'a, M: 'a>(
    label: Option<&str>,
    rows: impl IntoIterator<Item = Element<'a, M>>,
) -> Element<'a, M> {
    let mut items = Column::new().push(label.map(group_title)).spacing(ITEM_GAP);
    for row in rows {
        items = items.push(row);
    }
    container(items)
        .padding(Padding {
            bottom: GROUP_MARGIN,
            ..Padding::ZERO
        })
        .into()
}

/// `.sidebarCategoryTitle`: small, semibold, uppercase, `--text-tertiary`.
fn group_title<'a, M: 'a>(label: &str) -> Element<'a, M> {
    container(
        text(label.to_uppercase())
            .size(GROUP_SIZE)
            .line_height(Pixels(GROUP_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD)
            .style(palette::text::muted),
    )
    .padding(GROUP_PADDING)
    .into()
}

/// The account named over the search's field: the groups' heading style, as the host or
/// username the rail labels it with (not upper-cased: a host or a username is a name).
fn account_title<'a, M: 'a>(label: &str) -> Element<'a, M> {
    container(
        text(label.to_owned())
            .size(GROUP_SIZE)
            .line_height(Pixels(GROUP_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(palette::text::muted),
    )
    .padding(GROUP_PADDING)
    .into()
}

/// `.sidebarItem`: one tab; `.sidebarItemSelected` when it is the open one.
fn item<'a>(item: NavItem) -> Element<'a, Message> {
    row(
        item.label,
        None,
        RowLook {
            selected: item.selected,
            ..RowLook::default()
        },
        Message::SelectTab(item.tab),
    )
}

/// `.sidebarItem`: one row of the navigation, `icon` before its label
/// (`.sidebarItemIcon`), drawn as `look` says; a click sends `on_press`.
pub fn row<'a, M: Clone + 'a>(
    label: &str,
    icon: Option<IconName>,
    look: RowLook,
    on_press: M,
) -> Element<'a, M> {
    let label = text(label.to_owned())
        .size(ITEM_SIZE)
        .line_height(Pixels(ITEM_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .align_y(Center)
        .height(Fill);
    let content: Element<'a, M> = if icon.is_none() && !look.external {
        label.into()
    } else {
        let glyph = move |name: IconName, size: f32| {
            svg(icons::svg(name))
                .width(size)
                .height(size)
                .style(move |theme: &Theme, status| svg::Style {
                    color: Some(icon_color(theme, status, look)),
                })
        };
        row_of![]
            .push(icon.map(|name| glyph(name, ICON_SIZE)))
            .push(label.width(Fill))
            .push(look.external.then(|| {
                container(
                    svg(icons::svg(IconName::ArrowSquareOutBold))
                        .width(TRAILING_SIZE)
                        .height(TRAILING_SIZE)
                        .style(palette::svg::icon_muted),
                )
                .padding(Padding {
                    left: TRAILING_GAP,
                    ..Padding::ZERO
                })
            }))
            .spacing(ICON_GAP)
            .align_y(Center)
            .height(Fill)
            .into()
    };
    button(content)
        .width(Fill)
        .height(ITEM_HEIGHT)
        .padding(Padding {
            left: ITEM_PADDING_X,
            right: ITEM_PADDING_X,
            ..Padding::ZERO
        })
        .clip(true)
        .on_press(on_press)
        .style(move |theme: &Theme, status| row_style(theme, status, look))
        .into()
}

/// `--settings-danger-text`: `color-mix(in srgb, var(--status-danger) 78%,
/// var(--text-primary) 22%)`.
fn danger_text(theme: &Theme) -> Color {
    let colors = theme.colors();
    palette::mix(colors.text_primary, colors.status_danger, 78.0)
}

/// `.sidebarItemIcon`: `--text-tertiary`, `--text-primary` when selected or hovered, the
/// danger text on a danger row.
fn icon_color(theme: &Theme, status: svg::Status, look: RowLook) -> Color {
    let colors = theme.colors();
    if look.danger {
        danger_text(theme)
    } else if look.selected || status == svg::Status::Hovered {
        colors.text_primary
    } else {
        colors.text_tertiary
    }
}

fn row_style(theme: &Theme, status: button::Status, look: RowLook) -> button::Style {
    if look.danger {
        let colors = theme.colors();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        return button::Style {
            // `--settings-danger-background`: `color-mix(in srgb, var(--status-danger) 6%,
            // var(--surface-interactive-hover-bg))`.
            background: hovered.then(|| {
                palette::mix(colors.background_modifier_hover, colors.status_danger, 6.0).into()
            }),
            text_color: danger_text(theme),
            border: border::rounded(ITEM_RADIUS),
            ..button::Style::default()
        };
    }
    item_style(theme, status, look.selected)
}

fn item_style(theme: &Theme, status: button::Status, selected: bool) -> button::Style {
    let colors = theme.colors();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let background = if selected {
        // `--settings-sidebar-selected-background` (`--surface-interactive-selected-bg`).
        Some(colors.background_modifier_selected)
    } else if hovered {
        // `--settings-hover-background` (`--surface-interactive-hover-bg`).
        Some(colors.background_modifier_hover)
    } else {
        None
    };
    button::Style {
        background: background.map(Into::into),
        text_color: if selected || hovered {
            colors.text_primary
        } else {
            colors.text_primary_muted
        },
        border: border::rounded(ITEM_RADIUS),
        ..button::Style::default()
    }
}
