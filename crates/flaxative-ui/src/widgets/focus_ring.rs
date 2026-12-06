//! The focus ring of the chat text area (`ui/focus_ring/FocusRing.module.css`,
//! `LexicalComposerInput.tsx:766-771`): while "Show focus ring on chat text area" is on and
//! the box holds the keyboard focus, a 4 px ring in `--focus-primary` around it, 2 px of it
//! over the box's edge (`box-shadow: 0 0 0 0.25rem`, `offset={-2}`).
//!
//! The original draws focus rings only in its keyboard mode (`FocusRingManager.ringsEnabled`
//! follows `KeyboardMode.keyboardModeEnabled`): Tab turns it on, a pointer press turns it off
//! (`KeyboardModeListener.ts`). This client has no keyboard mode yet (Settings spec row 59),
//! so the ring keeps that rule for itself: a Tab key press anywhere in the window starts it,
//! a mouse button press ends it.
//!
//! ```text
//! focus_ring(composer_box, enabled, radius)
//! ```

use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, key};
use iced::{Border, Color, Event, Length, Rectangle, Size, Vector, mouse};

use crate::Element;
use crate::theme::{Theme, palette};

/// `box-shadow: 0 0 0 0.25rem`: the ring's width.
pub const RING_WIDTH: f32 = 4.0;
/// `offset={-2}`: the ring starts this far inside the box's edge.
pub const RING_INSET: f32 = 2.0;

/// `content` (the composer's rounded box, `radius` its corner) with the focus ring around it
/// while `enabled`, a widget inside it has the keyboard focus, and the keyboard is in use.
pub fn focus_ring<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    enabled: bool,
    radius: f32,
) -> Element<'a, Message> {
    Element::new(FocusRing {
        content: content.into(),
        enabled,
        radius,
    })
}

/// Whether the ring shows, from the state the widget keeps between frames.
#[must_use]
pub fn shows(enabled: bool, keyboard_mode: bool, focused: bool) -> bool {
    enabled && keyboard_mode && focused
}

struct FocusRing<'a, Message> {
    content: Element<'a, Message>,
    enabled: bool,
    radius: f32,
}

/// What the ring keeps between frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct State {
    /// Tab was pressed since the last mouse button press.
    keyboard_mode: bool,
    /// A widget inside holds the keyboard focus.
    focused: bool,
}

/// Finds whether any focusable widget inside has the focus.
#[derive(Default)]
struct AnyFocused {
    found: bool,
}

impl Operation for AnyFocused {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        if !self.found {
            operate(self);
        }
    }

    fn focusable(
        &mut self,
        _id: Option<&Id>,
        _bounds: Rectangle,
        state: &mut dyn iced::advanced::widget::operation::Focusable,
    ) {
        self.found |= state.is_focused();
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for FocusRing<'_, Message> {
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
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let before = *tree.state.downcast_ref::<State>();
        let mut after = before;
        match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Tab),
                ..
            }) => after.keyboard_mode = true,
            Event::Mouse(mouse::Event::ButtonPressed(_)) => after.keyboard_mode = false,
            _ => {}
        }
        let mut finder = AnyFocused::default();
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, &mut finder);
        after.focused = finder.found;
        if after != before {
            *tree.state.downcast_mut::<State>() = after;
            if shows(self.enabled, before.keyboard_mode, before.focused)
                != shows(self.enabled, after.keyboard_mode, after.focused)
            {
                shell.request_redraw();
            }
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
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let state = tree.state.downcast_ref::<State>();
        if shows(self.enabled, state.keyboard_mode, state.focused) {
            let ring = layout.bounds().expand(RING_WIDTH - RING_INSET);
            renderer::Renderer::fill_quad(
                renderer,
                renderer::Quad {
                    bounds: ring,
                    border: Border {
                        color: palette::FOCUS_PRIMARY,
                        width: RING_WIDTH,
                        radius: (self.radius + RING_WIDTH - RING_INSET).into(),
                    },
                    ..renderer::Quad::default()
                },
                Color::TRANSPARENT,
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
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_needs_the_switch_the_keyboard_and_the_focus() {
        assert!(shows(true, true, true));
        assert!(!shows(false, true, true));
        assert!(!shows(true, false, true));
        assert!(!shows(true, true, false));
    }
}
