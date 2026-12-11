//! The permission list of the role editor and the channel Permissions tab (Server
//! administration spec §3.4, §3.7, §8; `DLG/shared/PermissionComponents.tsx`,
//! `PermissionComponents.module.css`, `RoleEditor.tsx`'s permission section,
//! `GuildRolesTab.module.css`):
//!
//! ```text
//! [ (glass) Search permissions                 ]   search
//!
//! GENERAL COMMUNITY PERMISSIONS                    group: heading (uppercase)
//! Administrator                           (switch)  row: title, description, control
//! Members with this permission have every …
//! ------------------------------------------------  divider above every group but the first
//! CHANNEL ACCESS
//! View channels                          [x|-|v]    the overrides editor's tri-state
//! …
//! ```
//!
//! Plain components over what the caller hands them: a row is a title, a description, a
//! [`Control`] (the role editor's switch or the overrides editor's three buttons) and,
//! when it cannot be changed, the reason as its tooltip. The original's default layout only
//! (comfy, one column): the dense and two-column toggle is left out (spec §13).

use flaxative_core::admin::overwrites;
use flaxative_i18n::{msg, t};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, column, container, mouse_area, row as hrow, space, stack, svg, text, toggler,
};
use iced::{Center, Fill, Padding, Pixels, mouse};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::text_input::synced;
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::tri_state::{self, TriState};

/// `SEARCH_PERMISSIONS_DESCRIPTOR` (`RoleEditor.tsx`): the role editor's search placeholder.
/// The overrides editor's is [`overwrites::SEARCH_PERMISSIONS`].
pub const SEARCH_PERMISSIONS: &str = msg!("Search permissions");
/// `<Trans>Permissions</Trans>` (`RoleEditor.tsx`): the section subtitle above the search.
pub const PERMISSIONS: &str = msg!("Permissions");
/// `<Trans>Use this button to quickly clear all permissions.</Trans>` (`RoleEditor.tsx`):
/// beside "Clear permissions".
pub const CLEAR_HELP: &str = msg!("Use this button to quickly clear all permissions.");
/// `<Trans>No permissions found</Trans>`: a search that matches nothing.
pub const NO_PERMISSIONS_FOUND: &str = overwrites::NO_PERMISSIONS_FOUND;

/// `.permCategories { gap: 1.125rem; margin-top: 1rem }`.
const GROUPS_GAP: f32 = 18.0;
const GROUPS_MARGIN_TOP: f32 = 16.0;
/// `.roleCategoryContainer { gap: 0.5rem }`, `.roleCategoryPermissions { gap: 0.25rem }`.
const GROUP_GAP: f32 = 8.0;
const ROWS_GAP: f32 = 4.0;
/// `.roleCategoryTitle { margin: 0.25rem 0 0.125rem; font-size: 0.6875rem }` (the
/// overrides editor's `.categoryTitle` has `margin-top: 0.125rem`). Its
/// `letter-spacing: 0.03em` is left out: iced text has no letter spacing.
const GROUP_TITLE_SIZE: f32 = 11.0;
const GROUP_TITLE_MARGIN_BOTTOM: f32 = 2.0;
/// `.roleToggle { padding: 0.25rem 0 }` around `FormSwitch`'s `.container { gap: 1rem;
/// padding: 0.25rem 0 }`; `.labelContainer { gap: 0.25rem }`; `.label`
/// and `.description` `0.875rem / 1.25rem`, the description `padding-inline-end: 1rem`.
const SWITCH_ROW_PADDING: f32 = 8.0;
const SWITCH_GAP: f32 = 16.0;
const SWITCH_TEXT_GAP: f32 = 4.0;
const SWITCH_TEXT_SIZE: f32 = 14.0;
const SWITCH_LINE_HEIGHT: f32 = 20.0;
const SWITCH_DESCRIPTION_END: f32 = 16.0;
/// `.overwriteToggle { gap: 0.75rem; padding: 0.375rem 0 }`, `.overwriteToggleContent
/// { gap: 0.125rem }`, `.overwriteToggleTitle { 0.875rem / 1.25 }`,
/// `.overwriteToggleDescription { 0.75rem / 1.3 }`.
const TRI_ROW_PADDING: f32 = 6.0;
const TRI_GAP: f32 = 12.0;
const TRI_TEXT_GAP: f32 = 2.0;
const TRI_TITLE_SIZE: f32 = 14.0;
const TRI_TITLE_LINE_HEIGHT: f32 = 17.5;
const TRI_DESCRIPTION_SIZE: f32 = 12.0;
const TRI_DESCRIPTION_LINE_HEIGHT: f32 = 15.6;
/// The search field's glass (`MagnifyingGlassIcon size={16} weight="bold"`) inside the
/// `Input`'s `padding: 0.625rem 1rem`, `0.75rem` from its left edge.
const SEARCH_ICON: f32 = 16.0;
const SEARCH_ICON_LEFT: f32 = 12.0;
/// `.emptyState { padding: 1rem 0; font-size: 0.875rem }`.
const EMPTY_PADDING: f32 = 16.0;
const EMPTY_SIZE: f32 = 14.0;

/// Which editor the list is drawn in: the two have their own category metrics
/// (`PermissionRoleCategory`, `PermissionOverwriteCategory`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    Role,
    Overwrite,
}

/// What a row changes: the role editor's switch (`PermissionRoleToggle`) or the overrides
/// editor's three buttons (`PermissionOverwriteToggle`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Switch(bool),
    TriState(TriState),
}

/// The search field with its glass (`Input leftIcon`); `placeholder` is
/// [`SEARCH_PERMISSIONS`] in the role editor.
pub fn search<'a, M: Clone + 'a>(
    placeholder: &str,
    query: &str,
    on_input: impl Fn(String) -> M + 'a,
) -> Element<'a, M> {
    search_with_id(placeholder, query, None, on_input)
}

/// [`search`] with the widget `id` the shell focuses (the add-override popout's
/// `autoFocus`).
pub fn search_with_id<'a, M: Clone + 'a>(
    placeholder: &str,
    query: &str,
    id: Option<&'static str>,
    on_input: impl Fn(String) -> M + 'a,
) -> Element<'a, M> {
    let mut field = synced(placeholder, query).on_input(on_input);
    if let Some(id) = id {
        field = field.id(id);
    }
    let field = field
        .padding(Padding {
            top: 10.0,
            right: 16.0,
            bottom: 10.0,
            left: 16.0 + SEARCH_ICON + 8.0,
        })
        .style(palette::text_input::default);
    stack![
        field,
        container(
            svg(icons::svg(IconName::MagnifyingGlass))
                .width(SEARCH_ICON)
                .height(SEARCH_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_secondary),
                }),
        )
        .padding(Padding {
            left: SEARCH_ICON_LEFT,
            ..Padding::ZERO
        })
        .height(Fill)
        .center_y(Fill),
    ]
    .into()
}

/// The groups under the search, `.permCategories`; [`empty`] when a search matched
/// nothing.
pub fn groups<'a, M: 'a>(groups: Vec<Element<'a, M>>) -> Element<'a, M> {
    container(
        Column::with_children(groups)
            .spacing(GROUPS_GAP)
            .width(Fill),
    )
    .padding(Padding {
        top: GROUPS_MARGIN_TOP,
        ..Padding::ZERO
    })
    .into()
}

/// One group: a divider above it unless it is the `first`, its title (uppercase) and its
/// rows.
pub fn group<'a, M: 'a>(
    editor: Editor,
    title: &str,
    first: bool,
    rows: Vec<Element<'a, M>>,
) -> Element<'a, M> {
    let margin_top = match editor {
        Editor::Role => 4.0,
        Editor::Overwrite => 2.0,
    };
    let heading = container(
        text(title.to_uppercase())
            .size(GROUP_TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .padding(Padding {
        top: margin_top,
        bottom: GROUP_TITLE_MARGIN_BOTTOM,
        ..Padding::ZERO
    });
    let divider = (!first).then(|| {
        container(space())
            .width(Fill)
            .height(1)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_modifier_accent.into()),
                ..container::Style::default()
            })
    });
    column![]
        .push(divider)
        .push(heading)
        .push(Column::with_children(rows).spacing(ROWS_GAP).width(Fill))
        .spacing(GROUP_GAP)
        .width(Fill)
        .into()
}

/// One permission: its `title`, its `description` and its `control`. `disabled` is
/// `Some(reason)` when it cannot be changed: the control does nothing, and `reason` (when
/// not empty) is its tooltip. Otherwise a change sends `on_change` with the control's new
/// value; a switch also flips from a press on its label (`FormSwitch`'s clickable label).
pub fn row<'a, M: Clone + 'a>(
    title: &str,
    description: &str,
    control: Control,
    disabled: Option<&str>,
    on_change: impl Fn(Control) -> M + 'a,
) -> Element<'a, M> {
    match control {
        Control::Switch(on) => switch_row(title, description, on, disabled, on_change),
        Control::TriState(state) => tri_state_row(title, description, state, disabled, on_change),
    }
}

/// `PermissionRoleToggle`: a form `Switch` with the title and description beside it, the
/// whole block under the tooltip (`.tooltipTriggerBlock`).
fn switch_row<'a, M: Clone + 'a>(
    title: &str,
    description: &str,
    on: bool,
    disabled: Option<&str>,
    on_change: impl Fn(Control) -> M + 'a,
) -> Element<'a, M> {
    let flipped = (disabled.is_none()).then(|| on_change(Control::Switch(!on)));
    let words = column![
        text(title.to_owned())
            .size(SWITCH_TEXT_SIZE)
            .line_height(Pixels(SWITCH_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM),
        container(
            text(description.to_owned())
                .size(SWITCH_TEXT_SIZE)
                .line_height(Pixels(SWITCH_LINE_HEIGHT))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        )
        .padding(Padding {
            right: SWITCH_DESCRIPTION_END,
            ..Padding::ZERO
        }),
    ]
    .spacing(SWITCH_TEXT_GAP)
    .width(Fill);
    let words: Element<'a, M> = match flipped.clone() {
        Some(message) => mouse_area(words)
            .on_press(message)
            .interaction(mouse::Interaction::Pointer)
            .into(),
        None => words.into(),
    };
    let switch = toggler(on)
        .size(20)
        .on_toggle_maybe(flipped.map(|message| move |_| message.clone()))
        .style(palette::toggler::form);
    // `FormSwitch`'s `min-height: 2.75rem` is the title and one line of description.
    let block: Element<'a, M> = container(hrow![words, switch].spacing(SWITCH_GAP).align_y(Center))
        .padding(Padding {
            top: SWITCH_ROW_PADDING,
            bottom: SWITCH_ROW_PADDING,
            ..Padding::ZERO
        })
        .width(Fill)
        .into();
    match disabled {
        Some(reason) if !reason.is_empty() => tooltip_for(block, reason, Position::Top).into(),
        _ => block,
    }
}

/// `PermissionOverwriteToggle`: the title (muted while disabled) and the description, the
/// three buttons on the right with their own tooltip.
fn tri_state_row<'a, M: Clone + 'a>(
    title: &str,
    description: &str,
    state: TriState,
    disabled: Option<&str>,
    on_change: impl Fn(Control) -> M + 'a,
) -> Element<'a, M> {
    let muted = disabled.is_some();
    let words = column![
        text(title.to_owned())
            .size(TRI_TITLE_SIZE)
            .line_height(Pixels(TRI_TITLE_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .style(move |theme: &Theme| text::Style {
                color: Some(if muted {
                    theme.colors().text_primary_muted
                } else {
                    theme.colors().text_primary
                }),
            }),
        text(description.to_owned())
            .size(TRI_DESCRIPTION_SIZE)
            .line_height(Pixels(TRI_DESCRIPTION_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    ]
    .spacing(TRI_TEXT_GAP)
    .width(Fill);
    container(
        hrow![
            words,
            tri_state::view(state, disabled, move |state| on_change(Control::TriState(
                state
            )))
        ]
        .spacing(TRI_GAP)
        .align_y(Center),
    )
    .padding(Padding {
        top: TRI_ROW_PADDING,
        bottom: TRI_ROW_PADDING,
        ..Padding::ZERO
    })
    .width(Fill)
    .into()
}

/// `.emptyState`: "No permissions found", centred.
pub fn empty<'a, M: 'a>() -> Element<'a, M> {
    container(
        text(t(NO_PERMISSIONS_FOUND))
            .size(EMPTY_SIZE)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .center_x(Fill)
    .padding(Padding {
        top: EMPTY_PADDING,
        bottom: EMPTY_PADDING,
        ..Padding::ZERO
    })
    .into()
}
