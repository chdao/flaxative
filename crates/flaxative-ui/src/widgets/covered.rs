//! A screen under a layer that covers it ([`covered`]): the lightbox (#610), the modals
//! (#646), the context menus and the popouts (#660) are drawn over the main screen, and
//! nothing of it may float over them or take the pointer.

use iced::{Size, Vector, mouse};

use crate::Element;
use crate::theme::Theme;

/// `screen` as an overlay's layer has it while the overlay is closed: alone in a stack.
/// Open, the layer is a stack with the (covered) screen first and the overlay above it; a
/// closed one keeps that shape, so that the overlay opening or closing leaves the screen's
/// widget state alone: a focused text field keeps its focus, a list its scroll (#485, #552).
pub fn alone<'a, M: 'a>(screen: Element<'a, M>) -> Element<'a, M> {
    iced::widget::stack![screen].into()
}

/// `screen` under a layer that covers it (the lightbox, #610; a modal, #646; a context
/// menu or a popout, #660): drawn, with
/// its widget state kept. What floats over the screen (the hover bar of a message,
/// tooltips) is an iced overlay, which a stack draws over every layer, so the covered
/// screen has none; and the pointer is never over it, so nothing under the layer is
/// hovered.
pub fn covered<'a, M: 'a>(screen: Element<'a, M>) -> Element<'a, M> {
    Element::new(Covered { screen })
}

struct Covered<'a, M> {
    screen: Element<'a, M>,
}

impl<M> iced::advanced::Widget<M, Theme, iced::Renderer> for Covered<'_, M> {
    // The screen's own tree, so that covering it keeps its widgets' state.
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.screen.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.screen.as_widget().state()
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        self.screen.as_widget().children()
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        self.screen.as_widget().diff(tree);
    }

    fn size(&self) -> Size<iced::Length> {
        self.screen.as_widget().size()
    }

    fn size_hint(&self) -> Size<iced::Length> {
        self.screen.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.screen.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.screen
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, M>,
        viewport: &iced::Rectangle,
    ) {
        self.screen.as_widget_mut().update(
            tree,
            event,
            layout,
            cursor.levitate(),
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        self.screen.as_widget().draw(
            tree,
            renderer,
            theme,
            style,
            layout,
            cursor.levitate(),
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        _tree: &iced::advanced::widget::Tree,
        _layout: iced::advanced::Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &iced::Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        mouse::Interaction::None
    }

    fn overlay<'b>(
        &'b mut self,
        _tree: &'b mut iced::advanced::widget::Tree,
        _layout: iced::advanced::Layout<'b>,
        _renderer: &iced::Renderer,
        _viewport: &iced::Rectangle,
        _translation: Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, M, Theme, iced::Renderer>> {
        None
    }
}
