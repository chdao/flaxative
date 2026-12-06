//! One of two layouts by the width it is given ([`width_switch`]): a CSS container query
//! (`@container (max-width: …)`), such as the channel header's with the thread panel open
//! (`ChannelHeader.module.css`, #656).
//!
//! Both children are kept in the tree; only the one chosen at the last layout is laid out
//! again, drawn and given events, operations and overlays.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Event, Length, Rectangle, Size, Vector};

use crate::Element;
use crate::theme::Theme;

/// `wide`, or `narrow` while the width it may take is at most `narrow_max`.
pub fn width_switch<'a, M: 'a>(
    narrow_max: f32,
    wide: impl Into<Element<'a, M>>,
    narrow: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    Element::new(WidthSwitch {
        narrow_max,
        children: [wide.into(), narrow.into()],
    })
}

/// Whether a `width` wide space takes the narrow layout.
#[must_use]
pub fn is_narrow(width: f32, narrow_max: f32) -> bool {
    width <= narrow_max
}

struct WidthSwitch<'a, M> {
    narrow_max: f32,
    children: [Element<'a, M>; 2],
}

/// The child chosen at the last layout: 0 wide, 1 narrow.
#[derive(Default)]
struct Chosen(usize);

impl<M> WidthSwitch<'_, M> {
    fn chosen(tree: &Tree) -> usize {
        tree.state.downcast_ref::<Chosen>().0
    }
}

impl<M> Widget<M, Theme, iced::Renderer> for WidthSwitch<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Chosen>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Chosen::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        self.children[0].as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.children[0].as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let index = usize::from(is_narrow(limits.max().width, self.narrow_max));
        tree.state.downcast_mut::<Chosen>().0 = index;
        self.children[index]
            .as_widget_mut()
            .layout(&mut tree.children[index], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let index = Self::chosen(tree);
        self.children[index].as_widget_mut().operate(
            &mut tree.children[index],
            layout,
            renderer,
            operation,
        );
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
        let index = Self::chosen(tree);
        self.children[index].as_widget_mut().update(
            &mut tree.children[index],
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
        let index = Self::chosen(tree);
        self.children[index].as_widget().mouse_interaction(
            &tree.children[index],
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
        let index = Self::chosen(tree);
        self.children[index].as_widget().draw(
            &tree.children[index],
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
        let index = Self::chosen(tree);
        self.children[index].as_widget_mut().overlay(
            &mut tree.children[index],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
