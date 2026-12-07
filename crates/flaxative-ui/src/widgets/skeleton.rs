//! A member row the client does not hold yet, drawn as a placeholder in its slot: a circle
//! where the avatar is and two bars where the name and the status line are
//! (`fork:fluxer_app/src/features/channel/components/MemberListSkeleton.{tsx,module.css}`,
//! `app/components/skeleton/Skeleton.module.css`; member list ranges spec §3.6, §5.4).
//!
//! Static: the original's 3.2 s shimmer is left out, as its reduced-motion look does (D6), so a
//! placeholder needs no redraw loop. A placeholder is not a target: it takes no hover, no click
//! and no menu. Its bar widths are seeded from the row's index (xorshift32, as the original's
//! `SkeletonSeed.ts`), so a row keeps them from frame to frame.

use iced::widget::{column, container, row, space};
use iced::{Alignment, Length, border};

use crate::Element;
use crate::theme::{Theme, palette};

/// `NAME_HEIGHT = '0.625rem'`: the name bar's height.
pub const NAME_BAR: f32 = 10.0;
/// `STATUS_HEIGHT = '0.5rem'`: the status bar's height.
pub const STATUS_BAR: f32 = 8.0;
/// `--skeleton-opacity-default: 0.45`: the circle and the name bar.
pub const OPACITY: f32 = 0.45;
/// `--skeleton-opacity-muted: 0.35`: the status bar (`SkeletonEmphasis.MUTED`).
pub const OPACITY_MUTED: f32 = 0.35;

/// `NAME_WIDTH_MIN = 40`, `NAME_WIDTH_RANGE = 40`: the name bar is 40–80 % of the text
/// column.
const NAME_MIN: f32 = 0.40;
const NAME_RANGE: f32 = 0.40;
/// `STATUS_WIDTH_MIN = 30`, `STATUS_WIDTH_RANGE = 50`: the status bar is 30–80 %.
const STATUS_MIN: f32 = 0.30;
const STATUS_RANGE: f32 = 0.50;
/// `createSkeletonRandom`'s state for a seed of 0.
const ZERO_SEED: u32 = 0x9e37_79b9;

/// The xorshift32 generator of `SkeletonSeed.ts` (`createSkeletonRandom`): numbers in
/// `0.0..1.0`.
struct Random(u32);

impl Random {
    fn new(seed: u32) -> Self {
        Self(if seed == 0 { ZERO_SEED } else { seed })
    }

    fn next(&mut self) -> f32 {
        let mut state = self.0;
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        self.0 = state;
        // `(state >>> 0) / 4294967296`, in f64 so that the largest state stays below 1.
        (f64::from(state) / 4_294_967_296.0) as f32
    }
}

/// The seed of placeholder `row`: the row's index spread over the 32 bits (a Fibonacci hash
/// of `row + 1`, folded), where the original hashes a string key. Without it, the small
/// indices of the first rows would all start the generator near 0 and draw bars of the same
/// width; `+ 1` keeps row 0 off the zero seed's state, which row 1 would otherwise share.
fn seed(row: u64) -> u32 {
    let hash = row.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((hash >> 32) ^ hash) as u32
}

/// The bar widths of placeholder `row`, as fractions of the text column: the name's in
/// `0.40..=0.80` and the status's in `0.30..=0.80`. The same row always has the same widths.
#[must_use]
pub fn widths(row: u64) -> (f32, f32) {
    let mut random = Random::new(seed(row));
    let name = (NAME_MIN + random.next() * NAME_RANGE).clamp(NAME_MIN, NAME_MIN + NAME_RANGE);
    let status =
        (STATUS_MIN + random.next() * STATUS_RANGE).clamp(STATUS_MIN, STATUS_MIN + STATUS_RANGE);
    (name, status)
}

/// What a placeholder row is drawn with: the member list's own metrics, passed in by the list
/// so that a placeholder fills the slot a member row would.
#[derive(Clone, Copy, Debug)]
pub struct RowMetrics {
    /// The row's slot height (44 px in a community's list).
    pub slot: f32,
    /// The row's inline padding (`--member-list-item-padding-inline`).
    pub padding_x: f32,
    /// The avatar's size, and so the circle's.
    pub avatar: f32,
    /// The gap between the avatar and the text (`--member-list-item-content-gap`).
    pub gap: f32,
    /// The name line's height, the name bar centred in it.
    pub name_line: f32,
    /// The status line's height, the status bar centred in it.
    pub status_line: f32,
    /// The row's width.
    pub width: f32,
}

impl RowMetrics {
    /// The width of the text column: the row without its padding, the avatar and the gap.
    #[must_use]
    pub fn text_width(&self) -> f32 {
        (self.width - 2.0 * self.padding_x - self.avatar - self.gap).max(0.0)
    }
}

/// A pill of `width` × `height` in `color`.
fn bar<'a, M: 'a>(width: f32, height: f32, color: fn(&Theme) -> iced::Color) -> Element<'a, M> {
    container(space())
        .width(width)
        .height(height)
        .style(move |theme: &Theme| container::Style {
            background: Some(color(theme).into()),
            border: border::rounded(height / 2.0),
            ..container::Style::default()
        })
        .into()
}

/// A member placeholder for list row `row`: a circle and two bars, centred in the slot. Not a
/// target.
pub fn member_row<'a, M: 'a>(row: u64, metrics: RowMetrics) -> Element<'a, M> {
    let (name, status) = widths(row);
    let text_width = metrics.text_width();
    let line = |bar: Element<'a, M>, height: f32| {
        container(bar)
            .width(text_width)
            .height(height)
            .align_y(Alignment::Center)
    };
    let text = column![
        line(
            bar(name * text_width, NAME_BAR, palette::skeleton),
            metrics.name_line
        ),
        line(
            bar(status * text_width, STATUS_BAR, palette::skeleton_muted),
            metrics.status_line
        ),
    ];
    let circle = container(space())
        .width(metrics.avatar)
        .height(metrics.avatar)
        .style(move |theme: &Theme| container::Style {
            background: Some(palette::skeleton(theme).into()),
            border: border::rounded(metrics.avatar / 2.0),
            ..container::Style::default()
        });
    container(
        row![circle, text]
            .spacing(metrics.gap)
            .align_y(Alignment::Center),
    )
    .padding([0.0, metrics.padding_x])
    .width(metrics.width)
    .height(Length::Fixed(metrics.slot))
    .align_y(Alignment::Center)
    .clip(true)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_range((name, status): (f32, f32)) -> bool {
        (0.40..=0.80).contains(&name) && (0.30..=0.80).contains(&status)
    }

    #[test]
    fn widths_are_in_range_for_every_row() {
        for row in (0..10_000).chain([u64::MAX, u64::MAX - 1, 1 << 32, u64::from(u32::MAX)]) {
            let widths = widths(row);
            assert!(in_range(widths), "row {row}: {widths:?}");
        }
    }

    #[test]
    fn widths_are_stable() {
        for row in [0, 1, 99, 100, 100_000] {
            assert_eq!(widths(row), widths(row));
        }
        let pinned: Vec<(u64, (f32, f32))> = [0, 1, 2, 99, 100_000]
            .into_iter()
            .map(|row| (row, widths(row)))
            .collect();
        assert_eq!(pinned, PINNED.to_vec());
    }

    #[test]
    fn neighbouring_rows_differ() {
        for row in 0..1_000u64 {
            let (a, b) = (widths(row), widths(row + 1));
            assert!(
                (a.0 - b.0).abs() > 1e-4 || (a.1 - b.1).abs() > 1e-4,
                "rows {row} and {}: {a:?} {b:?}",
                row + 1
            );
        }
        // Not all near one width: the first rows spread over the range.
        let names: Vec<f32> = (0..16).map(|row| widths(row).0).collect();
        let spread = names.iter().copied().fold(f32::MIN, f32::max)
            - names.iter().copied().fold(f32::MAX, f32::min);
        assert!(spread > 0.15, "the first rows' name bars: {names:?}");
    }

    #[test]
    fn the_zero_seed_is_the_originals() {
        assert_eq!(Random::new(0).0, ZERO_SEED);
        assert_eq!(seed(u64::MAX), 0);
        assert_ne!(seed(0), seed(1));
    }

    #[test]
    fn the_text_column_never_goes_negative() {
        let metrics = RowMetrics {
            slot: 44.0,
            padding_x: 8.0,
            avatar: 32.0,
            gap: 10.0,
            name_line: 20.0,
            status_line: 14.0,
            width: 20.0,
        };
        assert_eq!(metrics.text_width(), 0.0);
        assert_eq!(
            RowMetrics {
                width: 248.0,
                ..metrics
            }
            .text_width(),
            190.0
        );
    }

    /// Five rows' widths, pinned: a change of the generator moves every placeholder.
    const PINNED: [(u64, (f32, f32)); 5] = [
        (0, (0.588_843_1, 0.714_027_64)),
        (1, (0.777_686_1, 0.627_929_33)),
        (2, (0.423_805_92, 0.332_898_3)),
        (99, (0.520_715_24, 0.396_330_48)),
        (100_000, (0.741_993_67, 0.515_460_4)),
    ];
}
