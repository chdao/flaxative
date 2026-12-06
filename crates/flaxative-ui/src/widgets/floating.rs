//! A card that floats over the area it is put in, sits in one of its corners and can be
//! dragged to another (#934; the picture-in-picture card's drag of
//! `fork:fluxer_app/src/features/voice/components/pip_overlay/PiPOverlayInner.tsx`).
//!
//! The widget fills its area and places its content, laid out at its own size, in the
//! corner it is given, [`PIP_EDGE`] from the edges. A left press on the content that no
//! widget inside took (a button takes its own) starts a drag once the pointer has moved
//! [`PIP_DRAG_THRESHOLD`](flaxative_core::voice::call_view::PIP_DRAG_THRESHOLD); the card
//! follows the pointer inside the area and, on release, snaps to the corner of the quadrant
//! it is in ([`PipBounds::snap`]), which `on_drop` reports. A press without a drag does
//! nothing more than it did before. The drag lives in the widget's state, so a move does
//! not rebuild the screen; only the drop is a message. Until the caller hands the new
//! corner back, the card stays where it was dropped.
//!
//! Outside the card, the area lets events and the pointer through to what is under it.

use flaxative_core::voice::PipCorner;
use flaxative_core::voice::call_view::{PIP_EDGE, PipBounds, is_drag};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::{Element as IcedElement, Event, Length, Point, Rectangle, Size, Vector, mouse};

use crate::Element;
use crate::theme::Theme;

/// `content` floating in `corner` of the area this is put in; `on_drop` tells where the user
/// dropped it.
pub fn floating<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    corner: PipCorner,
    on_drop: impl Fn(PipCorner) -> M + 'a,
) -> Element<'a, M> {
    IcedElement::new(Floating {
        content: content.into(),
        corner,
        on_drop: Box::new(on_drop),
    })
}

struct Floating<'a, M> {
    content: Element<'a, M>,
    corner: PipCorner,
    on_drop: Box<dyn Fn(PipCorner) -> M + 'a>,
}

/// The drag in progress.
#[derive(Debug, Default)]
struct State {
    /// Where the left button went down on the card, in window coordinates.
    pressed: Option<Point>,
    /// How far the pointer has moved from there, once the press is a drag.
    moved: Option<Vector>,
    /// The corner the card was dropped in, until the caller's corner says the same.
    dropped: Option<PipCorner>,
}

impl State {
    fn corner(&self, given: PipCorner) -> PipCorner {
        self.dropped.unwrap_or(given)
    }
}

impl<M> Floating<'_, M> {
    fn bounds(area: Rectangle, card: Size) -> PipBounds {
        PipBounds::new(
            (area.width, area.height),
            (card.width, card.height),
            PIP_EDGE,
        )
    }
}

impl<M> Widget<M, Theme, iced::Renderer> for Floating<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
        let state = tree.state.downcast_mut::<State>();
        if state.dropped == Some(self.corner) {
            state.dropped = None;
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let area = limits.width(Length::Fill).height(Length::Fill).max();
        let card = self.content.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(Size::ZERO, area),
        );
        let bounds = Self::bounds(Rectangle::with_size(area), card.size());
        let state = tree.state.downcast_ref::<State>();
        let corner = state.corner(self.corner);
        let (x, y) = match state.moved {
            Some(moved) => bounds.dragged(corner, (moved.x, moved.y)),
            None => bounds.corner_point(corner),
        };
        layout::Node::with_children(area, vec![card.move_to(Point::new(x, y))])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(card) = layout.children().next() {
            self.content
                .as_widget_mut()
                .operate(&mut tree.children[0], card, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let Some(card) = layout.children().next() else {
            return;
        };
        let dragging = tree.state.downcast_ref::<State>().moved.is_some();
        if !dragging {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                card,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
        let state = tree.state.downcast_mut::<State>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if shell.is_event_captured() {
                    return;
                }
                if let Some(at) = cursor.position_over(card.bounds()) {
                    state.pressed = Some(at);
                    state.moved = None;
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let Some(pressed) = state.pressed else {
                    return;
                };
                let moved = *position - pressed;
                if state.moved.is_some() || is_drag((moved.x, moved.y)) {
                    state.moved = Some(moved);
                    shell.invalidate_layout();
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.pressed.take().is_none() {
                    return;
                }
                let Some(moved) = state.moved.take() else {
                    return;
                };
                // In the area's own coordinates, as the layout placed the card.
                let bounds = Self::bounds(layout.bounds(), card.bounds().size());
                let corner =
                    bounds.snap(bounds.dragged(state.corner(self.corner), (moved.x, moved.y)));
                state.dropped = Some(corner);
                shell.publish((self.on_drop)(corner));
                shell.invalidate_layout();
                shell.request_redraw();
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let Some(card) = layout.children().next() else {
            return mouse::Interaction::None;
        };
        if tree.state.downcast_ref::<State>().moved.is_some() {
            return mouse::Interaction::Grabbing;
        }
        if !cursor.is_over(card.bounds()) {
            return mouse::Interaction::None;
        }
        match self.content.as_widget().mouse_interaction(
            &tree.children[0],
            card,
            cursor,
            viewport,
            renderer,
        ) {
            mouse::Interaction::None | mouse::Interaction::Idle => mouse::Interaction::Grab,
            other => other,
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(card) = layout.children().next() {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                card,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        let card = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            card,
            renderer,
            viewport,
            translation,
        )
    }
}
