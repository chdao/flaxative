//! The "Flag" choice of the cosmetics picker (flag banners, #1528): in "Edit community
//! profile" and Settings → Profile's "Name style", between the "Your banner" card (or the
//! sample rows) and the banner tiles.
//!
//! ```text
//! Flag
//! [🇨🇦 Canada                    ] [Change…] [Remove flag]      or  [Choose a flag…]
//! Forked doesn't show flag banners. Members here see the banner below instead.
//! [ Search countries and regions                                        ]
//! | 🇦🇫 Afghanistan                                              AF |   a virtualised list:
//! | 🇦🇽 Åland Islands                                            AX |   only the rows in view
//! ```
//!
//! The member wears one of a flag, their own banner, or neither (the banner tiles keep their
//! "shown here when the first choice isn't" meaning): picking a flag turns "Wear it here" off,
//! turning it on drops the flag ([`super::cosmetics_picker`]). The list is the bundled English
//! names (`widgets::flag_banner::art::COUNTRIES`: the 249 countries and territories, `EU`,
//! `UN`, Quebec and Maryland, alphabetical by name), searched by name, other name or code; each
//! row shows the flag's bundled art (`art::art_for`; nothing is requested). Shown only on a
//! server with flag banners (`App::flag_banners_shown`).

use std::ops::Range;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::FlagCode;
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, column, container, row, scrollable, space, svg, text};
use iced::{Center, Fill, Pixels};

use super::cosmetics_picker::{Context, Message};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::palette;
use crate::widgets::button as buttons;
use crate::widgets::flag_banner::art::{self, Country};

/// The section's title and its buttons (new strings, flag banners).
pub const FLAG: &str = msg!("Flag");
pub const CHOOSE_FLAG: &str = msg!("Choose a flag…");
pub const CHANGE_FLAG: &str = msg!("Change…");
pub const REMOVE_FLAG: &str = msg!("Remove flag");
pub const DONE: &str = msg!("Done");
pub const SEARCH_PLACEHOLDER: &str = msg!("Search countries and regions");
pub const NO_MATCH: &str = msg!("No country or region matches.");
/// What the Profile card says under the choice: it goes with "Use in all my communities".
pub const PROFILE_HINT: &str = msg!("Your flag shows where communities show flag banners.");
/// A save refused for its flag (`MISSING_PERMISSIONS`: flag banners off for the user), and
/// the button that saves the rest.
pub const FLAG_REFUSED: &str =
    msg!("Flags aren't available on your account right now, so this wasn't saved.");
pub const SAVE_WITHOUT_FLAG: &str = msg!("Save without the flag");

/// "{Community} doesn't show flag banners. …" (as the personal card's line, spec §8.1), in
/// the interface language.
#[must_use]
pub fn hidden_line(community: &str) -> String {
    tf!(
        "{community} doesn't show flag banners. Members here see the banner below instead.",
        community = community
    )
}

/// A row of the list.
pub const ROW_HEIGHT: f32 = 32.0;
/// The list's height: seven and a half rows, so it reads as scrollable.
pub const LIST_HEIGHT: f32 = 7.5 * ROW_HEIGHT;
/// The flag art's box beside a name (the 4:3 flag 24×18 inside it).
pub const ART_SIZE: f32 = 24.0;
/// How many rows beyond the list's view are drawn.
const ANTICIPATE_ROWS: usize = 4;
const NAME_SIZE: f32 = 14.0;
const NAME_LINE: f32 = 20.0;
const CODE_SIZE: f32 = 12.0;

/// The open country list: its search and its scroll position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListState {
    pub query: String,
    /// How far the list is scrolled, in whole pixels.
    pub offset: u32,
    /// How many searches the list has had: each starts a new scrollable ([`list`]).
    pub generation: u32,
}

/// The rows of a list of `count` rows scrolled `offset` down to draw: those in view and
/// [`ANTICIPATE_ROWS`] on each side.
#[must_use]
pub fn visible_rows(count: usize, offset: f32) -> Range<usize> {
    let offset = if offset.is_finite() {
        offset.max(0.0)
    } else {
        0.0
    };
    // Rows are a whole number of pixels high; a list holds at most a few hundred.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let first = (offset / ROW_HEIGHT).floor() as usize;
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let shown = (LIST_HEIGHT / ROW_HEIGHT).ceil() as usize + 1;
    let start = first.saturating_sub(ANTICIPATE_ROWS).min(count);
    let end = (first + shown + ANTICIPATE_ROWS).min(count);
    start..end
}

/// `list`'s scroll offset in pixels.
fn offset_of(list: &ListState) -> f32 {
    // A list a few hundred rows long: far within f32's exact integers.
    #[expect(clippy::cast_precision_loss, reason = "a few thousand pixels")]
    let offset = list.offset as f32;
    offset
}

/// The bundled art of `code` as a small picture (its 4:3 drawn in the row's art box), or an
/// empty box of the same size for a code without art. Nothing is requested.
fn art_view<'a>(code: &FlagCode) -> Element<'a, Message> {
    match art::art_for(code) {
        Some(source) => container(
            svg(svg::Handle::from_memory(source))
                .width(ART_SIZE)
                .height(ART_SIZE * 3.0 / 4.0),
        )
        .height(ART_SIZE)
        .align_y(Center)
        .into(),
        None => space().width(ART_SIZE).height(ART_SIZE).into(),
    }
}

/// The name of `code` in the list, or the code itself.
#[must_use]
pub fn display_name(code: &FlagCode) -> String {
    art::name_of(code).map_or_else(|| code.as_str().to_owned(), str::to_owned)
}

fn title<'a>() -> Element<'a, Message> {
    text(t(FLAG))
        .size(14.0)
        .line_height(Pixels(20.0))
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        })
        .into()
}

fn line<'a>(content: String) -> Element<'a, Message> {
    text(content)
        .size(12.0)
        .line_height(Pixels(16.0))
        .style(palette::text::muted)
        .into()
}

/// One row of the list: the flag, its name and its code; bordered when chosen.
fn list_row<'a>(country: &Country, chosen: bool) -> Element<'a, Message> {
    let content = row![
        art_view(&country.code),
        container(
            text(country.name)
                .size(NAME_SIZE)
                .line_height(Pixels(NAME_LINE))
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
        )
        .width(Fill)
        .clip(true),
        text(country.code.as_str().to_owned())
            .size(CODE_SIZE)
            .style(palette::text::muted),
    ]
    .spacing(8.0)
    .align_y(Center);
    let code = country.code;
    button(content)
        .width(Fill)
        .height(ROW_HEIGHT)
        .padding([4.0, 8.0])
        .style(move |theme: &Theme, status: button::Status| {
            let colors = theme.colors();
            let background = match status {
                button::Status::Hovered | button::Status::Pressed => {
                    Some(colors.background_modifier_hover.into())
                }
                _ if chosen => Some(colors.background_modifier_selected.into()),
                _ => None,
            };
            button::Style {
                background,
                text_color: colors.text_primary,
                border: iced::border::rounded(4.0),
                ..button::Style::default()
            }
        })
        .on_press(Message::FlagPick(code))
        .into()
}

/// The searchable, virtualised country and region list.
fn list<'a>(state: &ListState, chosen: Option<FlagCode>) -> Element<'a, Message> {
    let search = crate::widgets::text_input::input(t(SEARCH_PLACEHOLDER), &state.query)
        .on_input(Message::FlagQuery)
        .width(Fill);
    let matches = art::search(&state.query);
    let body: Element<'a, Message> = if matches.is_empty() {
        container(line(t(NO_MATCH).to_owned()))
            .height(ROW_HEIGHT)
            .align_y(Center)
            .into()
    } else {
        let range = visible_rows(matches.len(), offset_of(state));
        // Spacers stand for the rows not drawn, so the scroll bar is the whole list's.
        #[expect(clippy::cast_precision_loss, reason = "a few hundred rows")]
        let (above, below) = (
            range.start as f32 * ROW_HEIGHT,
            (matches.len() - range.end) as f32 * ROW_HEIGHT,
        );
        let rows = matches[range.clone()]
            .iter()
            .map(|country| list_row(country, chosen == Some(country.code)));
        let column = Column::new()
            .push(space().height(above))
            .extend(rows)
            .push(space().height(below));
        let list: Element<'a, Message> = scrollable(column)
            .height(LIST_HEIGHT)
            .on_scroll(|viewport| Message::FlagScrolled(viewport.absolute_offset().y))
            .into();
        // Each search is a new scrollable, at its top as the rows drawn are (its old offset
        // would show an empty window): every other search wraps it once more, so the widget
        // tree at its place changes kind and iced starts its state afresh.
        // (A column has a tree of its own; a container shares its content's.)
        if state.generation.is_multiple_of(2) {
            list
        } else {
            Column::new().push(list).into()
        }
    };
    column![search, body].spacing(6.0).into()
}

/// The "Flag" section of the picker, or `None` without the capability.
#[must_use]
pub fn section<'a>(cx: Context<'_>) -> Option<Element<'a, Message>> {
    if !cx.app.flag_banners_shown() {
        return None;
    }
    let chosen = super::cosmetics_picker::shown_flag(cx.app, cx.state, cx.guild);
    let open = cx.state.flag_list.as_ref();
    let mut current = row![].spacing(8.0).align_y(Center);
    match chosen {
        Some(code) => {
            current = current
                .push(art_view(&code))
                .push(
                    text(display_name(&code))
                        .size(NAME_SIZE)
                        .line_height(Pixels(NAME_LINE))
                        .font(FONT_SANS_MEDIUM),
                )
                .push(space().width(Fill));
            if open.is_none() {
                current = current.push(
                    buttons::secondary(t(CHANGE_FLAG))
                        .width(iced::Length::Shrink)
                        .on_press(Message::FlagOpen),
                );
            }
            current = current.push(
                buttons::secondary(t(REMOVE_FLAG))
                    .width(iced::Length::Shrink)
                    .on_press(Message::FlagClear),
            );
        }
        None if open.is_none() => {
            current = current.push(
                buttons::secondary(t(CHOOSE_FLAG))
                    .width(iced::Length::Shrink)
                    .on_press(Message::FlagOpen),
            );
        }
        None => {}
    }
    if open.is_some() {
        if chosen.is_none() {
            current = current.push(space().width(Fill));
        }
        current = current.push(
            buttons::secondary(t(DONE))
                .width(iced::Length::Shrink)
                .on_press(Message::FlagClose),
        );
    }
    let mut column = Column::new().spacing(6.0).push(title()).push(current);
    match cx.guild {
        Some(guild) if super::cosmetics_picker::flags_hidden(cx.app, guild) => {
            let name = cx
                .app
                .guilds
                .by_id
                .get(&guild)
                .map_or_else(String::new, |record| record.guild.name.clone());
            column = column.push(line(hidden_line(&name)));
        }
        Some(_) => {}
        None => column = column.push(line(t(PROFILE_HINT).to_owned())),
    }
    // A save refused for its flag: say so, and offer to save the rest.
    if cx.app.cosmetics.picker.flag_refused && cx.state.sent.is_some() {
        column = column.push(
            row![
                text(t(FLAG_REFUSED))
                    .size(12.0)
                    .line_height(Pixels(16.0))
                    .style(palette::text::danger)
                    .width(Fill),
                buttons::secondary(t(SAVE_WITHOUT_FLAG))
                    .width(iced::Length::Shrink)
                    .on_press(Message::SaveWithoutFlag),
            ]
            .spacing(8.0)
            .align_y(Center),
        );
    }
    if let Some(state) = open {
        column = column.push(list(state, chosen));
    }
    Some(column.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_rows_near_the_view_are_drawn() {
        let range = visible_rows(253, 0.0);
        assert_eq!(range.start, 0);
        assert!(range.len() <= 9 + 2 * ANTICIPATE_ROWS, "{range:?}");
        let range = visible_rows(253, 100.0 * ROW_HEIGHT);
        assert_eq!(range.start, 100 - ANTICIPATE_ROWS);
        assert_eq!(visible_rows(3, 1e6), 3..3);
        assert_eq!(visible_rows(253, f32::NAN).start, 0);
    }

    #[test]
    fn the_hidden_line_names_the_community() {
        assert_eq!(
            hidden_line("Forked"),
            "Forked doesn't show flag banners. Members here see the banner below instead."
        );
    }
}
