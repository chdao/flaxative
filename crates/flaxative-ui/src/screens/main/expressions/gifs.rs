//! The GIFs tab (`feat/channel/components/pickers/gif/{GifPickerView,GifPickerHeader,
//! GifPickerGrid,GifPickerGridData,GifPickerGridItem}.tsx`, `GifPicker.module.css`,
//! `pickers/shared/ComputeColumns.ts`).
//!
//! - The default view: the "Favorites" and "Trending GIFs" tiles, then the featured
//!   categories (each a tile with its top GIF behind its name); a search typed in its field
//!   ("Search {provider}") shows the results, with the provider's suggestions above them.
//! - The trending, favourites and category views: a back button and the view's title in
//!   the header, the GIFs under it.
//! - The GIFs in a masonry of 200 px lanes ([`columns`]: `floor((w + 8) / 208)` in 2..=8,
//!   8 px gaps), each GIF into the shortest lane ([`masonry`]); the tiny animated WebP of
//!   each tile in view plays ([`preview`]); hovering a GIF shows its star, which adds it to
//!   the favourites or takes it out.
//! - A search that has waited 800 ms for its answer shows the skeleton grid.
//!
//! Everything the picker shows comes from `flaxative_core::selectors::gif_picker`: the store
//! owns the search text, its debounces, the views' fetches and the favourites. This module
//! keeps the scroll and the hovered tile, and says what to tell the store.

use flaxative_core::App;
use flaxative_core::UserAction;
use flaxative_core::chat::{GifRef, GifView};
use flaxative_core::selectors::GifPickerModel;
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::Gif;
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{
    Column, Row, Space, button, column, container, image, mouse_area, row, scrollable, space,
    stack, svg, text,
};
use iced::{Center, Color, Fill, Pixels, Size};
use url::Url;

use super::emoji_grid::search_field;
use super::{LIST_PADDING_TOP, LIST_PADDING_X, SEARCH_HEIGHT, Tab, grid_id};
use crate::Element;
use crate::screens::main::media;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, ThemeId, palette};

/// `computeMasonryColumns`: 200 px lanes.
pub const LANE: f32 = 200.0;
/// `tileSpacing`.
pub const GAP: f32 = 8.0;
/// `{minColumns: 2}`.
pub const MIN_COLUMNS: usize = 2;
/// At most this many lanes.
pub const MAX_COLUMNS: usize = 8;
/// `CATEGORY_TILE_WIDTH` × `CATEGORY_TILE_HEIGHT`: a category tile's aspect.
pub const CATEGORY_TILE: (u32, u32) = (200, 96);
/// `DEFAULT_GIF_SIZE`: the size of a tile whose GIF's size is unknown.
pub const DEFAULT_GIF_SIZE: u32 = 200;
/// The suggestions row above the results (`suggestionsHeight`).
pub const SUGGESTIONS_HEIGHT: f32 = 60.0;
/// `.gridItem { border-radius: 0.375rem }`.
const TILE_RADIUS: f32 = 6.0;
/// `.hoverActionButtons { top: 0.5rem; inset-inline-end: 0.5rem }`.
const STAR_INSET: f32 = 8.0;
/// The star's icon (`remFromPx(18)`).
const STAR_ICON: f32 = 18.0;
/// `--gif-picker-category-overlay-bg`: black at 68 % over a category's preview, white at
/// 56 % in the light theme (`GifPicker.module.css:10,434`), where the title is dark.
fn category_overlay(theme: &Theme) -> Color {
    if theme.id() == ThemeId::Light {
        palette::light_scrim(0.56)
    } else {
        palette::scrim(0.68)
    }
}
/// `--gif-picker-gif-overlay-bg`: black at 18 % over a GIF, white at 16 % in the light theme
/// (`GifPicker.module.css:12,436`).
fn gif_overlay(theme: &Theme) -> Color {
    if theme.id() == ThemeId::Light {
        palette::light_scrim(0.16)
    } else {
        palette::scrim(0.18)
    }
}
/// `.gridItem`: a tile's background, `--background-secondary` with a transparent border
/// (`GifPicker.module.css:167-175`); in the light theme 10 % of it over
/// `--background-primary`, bordered in 60 % `--background-modifier-accent` (`:444-447`).
fn grid_item(theme: &Theme) -> container::Style {
    let colors = theme.colors();
    if theme.id() == ThemeId::Light {
        container::Style {
            background: Some(
                palette::mix(colors.background_primary, colors.background_secondary, 10.0).into(),
            ),
            border: iced::border::rounded(TILE_RADIUS)
                .width(1)
                .color(colors.background_modifier_accent.scale_alpha(0.6)),
            ..container::Style::default()
        }
    } else {
        container::Style {
            background: Some(colors.background_secondary.into()),
            border: iced::border::rounded(TILE_RADIUS),
            ..container::Style::default()
        }
    }
}
/// `.gridItemCategoryEmpty`, a category without a preview: its background and text,
/// `--brand-primary-light` under `--text-on-brand-primary-light`
/// (`GifPicker.module.css:227-235,273-276`), `--brand-primary` under `--text-on-brand-primary`
/// in the light theme (`:458-463,482-488`).
fn empty_category(theme: &Theme) -> (Color, Color) {
    let colors = theme.colors();
    if theme.id() == ThemeId::Light {
        (colors.brand_primary, colors.text_on_brand_primary)
    } else {
        (
            colors.brand_primary_light,
            colors.text_on_brand_primary_light,
        )
    }
}
/// `.suggestionTag`: `--background-tertiary`, `--background-secondary` in the light theme
/// (`GifPicker.module.css:355,469-471`).
fn suggestion_tag(theme: &Theme) -> Color {
    let colors = theme.colors();
    if theme.id() == ThemeId::Light {
        colors.background_secondary
    } else {
        colors.background_tertiary
    }
}
/// The media formats a tile can show, best first: the still-picture class of
/// `PREVIEW_FORMAT_PRIORITY` (`GifMediaFormatKeys.ts`), the tiny animated WebP first. The
/// video formats the original prefers are not decoded here.
pub const PREVIEW_FORMATS: [&str; 8] = [
    "tinywebp",
    "tinygif",
    "mediumwebp",
    "webp",
    "mediumgif",
    "gif",
    "nanowebp",
    "nanogif",
];

/// `FAVORITES_DESCRIPTOR`.
pub const FAVORITES: &str = msg!("Favorites");
/// `TRENDING_GIFS_DESCRIPTOR`.
pub const TRENDING_GIFS: &str = msg!("Trending GIFs");
/// `FAVORITE_GIFS_DESCRIPTOR`.
pub const FAVORITE_GIFS: &str = msg!("Favorite GIFs");
/// `GIFS_DESCRIPTOR`: a category's title.
pub const GIFS: &str = msg!("GIFs");
/// `BACK_TO_GIF_CATEGORIES_DESCRIPTOR`.
pub const BACK: &str = msg!("Back to GIF categories");
/// `NO_SEARCH_RESULTS_DESCRIPTOR` and its hint.
pub const NO_RESULTS: &str = msg!("No search results");
pub const NO_RESULTS_HINT: &str = msg!("Try another search term");
/// `NO_FAVORITE_GIFS_YET_DESCRIPTOR` and its hint.
pub const NO_FAVORITES: &str = msg!("No favorite GIFs yet");
pub const NO_FAVORITES_HINT: &str = msg!("Star a GIF or import a list to see it here.");
/// `ADD_TO_FAVORITES_DESCRIPTOR`, `REMOVE_FROM_FAVORITES_DESCRIPTOR`.
pub const ADD_TO_FAVORITES: &str = msg!("Add to favorites");
pub const REMOVE_FROM_FAVORITES: &str = msg!("Remove from favorites");

/// `computeMasonryColumns(width, 8, {minColumns: 2})`: 2 to 8 lanes of 200 px.
#[must_use]
pub fn columns(width: f32) -> usize {
    if width.is_nan() || width <= 0.0 {
        return MIN_COLUMNS;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive width over 208 px lanes: a small count"
    )]
    let fit = ((width + GAP) / (LANE + GAP)).floor().min(64.0) as usize;
    fit.clamp(MIN_COLUMNS, MAX_COLUMNS)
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

/// The width of a lane when `width` holds `lanes` of them.
#[must_use]
pub fn lane_width(width: f32, lanes: usize) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "at most 8 lanes")]
    let lanes = lanes.max(1) as f32;
    ((width - GAP * (lanes - 1.0)) / lanes).max(1.0)
}

/// Each `(width, height)` into the shortest lane (the first of equal ones), as tall as its
/// aspect at the lane's width; an unknown size is a [`DEFAULT_GIF_SIZE`] square. The tiles
/// and the masonry's height.
#[must_use]
pub fn masonry(sizes: &[(u32, u32)], width: f32) -> (Vec<Tile>, f32) {
    let lanes = columns(width);
    let lane_width = lane_width(width, lanes);
    let mut heights = vec![0.0_f32; lanes];
    let mut tiles = Vec::with_capacity(sizes.len());
    for (index, &(w, h)) in sizes.iter().enumerate() {
        let (w, h) = if w > 0 && h > 0 {
            (w, h)
        } else {
            (DEFAULT_GIF_SIZE, DEFAULT_GIF_SIZE)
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
    let height = heights.into_iter().fold(0.0, f32::max);
    (tiles, (height - GAP).max(0.0))
}

/// What a category tile opens.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CategoryKind {
    Favorites,
    Trending,
    /// A featured search term.
    Term(String),
}

/// A tile of the GIF masonry (`GifPickerGridItemData`).
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Category {
        kind: CategoryKind,
        title: String,
        /// Its preview, when one can be shown.
        preview: Option<Url>,
    },
    Gif {
        /// What [`Message::Pick`] carries: the GIF's id, or a favourite's URL.
        pick: String,
        /// The GIF as the favourites keep it.
        gif: GifRef,
        title: String,
        preview: Option<Url>,
        width: u32,
        height: u32,
        favorited: bool,
    },
    /// A tile of the loading grid.
    Skeleton,
}

impl Item {
    /// The size the masonry lays it out at.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Category { .. } => CATEGORY_TILE,
            Self::Gif { width, height, .. } => (*width, *height),
            Self::Skeleton => (DEFAULT_GIF_SIZE, DEFAULT_GIF_SIZE),
        }
    }

    fn preview(&self) -> Option<&Url> {
        match self {
            Self::Category { preview, .. } | Self::Gif { preview, .. } => preview.as_ref(),
            Self::Skeleton => None,
        }
    }
}

/// The picture a tile of `gif` shows: its best still-picture format through the media
/// proxy (the tiny animated WebP when there is one), else its own file when that is a
/// picture.
#[must_use]
pub fn preview(gif: &Gif) -> Option<Url> {
    PREVIEW_FORMATS
        .iter()
        .filter_map(|key| gif.media.get(*key))
        .filter(|format| format.width > 0 && format.height > 0)
        .find_map(|format| picture_url(&format.proxy_src))
        .or_else(|| picture_url(&gif.proxy_src))
}

/// `src` when it is a URL of a picture the image loader decodes.
fn picture_url(src: &str) -> Option<Url> {
    let url = Url::parse(src).ok()?;
    let path = url.path().to_ascii_lowercase();
    [".webp", ".gif", ".png", ".jpg", ".jpeg", ".avif"]
        .iter()
        .any(|ext| path.ends_with(ext))
        .then_some(url)
}

/// The GIF as the favourites keep it.
#[must_use]
pub fn gif_ref(gif: &Gif) -> GifRef {
    GifRef {
        url: gif.url.clone(),
        src: gif.src.clone(),
        proxy_src: gif.proxy_src.clone(),
        width: gif.width,
        height: gif.height,
    }
}

/// Every GIF the store holds now (results, trending, featured), to find a favourite's
/// preview by its page URL.
fn known_gifs(app: &App) -> impl Iterator<Item = &Gif> {
    let gifs = &app.chat.expressions.gifs;
    let featured = gifs.featured.as_ref();
    gifs.results
        .iter()
        .chain(&gifs.trending)
        .chain(featured.into_iter().flat_map(|f| f.gifs.iter()))
        .chain(
            featured
                .into_iter()
                .flat_map(|f| f.categories.iter())
                .filter_map(|category| category.gif.as_ref()),
        )
}

/// The tiles of the view (`buildGifPickerGridData`): the favourites (newest first), the
/// default view's category tiles, or the GIFs of the search, the category or trending;
/// `max(columns × 3, 12)` skeleton tiles while they take longer than 800 ms.
#[must_use]
pub fn items(app: &App, model: &GifPickerModel, columns: usize) -> Vec<Item> {
    let searching = !model.query.trim().is_empty();
    let favorited = |url: &str| model.favorites.iter().any(|f| f.url == url);
    match (&model.view, searching) {
        (GifView::Favorites, _) => model
            .favorites
            .iter()
            .rev()
            .map(|favorite| {
                let known = known_gifs(app).find(|gif| gif.url == favorite.url);
                Item::Gif {
                    pick: favorite.url.clone(),
                    gif: favorite.clone(),
                    title: "GIF".to_owned(),
                    preview: known
                        .and_then(preview)
                        .or_else(|| picture_url(&favorite.proxy_src)),
                    width: favorite.width,
                    height: favorite.height,
                    favorited: true,
                }
            })
            .collect(),
        _ if model.loading_skeleton => {
            vec![Item::Skeleton; (columns * 3).max(12)]
        }
        (GifView::Default, false) => {
            let featured = app.chat.expressions.gifs.featured.as_ref();
            let newest_favorite = model.favorites.last().and_then(|favorite| {
                known_gifs(app)
                    .find(|gif| gif.url == favorite.url)
                    .and_then(preview)
                    .or_else(|| picture_url(&favorite.proxy_src))
            });
            let mut tiles = vec![
                Item::Category {
                    kind: CategoryKind::Favorites,
                    title: t(FAVORITES).to_owned(),
                    preview: newest_favorite,
                },
                Item::Category {
                    kind: CategoryKind::Trending,
                    title: t(TRENDING_GIFS).to_owned(),
                    preview: featured.and_then(|f| f.gifs.first()).and_then(preview),
                },
            ];
            tiles.extend(model.categories.iter().map(|category| {
                Item::Category {
                    kind: CategoryKind::Term(category.name.clone()),
                    title: category.name.clone(),
                    preview: category
                        .gif
                        .as_ref()
                        .and_then(preview)
                        .or_else(|| picture_url(&category.proxy_src)),
                }
            }));
            tiles
        }
        _ => model
            .results
            .iter()
            .map(|gif| Item::Gif {
                pick: gif.id.clone(),
                gif: gif_ref(gif),
                title: gif.title.clone(),
                preview: preview(gif),
                width: gif.width,
                height: gif.height,
                favorited: favorited(&gif.url),
            })
            .collect(),
    }
}

/// What the tab's body shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    Grid,
    /// A search (or a category) answered with nothing.
    NoResults,
    /// The favourites view without favourites.
    NoFavorites,
}

/// The body of the view (`GifPickerView`'s states).
#[must_use]
pub fn body(app: &App, model: &GifPickerModel) -> Body {
    let searching = !model.query.trim().is_empty();
    match &model.view {
        GifView::Favorites if model.favorites.is_empty() => Body::NoFavorites,
        GifView::Favorites => Body::Grid,
        GifView::Default if !searching => Body::Grid,
        _ if app.chat.expressions.gifs.loading || model.loading_skeleton => Body::Grid,
        GifView::Trending if !searching => Body::Grid,
        _ if model.results.is_empty() => Body::NoResults,
        _ => Body::Grid,
    }
}

/// The header's title of a view; `None` for the default view, which has the search field.
#[must_use]
pub fn title(view: &GifView) -> Option<&'static str> {
    match view {
        GifView::Default => None,
        GifView::Trending => Some(t(TRENDING_GIFS)),
        GifView::Favorites => Some(t(FAVORITE_GIFS)),
        GifView::Category(_) => Some(t(GIFS)),
    }
}

/// "Search {gifProviderName}".
#[must_use]
pub fn search_placeholder(model: &GifPickerModel) -> String {
    tf!(
        msg!("Search {gifProviderName}"),
        gifProviderName = model.provider_name.as_deref().unwrap_or(t(GIFS))
    )
}

/// The GIFs tab's view state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub scroll_y: f32,
    /// The tile under the pointer, which shows its star.
    pub hovered: Option<usize>,
}

/// What the user did in the GIFs tab.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The search text changed.
    Query(String),
    /// A suggestion was clicked: it becomes the search.
    Suggestion(String),
    /// A category tile.
    Open(CategoryKind),
    /// The header's back button.
    Back,
    /// A GIF tile: the GIF's id, or a favourite's URL.
    Pick(String),
    /// A GIF's star.
    ToggleFavorite(GifRef),
    Scrolled(f32),
    /// The pointer entered (`entered`) or left the tile `index`.
    Hover {
        index: usize,
        entered: bool,
    },
}

/// What [`update`] asks of the picker.
#[derive(Clone, Debug)]
pub enum Outcome {
    /// Tell the store these.
    Store(Vec<UserAction>),
    /// A GIF was picked (an id or a favourite's URL).
    Pick(String),
    /// Show the saved media tab instead of empty favourites (`handleShowFavorites` when
    /// GIF favourites are saved as saved media).
    SavedMedia,
}

/// Applies `message`.
pub fn update(state: &mut State, message: Message, app: &App) -> Outcome {
    let view = |view: GifView, state: &mut State| {
        state.scroll_y = 0.0;
        state.hovered = None;
        Outcome::Store(vec![UserAction::OpenGifView(view)])
    };
    match message {
        Message::Query(query) | Message::Suggestion(query) => {
            state.scroll_y = 0.0;
            state.hovered = None;
            Outcome::Store(vec![UserAction::GifSearch(query)])
        }
        Message::Open(CategoryKind::Favorites) => {
            let expressions = &app.chat.expressions;
            if app.chat.settings.save_gif_favorites_as_saved_media
                && expressions.gifs.favorites.is_empty()
            {
                Outcome::SavedMedia
            } else {
                view(GifView::Favorites, state)
            }
        }
        Message::Open(CategoryKind::Trending) => view(GifView::Trending, state),
        Message::Open(CategoryKind::Term(term)) => view(GifView::Category(term), state),
        Message::Back => view(GifView::Default, state),
        Message::Pick(pick) => Outcome::Pick(pick),
        Message::ToggleFavorite(gif) => Outcome::Store(vec![UserAction::ToggleFavoriteGif(gif)]),
        Message::Scrolled(y) => {
            state.scroll_y = y;
            Outcome::Store(Vec::new())
        }
        Message::Hover { index, entered } => {
            if entered {
                state.hovered = Some(index);
            } else if state.hovered == Some(index) {
                // An exit that arrives after the next tile's entry changes nothing.
                state.hovered = None;
            }
            Outcome::Store(Vec::new())
        }
    }
}

/// The height above the masonry: the list's top padding and the suggestions row.
fn masonry_top(model: &GifPickerModel) -> f32 {
    let suggestions = if model.suggestions.is_empty() {
        0.0
    } else {
        SUGGESTIONS_HEIGHT
    };
    LIST_PADDING_TOP + suggestions
}

/// The previews of the tiles in view (`viewport`: the masonry's width and the visible
/// height): they are loaded and play; nothing else is.
#[must_use]
pub fn wanted(app: &App, state: &State, model: &GifPickerModel, viewport: Size) -> Vec<Url> {
    if body(app, model) != Body::Grid {
        return Vec::new();
    }
    let lanes = columns(viewport.width);
    let items = items(app, model, lanes);
    let sizes: Vec<(u32, u32)> = items.iter().map(Item::size).collect();
    let (tiles, _) = masonry(&sizes, viewport.width);
    let top = masonry_top(model);
    let from = state.scroll_y;
    let to = state.scroll_y + viewport.height;
    tiles
        .iter()
        .filter(|tile| top + tile.y + tile.height >= from && top + tile.y <= to)
        .filter_map(|tile| items[tile.index].preview().cloned())
        .collect()
}

/// The header: the search field in the default view (`PickerSearchInput`), else the back
/// button and the view's title.
pub fn header<'a>(model: &GifPickerModel) -> Element<'a, Message> {
    let Some(title) = title(&model.view) else {
        return search_field(&search_placeholder(model), &model.query, Message::Query);
    };
    let back = button(
        svg(icons::svg(IconName::ArrowLeftRegular))
            .width(20.0)
            .height(20.0)
            .style(|theme: &Theme, status| svg::Style {
                color: Some(if matches!(status, svg::Status::Hovered) {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            }),
    )
    .width(SEARCH_HEIGHT)
    .height(SEARCH_HEIGHT)
    .padding(8.0)
    .on_press(Message::Back)
    .style(|theme: &Theme, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then(|| theme.colors().background_modifier_hover.into()),
        border: iced::border::rounded(theme.tokens().radii.md),
        ..button::Style::default()
    });
    row![
        back,
        text(title)
            .size(16.0)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    ]
    .spacing(8.0)
    .height(SEARCH_HEIGHT)
    .align_y(Center)
    .into()
}

/// An empty state (`PickerEmptyState`) with its icon.
fn empty_state<'a>(icon: IconName, title: &str, description: &str) -> Element<'a, Message> {
    let muted = |theme: &Theme| text::Style {
        color: Some(theme.colors().text_primary_muted.scale_alpha(0.7)),
    };
    container(
        column![
            svg(icons::svg(icon))
                .width(42.0)
                .height(42.0)
                .opacity(0.7_f32)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
            text(title.to_owned()).size(14.0).style(muted),
            text(description.to_owned()).size(13.0).style(muted),
        ]
        .spacing(8.0)
        .align_x(Center),
    )
    .center(Fill)
    .into()
}

/// The tab under the header; `size` is the masonry's width and the tab's height.
pub fn view<'a>(
    app: &'a App,
    model: GifPickerModel,
    state: &'a State,
    media: &'a media::State,
    size: Size,
) -> Element<'a, Message> {
    match body(app, &model) {
        Body::NoFavorites => {
            return empty_state(IconName::StarBold, t(NO_FAVORITES), t(NO_FAVORITES_HINT));
        }
        Body::NoResults => {
            return empty_state(IconName::SmileySad, t(NO_RESULTS), t(NO_RESULTS_HINT));
        }
        Body::Grid => {}
    }
    let lanes = columns(size.width);
    let lane_width = lane_width(size.width, lanes);
    let items = items(app, &model, lanes);
    let sizes: Vec<(u32, u32)> = items.iter().map(Item::size).collect();
    let (tiles, _) = masonry(&sizes, size.width);
    let mut lanes_view: Vec<Vec<Element<'a, Message>>> = (0..lanes).map(|_| Vec::new()).collect();
    for tile in &tiles {
        let hovered = state.hovered == Some(tile.index);
        let element = tile_view(
            &items[tile.index],
            tile.index,
            hovered,
            tile_plays(app, hovered),
            media,
            Size::new(lane_width, tile.height),
        );
        lanes_view[tile.lane].push(element);
    }
    let mut grid = Row::new().spacing(GAP);
    for lane in lanes_view {
        grid = grid.push(Column::with_children(lane).spacing(GAP).width(lane_width));
    }
    let mut list = column![space().height(LIST_PADDING_TOP)];
    if !model.suggestions.is_empty() {
        list = list.push(suggestions(&model.suggestions));
    }
    list = list.push(grid).push(space().height(2.0 * GAP));
    scrollable(container(list).padding([0.0, LIST_PADDING_X]))
        .id(grid_id(Tab::Gifs))
        .direction(Direction::Vertical(
            Scrollbar::new().width(4.0).scroller_width(4.0).margin(2.0),
        ))
        .on_scroll(|viewport| Message::Scrolled(viewport.absolute_offset().y))
        .height(Fill)
        .into()
}

/// The suggestions row (`.suggestionsContainer`, `.suggestionTag`).
fn suggestions<'a>(suggestions: &[String]) -> Element<'a, Message> {
    let mut tags = Row::new().spacing(8.0);
    for suggestion in suggestions {
        tags = tags.push(
            button(text(suggestion.clone()).size(14.0))
                .padding([8.0, 16.0])
                .on_press(Message::Suggestion(suggestion.clone()))
                .style(|theme: &Theme, status| {
                    let colors = theme.colors();
                    button::Style {
                        background: Some(
                            match status {
                                button::Status::Hovered => colors.background_modifier_hover,
                                button::Status::Pressed => colors.background_modifier_selected,
                                _ => suggestion_tag(theme),
                            }
                            .into(),
                        ),
                        text_color: colors.text_primary,
                        border: iced::border::rounded(16.0),
                        ..button::Style::default()
                    }
                }),
        );
    }
    container(scrollable(tags).direction(Direction::Horizontal(
        Scrollbar::new().width(0.0).scroller_width(0.0),
    )))
    .padding(iced::Padding {
        top: 8.0,
        bottom: 16.0,
        left: 8.0,
        right: 8.0,
    })
    .height(SUGGESTIONS_HEIGHT)
    .center_x(Fill)
    .into()
}

/// The frame of `url` to draw now: an animation's current frame while it plays, else its
/// first frame (the still of "Play GIFs in the GIF picker" off).
fn picture(media: &media::State, url: &Url, play: bool) -> Option<iced::widget::image::Handle> {
    let at = if play {
        media.elapsed
    } else {
        std::time::Duration::ZERO
    };
    media
        .images
        .picture(url)
        .map(|picture| picture.frame_at(at).clone())
}

/// Whether a GIF tile plays (`GifPickerGridItem.tsx:127`): "Play GIFs in the GIF picker"
/// (`animate_gif_picker`, on by default), else while it is hovered.
#[must_use]
pub fn tile_plays(app: &App, hovered: bool) -> bool {
    hovered || flaxative_core::selectors::settings_pages::accessibility(app).animate_gif_picker
}

/// The previews that play now: those of [`wanted`], or only the hovered tile's while "Play
/// GIFs in the GIF picker" is off (the others show their first frame).
#[must_use]
pub fn playing(app: &App, state: &State, model: &GifPickerModel, viewport: Size) -> Vec<Url> {
    let wanted = wanted(app, state, model, viewport);
    if tile_plays(app, false) {
        return wanted;
    }
    let lanes = columns(viewport.width);
    let hovered = state.hovered.and_then(|index| {
        items(app, model, lanes)
            .get(index)
            .and_then(|item| item.preview().cloned())
    });
    wanted
        .into_iter()
        .filter(|url| hovered.as_ref() == Some(url))
        .collect()
}

/// A tile of the masonry at `size`.
fn tile_view<'a>(
    item: &Item,
    index: usize,
    hovered: bool,
    play: bool,
    media: &'a media::State,
    size: Size,
) -> Element<'a, Message> {
    // A category's preview plays as before; a GIF's as "Play GIFs in the GIF picker" says.
    let gif = matches!(item, Item::Gif { .. });
    let picture_layer = |url: Option<&Url>| -> Option<Element<'a, Message>> {
        let handle = url.and_then(|url| picture(media, url, play || !gif))?;
        Some(
            image(handle)
                .width(size.width)
                .height(size.height)
                .content_fit(iced::ContentFit::Cover)
                .into(),
        )
    };
    match item {
        Item::Skeleton => container(Space::new().width(size.width).height(size.height))
            .style(grid_item)
            .into(),
        Item::Category {
            kind,
            title,
            preview,
        } => {
            let favorites = *kind == CategoryKind::Favorites;
            let picture = picture_layer(preview.as_ref());
            let has_preview = picture.is_some();
            let mut layers = stack![].width(size.width).height(size.height);
            if let Some(picture) = picture {
                layers = layers.push(picture);
            }
            // `.gridItemBackdrop`: dark over a preview, the brand colour for Favorites.
            layers = layers.push(container(space().width(Fill).height(Fill)).style(
                move |theme: &Theme| {
                    let colors = theme.colors();
                    let background = match (favorites, has_preview) {
                        (true, true) => colors.brand_primary.scale_alpha(0.6),
                        (true, false) => colors.brand_primary,
                        (false, true) => category_overlay(theme),
                        (false, false) => empty_category(theme).0,
                    };
                    container::Style {
                        background: Some(background.into()),
                        ..container::Style::default()
                    }
                },
            ));
            let icon = match kind {
                CategoryKind::Favorites => Some(IconName::StarFill),
                CategoryKind::Trending => Some(IconName::TrendUp),
                CategoryKind::Term(_) => None,
            };
            let on_brand = favorites || !has_preview;
            let color = move |theme: &Theme| {
                let colors = theme.colors();
                match (favorites, on_brand) {
                    (true, _) => colors.text_on_brand_primary,
                    (false, true) => empty_category(theme).1,
                    (false, false) => colors.text_primary,
                }
            };
            let mut label = Row::new().spacing(4.0).align_y(Center);
            if let Some(icon) = icon {
                label = label.push(svg(icons::svg(icon)).width(20.0).height(20.0).style(
                    move |theme: &Theme, _| svg::Style {
                        color: Some(color(theme)),
                    },
                ));
            }
            label = label.push(
                text(title.clone())
                    .size(16.0)
                    .line_height(Pixels(16.0))
                    .font(FONT_SANS_SEMIBOLD)
                    .style(move |theme: &Theme| text::Style {
                        color: Some(color(theme)),
                    }),
            );
            let layers = layers.push(container(label).center(Fill));
            let tile = container(layers)
                .width(size.width)
                .height(size.height)
                .clip(true)
                .style(grid_item);
            button(tile)
                .padding(0)
                .on_press(Message::Open(kind.clone()))
                .style(|_: &Theme, _| button::Style::default())
                .into()
        }
        Item::Gif {
            pick,
            gif,
            preview,
            favorited,
            ..
        } => {
            let mut layers = stack![].width(size.width).height(size.height);
            if let Some(picture) = picture_layer(preview.as_ref()) {
                layers = layers.push(picture);
            }
            layers = layers.push(container(space().width(Fill).height(Fill)).style(
                |theme: &Theme| container::Style {
                    background: Some(gif_overlay(theme).into()),
                    border: iced::border::rounded(TILE_RADIUS),
                    ..container::Style::default()
                },
            ));
            let tile = button(
                container(layers)
                    .width(size.width)
                    .height(size.height)
                    .clip(true)
                    .style(grid_item),
            )
            .padding(0)
            .on_press(Message::Pick(pick.clone()))
            .style(|_: &Theme, _| button::Style::default());
            let mut layers = stack![tile];
            if hovered {
                layers = layers.push(
                    container(star(gif.clone(), *favorited))
                        .padding([STAR_INSET, STAR_INSET])
                        .align_right(size.width)
                        .align_top(size.height),
                );
            }
            mouse_area(layers)
                .on_enter(Message::Hover {
                    index,
                    entered: true,
                })
                .on_exit(Message::Hover {
                    index,
                    entered: false,
                })
                .into()
        }
    }
}

/// The hover toolbar's star (`.hoverActionButtons`, `.favoriteButton`).
fn star<'a>(gif: GifRef, favorited: bool) -> Element<'a, Message> {
    let icon = if favorited {
        IconName::StarFill
    } else {
        IconName::StarBold
    };
    container(
        button(
            svg(icons::svg(icon))
                .width(STAR_ICON)
                .height(STAR_ICON)
                .style(move |theme: &Theme, status| svg::Style {
                    color: Some(if favorited || matches!(status, svg::Status::Hovered) {
                        theme.colors().text_primary
                    } else {
                        theme.colors().text_primary_muted
                    }),
                }),
        )
        .padding(5.0)
        .on_press(Message::ToggleFavorite(gif))
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: (favorited || hovered).then(|| {
                    if favorited {
                        colors.background_modifier_selected.into()
                    } else {
                        colors.background_modifier_hover.into()
                    }
                }),
                border: iced::border::rounded(theme.tokens().radii.md),
                ..button::Style::default()
            }
        }),
    )
    .padding(2.0)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary.into()),
            border: iced::Border {
                color: colors.background_modifier_accent,
                width: 1.0,
                radius: theme.tokens().radii.md.into(),
            },
            ..container::Style::default()
        }
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three themes the light rules leave as they were.
    const OTHERS: [Theme; 3] = [Theme::DARK, Theme::DARK_LEGACY, Theme::COAL];

    /// `GifPicker.module.css:444-447,458-463,469-471,482-488` (#1209).
    #[test]
    fn the_light_theme_has_the_pickers_light_tiles() {
        let light = &Theme::LIGHT;
        let colors = light.colors();
        let tile = grid_item(light);
        assert_eq!(
            tile.background,
            Some(palette::mix(colors.background_primary, colors.background_secondary, 10.0).into())
        );
        assert_eq!(
            tile.border.color,
            colors.background_modifier_accent.scale_alpha(0.6)
        );
        assert!((tile.border.width - 1.0).abs() < f32::EPSILON);
        assert_eq!(
            empty_category(light),
            (colors.brand_primary, colors.text_on_brand_primary)
        );
        assert_eq!(suggestion_tag(light), colors.background_secondary);
        for theme in &OTHERS {
            let colors = theme.colors();
            let tile = grid_item(theme);
            assert_eq!(tile.background, Some(colors.background_secondary.into()));
            assert!(tile.border.width.abs() < f32::EPSILON);
            assert_eq!(
                empty_category(theme),
                (
                    colors.brand_primary_light,
                    colors.text_on_brand_primary_light
                )
            );
            assert_eq!(suggestion_tag(theme), colors.background_tertiary);
        }
    }
}
