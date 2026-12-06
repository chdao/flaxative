//! Where the panel goes on an output (spec §5.2): pure and table-tested. Wayland needs only
//! the corner as an anchor; X11 and Windows place the window at [`origin`].

use flaxative_core::overlay::{OverlayCorner, OverlayOutput};

/// A rectangle on the desktop: an output's, in the units the back end places windows in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl From<&OverlayOutput> for Rect {
    fn from(output: &OverlayOutput) -> Self {
        Self {
            x: output.x,
            y: output.y,
            width: output.width,
            height: output.height,
        }
    }
}

/// The top-left corner of a `size` panel in `corner` of `output`, `margins` (horizontal,
/// vertical) from its edges.
///
/// The panel stays on the output: where the margin would push it past the far edge it is
/// brought back onto the output, and a panel larger than the output starts at its top-left
/// edge on that axis.
#[must_use]
pub fn origin(
    corner: OverlayCorner,
    margins: (u32, u32),
    output: Rect,
    size: (u32, u32),
) -> (i32, i32) {
    let leading = matches!(corner, OverlayCorner::TopLeft | OverlayCorner::BottomLeft);
    let top = matches!(corner, OverlayCorner::TopLeft | OverlayCorner::TopRight);
    (
        axis(output.x, output.width, size.0, margins.0, leading),
        axis(output.y, output.height, size.1, margins.1, top),
    )
}

/// One axis of [`origin`]: from `start` (or the far end) of a span of `length`.
fn axis(start: i32, length: u32, size: u32, margin: u32, from_start: bool) -> i32 {
    let start = i64::from(start);
    let last = start + i64::from(length) - i64::from(size);
    let wanted = if from_start {
        start + i64::from(margin)
    } else {
        last - i64::from(margin)
    };
    let placed = if last < start {
        start
    } else {
        wanted.clamp(start, last)
    };
    i32::try_from(placed).unwrap_or(if placed < 0 { i32::MIN } else { i32::MAX })
}
