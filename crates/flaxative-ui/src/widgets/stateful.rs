//! A widget with a state of its own: what a field remembers between frames that is not the
//! value it edits (the text being typed in the colour field before it is committed, the
//! query of a searchable select and whether its list is open, the multi-line field's
//! cursor and selection). The form widgets of `widgets::{color_field, form, text_input}`
//! are built on it, so that their callers keep only the value, as with iced's own widgets.
//!
//! [`Stateful`] keeps a state `S` in the widget tree. Its content is drawn from the state
//! by `view`, publishing inner messages `I`; `update` takes each inner message into the
//! state and may answer with a message `M` for the caller. `sync` runs on every rebuild of
//! the view, so the state follows a value the caller changed.
//!
//! iced's widgets remember their status (hovered, disabled) in the widget itself, set when
//! they see the frame's `RedrawRequested` and read when they are drawn: a content built anew
//! for the drawing would look disabled. So a content that owns its data
//! ([`Stateful::owned`]) is built once and kept until the state changes. A content that
//! borrows the state ([`Stateful::new`]: a text editor borrows its `Content`) is built for
//! each call; it must not hold a widget that is styled from that status (a text editor is
//! not: it falls back to "active").
//!
//! An optional `overlay` floats under the content (a dropdown, a popover): it is drawn from
//! a snapshot of the state, so its own messages go through `update` as well. A press outside
//! both, or Escape, sends the `dismiss` message. The runtime asks for the overlay again
//! before drawing it, so it is kept, as the owned content is, until the state changes: the
//! overlay that is drawn is the one that saw the frame's events.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, key};
use iced::window::RedrawRequest;
use iced::{Event, Length, Point, Rectangle, Size, Vector, mouse};

use crate::Element;
use crate::theme::Theme;

/// The gap between the content and its overlay (`Popover offset={8}`).
pub const OVERLAY_GAP: f32 = 8.0;

/// A content that borrows the state.
type BorrowedView<'a, S, I> = Box<dyn for<'b> Fn(&'b S) -> Element<'b, I> + 'a>;
/// A content that owns its data.
type OwnedView<'a, S, I> = Box<dyn Fn(&S) -> Element<'a, I> + 'a>;

/// How the content is drawn from the state.
enum View<'a, S, I> {
    /// Borrowing the state: built for each call.
    Borrowed(BorrowedView<'a, S, I>),
    /// Owning its data: built once, kept in [`Stateful::cache`] until the state changes.
    Owned(OwnedView<'a, S, I>),
}
type Update<'a, S, I, M> = Box<dyn Fn(&mut S, I) -> Option<M> + 'a>;
type OverlayView<'a, S, I> = Box<dyn Fn(&S, Rectangle) -> Option<Element<'a, I>> + 'a>;

/// A widget drawn from a state of its own. See the module documentation.
pub struct Stateful<'a, S, I, M> {
    init: Box<dyn Fn() -> S + 'a>,
    sync: Box<dyn Fn(&mut S) + 'a>,
    view: View<'a, S, I>,
    /// The owned content, built from the state as it is now.
    cache: Option<Element<'a, I>>,
    update: Update<'a, S, I, M>,
    overlay: Option<OverlayView<'a, S, I>>,
    /// The overlay built from the state as it is now, with the anchor it was built for.
    floating: Option<(Rectangle, Element<'a, I>)>,
    /// Sent for a press inside the content (before the content sees it).
    on_press: Option<I>,
    /// Sent for a press outside the content and its overlay.
    on_press_outside: Option<I>,
    /// Sent for Escape while the overlay is open.
    dismiss: Option<I>,
    width: Length,
    height: Length,
}

/// What the tree keeps: the state, and whether it changed since the content was laid out.
struct Holder<S> {
    state: S,
    /// The state changed after the last layout: the content of the last layout is not the
    /// one the state draws any more, so nothing is drawn until the next layout.
    stale: bool,
}

impl<'a, S: 'static, I: Clone + 'a, M: 'a> Stateful<'a, S, I, M> {
    /// A widget whose state starts as `init()` and whose content is `view(&state)`, which
    /// borrows the state; `update` takes in the content's messages.
    pub fn new(
        init: impl Fn() -> S + 'a,
        view: impl for<'b> Fn(&'b S) -> Element<'b, I> + 'a,
        update: impl Fn(&mut S, I) -> Option<M> + 'a,
    ) -> Self {
        Self::with_view(init, View::Borrowed(Box::new(view)), update)
    }

    /// [`Stateful::new`] with a content that owns what it shows (it copies it from the
    /// state), so that it is kept between calls.
    pub fn owned(
        init: impl Fn() -> S + 'a,
        view: impl Fn(&S) -> Element<'a, I> + 'a,
        update: impl Fn(&mut S, I) -> Option<M> + 'a,
    ) -> Self {
        Self::with_view(init, View::Owned(Box::new(view)), update)
    }

    fn with_view(
        init: impl Fn() -> S + 'a,
        view: View<'a, S, I>,
        update: impl Fn(&mut S, I) -> Option<M> + 'a,
    ) -> Self {
        Self {
            init: Box::new(init),
            sync: Box::new(|_| {}),
            view,
            cache: None,
            update: Box::new(update),
            overlay: None,
            floating: None,
            on_press: None,
            on_press_outside: None,
            dismiss: None,
            width: Length::Fill,
            height: Length::Shrink,
        }
    }

    /// Runs `sync` on the state when it is created and whenever the view is rebuilt.
    #[must_use]
    pub fn sync(mut self, sync: impl Fn(&mut S) + 'a) -> Self {
        self.sync = Box::new(sync);
        self
    }

    /// Floats `overlay(&state, content_bounds)` under the content while it returns one.
    #[must_use]
    pub fn overlay(
        mut self,
        overlay: impl Fn(&S, Rectangle) -> Option<Element<'a, I>> + 'a,
    ) -> Self {
        self.overlay = Some(Box::new(overlay));
        self
    }

    /// Sends `message` for a left press inside the content.
    #[must_use]
    pub fn on_press(mut self, message: I) -> Self {
        self.on_press = Some(message);
        self
    }

    /// Sends `message` for a press outside the content and its overlay (a blur).
    #[must_use]
    pub fn on_press_outside(mut self, message: I) -> Self {
        self.on_press_outside = Some(message);
        self
    }

    /// Sends `message` for Escape while the overlay is open, and for a press outside it.
    #[must_use]
    pub fn dismiss(mut self, message: I) -> Self {
        self.dismiss = Some(message);
        self
    }

    /// The widget's width (`Fill` by default).
    #[must_use]
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    /// Drops what was built from the state: the content and the overlay.
    fn forget(&mut self) {
        self.cache = None;
        self.floating = None;
    }

    fn holder(tree: &Tree) -> &Holder<S> {
        tree.state.downcast_ref::<Holder<S>>()
    }

    /// Runs `f` on the content drawn from `state`: the kept one, built when there is none,
    /// or one built for the call.
    fn with_content<R>(
        &mut self,
        state: &S,
        f: impl for<'c> FnOnce(&mut Element<'c, I>) -> R,
    ) -> R {
        match &self.view {
            View::Borrowed(view) => f(&mut view(state)),
            View::Owned(view) => {
                let content = self.cache.get_or_insert_with(|| view(state));
                f(content)
            }
        }
    }

    /// [`Self::with_content`] for a call that cannot keep what it builds (`draw`).
    fn with_content_ref<R>(&self, state: &S, f: impl for<'c> FnOnce(&Element<'c, I>) -> R) -> R {
        match (&self.view, &self.cache) {
            (View::Owned(_), Some(content)) => f(content),
            (View::Owned(view), None) => f(&view(state)),
            (View::Borrowed(view), _) => f(&view(state)),
        }
    }
}

/// Takes `messages` into the state through `update` and hands what it answers to `shell`;
/// the content changes, so the layout is redone.
fn apply<S, I, M>(
    holder: &mut Holder<S>,
    update: &dyn Fn(&mut S, I) -> Option<M>,
    messages: Vec<I>,
    shell: &mut Shell<'_, M>,
) {
    if messages.is_empty() {
        return;
    }
    for message in messages {
        if let Some(message) = update(&mut holder.state, message) {
            shell.publish(message);
        }
    }
    holder.stale = true;
    shell.invalidate_layout();
    shell.request_redraw();
}

/// Hands what an inner shell asked for (capture, redraw, layout, input method) to `shell`.
fn forward<I, M>(inner: &Shell<'_, I>, shell: &mut Shell<'_, M>) {
    if inner.is_event_captured() {
        shell.capture_event();
    }
    match inner.redraw_request() {
        RedrawRequest::NextFrame => shell.request_redraw(),
        RedrawRequest::At(at) => shell.request_redraw_at(at),
        RedrawRequest::Wait => {}
    }
    if inner.is_layout_invalid() {
        shell.invalidate_layout();
    }
    if inner.are_widgets_invalid() {
        shell.invalidate_widgets();
    }
    shell.input_method_mut().merge(inner.input_method());
}

fn is_escape(event: &Event) -> bool {
    matches!(
        event,
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(key::Named::Escape),
            ..
        })
    )
}

fn is_press(event: &Event) -> bool {
    matches!(
        event,
        Event::Mouse(mouse::Event::ButtonPressed(_))
            | Event::Touch(iced::touch::Event::FingerPressed { .. })
    )
}

impl<'a, S: 'static, I: Clone + 'a, M: 'a> Widget<M, Theme, iced::Renderer>
    for Stateful<'a, S, I, M>
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Holder<S>>()
    }

    fn state(&self) -> tree::State {
        let mut state = (self.init)();
        (self.sync)(&mut state);
        tree::State::new(Holder { state, stale: true })
    }

    fn children(&self) -> Vec<Tree> {
        // The content's tree is made on the first layout, from the state; the overlay's when
        // it first opens.
        vec![Tree::empty(), Tree::empty()]
    }

    fn diff(&self, tree: &mut Tree) {
        let holder = tree.state.downcast_mut::<Holder<S>>();
        (self.sync)(&mut holder.state);
        holder.stale = true;
        if tree.children.len() != 2 {
            tree.children = self.children();
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, self.height)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let Tree {
            state, children, ..
        } = tree;
        let holder = state.downcast_mut::<Holder<S>>();
        if holder.stale {
            self.forget();
        }
        holder.stale = false;
        let limits = limits.width(self.width).height(self.height);
        let node = self.with_content(&holder.state, |content| {
            children[0].diff(&*content);
            content
                .as_widget_mut()
                .layout(&mut children[0], renderer, &limits)
        });
        let size = limits.resolve(self.width, self.height, node.size());
        layout::Node::with_children(size, vec![node])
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
        let holder = Self::holder(tree);
        let Some(child) = layout.children().next() else {
            return;
        };
        if holder.stale {
            return;
        }
        self.with_content_ref(&holder.state, |content| {
            content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child,
                cursor,
                viewport,
            );
        });
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let Tree {
            state, children, ..
        } = tree;
        let holder = state.downcast_ref::<Holder<S>>();
        let Some(child) = layout.children().next() else {
            return;
        };
        self.with_content(&holder.state, |content| {
            children[0].diff(&*content);
            content
                .as_widget_mut()
                .operate(&mut children[0], child, renderer, operation);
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
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let Some(child) = layout.children().next() else {
            return;
        };
        let mut inner = Vec::new();
        if is_press(event) {
            if cursor.is_over(layout.bounds()) {
                inner.extend(self.on_press.clone());
            } else if cursor.position().is_some() {
                // Not over the content, nor over an overlay (the runtime hides the pointer
                // from what is under one).
                inner.extend(self.on_press_outside.clone());
            }
        }
        {
            let Tree {
                state, children, ..
            } = &mut *tree;
            let holder = state.downcast_mut::<Holder<S>>();
            if holder.stale {
                self.forget();
            }
            let mut local = Shell::new(&mut inner);
            self.with_content(&holder.state, |content| {
                children[0].diff(&*content);
                content.as_widget_mut().update(
                    &mut children[0],
                    event,
                    child,
                    cursor,
                    renderer,
                    clipboard,
                    &mut local,
                    viewport,
                );
            });
            forward(&local, shell);
        }
        if !inner.is_empty() {
            self.forget();
        }
        let holder = tree.state.downcast_mut::<Holder<S>>();
        apply(holder, self.update.as_ref(), inner, shell);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let holder = Self::holder(tree);
        let Some(child) = layout.children().next() else {
            return mouse::Interaction::None;
        };
        if holder.stale {
            return mouse::Interaction::None;
        }
        self.with_content_ref(&holder.state, |content| {
            content.as_widget().mouse_interaction(
                &tree.children[0],
                child,
                cursor,
                viewport,
                renderer,
            )
        })
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        _renderer: &iced::Renderer,
        _viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        let anchor = layout.bounds() + translation;
        let Tree {
            state, children, ..
        } = tree;
        let holder = state.downcast_mut::<Holder<S>>();
        if holder.stale {
            self.forget();
        }
        // Kept while the state and the anchor stay: a state the overlay changes is stale
        // until the next layout, which builds both anew.
        if self
            .floating
            .as_ref()
            .is_none_or(|(built_for, _)| *built_for != anchor)
        {
            let view = self.overlay.as_ref()?;
            self.floating = view(&holder.state, anchor).map(|element| (anchor, element));
        }
        let (_, element) = self.floating.as_mut()?;
        let overlay_tree = &mut children[1];
        overlay_tree.diff(&*element);
        Some(overlay::Element::new(Box::new(Floating {
            element,
            tree: overlay_tree,
            holder,
            update: self.update.as_ref(),
            dismiss: self.dismiss.clone(),
            anchor,
        })))
    }
}

/// The overlay of a [`Stateful`]: its element, laid out under the content (above it when
/// there is no room below), left edges aligned.
struct Floating<'b, 'a, S, I, M> {
    element: &'b mut Element<'a, I>,
    tree: &'b mut Tree,
    holder: &'b mut Holder<S>,
    update: &'b dyn Fn(&mut S, I) -> Option<M>,
    dismiss: Option<I>,
    anchor: Rectangle,
}

impl<S, I: Clone, M> overlay::Overlay<M, Theme, iced::Renderer> for Floating<'_, '_, S, I, M> {
    fn layout(&mut self, renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        let limits = layout::Limits::new(Size::ZERO, bounds);
        let node = self
            .element
            .as_widget_mut()
            .layout(self.tree, renderer, &limits);
        let size = node.size();
        let below = self.anchor.y + self.anchor.height + OVERLAY_GAP;
        let above = self.anchor.y - OVERLAY_GAP - size.height;
        let y = if below + size.height > bounds.height && above >= 0.0 {
            above
        } else {
            below
        };
        let x = self.anchor.x.min(bounds.width - size.width).max(0.0);
        node.move_to(Point::new(x, y))
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        if self.holder.stale {
            return;
        }
        self.element.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &layout.bounds(),
        );
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.element
            .as_widget_mut()
            .operate(self.tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
    ) {
        let mut inner = Vec::new();
        let outside =
            is_press(event) && !cursor.is_over(layout.bounds()) && !cursor.is_over(self.anchor);
        if outside || is_escape(event) {
            inner.extend(self.dismiss.clone());
            if is_escape(event) {
                shell.capture_event();
            }
        }
        {
            let mut local = Shell::new(&mut inner);
            self.element.as_widget_mut().update(
                self.tree,
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                &mut local,
                &layout.bounds(),
            );
            forward(&local, shell);
        }
        apply(self.holder, self.update, inner, shell);
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        // Over the overlay: what is under it is not hovered.
        match self.element.as_widget().mouse_interaction(
            self.tree,
            layout,
            cursor,
            &layout.bounds(),
            renderer,
        ) {
            mouse::Interaction::None => mouse::Interaction::Idle,
            interaction => interaction,
        }
    }
}

impl<'a, S: 'static, I: Clone + 'a, M: 'a> From<Stateful<'a, S, I, M>> for Element<'a, M> {
    fn from(widget: Stateful<'a, S, I, M>) -> Self {
        Element::new(widget)
    }
}
