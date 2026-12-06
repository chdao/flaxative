//! A hover target that remembers what it was entered as ([`keyed_hover`]): the member list's
//! rows (member cosmetics plan Task 24, review of PR #1463, finding 2).
//!
//! iced keeps a widget's state by its place in the tree, so a `mouse_area` in a list that
//! changes under a still pointer (a member above comes online) keeps "hovered" for the row
//! now drawn in its place, never enters it, and sends that row's exit when the pointer
//! leaves: the row first entered stays hovered. This target keeps the key it entered with
//! and its exit names that key; when the key drawn in its place changes while it is
//! hovered, the next event (a pointer move, a redraw) leaves the old key and enters the new.
//! A keyed column does not help: iced's keyed diff only follows a change at the start or the
//! end of the list.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Event, Length, Rectangle, Size, Vector};

use crate::Element;
use crate::theme::Theme;

/// `content`, a hover target for `key`: `on_enter(key)` when the pointer comes over it,
/// `on_exit(entered)` when it leaves, with the key it was entered as.
pub fn keyed_hover<'a, M, K>(
    content: impl Into<Element<'a, M>>,
    key: K,
    on_enter: impl Fn(K) -> M + 'a,
    on_exit: impl Fn(K) -> M + 'a,
) -> Element<'a, M>
where
    M: 'a,
    K: Copy + PartialEq + 'static,
{
    Element::new(KeyedHover {
        content: content.into(),
        key,
        on_enter: Box::new(on_enter),
        on_exit: Box::new(on_exit),
    })
}

struct KeyedHover<'a, M, K> {
    content: Element<'a, M>,
    key: K,
    on_enter: Box<dyn Fn(K) -> M + 'a>,
    on_exit: Box<dyn Fn(K) -> M + 'a>,
}

/// The key the target was entered as, while the pointer is over it.
struct Entered<K>(Option<K>);

impl<M, K> Widget<M, Theme, iced::Renderer> for KeyedHover<'_, M, K>
where
    K: Copy + PartialEq + 'static,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Entered<K>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Entered::<K>(None))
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

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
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
        // Tracked on every event, captured or not: hovering is passive.
        let over = cursor.is_over(layout.bounds());
        let Entered(entered) = tree.state.downcast_mut::<Entered<K>>();
        if let Some(was) = *entered
            && (!over || was != self.key)
        {
            shell.publish((self.on_exit)(was));
            *entered = None;
        }
        if over && entered.is_none() {
            shell.publish((self.on_enter)(self.key));
            *entered = Some(self.key);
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
