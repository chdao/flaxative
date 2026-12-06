//! Geometry of the call view's floating picture-in-picture card, without a toolkit
//! (#934; `fork:fluxer_app/src/features/ui/floating_pane/*.ts`,
//! `features/voice/components/pip_overlay/shared.ts`).
//!
//! The card floats over the whole window, [`PIP_EDGE`] from every edge. It can be dragged
//! anywhere inside those bounds; on release it snaps to the corner of the quadrant its
//! top-left point is in (`snapPointToCorner`), and that corner is stored
//! ([`VideoSettings::pip_corner`](super::VideoSettings::pip_corner)). The original adds the
//! native title bar's height at the top; the native window has the system's decorations,
//! so there is nothing to add.

use super::settings::PipCorner;

/// `EDGE_PADDING`: the card keeps this far from the window's edges, in logical pixels.
pub const PIP_EDGE: f32 = 20.0;

/// A press only becomes a drag once the pointer has moved this far from where it went down,
/// so a click stays a click (`PIP_DRAG_THRESHOLD_SQ = 9`).
pub const PIP_DRAG_THRESHOLD: f32 = 3.0;

/// Where the card's top-left point may be (`DragBounds`), in the coordinates of the area it
/// floats over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PipBounds {
    pub min_x: f32,
    pub max_x: f32,
    pub min_y: f32,
    pub max_y: f32,
}

impl PipBounds {
    /// The bounds of a card `card` (width, height) large over an area `area` large, `edge`
    /// from every side (`getDragBounds`). A card too large for the area stays at the
    /// top-left edge.
    #[must_use]
    pub fn new(area: (f32, f32), card: (f32, f32), edge: f32) -> Self {
        let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
        let (min_x, min_y) = (edge, edge);
        Self {
            min_x,
            min_y,
            max_x: (finite(area.0) - finite(card.0) - edge).max(min_x),
            max_y: (finite(area.1) - finite(card.1) - edge).max(min_y),
        }
    }

    /// The card's top-left point in `corner` (`getCornerPoint`).
    #[must_use]
    pub fn corner_point(self, corner: PipCorner) -> (f32, f32) {
        match corner {
            PipCorner::TopLeft => (self.min_x, self.min_y),
            PipCorner::TopRight => (self.max_x, self.min_y),
            PipCorner::BottomRight => (self.max_x, self.max_y),
            PipCorner::BottomLeft => (self.min_x, self.max_y),
        }
    }

    /// `point` kept inside the bounds; a coordinate that is not a number goes to the
    /// minimum.
    #[must_use]
    pub fn clamp(self, point: (f32, f32)) -> (f32, f32) {
        let clamp = |value: f32, min: f32, max: f32| {
            if value.is_finite() {
                value.clamp(min, max)
            } else {
                min
            }
        };
        (
            clamp(point.0, self.min_x, self.max_x),
            clamp(point.1, self.min_y, self.max_y),
        )
    }

    /// The corner a card whose top-left point is at `point` snaps to: the quadrant of the
    /// bounds it is in, the middle counting as right and bottom (`snapPointToCorner`).
    #[must_use]
    pub fn snap(self, point: (f32, f32)) -> PipCorner {
        let (x, y) = self.clamp(point);
        let right = x >= f32::midpoint(self.min_x, self.max_x);
        let bottom = y >= f32::midpoint(self.min_y, self.max_y);
        match (bottom, right) {
            (false, false) => PipCorner::TopLeft,
            (false, true) => PipCorner::TopRight,
            (true, true) => PipCorner::BottomRight,
            (true, false) => PipCorner::BottomLeft,
        }
    }

    /// Where a card that sits in `corner` is while it is dragged by `delta` (pointer now
    /// minus pointer at the press): its corner point moved by `delta`, kept inside.
    #[must_use]
    pub fn dragged(self, corner: PipCorner, delta: (f32, f32)) -> (f32, f32) {
        let (x, y) = self.corner_point(corner);
        self.clamp((x + delta.0, y + delta.1))
    }
}

/// Whether a press that has moved by `delta` is a drag yet ([`PIP_DRAG_THRESHOLD`]).
#[must_use]
pub fn is_drag(delta: (f32, f32)) -> bool {
    delta.0 * delta.0 + delta.1 * delta.1 > PIP_DRAG_THRESHOLD * PIP_DRAG_THRESHOLD
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 320 × 180 card over a 1280 × 720 window.
    fn window() -> PipBounds {
        PipBounds::new((1280.0, 720.0), (320.0, 180.0), PIP_EDGE)
    }

    #[test]
    fn bounds_keep_the_edge() {
        let bounds = window();
        assert_eq!(bounds.corner_point(PipCorner::TopLeft), (20.0, 20.0));
        assert_eq!(bounds.corner_point(PipCorner::BottomRight), (940.0, 520.0));
        assert_eq!(bounds.corner_point(PipCorner::TopRight), (940.0, 20.0));
        assert_eq!(bounds.corner_point(PipCorner::BottomLeft), (20.0, 520.0));
    }

    #[test]
    fn a_card_larger_than_the_area_stays_at_the_top_left() {
        let bounds = PipBounds::new((200.0, 100.0), (320.0, 180.0), PIP_EDGE);
        assert_eq!(bounds.corner_point(PipCorner::BottomRight), (20.0, 20.0));
        let bounds = PipBounds::new((f32::NAN, f32::INFINITY), (320.0, 180.0), PIP_EDGE);
        assert_eq!(bounds.corner_point(PipCorner::BottomRight), (20.0, 20.0));
    }

    #[test]
    fn release_snaps_to_the_quadrant() {
        let bounds = window();
        // The middle is at (480, 270).
        assert_eq!(bounds.snap((100.0, 100.0)), PipCorner::TopLeft);
        assert_eq!(bounds.snap((700.0, 100.0)), PipCorner::TopRight);
        assert_eq!(bounds.snap((100.0, 400.0)), PipCorner::BottomLeft);
        assert_eq!(bounds.snap((900.0, 500.0)), PipCorner::BottomRight);
        assert_eq!(bounds.snap((480.0, 270.0)), PipCorner::BottomRight);
        assert_eq!(bounds.snap((479.0, 269.0)), PipCorner::TopLeft);
        // Outside the bounds counts as their edge; not a number as the minimum.
        assert_eq!(bounds.snap((-500.0, 5000.0)), PipCorner::BottomLeft);
        assert_eq!(bounds.snap((f32::NAN, f32::NAN)), PipCorner::TopLeft);
    }

    #[test]
    fn dragging_from_a_corner_moves_the_card_inside() {
        let bounds = window();
        // From bottom right, dragged up and left past the middle: top left.
        let at = bounds.dragged(PipCorner::BottomRight, (-800.0, -400.0));
        assert_eq!(at, (140.0, 120.0));
        assert_eq!(bounds.snap(at), PipCorner::TopLeft);
        // Dragged past the window: held at the edge.
        assert_eq!(
            bounds.dragged(PipCorner::TopLeft, (-100.0, 5000.0)),
            (20.0, 520.0)
        );
        // A short move stays in its corner.
        let at = bounds.dragged(PipCorner::BottomRight, (-200.0, -100.0));
        assert_eq!(bounds.snap(at), PipCorner::BottomRight);
    }

    #[test]
    fn a_press_becomes_a_drag_after_three_pixels() {
        assert!(!is_drag((0.0, 0.0)));
        assert!(!is_drag((3.0, 0.0)));
        assert!(!is_drag((2.0, 2.0)));
        assert!(is_drag((3.0, 1.0)));
        assert!(is_drag((0.0, -4.0)));
    }
}
