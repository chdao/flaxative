//! The mosaic of a message's pictures and videos (spec §3.5): the fixed grids of
//! `fork:fluxer_app/src/features/channel/components/MessageAttachmentUtils.ts:38-73` and
//! `feat/theme/styles/AttachmentLayoutGrid.module.css`, 550 px wide
//! (`getMosaicMediaDimensions`), 4 px gaps, every tile filled (`object-fit: cover`).
//!
//! The original nests grids (a hero over a 3 × 2 grid, …); here every layout is one grid of
//! [`GRID_COLUMNS`] columns, whose rows are as high as their tiles' aspect ratio makes them.

use iced::Rectangle;

/// Columns of the common grid: halves, thirds and sixths of the width all fit it.
pub const GRID_COLUMNS: u16 = 6;
/// `gap: 0.25rem` between tiles.
pub const GAP: f32 = 4.0;
/// `--attachment-media-max-width`: 34.375 rem.
pub const MAX_WIDTH: f32 = 550.0;
/// The aspect of the only tile of a single picture: its own, fitted to 550 × 350
/// ([`fit`](super::attachments::fit)).
pub const OWN_ASPECT: f32 = 0.0;

/// One tile: where it sits on the grid and its width / height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub col: u16,
    pub row: u16,
    pub col_span: u16,
    pub row_span: u16,
    /// Width over height; a tile over several rows takes their height instead.
    pub aspect: f32,
}

/// Where the tiles go at a width, and how high the mosaic is.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub rects: Vec<Rectangle>,
    pub height: f32,
}

const fn tile(col: u16, row: u16, col_span: u16, row_span: u16, aspect: f32) -> Tile {
    Tile {
        col,
        row,
        col_span,
        row_span,
        aspect,
    }
}

/// `16 / 9`: the hero of 7 and 10.
const HERO: f32 = 16.0 / 9.0;
/// `3 / 2`: the tiles of 4 and the halves of 5 and 8.
const WIDE: f32 = 1.5;

/// A row of two 3:2 halves.
fn pair(row: u16) -> [Tile; 2] {
    [tile(0, row, 3, 1, WIDE), tile(3, row, 3, 1, WIDE)]
}

/// Rows of three squares.
fn thirds(rows: std::ops::Range<u16>) -> impl Iterator<Item = Tile> {
    rows.flat_map(|row| (0..3).map(move |col| tile(col * 2, row, 2, 1, 1.0)))
}

/// The tiles of `n` pictures, in message order. One picture is drawn at its own size;
/// more than ten (the server's limit) fall back to 3:2 pairs, as `getLayoutConfig` falls
/// back to the four-grid.
#[must_use]
pub fn layout(n: usize) -> Vec<Tile> {
    match n {
        0 => Vec::new(),
        1 => vec![tile(0, 0, GRID_COLUMNS, 1, OWN_ASPECT)],
        2 => vec![tile(0, 0, 3, 1, 1.0), tile(3, 0, 3, 1, 1.0)],
        // `grid-template-columns: 2fr 1fr`, the first over both rows.
        3 => vec![
            tile(0, 0, 4, 2, 1.0),
            tile(4, 0, 2, 1, 1.0),
            tile(4, 1, 2, 1, 1.0),
        ],
        4 => [pair(0), pair(1)].concat(),
        5 => pair(0)
            .into_iter()
            .chain((0..3).map(|col| tile(col * 2, 1, 2, 1, 1.0)))
            .collect(),
        6 => thirds(0..2).collect(),
        7 => std::iter::once(tile(0, 0, GRID_COLUMNS, 1, HERO))
            .chain(thirds(1..3))
            .collect(),
        8 => pair(0).into_iter().chain(thirds(1..3)).collect(),
        9 => thirds(0..3).collect(),
        10 => std::iter::once(tile(0, 0, GRID_COLUMNS, 1, HERO))
            .chain(thirds(1..4))
            .collect(),
        _ => (0..n)
            .map(|index| {
                let row = u16::try_from(index / 2).unwrap_or(u16::MAX);
                if index % 2 == 0 {
                    tile(0, row, 3, 1, WIDE)
                } else {
                    tile(3, row, 3, 1, WIDE)
                }
            })
            .collect(),
    }
}

/// The tiles at `width`: the column track is `(width - 5 gaps) / 6`; a row is as high as
/// its one-row tiles (width / aspect), a tile over several rows as high as they are with
/// the gaps between them. A tile with [`OWN_ASPECT`] is a square here; the single picture
/// is sized by [`fit`](super::attachments::fit) instead.
#[must_use]
pub fn place(tiles: &[Tile], width: f32) -> Placement {
    let track = (width - f32::from(GRID_COLUMNS - 1) * GAP) / f32::from(GRID_COLUMNS);
    let tile_width =
        |tile: &Tile| track * f32::from(tile.col_span) + f32::from(tile.col_span - 1) * GAP;
    let rows = tiles
        .iter()
        .map(|tile| usize::from(tile.row + tile.row_span))
        .max()
        .unwrap_or(0);
    let mut heights = vec![0.0_f32; rows];
    for tile in tiles.iter().filter(|tile| tile.row_span == 1) {
        let aspect = if tile.aspect > 0.0 { tile.aspect } else { 1.0 };
        let height = (tile_width(tile) / aspect).max(1.0);
        let row = &mut heights[usize::from(tile.row)];
        *row = row.max(height);
    }
    let top = |row: usize| -> f32 { heights[..row].iter().map(|height| height + GAP).sum() };
    let rects = tiles
        .iter()
        .map(|tile| {
            let row = usize::from(tile.row);
            let span = usize::from(tile.row_span);
            let height = heights[row..row + span].iter().sum::<f32>()
                + GAP * f32::from(tile.row_span.saturating_sub(1));
            Rectangle {
                x: f32::from(tile.col) * (track + GAP),
                y: top(row),
                width: tile_width(tile).max(1.0),
                height: height.max(1.0),
            }
        })
        .collect();
    let height = if rows == 0 { 0.0 } else { top(rows) - GAP };
    Placement { rects, height }
}
