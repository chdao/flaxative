//! A community member list's rows in pixels (member list ranges spec §3.2, §7.2): every member
//! row in a [`SLOT`] of 44 px, every group header in a [`HEADER_SLOT`] of 32 px, nothing between
//! them (`ChannelMembers.module.css:57-90`, `MemberListMetrics.ts:7-10`). Pure arithmetic over
//! the groups' counts: no widget, no array of offsets, nothing that grows with the list.
//!
//! Rows are numbered as the server numbers them (`member/utils/MemberListLayout.ts`): a group
//! with a count of 0 takes no row; each other group takes a header row, then one row per
//! member. The list is laid out as if it ended at row 100,000 (spec §5.7: no range may end
//! past it), so it has at most [`MAX_ROWS`] rows.

use std::ops::Range;

use super::{FIRST_SCREEN_HEIGHT, MemberViewport};

/// `MEMBER_LIST_ITEM_HEIGHT_PX`: a member row's slot.
pub const SLOT: f32 = 44.0;
/// `MEMBER_LIST_GROUP_HEADER_HEIGHT_PX`: a group header's slot.
pub const HEADER_SLOT: f32 = 32.0;
/// `MEMBER_LIST_SCROLL_CHUNK_PX`: the render window is the viewport widened to chunks of this
/// height, with one more chunk either side (`quantizeMemberListScrollSpan`).
pub const RENDER_CHUNK: f32 = 256.0;
/// `MEMBER_LIST_SUBSCRIPTION_VIEWPORT_RATIO`: the buffer is half a viewport of rows.
const BUFFER_RATIO: f32 = 0.5;
/// Rows 0 to 100,000 (`MEMBER_LIST_RANGE_MAX_END`).
pub const MAX_ROWS: u64 = 100_001;

/// The rows of a list in pixels: `top` is what precedes the first row (the list's padding and
/// the Activity section), `bottom` what follows the last (the list's padding), `counts` each
/// group's member count, in list order. `grouped` is false for a list the server sent without
/// groups (spec §5.7): its rows are then `counts`' sum of member rows and no header.
#[derive(Clone, Copy, Debug)]
pub struct Metrics<'a> {
    pub top: f32,
    pub bottom: f32,
    pub counts: &'a [u64],
    pub grouped: bool,
}

/// Each group that takes rows: its header row and its member count, in list order, cut so
/// that no row lies past [`MAX_ROWS`].
fn groups(counts: &[u64]) -> impl Iterator<Item = (u64, u64)> + '_ {
    let mut header = 0u64;
    counts
        .iter()
        .filter(|count| **count > 0)
        .map_while(move |count| {
            if header >= MAX_ROWS {
                return None;
            }
            let at = header;
            let count = (*count).min(MAX_ROWS - at - 1);
            header = at.saturating_add(count).saturating_add(1);
            Some((at, count))
        })
}

/// A finite, non-negative `value`, else `fallback`.
fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        fallback
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "at most 100,001 rows: exact in f32"
)]
fn px(rows: u64) -> f32 {
    rows as f32
}

impl<'a> Metrics<'a> {
    /// The metrics of a list with groups (every group with members takes a header row).
    #[must_use]
    pub fn grouped(top: f32, bottom: f32, counts: &'a [u64]) -> Self {
        Self {
            top,
            bottom,
            counts,
            grouped: true,
        }
    }
}

impl Metrics<'_> {
    /// The rows of the list: a header and the members of each group with members (a list
    /// without groups: its members alone), at most [`MAX_ROWS`].
    #[must_use]
    pub fn total_rows(&self) -> u64 {
        if !self.grouped {
            return self
                .counts
                .iter()
                .fold(0u64, |sum, count| sum.saturating_add(*count))
                .min(MAX_ROWS);
        }
        groups(self.counts)
            .last()
            .map_or(0, |(header, count)| header + count + 1)
    }

    /// How many header rows lie before `row` (`row` itself not counted).
    #[must_use]
    pub fn headers_before(&self, row: u64) -> u64 {
        if !self.grouped {
            return 0;
        }
        groups(self.counts)
            .take_while(|(header, _)| *header < row)
            .count() as u64
    }

    /// Whether `row` is a group's header.
    #[must_use]
    pub fn is_header(&self, row: u64) -> bool {
        self.grouped
            && groups(self.counts)
                .take_while(|(header, _)| *header <= row)
                .any(|(header, _)| header == row)
    }

    /// The group whose header or member `row` is (an index into `counts`); `None` past the
    /// list and in a list without groups.
    #[must_use]
    pub fn group_of(&self, row: u64) -> Option<usize> {
        if !self.grouped {
            return None;
        }
        let mut header = 0u64;
        for (group, count) in self.counts.iter().enumerate() {
            if *count == 0 {
                continue;
            }
            if header >= MAX_ROWS {
                return None;
            }
            let next = header.saturating_add(count.saturating_add(1));
            if row < next.min(MAX_ROWS) {
                return Some(group);
            }
            header = next;
        }
        None
    }

    /// The top of `row`'s slot from the content's top; `row_top(total_rows())` is where the
    /// rows end. A row past the end is placed at the end.
    #[must_use]
    pub fn row_top(&self, row: u64) -> f32 {
        let row = row.min(self.total_rows());
        let headers = self.headers_before(row);
        self.top + SLOT * px(row - headers) + HEADER_SLOT * px(headers)
    }

    /// The height of `row`'s slot: [`HEADER_SLOT`] for a header, else [`SLOT`].
    #[must_use]
    pub fn row_height(&self, row: u64) -> f32 {
        if self.is_header(row) {
            HEADER_SLOT
        } else {
            SLOT
        }
    }

    /// The row whose slot holds `y` (`findRowForOffset`): row 0 at or above the first row's
    /// top, the last row at or below the last row's bottom (0 for a list without rows).
    #[must_use]
    pub fn row_at(&self, y: f32) -> u64 {
        let total = self.total_rows();
        if total == 0 || y.is_nan() || y <= self.top {
            return 0;
        }
        if y >= self.row_top(total) {
            return total - 1;
        }
        if !self.grouped {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a non-negative offset of at most 100,000 slots"
            )]
            let row = ((y - self.top) / SLOT).floor() as u64;
            return row.min(total - 1);
        }
        let mut top = self.top;
        for (header, count) in groups(self.counts) {
            let members = top + HEADER_SLOT;
            let end = members + SLOT * px(count);
            if y < end {
                if y < members {
                    return header;
                }
                // The member whose slot holds `y`, cut to the group in case of rounding.
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a non-negative offset of at most 100,000 slots"
                )]
                let nth = ((y - members) / SLOT).floor() as u64;
                return header + 1 + nth.min(count - 1);
            }
            top = end;
        }
        total - 1
    }

    /// The content's height: the rows, and what precedes and follows them.
    #[must_use]
    pub fn content_height(&self) -> f32 {
        self.row_top(self.total_rows()) + self.bottom
    }

    /// The viewport's height, and its offset with an offset past the end of a list that has
    /// since shrunk counted from its last screen.
    fn span(&self, viewport: MemberViewport) -> (f32, f32) {
        let height = finite(viewport.height, FIRST_SCREEN_HEIGHT);
        let last = (self.content_height() - height).max(0.0);
        let offset = finite(viewport.offset_y, 0.0).min(last);
        (offset, height)
    }

    /// The rows at the viewport's top and bottom edges (`resolveVisibleRowBounds` without the
    /// buffer): a viewport wholly above the rows (inside the Activity section) gives row 0 for
    /// both.
    #[must_use]
    pub fn visible(&self, viewport: MemberViewport) -> (u64, u64) {
        let (offset, height) = self.span(viewport);
        (self.row_at(offset), self.row_at(offset + height))
    }

    /// The rows either side of the window asked for (`commitRangeUpdate`):
    /// `max(1, ceil(height × 0.5 / 44))`; 1 for a height that is not a number.
    #[must_use]
    pub fn buffer_rows(viewport: MemberViewport) -> u16 {
        let height = finite(viewport.height, 0.0);
        let rows = (height * BUFFER_RATIO / SLOT).ceil();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to u16's range first"
        )]
        let rows = rows.clamp(1.0, f32::from(u16::MAX)) as u16;
        rows
    }

    /// The rows within one screen of the viewport either side (`offset − height` to
    /// `offset + 2 × height`): the rows whose images are asked for (member cosmetics spec §7).
    #[must_use]
    pub fn near(&self, viewport: MemberViewport) -> Range<u64> {
        let (top, bottom) = self.near_span(viewport);
        self.rows_between(top, bottom)
    }

    /// The rows drawn (`quantizeMemberListScrollSpan`, `buildMemberListRenderWindow`): the
    /// viewport widened to [`RENDER_CHUNK`]s, one more chunk either side.
    #[must_use]
    pub fn render(&self, viewport: MemberViewport) -> Range<u64> {
        let (top, bottom) = self.render_span(viewport);
        self.rows_between(top, bottom)
    }

    /// The pixels of the render window ([`render`](Self::render)), from the content's top:
    /// the viewport widened to [`RENDER_CHUNK`]s, one more chunk either side.
    #[must_use]
    pub fn render_span(&self, viewport: MemberViewport) -> (f32, f32) {
        let (offset, height) = self.span(viewport);
        let first_chunk = (offset / RENDER_CHUNK).floor() - 1.0;
        let last_chunk = ((offset + height) / RENDER_CHUNK).ceil() + 1.0;
        let top = (first_chunk * RENDER_CHUNK).max(0.0);
        let bottom = (last_chunk * RENDER_CHUNK).max(top);
        (top, bottom)
    }

    /// The pixels within one screen of the viewport either side ([`near`](Self::near)), from
    /// the content's top.
    #[must_use]
    pub fn near_span(&self, viewport: MemberViewport) -> (f32, f32) {
        let (offset, height) = self.span(viewport);
        (offset - height, offset + 2.0 * height)
    }

    /// The rows built for `viewport` (spec §5.6): those [`near`](Self::near) it, widened to
    /// the [`render`](Self::render) window when that reaches further (a short viewport), so
    /// that every row drawn is built.
    #[must_use]
    pub fn built(&self, viewport: MemberViewport) -> Range<u64> {
        let near = self.near(viewport);
        let render = self.render(viewport);
        if near.is_empty() {
            return render;
        }
        if render.is_empty() {
            return near;
        }
        near.start.min(render.start)..near.end.max(render.end)
    }

    /// The rows from the one at `top` to the one at `bottom`, both included; empty for a list
    /// without rows.
    fn rows_between(&self, top: f32, bottom: f32) -> Range<u64> {
        if self.total_rows() == 0 {
            return 0..0;
        }
        self.row_at(top)..self.row_at(bottom) + 1
    }
}
