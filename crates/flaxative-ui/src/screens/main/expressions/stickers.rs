//! The stickers tab (`feat/channel/components/StickersPicker.tsx`,
//! `sticker_picker/{StickerPickerConstants.ts,StickerPickerSearchBar.tsx,
//! StickerPickerInspector.tsx}`): the search bar, the rail of guild icons, the frequently used
//! stickers and each guild's in 120 px tracks (4 per row at the default size), the
//! inspector. The sections come from `flaxative_core::selectors::sticker_picker`; a pick goes to
//! the store (`PickSticker`), which sends the sticker alone or holds it as the draft's pending
//! sticker. A section's header folds it (`UserAction::ToggleStickerSection`, not while
//! searching); the arrow keys move the selection through the stickers shown and Enter in the
//! search picks it, or the first (`usePickerGridKeyboard`, #414).

use flaxative_core::chat::expressions::{FREQUENT_STICKERS_SECTION, sticker_section_id};
use flaxative_core::selectors::{SectionIcon, StickerPickerModel, sticker_picker};
use flaxative_core::{App, Auth, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::{Endpoints, GuildSticker, Snowflake};
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{
    Column, Row, button, column, container, image, mouse_area, row, scrollable, space,
};
use iced::{Fill, Size};
use url::Url;

use super::emoji_grid::{
    Arrow, FREQUENTLY_USED, HEADER_GAP, HEADER_HEIGHT, SECTION_GAP, empty_state, header_row,
    inspector_frame, inspector_row, rail_divider, rail_view, search_field_with, step_rows,
};
use super::{Tab, grid_id};
use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;

/// `STICKER_GRID_TRACK_WIDTH`.
pub const TRACK: f32 = 120.0;
/// `STICKER_GRID_GAP`.
pub const GAP: f32 = 8.0;
/// `getFixedStickerRowHeight`: a track and the 8 px under it.
pub const ROW_HEIGHT: f32 = TRACK + 8.0;
/// The size asked of the media proxy (`getStickerURL`, as the autocomplete asks).
const IMAGE_SIZE: u16 = 320;

/// `FIND_THE_PERFECT_STICKER_DESCRIPTOR`.
pub const PLACEHOLDER: &str = msg!("Find the perfect sticker");
/// `NO_STICKERS_AVAILABLE_DESCRIPTOR`.
pub const NO_STICKERS: &str = msg!("No stickers yet");
/// `STICKERS_FROM_YOUR_COMMUNITIES_DESCRIPTOR`.
pub const NO_STICKERS_HINT: &str = msg!("Stickers added to your communities show up here.");
/// `NO_STICKERS_MATCH_YOUR_SEARCH_DESCRIPTOR`.
pub const NO_MATCH: &str = msg!("No stickers match that search");

/// `getStickerGridColumns`: as many 120 px tracks with 8 px gaps as fit, at least one.
#[must_use]
pub fn columns(width: f32) -> usize {
    if width <= 0.0 {
        return 4;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive width over 128 px tracks: a small count"
    )]
    let fit = ((width + GAP) / (TRACK + GAP)).floor() as usize;
    fit.max(1)
}

fn matches(sticker: &GuildSticker, query: &str) -> bool {
    query.is_empty()
        || sticker.name.to_lowercase().contains(query)
        || sticker.description.to_lowercase().contains(query)
        || sticker
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(query))
}

/// The sticker picker for `channel`, searched for `query` (name, description or a tag;
/// while searching there is no "Frequently used").
#[must_use]
pub fn model(app: &App, channel: Option<Snowflake>, query: &str) -> StickerPickerModel {
    let mut model = sticker_picker(app, channel);
    let query = query.trim().to_lowercase();
    if !query.is_empty() {
        // Search results never fold (`buildPickerRows` lists them without headers).
        model.frequently_used.clear();
        model.frequently_used_collapsed = false;
        for section in &mut model.sections {
            section.collapsed = false;
        }
        for section in &mut model.sections {
            section.stickers.retain(|sticker| matches(sticker, &query));
        }
        model
            .sections
            .retain(|section| !section.stickers.is_empty());
    }
    model
}

/// A section as the grid lists it.
struct Section<'m> {
    /// What it folds by (`frequently-used` or the guild's id).
    id: String,
    icon: SectionIcon,
    label: String,
    stickers: &'m [GuildSticker],
    collapsed: bool,
}

fn sections(model: &StickerPickerModel) -> Vec<Section<'_>> {
    let mut out = Vec::new();
    if !model.frequently_used.is_empty() {
        out.push(Section {
            id: FREQUENT_STICKERS_SECTION.to_owned(),
            icon: SectionIcon::FrequentlyUsed,
            label: t(FREQUENTLY_USED).to_owned(),
            stickers: &model.frequently_used,
            collapsed: model.frequently_used_collapsed,
        });
    }
    out.extend(model.sections.iter().map(|section| Section {
        id: sticker_section_id(section.guild_id),
        icon: SectionIcon::Guild(section.guild_id),
        label: section.label.clone(),
        stickers: &section.stickers,
        collapsed: section.collapsed,
    }));
    out
}

/// A row of the grid: its section and, for a row of stickers, their range.
type StickerRow = (usize, Option<(usize, usize)>);

/// The rows of the grid: `(section, start..end)` per row (`None` range for a header), and
/// each row's top, the total last.
fn layout(sections: &[Section<'_>], columns: usize) -> (Vec<StickerRow>, Vec<f32>) {
    let columns = columns.max(1);
    let mut rows = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        rows.push((index, None));
        // A folded section shows its header alone (#414).
        let mut start = if section.collapsed {
            section.stickers.len()
        } else {
            0
        };
        while start < section.stickers.len() {
            let end = (start + columns).min(section.stickers.len());
            rows.push((index, Some((start, end))));
            start = end;
        }
    }
    let mut offsets = vec![0.0];
    let mut running = 0.0;
    for (at, (_, cells)) in rows.iter().enumerate() {
        if cells.is_none() {
            running += HEADER_HEIGHT + HEADER_GAP;
        } else {
            running += ROW_HEIGHT;
            if matches!(rows.get(at + 1), Some((_, None))) {
                running += SECTION_GAP;
            }
        }
        offsets.push(running);
    }
    (rows, offsets)
}

fn visible(offsets: &[f32], top: f32, height: f32) -> std::ops::Range<usize> {
    let count = offsets.len().saturating_sub(1);
    if count == 0 || height <= 0.0 {
        return 0..0;
    }
    let row_at = |pixel: f32| {
        if pixel <= 0.0 {
            0
        } else {
            offsets[..count]
                .partition_point(|offset| *offset <= pixel)
                .saturating_sub(1)
        }
    };
    let top = top.max(0.0);
    row_at(top)..(row_at(top + height) + 1).min(count)
}

/// The rows of stickers of a layout, each `(section, start, end, index in the rows)`.
fn cell_rows(rows: &[StickerRow]) -> Vec<(usize, usize, usize, usize)> {
    rows.iter()
        .enumerate()
        .filter_map(|(index, (section, cells))| {
            cells.map(|(start, end)| (*section, start, end, index))
        })
        .collect()
}

/// The stickers tab's view state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub query: String,
    pub scroll_y: f32,
    /// The sticker under the pointer, or the one the arrow keys selected (the original's
    /// selection is its hover, `useVirtualPickerGrid`): highlighted and in the inspector.
    pub hovered: Option<Snowflake>,
    /// The offset a rail press asks the list to scroll to.
    jump: Option<f32>,
}

impl State {
    /// The scroll a rail press or an arrow key asked for, once.
    pub fn take_jump(&mut self) -> Option<f32> {
        self.jump.take()
    }
}

/// What the store has to be told after a stickers tab message.
#[derive(Clone, Debug)]
pub enum Outcome {
    /// This sticker was picked.
    Pick(Snowflake),
    /// Tell the store this (a section folded).
    Store(UserAction),
}

/// What the user did in the stickers tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Query(String),
    Scrolled(OrderedOffset),
    /// A rail entry: scroll to this section.
    Jump(usize),
    Hover(Option<Snowflake>),
    Pick(Snowflake),
    /// A section header: fold or unfold it (#414).
    ToggleSection(usize),
    /// An arrow key moves the selection (`usePickerGridKeyboard`, #414).
    Arrow(Arrow),
    /// Enter in the search field: pick the selected sticker, else the first (#414).
    Submit,
}

/// A scroll offset that can sit in an `Eq` message (whole pixels).
pub type OrderedOffset = i32;

/// Applies `message` (the grid `viewport` sized as drawn); what the store has to hear, if
/// anything.
pub fn update(
    state: &mut State,
    message: Message,
    app: &App,
    channel: Snowflake,
    viewport: Size,
) -> Option<Outcome> {
    let width = viewport.width;
    match message {
        Message::Query(query) => {
            state.query = query;
            state.scroll_y = 0.0;
            state.hovered = None;
        }
        #[expect(clippy::cast_precision_loss, reason = "whole pixels")]
        Message::Scrolled(y) => state.scroll_y = y as f32,
        Message::Hover(hovered) => state.hovered = hovered,
        Message::Jump(section) => {
            let model = model(app, Some(channel), &state.query);
            let sections = sections(&model);
            let (rows, offsets) = layout(&sections, columns(width));
            if let Some(at) = rows.iter().position(|(index, _)| *index == section) {
                state.jump = Some(offsets[at] + super::LIST_PADDING_TOP);
            }
        }
        Message::Pick(sticker) => return Some(Outcome::Pick(sticker)),
        Message::ToggleSection(index) => {
            if !state.query.trim().is_empty() {
                return None;
            }
            let model = model(app, Some(channel), &state.query);
            let sections = sections(&model);
            let section = sections.get(index)?;
            state.hovered = None;
            return Some(Outcome::Store(UserAction::ToggleStickerSection(
                section.id.clone(),
            )));
        }
        Message::Arrow(arrow) => {
            let model = model(app, Some(channel), &state.query);
            let sections = sections(&model);
            let (rows, offsets) = layout(&sections, columns(width));
            let cells = cell_rows(&rows);
            let from = state.hovered.and_then(|id| position(&sections, id));
            let ((section, item), row) = step_rows(&cells, from, arrow)?;
            state.hovered = Some(sections[section].stickers[item].id);
            // Scrolled into view (`onSelectionChange(…, shouldScroll)`).
            let top = offsets[row] + super::LIST_PADDING_TOP;
            let bottom = offsets[row + 1] + super::LIST_PADDING_TOP;
            if top < state.scroll_y {
                state.scroll_y = top;
                state.jump = Some(top);
            } else if bottom > state.scroll_y + viewport.height {
                let y = (bottom - viewport.height).max(0.0);
                state.scroll_y = y;
                state.jump = Some(y);
            }
        }
        Message::Submit => {
            let model = model(app, Some(channel), &state.query);
            let sections = sections(&model);
            let picked = state
                .hovered
                .filter(|id| position(&sections, *id).is_some())
                .or_else(|| {
                    let (rows, _) = layout(&sections, columns(width));
                    step_rows(&cell_rows(&rows), None, Arrow::Right)
                        .map(|((section, item), _)| sections[section].stickers[item].id)
                })?;
            return Some(Outcome::Pick(picked));
        }
    }
    None
}

/// Where the sticker `id` is shown: `(section, index)`, in an unfolded section.
fn position(sections: &[Section<'_>], id: Snowflake) -> Option<(usize, usize)> {
    sections.iter().enumerate().find_map(|(index, section)| {
        if section.collapsed {
            return None;
        }
        section
            .stickers
            .iter()
            .position(|sticker| sticker.id == id)
            .map(|item| (index, item))
    })
}

fn sticker_url(endpoints: &Endpoints, sticker: &GuildSticker) -> Option<Url> {
    flaxative_core::media_urls::sticker(endpoints, sticker.id, sticker.animated, IMAGE_SIZE)
}

/// The images of the stickers in view and of the hovered one.
#[must_use]
pub fn wanted(
    model: &StickerPickerModel,
    state: &State,
    endpoints: &Endpoints,
    viewport: Size,
) -> Vec<Url> {
    let sections = sections(model);
    let (rows, offsets) = layout(&sections, columns(viewport.width));
    let mut urls = Vec::new();
    for (section, cells) in &rows[visible(
        &offsets,
        state.scroll_y - super::LIST_PADDING_TOP,
        viewport.height,
    )] {
        if let Some((start, end)) = cells {
            for sticker in &sections[*section].stickers[*start..*end] {
                urls.extend(sticker_url(endpoints, sticker));
            }
        }
    }
    urls
}

/// The search bar (`StickerPickerSearchBar.tsx`).
pub fn search_bar(state: &State) -> Element<'_, Message> {
    search_field_with(
        t(PLACEHOLDER),
        &state.query,
        Message::Query,
        Some(Message::Submit),
    )
}

/// The stickers tab under the header.
pub fn view<'a>(
    app: &'a App,
    model: StickerPickerModel,
    state: &'a State,
    media: &'a media::State,
    viewport: Size,
) -> Element<'a, Message> {
    let endpoints = match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => Some(endpoints),
        _ => None,
    };
    let sections = sections(&model);
    let entries = sections
        .iter()
        .enumerate()
        .filter(|(_, section)| matches!(section.icon, SectionIcon::Guild(_)))
        .map(|(index, section)| (index, section.icon, section.label.clone()))
        .collect();
    let rail = rail_view(app, entries, media, Message::Jump);
    if sections.is_empty() {
        let empty = if state.query.trim().is_empty() {
            empty_state(t(NO_STICKERS), Some(t(NO_STICKERS_HINT)))
        } else {
            empty_state(t(NO_MATCH), None)
        };
        return row![
            rail,
            rail_divider(),
            container(empty).width(Fill).height(Fill)
        ]
        .into();
    }
    let columns = columns(viewport.width);
    #[expect(clippy::cast_precision_loss, reason = "a handful of columns")]
    let track = ((viewport.width - GAP * (columns as f32 - 1.0)) / columns as f32).min(TRACK);
    let (rows, offsets) = layout(&sections, columns);
    let range = visible(
        &offsets,
        state.scroll_y - super::LIST_PADDING_TOP,
        viewport.height,
    );
    let mut list = Column::new().width(Fill);
    list = list.push(space().height(super::LIST_PADDING_TOP + offsets[range.start]));
    let mut hovered: Option<(&GuildSticker, &str)> = None;
    for section in &sections {
        if let Some(sticker) = section
            .stickers
            .iter()
            .find(|sticker| Some(sticker.id) == state.hovered)
        {
            hovered = Some((sticker, &section.label));
        }
    }
    let searching = !state.query.trim().is_empty();
    for (section, cells) in &rows[range.clone()] {
        let section_model = &sections[*section];
        match cells {
            None => {
                list = list.push(header_row(
                    app,
                    section_model.icon,
                    &section_model.label,
                    media,
                    (!searching)
                        .then_some((section_model.collapsed, Message::ToggleSection(*section))),
                ));
            }
            Some((start, end)) => {
                let mut line = Row::new().spacing(GAP).height(ROW_HEIGHT);
                for sticker in &section_model.stickers[*start..*end] {
                    let handle = endpoints
                        .and_then(|endpoints| sticker_url(endpoints, sticker))
                        .and_then(|url| media.images.get(&url).cloned());
                    let picture: Element<'a, Message> = match handle {
                        Some(handle) => image(handle).width(track).height(track).into(),
                        None => space().width(track).height(track).into(),
                    };
                    let is_hovered = state.hovered == Some(sticker.id);
                    let cell = button(picture)
                        .width(track)
                        .height(track)
                        .padding(0)
                        .on_press(Message::Pick(sticker.id))
                        .style(move |theme: &Theme, status| iced::widget::button::Style {
                            background: (is_hovered
                                || matches!(
                                    status,
                                    iced::widget::button::Status::Hovered
                                        | iced::widget::button::Status::Pressed
                                ))
                            .then(|| theme.colors().background_modifier_selected.into()),
                            border: iced::border::rounded(8.0),
                            ..iced::widget::button::Style::default()
                        });
                    line = line.push(mouse_area(cell).on_enter(Message::Hover(Some(sticker.id))));
                }
                list = list.push(line);
            }
        }
    }
    let after = offsets.last().copied().unwrap_or(0.0) - offsets[range.end];
    list = list.push(space().height(after.max(0.0)));
    let grid = container(
        scrollable(container(list).padding([0.0, super::LIST_PADDING_X]))
            .id(grid_id(Tab::Stickers))
            .direction(Direction::Vertical(
                Scrollbar::new().width(4.0).scroller_width(4.0).margin(2.0),
            ))
            .on_scroll(|viewport| {
                #[expect(clippy::cast_possible_truncation, reason = "whole pixels")]
                Message::Scrolled(viewport.absolute_offset().y.round() as i32)
            })
            .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_tertiary.into()),
        ..container::Style::default()
    });
    let inspector_content: Element<'a, Message> = match hovered {
        Some((sticker, label)) => {
            let handle = endpoints
                .and_then(|endpoints| sticker_url(endpoints, sticker))
                .and_then(|url| media.images.get(&url).cloned());
            let picture: Element<'a, Message> = match handle {
                Some(handle) => image(handle).width(32.0).height(32.0).into(),
                None => space().width(32.0).height(32.0).into(),
            };
            inspector_row(picture, sticker.name.clone(), Some(label.to_owned()))
        }
        None => space().into(),
    };
    row![
        rail,
        rail_divider(),
        column![grid, inspector_frame(inspector_content)].width(Fill),
    ]
    .into()
}
