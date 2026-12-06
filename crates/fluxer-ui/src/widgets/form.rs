//! The rows of a settings form, shared by the user settings (`screens::settings`) and the
//! community and channel settings (Server administration): a section with its title, a
//! labelled value, a switch row, a group of radio buttons with descriptions, the dropdown of
//! [`Choice`]s and the searchable [`select`] (the channel, role and region pickers).
//!
//! The section, the labelled value, the switch row and the dropdown are the ones the user
//! settings drew (`SettingsSection.module.css`, the web app's form `Switch`, its
//! `Combobox`), moved here unchanged; `screens::settings` re-exports them under their old
//! names.

use std::fmt;

use iced::widget::svg;
use iced::widget::{
    Column, button, column, container, pick_list, radio, row, scrollable, space, text,
    text_input as iced_input, toggler,
};
use iced::{Background, Border, Center, Color, Fill, Padding, Pixels, border};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::stateful::Stateful;

/// `.sectionTitle { font-size: 1.125rem; line-height: 1.3 }`.
const SECTION_TITLE_SIZE: f32 = 18.0;
/// `.sectionDescription { font-size: 0.875rem; line-height: 1.35 }`, also the size of a
/// panel's own text.
pub const BODY_SIZE: f32 = 14.0;
pub const BODY_LINE_HEIGHT: f32 = 19.0;
/// The radio buttons' circle (`MenuItemRadio`, the settings' radio rows).
const RADIO_SIZE: f32 = 18.0;
/// A radio's description under its label: indented past the circle and its gap.
const RADIO_DESCRIPTION_INDENT: f32 = 26.0;
/// The select's field: the form `Input`'s 40 px.
pub const SELECT_HEIGHT: f32 = 40.0;
/// The select's list: at most this high, then it scrolls (`Combobox` `maxMenuHeight`).
const SELECT_LIST_MAX_HEIGHT: f32 = 300.0;
/// A row of the select's list.
const SELECT_ROW_HEIGHT: f32 = 36.0;
/// The select's caret.
const CARET: f32 = 16.0;
/// `.input { border-radius: 0.5rem }`, the list card's too.
const RADIUS: f32 = 8.0;
/// What the select's list says when nothing matches the query (`FormCombobox`
/// `NO_RESULTS_FOUND_DESCRIPTOR`).
pub const NO_RESULTS: &str = "No results found";
/// What the select's field shows while nothing is chosen (`FormCombobox`
/// `SELECT_DESCRIPTOR`).
pub const SELECT_PLACEHOLDER: &str = "Select…";

/// A settings section (`SettingsSection.module.css`): its title, an optional description and
/// its content.
pub fn section<'a, M: 'a>(
    title: &str,
    description: Option<&str>,
    content: Option<Element<'a, M>>,
) -> Element<'a, M> {
    section_with_action(title, description, None, content)
}

/// A [`section`] with `action` at the end of its title row (`SettingsSection`'s `actions`,
/// `.sectionActions`: the slider reset of Appearance → "App zoom level").
pub fn section_with_action<'a, M: 'a>(
    title: &str,
    description: Option<&str>,
    action: Option<Element<'a, M>>,
    content: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let spacing = DARK.spacing;
    let title: Element<'a, M> = text(title.to_owned())
        .size(SECTION_TITLE_SIZE)
        .line_height(1.3)
        .font(FONT_SANS_SEMIBOLD)
        .into();
    let title = match action {
        Some(action) => row![container(title).width(Fill), action]
            .spacing(spacing.s2)
            .align_y(Center)
            .into(),
        None => title,
    };
    // `.sectionHeader { gap: var(--spacing-1) }`
    let heading = column![title]
        .push(description.map(body_text))
        .spacing(spacing.s1);
    // `.section { gap: var(--spacing-4) }`
    column![heading]
        .push(content)
        .spacing(spacing.s4)
        .width(Fill)
        .into()
}

/// A paragraph in `--text-secondary` (`.sectionDescription`).
pub fn body_text<'a, M: 'a>(content: &str) -> Element<'a, M> {
    text(content.to_owned())
        .size(BODY_SIZE)
        .line_height(Pixels(BODY_LINE_HEIGHT))
        .style(palette::text::secondary)
        .into()
}

/// A labelled value on one line: the label on the left in `--text-secondary`.
pub fn labelled<'a, M: 'a>(label: &str, value: Element<'a, M>) -> Element<'a, M> {
    row![
        text(label.to_owned())
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .width(120)
            .style(palette::text::secondary),
        value,
        space().width(Fill),
    ]
    .spacing(DARK.spacing.s3)
    .align_y(Center)
    .into()
}

/// A switch with its label on the left, like the web app's form `Switch`.
pub fn switch_row<'a, M: 'a>(
    label: &str,
    value: bool,
    on_toggle: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
    row![
        text(label.to_owned())
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .width(Fill),
        toggler(value).size(20).on_toggle(on_toggle),
    ]
    .spacing(DARK.spacing.s3)
    .align_y(Center)
    .into()
}

/// A group of radio buttons, one per `(value, label, description)`, the one equal to
/// `selected` checked; picking one sends `on_pick` with its value. A description is drawn
/// under its label in `--text-secondary`, as the settings' radio rows (the spoiler choice).
pub fn radio_group<'a, T, M>(
    options: &[(T, &str, Option<&str>)],
    selected: Option<T>,
    on_pick: impl Fn(T) -> M + Clone + 'a,
) -> Element<'a, M>
where
    T: Copy + Eq + 'a,
    M: Clone + 'a,
{
    let spacing = DARK.spacing;
    let mut group = Column::new().spacing(spacing.s3);
    for (value, label, description) in options {
        let on_pick = on_pick.clone();
        let choice = radio(*label, *value, selected, on_pick)
            .size(RADIO_SIZE)
            .spacing(spacing.s2)
            .text_size(BODY_SIZE)
            .font(FONT_SANS_MEDIUM);
        let mut item = column![choice].spacing(spacing.s1);
        if let Some(description) = description {
            item = item.push(
                container(
                    text((*description).to_owned())
                        .size(BODY_SIZE - 1.0)
                        .style(palette::text::secondary),
                )
                .padding(Padding {
                    left: RADIO_DESCRIPTION_INDENT,
                    ..Padding::ZERO
                }),
            );
        }
        group = group.push(item);
    }
    group.into()
}

/// One entry of a settings dropdown: its value, its label, and whether it can be picked
/// (the original's `ComboboxOption.isDisabled`). iced's `pick_list` cannot grey an entry
/// out, so a disabled one is listed and picking it does nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice<T> {
    pub value: T,
    pub label: String,
    pub disabled: bool,
    /// An image before the label (a voice region's flag), in a [`select`].
    pub icon: Option<svg::Handle>,
    /// More text a [`select`]'s search matches besides the label (a voice region's id).
    pub keywords: Option<String>,
}

impl<T> Choice<T> {
    /// An entry that can be picked.
    pub fn new(value: T, label: impl Into<String>) -> Self {
        Self {
            value,
            label: label.into(),
            disabled: false,
            icon: None,
            keywords: None,
        }
    }

    /// Listed, but cannot be picked when `disabled`.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// With `icon` before its label.
    #[must_use]
    pub fn icon(mut self, icon: Option<svg::Handle>) -> Self {
        self.icon = icon;
        self
    }

    /// Also found by `keywords`.
    #[must_use]
    pub fn keywords(mut self, keywords: impl Into<String>) -> Self {
        self.keywords = Some(keywords.into());
        self
    }

    /// Whether a search for `query` (lowercase, trimmed) finds it: its label or its keywords
    /// contain it.
    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || self.label.to_lowercase().contains(query)
            || self
                .keywords
                .as_deref()
                .is_some_and(|keywords| keywords.to_lowercase().contains(query))
    }
}

impl<T> fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

/// A dropdown of `choices` showing the one whose value is `selected`; picking an entry
/// sends `on_pick` with its value. Whoever takes the message ignores a disabled entry: it
/// is the store's state that says what can be picked.
pub fn dropdown<'a, T, M>(
    choices: &[Choice<T>],
    selected: &T,
    width: f32,
    on_pick: impl Fn(T) -> M + 'a,
) -> Element<'a, M>
where
    T: Clone + PartialEq + 'a,
    M: Clone + 'a,
{
    let current = choices
        .iter()
        .find(|choice| choice.value == *selected)
        .cloned();
    pick_list(choices.to_vec(), current, move |choice: Choice<T>| {
        on_pick(choice.value)
    })
    .text_size(BODY_SIZE)
    .width(width)
    .into()
}

/// The entries of `choices` whose label (or keywords) contains `query`, ignoring case and
/// the spaces around it, in their order; all of them for an empty query.
#[must_use]
pub fn filter<'c, T>(choices: &'c [Choice<T>], query: &str) -> Vec<&'c Choice<T>> {
    let query = query.trim().to_lowercase();
    choices
        .iter()
        .filter(|choice| choice.matches(&query))
        .collect()
}

/// What a [`select`] keeps between frames.
#[derive(Clone, Debug, Default)]
struct SelectState {
    query: String,
    open: bool,
}

#[derive(Clone, Debug)]
enum SelectEvent {
    Query(String),
    Open,
    Pick(usize),
    Dismiss,
}

/// A searchable dropdown (the original's `Combobox` with `isSearchable`): the field shows
/// the entry whose value is `selected`; a click opens the list under it, typing filters it
/// ([`filter`]), a click on an entry sends `on_pick` with its value and closes it; Escape or
/// a click elsewhere closes it. Disabled entries are listed, greyed, and cannot be picked.
pub fn select<'a, T, M>(
    choices: &[Choice<T>],
    selected: Option<&T>,
    on_pick: impl Fn(T) -> M + 'a,
) -> Element<'a, M>
where
    T: Clone + PartialEq + 'a,
    M: 'a,
{
    let choices: Vec<Choice<T>> = choices.to_vec();
    let chosen = selected
        .and_then(|selected| choices.iter().find(|choice| choice.value == *selected))
        .map(|choice| (choice.label.clone(), choice.icon.clone()));
    let (current, current_icon) = chosen.unzip();
    let current_icon = current_icon.flatten();
    let listed = choices.clone();
    Stateful::owned(
        SelectState::default,
        move |state: &SelectState| select_field(state, current.as_deref(), current_icon.clone()),
        move |state: &mut SelectState, event: SelectEvent| match event {
            SelectEvent::Query(query) => {
                state.query = query;
                state.open = true;
                None
            }
            SelectEvent::Open => {
                state.open = true;
                None
            }
            SelectEvent::Dismiss => {
                state.open = false;
                state.query.clear();
                None
            }
            SelectEvent::Pick(index) => {
                let choice = choices.get(index).filter(|choice| !choice.disabled)?;
                state.open = false;
                state.query.clear();
                Some(on_pick(choice.value.clone()))
            }
        },
    )
    .overlay(move |state: &SelectState, anchor| {
        state
            .open
            .then(|| select_list(&listed, &state.query, anchor.width))
    })
    .on_press(SelectEvent::Open)
    .on_press_outside(SelectEvent::Dismiss)
    .dismiss(SelectEvent::Dismiss)
    .into()
}

/// The select's field: the query box, with the chosen entry as its placeholder (in
/// `--text-primary` while the list is closed) or [`SELECT_PLACEHOLDER`] when there is
/// none, and the caret.
fn select_field<'x>(
    state: &SelectState,
    current: Option<&str>,
    icon: Option<svg::Handle>,
) -> Element<'x, SelectEvent> {
    // The chosen entry reads as a value while the list is closed; "Select…" as a placeholder.
    let open = state.open;
    let muted = open || current.is_none();
    let input = iced_input(current.unwrap_or(SELECT_PLACEHOLDER), &state.query)
        .on_input(SelectEvent::Query)
        .size(BODY_SIZE)
        .line_height(Pixels(20.0))
        .padding([10, 12])
        .width(Fill)
        .style(move |theme: &Theme, _status| {
            let colors = theme.colors();
            iced_input::Style {
                background: Background::Color(Color::TRANSPARENT),
                border: Border::default(),
                icon: colors.text_tertiary,
                placeholder: if muted {
                    colors.text_tertiary_muted
                } else {
                    colors.text_primary
                },
                value: colors.text_primary,
                selection: colors.text_selection,
            }
        });
    let caret = iced::widget::svg(icons::svg(IconName::CaretDown))
        .width(CARET)
        .height(CARET)
        .style(palette::svg::icon_muted);
    // The chosen entry's image, before its label while the list is closed (`renderValue`).
    let icon = icon.filter(|_| !open).map(|icon| {
        container(choice_icon(icon)).padding(Padding {
            left: 12.0,
            ..Padding::ZERO
        })
    });
    container(
        row![]
            .push(icon)
            .push(input)
            .push(caret)
            .align_y(Center)
            .padding(Padding {
                right: 12.0,
                ..Padding::ZERO
            }),
    )
    .height(SELECT_HEIGHT)
    .width(Fill)
    .style(move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_tertiary.into()),
            border: border::rounded(RADIUS).width(1).color(if open {
                colors.background_modifier_accent_focus
            } else {
                colors.background_modifier_accent
            }),
            ..container::Style::default()
        }
    })
    .into()
}

/// `.regionOption { gap: 0.5rem }`, `.regionEmoji { 1.25rem }` (`RtcRegionSelect.module.css`).
const CHOICE_ICON_GAP: f32 = 8.0;
const CHOICE_ICON: f32 = 20.0;

/// An entry's image.
fn choice_icon<'x>(icon: svg::Handle) -> Element<'x, SelectEvent> {
    iced::widget::svg(icon)
        .width(CHOICE_ICON)
        .height(CHOICE_ICON)
        .into()
}

/// The select's open list: the entries matching `query`, `width` wide.
fn select_list<'a, T: 'a>(
    choices: &[Choice<T>],
    query: &str,
    width: f32,
) -> Element<'a, SelectEvent> {
    let query = query.trim().to_lowercase();
    let mut rows = Column::new().spacing(2).padding(4);
    let mut any = false;
    for (index, choice) in choices.iter().enumerate() {
        if !choice.matches(&query) {
            continue;
        }
        any = true;
        let disabled = choice.disabled;
        let label = text(choice.label.clone())
            .size(BODY_SIZE)
            .line_height(Pixels(20.0))
            .width(Fill);
        let mut entry = button(
            row![]
                .push(choice.icon.clone().map(choice_icon))
                .push(label)
                .spacing(CHOICE_ICON_GAP)
                .align_y(Center),
        )
        .width(Fill)
        .height(SELECT_ROW_HEIGHT)
        .padding([8, 8])
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            button::Style {
                background: match status {
                    button::Status::Hovered | button::Status::Pressed => {
                        Some(colors.background_modifier_hover.into())
                    }
                    _ => None,
                },
                text_color: if disabled {
                    colors.text_tertiary_muted
                } else {
                    colors.text_primary
                },
                border: border::rounded(4),
                ..button::Style::default()
            }
        });
        if !disabled {
            entry = entry.on_press(SelectEvent::Pick(index));
        }
        rows = rows.push(entry);
    }
    if !any {
        rows = rows.push(
            container(
                text(NO_RESULTS)
                    .size(BODY_SIZE)
                    .style(palette::text::secondary),
            )
            .padding([8, 8]),
        );
    }
    container(scrollable(rows).height(iced::Shrink))
        .width(width)
        .max_height(SELECT_LIST_MAX_HEIGHT)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                border: border::rounded(RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}
