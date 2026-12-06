//! The player's keyboard focus (#475): the original's player container has a `tabIndex`, so a
//! click on it focuses it and `useMediaKeyboard.ts` takes the keys while it holds the focus,
//! wherever the pointer goes; a click anywhere else takes the focus away. iced has no focus
//! for a group of widgets, so [`focus_area`] watches the presses itself: a press (or a touch)
//! on the player publishes `on_focus` unless it is focused already, one anywhere else while
//! it is focused publishes `on_blur`. Either is published even when a widget inside, or
//! another one, takes the press, and the press goes on as it would have.
//!
//! ```text
//! focus_area(player, focused, Message::Focus(id), Message::Blur(id))
//! ```

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::{Element as IcedElement, Event, Length, Rectangle, Size, Vector, mouse, touch};

use crate::Element;
use crate::theme::Theme;

/// `content` that publishes `on_focus` for a press on it and, while `focused`, `on_blur` for
/// one anywhere else.
pub fn focus_area<'a, M: Clone + 'a>(
    content: Element<'a, M>,
    focused: bool,
    on_focus: M,
    on_blur: M,
) -> Element<'a, M> {
    IcedElement::new(FocusArea {
        content,
        focused,
        on_focus,
        on_blur,
    })
}

/// What a press means for the area: `Some(true)` focuses it, `Some(false)` blurs it.
#[must_use]
pub fn press_effect(focused: bool, inside: bool) -> Option<bool> {
    match (focused, inside) {
        (false, true) => Some(true),
        (true, false) => Some(false),
        _ => None,
    }
}

struct FocusArea<'a, M> {
    content: Element<'a, M>,
    focused: bool,
    on_focus: M,
    on_blur: M,
}

impl<M: Clone> Widget<M, Theme, iced::Renderer> for FocusArea<'_, M> {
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
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let pressed = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(_))
                | Event::Touch(touch::Event::FingerPressed { .. })
        );
        if pressed {
            let inside = cursor.is_over(layout.bounds());
            match press_effect(self.focused, inside) {
                Some(true) => shell.publish(self.on_focus.clone()),
                Some(false) => shell.publish(self.on_blur.clone()),
                None => {}
            }
        }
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
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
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
    use super::press_effect;

    #[test]
    fn a_press_focuses_inside_and_blurs_outside() {
        assert_eq!(press_effect(false, true), Some(true));
        assert_eq!(press_effect(true, false), Some(false));
        assert_eq!(press_effect(true, true), None);
        assert_eq!(press_effect(false, false), None);
    }
}
