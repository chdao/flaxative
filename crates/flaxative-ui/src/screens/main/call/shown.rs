//! What is shown decides what is received (Camera spec §9): the call view reports the
//! connections whose camera tiles it draws, and the store subscribes their cameras.
//!
//! Which tiles are drawn is known only once the call view is laid out (the grid shows as
//! many as fit, [`super::grid::metrics`]). So the layouts put a [`report`] among their tiles:
//! a widget that draws nothing and, on the redraw after a layout, publishes
//! [`Message::ShownCameras`] when the set differs from what the store was told
//! ([`super::State::report_cameras`]). One message per layout that changes the set, however
//! often the window redraws: the widget remembers what it published until the store's
//! answer comes back with the next view.
//!
//! The view puts a report only while the window is shown ([`super::State::on_screen`]); when
//! the call view goes (another channel, the chat over the call, a settings screen, a hidden
//! window) the shell tells the store that nothing is shown ([`super::hide_cameras`]).

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, mouse};
use iced::{Event, Length, Rectangle, Size, window};

use super::Message;
use crate::Element;
use crate::theme::Theme;

/// A report of the camera tiles `shown` (the connections, in drawing order) to a store that
/// was told `told`.
pub fn report<'a>(shown: Vec<String>, told: &[String]) -> Element<'a, Message> {
    Element::new(Report {
        shown,
        told: told.to_vec(),
    })
}

struct Report {
    shown: Vec<String>,
    told: Vec<String>,
}

/// What the widget has seen: the store's set when it last looked, and what it published
/// since.
#[derive(Default)]
struct Seen {
    told: Option<Vec<String>>,
    published: Option<Vec<String>>,
}

impl Widget<Message, Theme, iced::Renderer> for Report {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Seen>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Seen::default())
    }

    // `Shrink`, laid out empty: a `Fixed(0.0)` size would be "void", which `Stack` and
    // `Column` leave out, events and all.
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        _limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(Size::ZERO)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if !matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
            return;
        }
        let seen = tree.state.downcast_mut::<Seen>();
        // The store answered (or the widget is new): what was published is settled.
        if seen.told.as_ref() != Some(&self.told) {
            seen.told = Some(self.told.clone());
            seen.published = None;
        }
        if self.shown != self.told && seen.published.as_ref() != Some(&self.shown) {
            seen.published = Some(self.shown.clone());
            shell.publish(Message::ShownCameras(self.shown.clone()));
        }
    }

    fn draw(
        &self,
        _tree: &Tree,
        _renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
    }
}
