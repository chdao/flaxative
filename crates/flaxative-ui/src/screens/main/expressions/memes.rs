//! The saved media tab (`feat/channel/components/pickers/memes/{MemesPickerView,MemesGrid,
//! MemesPickerHeader,MediaFormat}.tsx`, `MemesPicker.module.css`,
//! `pickers/shared/ComputeColumns.ts`): the search field and the filter pills in the header,
//! the user's saved media in a masonry of 200 px lanes with 8 px gaps. The list and its order
//! (most used first) come from `flaxative_core::selectors::meme_picker`; a pick goes to the
//! store (`PickMeme`).
//!
//! Pictures show their image; a video or an audio file shows its kind's icon on the tile
//! (the original plays video previews; in-client playback is Text chat 67).

use flaxative_core::App;
use flaxative_core::selectors::meme_picker;
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use fluxer_proto::models::FavoriteMeme;
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{Column, Row, button, column, container, image, scrollable, space, svg, text};
use iced::{Center, Fill, Pixels, Size};
use url::Url;

use super::emoji_grid::{empty_state, search_field};
use super::{Tab, grid_id};
use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};

/// `computeMasonryColumns`: 200 px lanes.
pub const LANE: f32 = 200.0;
/// `tileSpacing`.
pub const GAP: f32 = 8.0;
/// At most this many lanes.
pub const MAX_COLUMNS: usize = 8;

/// `SEARCH_SAVED_MEDIA_DESCRIPTOR`.
pub const PLACEHOLDER: &str = msg!("Search saved media");
/// `NO_SAVED_MEDIA_DESCRIPTOR` and its hint.
pub const NO_MEDIA: &str = msg!("No saved media");
pub const NO_MEDIA_HINT: &str = msg!("Save some media from messages to get started!");
/// `NO_RESULTS_DESCRIPTOR` and its hint.
pub const NO_RESULTS: &str = msg!("No results");
pub const NO_RESULTS_HINT: &str = msg!("Try a different search term or filter");

/// A filter pill (`ContentType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Filter {
    #[default]
    All,
    Image,
    Video,
    Audio,
    Gif,
}

impl Filter {
    pub const ALL: [Self; 5] = [Self::All, Self::Image, Self::Video, Self::Audio, Self::Gif];

    #[must_use]
    pub fn label(self) -> &'static str {
        t(match self {
            Self::All => msg!("All"),
            Self::Image => msg!("Images"),
            Self::Video => msg!("Videos"),
            Self::Audio => msg!("Audio"),
            Self::Gif => msg!("GIFs"),
        })
    }

    const fn icon(self) -> Option<IconName> {
        match self {
            Self::All => None,
            Self::Image => Some(IconName::ImageFill),
            Self::Video => Some(IconName::VideoCamera),
            Self::Audio => Some(IconName::MusicNote),
            Self::Gif => Some(IconName::Gif),
        }
    }

    /// `filterMemesByContentType`.
    #[must_use]
    pub fn admits(self, meme: &FavoriteMeme) -> bool {
        let kind = meme.content_type.to_lowercase();
        match self {
            Self::All => true,
            Self::Image => kind.starts_with("image/") && !kind.contains("gif") && !meme.is_gifv,
            Self::Video => kind.starts_with("video/") && !meme.is_gifv,
            Self::Audio => kind.starts_with("audio/"),
            Self::Gif => kind.contains("gif") || meme.is_gifv,
        }
    }
}

/// `computeMasonryColumns(width, 8)`: 1 to 8 lanes of 200 px.
#[must_use]
pub fn columns(width: f32) -> usize {
    if width <= 0.0 {
        return 1;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive width over 208 px lanes: a small count"
    )]
    let fit = ((width + GAP) / (LANE + GAP)).floor() as usize;
    fit.clamp(1, MAX_COLUMNS)
}

/// The saved media to show: the store's order, the filter, then the search (name, alt
/// text, file name or a tag contains it).
#[must_use]
pub fn filtered(app: &App, state: &State) -> Vec<FavoriteMeme> {
    let query = state.query.trim().to_lowercase();
    meme_picker(app)
        .memes
        .into_iter()
        .filter(|meme| state.filter.admits(meme))
        .filter(|meme| {
            query.is_empty()
                || meme.name.to_lowercase().contains(&query)
                || meme
                    .alt_text
                    .as_deref()
                    .is_some_and(|alt| alt.to_lowercase().contains(&query))
                || meme.filename.to_lowercase().contains(&query)
                || meme
                    .tags
                    .iter()
                    .any(|tag| tag.to_lowercase().contains(&query))
        })
        .collect()
}

/// A tile of the masonry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    /// Into the list it was laid out from.
    pub index: usize,
    pub lane: usize,
    pub y: f32,
    pub height: f32,
}

/// Each meme into the shortest lane, as tall as its aspect at the lane's width (200 × 200
/// when its size is unknown).
#[must_use]
pub fn masonry(memes: &[FavoriteMeme], width: f32) -> (Vec<Tile>, f32) {
    let lanes = columns(width);
    #[expect(clippy::cast_precision_loss, reason = "at most 8 lanes")]
    let lane_width = ((width - GAP * (lanes as f32 - 1.0)) / lanes as f32).max(1.0);
    let mut heights = vec![0.0_f32; lanes];
    let mut tiles = Vec::with_capacity(memes.len());
    for (index, meme) in memes.iter().enumerate() {
        let (w, h) = match (meme.width, meme.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => (w, h),
            _ => (200, 200),
        };
        #[expect(clippy::cast_precision_loss, reason = "picture sizes")]
        let height = lane_width * (h as f32 / w as f32);
        let lane = heights
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(b.1))
            .map_or(0, |(lane, _)| lane);
        tiles.push(Tile {
            index,
            lane,
            y: heights[lane],
            height,
        });
        heights[lane] += height + GAP;
    }
    (tiles, heights.into_iter().fold(0.0, f32::max))
}

/// The saved media tab's view state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub query: String,
    pub filter: Filter,
    pub scroll_y: f32,
}

/// What the user did in the saved media tab.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Query(String),
    Filter(Filter),
    Scrolled(f32),
    Pick(Snowflake),
}

/// Applies `message`; the item picked, if one was.
pub fn update(state: &mut State, message: Message) -> Option<Snowflake> {
    match message {
        Message::Query(query) => {
            state.query = query;
            state.scroll_y = 0.0;
        }
        Message::Filter(filter) => {
            state.filter = filter;
            state.scroll_y = 0.0;
        }
        Message::Scrolled(y) => state.scroll_y = y,
        Message::Pick(meme) => return Some(meme),
    }
    None
}

fn picture_url(meme: &FavoriteMeme) -> Option<Url> {
    let kind = meme.content_type.to_lowercase();
    (kind.starts_with("image/") && !meme.is_gifv)
        .then(|| Url::parse(&meme.url).ok())
        .flatten()
}

/// The pictures of the tiles in view (`viewport`: the masonry's width and visible height).
#[must_use]
pub fn wanted(app: &App, state: &State, viewport: Size) -> Vec<Url> {
    let memes = filtered(app, state);
    let (tiles, _) = masonry(&memes, viewport.width);
    tiles
        .iter()
        .filter(|tile| {
            tile.y + tile.height >= state.scroll_y && tile.y <= state.scroll_y + viewport.height
        })
        .filter_map(|tile| picture_url(&memes[tile.index]))
        .collect()
}

/// The header (`MemesPickerHeader.tsx`): the search field and the filter pills.
pub fn header(state: &State) -> Element<'_, Message> {
    let mut pills = Row::new().spacing(8.0);
    for filter in Filter::ALL {
        let active = state.filter == filter;
        let mut content = Row::new().spacing(4.0).align_y(Center);
        if let Some(icon) = filter.icon() {
            content = content.push(svg(icons::svg(icon)).width(14.0).height(14.0).style(
                move |theme: &Theme, _| svg::Style {
                    color: Some(if active {
                        theme.colors().text_primary
                    } else {
                        theme.colors().text_primary_muted
                    }),
                },
            ));
        }
        content = content.push(
            text(filter.label())
                .size(12.0)
                .line_height(Pixels(20.0))
                .font(FONT_SANS_SEMIBOLD),
        );
        pills = pills.push(
            button(content)
                .padding([4.0, 8.0])
                .on_press(Message::Filter(filter))
                .style(move |theme: &Theme, status| {
                    let colors = theme.colors();
                    let hovered =
                        matches!(status, button::Status::Hovered | button::Status::Pressed);
                    button::Style {
                        background: if active {
                            Some(colors.background_modifier_selected.into())
                        } else if hovered {
                            Some(colors.background_modifier_hover.into())
                        } else {
                            None
                        },
                        text_color: if active || hovered {
                            colors.text_primary
                        } else {
                            colors.text_primary_muted
                        },
                        border: iced::border::rounded(theme.tokens().radii.md),
                        ..button::Style::default()
                    }
                }),
        );
    }
    column![
        search_field(t(PLACEHOLDER), &state.query, Message::Query),
        pills
    ]
    .spacing(12.0)
    .into()
}

/// The saved media tab under the header; `size` is the masonry's width and the tab's
/// height.
pub fn view<'a>(
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    size: Size,
) -> Element<'a, Message> {
    if app.chat.expressions.memes.is_empty() {
        return empty_state(t(NO_MEDIA), Some(t(NO_MEDIA_HINT)));
    }
    let memes = filtered(app, state);
    if memes.is_empty() {
        return empty_state(t(NO_RESULTS), Some(t(NO_RESULTS_HINT)));
    }
    let (tiles, _) = masonry(&memes, size.width);
    let lanes = columns(size.width);
    #[expect(clippy::cast_precision_loss, reason = "at most 8 lanes")]
    let lane_width = ((size.width - GAP * (lanes as f32 - 1.0)) / lanes as f32).max(1.0);
    let mut columns_view: Vec<Vec<Element<'a, Message>>> = (0..lanes).map(|_| Vec::new()).collect();
    for tile in &tiles {
        let meme = &memes[tile.index];
        let handle = picture_url(meme).and_then(|url| media.images.get(&url).cloned());
        let content: Element<'a, Message> = match handle {
            Some(handle) => image(handle)
                .width(lane_width)
                .height(tile.height)
                .content_fit(iced::ContentFit::Cover)
                .into(),
            None => {
                let kind = meme.content_type.to_lowercase();
                let icon = if kind.starts_with("audio/") {
                    IconName::MusicNote
                } else if kind.starts_with("video/") || meme.is_gifv {
                    IconName::VideoCamera
                } else {
                    IconName::ImageFill
                };
                container(svg(icons::svg(icon)).width(32.0).height(32.0).style(
                    |theme: &Theme, _| svg::Style {
                        color: Some(theme.colors().text_primary_muted),
                    },
                ))
                .center(Fill)
                .into()
            }
        };
        let tile_button = button(
            container(content)
                .width(lane_width)
                .height(tile.height)
                .clip(true)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_secondary.into()),
                    border: iced::border::rounded(8.0),
                    ..container::Style::default()
                }),
        )
        .padding(0)
        .on_press(Message::Pick(meme.id))
        .style(|_: &Theme, _| button::Style::default());
        columns_view[tile.lane].push(tile_button.into());
    }
    let mut grid = Row::new().spacing(GAP);
    for lane in columns_view {
        grid = grid.push(Column::with_children(lane).spacing(GAP).width(lane_width));
    }
    scrollable(
        container(column![space().height(super::LIST_PADDING_TOP), grid])
            .padding([0.0, super::LIST_PADDING_X]),
    )
    .id(grid_id(Tab::Media))
    .direction(Direction::Vertical(
        Scrollbar::new().width(4.0).scroller_width(4.0).margin(2.0),
    ))
    .on_scroll(|viewport| Message::Scrolled(viewport.absolute_offset().y))
    .height(Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_from_width() {
        assert_eq!(columns(0.0), 1);
        assert_eq!(columns(574.0), 2);
        assert_eq!(columns(616.0), 3);
        assert_eq!(columns(10_000.0), 8);
    }

    #[test]
    fn tile_goes_to_the_shortest_lane() {
        let meme = |w: u32, h: u32| -> FavoriteMeme {
            serde_json::from_value(serde_json::json!({
                "id": "1", "user_id": "2", "name": "m", "tags": [], "attachment_id": "3",
                "filename": "m.png", "content_type": "image/png", "size": 1,
                "width": w, "height": h, "url": "https://media.example/m.png",
            }))
            .expect("a meme")
        };
        let (tiles, height) = masonry(&[meme(100, 200), meme(100, 100), meme(100, 100)], 408.0);
        assert_eq!(tiles[0].lane, 0);
        assert_eq!(tiles[1].lane, 1);
        // Lane 1 (200 + 8) is shorter than lane 0 (400 + 8).
        assert_eq!(tiles[2].lane, 1);
        assert!((tiles[2].y - 208.0).abs() < 0.01);
        assert!((height - 416.0).abs() < 0.01);
    }
}
