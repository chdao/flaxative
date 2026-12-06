//! Two panes side by side with a draggable boundary: the first has a width the user can
//! change by dragging its right edge, the second takes the rest; or, [`trailing`], the
//! second has the width and is dragged by its left edge (the thread side panel).
//!
//! [`trailing`]: ResizableSplit::trailing
//!
//! The widget does not own the width. While the edge is dragged it reports the width the
//! pointer asks for (clamped to the allowed range) through `on_resize`, and draws whatever
//! width it is built with next. Only the drag itself (which button is down, and where the
//! edge was grabbed) lives in the widget tree.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::{Event, Length, Point, Rectangle, Size, Vector, mouse};

use crate::Element;
use crate::theme::Theme;

/// How far to either side of the boundary the pointer grabs it.
pub const GRAB_MARGIN: f32 = 4.0;

/// See the module documentation.
pub struct ResizableSplit<'a, Message> {
    /// The resizable pane, then the one that fills the rest.
    panes: [Element<'a, Message>; 2],
    width: f32,
    min: f32,
    max: f32,
    /// The second pane has the width, not the first.
    trailing: bool,
    on_resize: Box<dyn Fn(u16) -> Message + 'a>,
}

/// A split whose `first` pane is `width` logical pixels wide and can be dragged between
/// `min` and `max`; `on_resize` gets the width asked for while the edge is dragged.
pub fn resizable_split<'a, Message>(
    first: impl Into<Element<'a, Message>>,
    second: impl Into<Element<'a, Message>>,
    width: u16,
    (min, max): (u16, u16),
    on_resize: impl Fn(u16) -> Message + 'a,
) -> ResizableSplit<'a, Message> {
    ResizableSplit {
        panes: [first.into(), second.into()],
        width: f32::from(width),
        min: f32::from(min),
        max: f32::from(max.max(min)),
        trailing: false,
        on_resize: Box::new(on_resize),
    }
}

/// The width a pointer at `pointer_x` asks for from a [trailing](ResizableSplit::trailing)
/// split that ends at `end_x`, when its edge was grabbed `grab_offset` pixels right of where
/// it was.
#[must_use]
pub fn requested_trailing_width(
    pointer_x: f32,
    end_x: f32,
    grab_offset: f32,
    min: u16,
    max: u16,
) -> u16 {
    requested_width(-pointer_x, -end_x, -grab_offset, min, max)
}

/// The width a pointer at `pointer_x` asks for, when the split starts at `origin_x` and the
/// edge was grabbed `grab_offset` pixels right of where it was.
#[must_use]
pub fn requested_width(pointer_x: f32, origin_x: f32, grab_offset: f32, min: u16, max: u16) -> u16 {
    let width = (pointer_x - origin_x - grab_offset)
        .round()
        .clamp(f32::from(min), f32::from(max.max(min)));
    // Clamped to the range of two `u16`s (NaN clamps to NaN and casts to 0, then `max`).
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value was just clamped between two u16s"
    )]
    let width = width as u16;
    width.clamp(min, max.max(min))
}

/// The drag in progress: how far right of the boundary the pointer grabbed it.
#[derive(Clone, Copy, Debug, Default)]
struct State {
    grab_offset: Option<f32>,
}

impl<Message> ResizableSplit<'_, Message> {
    /// The second pane has the width (between `min` and `max`) and the first takes the
    /// rest; the second pane's left edge is dragged.
    #[must_use]
    pub fn trailing(mut self) -> Self {
        self.trailing = true;
        self
    }

    /// Where the boundary is, from the split's left edge.
    fn boundary(&self, available: f32) -> f32 {
        let width = self.first_width(available);
        if self.trailing {
            available - width
        } else {
            width
        }
    }

    /// The strip around the boundary that starts a drag.
    fn handle(&self, bounds: Rectangle) -> Rectangle {
        Rectangle {
            x: bounds.x + self.boundary(bounds.width) - GRAB_MARGIN,
            y: bounds.y,
            width: GRAB_MARGIN * 2.0,
            height: bounds.height,
        }
    }

    /// The resizable pane's width inside `available`: never wider than the split itself.
    fn first_width(&self, available: f32) -> f32 {
        self.width.clamp(self.min, self.max).min(available)
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for ResizableSplit<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.panes.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.panes);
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
        let size = limits.max();
        let first_width = self.boundary(size.width);
        let [first, second] = &mut self.panes;
        let [first_tree, second_tree] = tree.children.as_mut_slice() else {
            return layout::Node::new(size);
        };

        let first_size = Size::new(first_width, size.height);
        let first_node = first.as_widget_mut().layout(
            first_tree,
            renderer,
            &layout::Limits::new(Size::ZERO, first_size),
        );
        let second_size = Size::new((size.width - first_width).max(0.0), size.height);
        let second_node = second
            .as_widget_mut()
            .layout(
                second_tree,
                renderer,
                &layout::Limits::new(Size::ZERO, second_size),
            )
            .move_to(Point::new(first_width, 0.0));

        layout::Node::with_children(size, vec![first_node, second_node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            self.panes
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .for_each(|((pane, state), layout)| {
                    pane.as_widget_mut()
                        .operate(state, layout, renderer, operation);
                });
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let handle = self.handle(bounds);
        let state = tree.state.downcast_mut::<State>();

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(position) = cursor.position_over(handle) {
                    state.grab_offset = Some(position.x - (handle.x + GRAB_MARGIN));
                    shell.capture_event();
                    // The press belongs to the edge, not to what is under it.
                    return;
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.grab_offset = None;
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(grab_offset) = state.grab_offset {
                    // Both bounds were built from `u16`s in `resizable_split`.
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "min and max are u16 values stored as f32"
                    )]
                    let (min, max) = (self.min as u16, self.max as u16);
                    let width = if self.trailing {
                        requested_trailing_width(
                            position.x,
                            bounds.x + bounds.width,
                            grab_offset,
                            min,
                            max,
                        )
                    } else {
                        requested_width(position.x, bounds.x, grab_offset, min, max)
                    };
                    if (f32::from(width) - self.width).abs() >= 1.0 {
                        shell.publish((self.on_resize)(width));
                    }
                    shell.capture_event();
                    // The panes do not see the pointer while the edge is dragged.
                    return;
                }
            }
            _ => {}
        }

        for ((pane, tree), layout) in self
            .panes
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            pane.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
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
        let dragging = tree.state.downcast_ref::<State>().grab_offset.is_some();
        if dragging || cursor.is_over(self.handle(layout.bounds())) {
            return mouse::Interaction::ResizingHorizontally;
        }
        self.panes
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((pane, tree), layout)| {
                pane.as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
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
        for ((pane, tree), layout) in self.panes.iter().zip(&tree.children).zip(layout.children()) {
            if let Some(visible) = layout.bounds().intersection(viewport) {
                pane.as_widget()
                    .draw(tree, renderer, theme, style, layout, cursor, &visible);
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        overlay::from_children(
            &mut self.panes,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<ResizableSplit<'a, Message>> for Element<'a, Message> {
    fn from(split: ResizableSplit<'a, Message>) -> Self {
        Element::new(split)
    }
}

#[cfg(test)]
mod tests {
    use super::{requested_trailing_width, requested_width};

    #[test]
    fn requested_trailing_width_follows_the_pointer_from_the_right() {
        // The split ends at x = 1280; the edge was grabbed 2 px right of the boundary.
        assert_eq!(
            requested_trailing_width(1280.0 - 450.0 + 2.0, 1280.0, 2.0, 360, 900),
            450
        );
        assert_eq!(requested_trailing_width(1280.0, 1280.0, 0.0, 360, 900), 360);
        assert_eq!(requested_trailing_width(0.0, 1280.0, 0.0, 360, 900), 900);
    }

    #[test]
    fn requested_width_follows_the_pointer_within_the_range() {
        // The split starts at x = 72 (after the guild rail); the edge was grabbed 2 px
        // right of the boundary.
        assert_eq!(
            requested_width(72.0 + 300.0 + 2.0, 72.0, 2.0, 200, 480),
            300
        );
        assert_eq!(requested_width(72.0 + 250.4, 72.0, 0.0, 200, 480), 250);
        assert_eq!(requested_width(0.0, 72.0, 0.0, 200, 480), 200);
        assert_eq!(requested_width(5_000.0, 72.0, 0.0, 200, 480), 480);
        assert_eq!(requested_width(f32::NAN, 72.0, 0.0, 200, 480), 200);
        // A range given the wrong way round collapses to its lower bound.
        assert_eq!(requested_width(300.0, 0.0, 0.0, 200, 100), 200);
    }
}
