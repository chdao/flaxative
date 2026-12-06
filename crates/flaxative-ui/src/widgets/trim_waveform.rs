//! The trimmer's waveform: bars, the dimmed parts outside the selection, two handles and,
//! while the selection plays, a playhead. Shared by the soundboard and entrance sound
//! trimmer (`screens::main::soundboard::trimmer`) and the voice message modal
//! (`screens::main::voice_note`; voice messages spec §5.2, plan Decision 8).
//!
//! The widget only draws and reports the pointer and the keys: the caller keeps the drag
//! state and turns [`TrimMessage`]s into its own messages.
//!
//! A press on the waveform holds the pointer until the button goes up (or the pointer
//! leaves the window, or the window loses the focus), as the original's
//! `setPointerCapture`: the drag goes on (and the pointer is reported, kept to the
//! waveform's width) wherever the pointer goes, so a handle can be taken to either end
//! (#1574). The two handles take the keyboard focus ([`START_HANDLE_ID`], [`END_HANDLE_ID`];
//! the original's `role="slider" tabIndex={0}`): ← and → move the focused one
//! ([`TrimMessage::Nudge`]), Shift for ten steps.

use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, renderer};
use iced::keyboard::{self, key};
use iced::widget::{Row, Space, container, stack};
use iced::{
    Border, Center, Color, Event, Length, Padding, Point, Rectangle, Size, border, mouse, touch,
};

use crate::Element;
use crate::theme::{Theme, palette};

/// What the waveform draws. Positions are ratios of the width, 0..=1.
#[derive(Clone, Debug, PartialEq)]
pub struct TrimWaveform {
    /// One height per bar, 0..=1.
    pub bars: Vec<f32>,
    /// How many bars the width is cut into (`bars` beyond it are not drawn).
    pub bar_count: usize,
    /// The selection.
    pub start: f32,
    pub end: f32,
    /// Where the playing selection is, if it plays.
    pub playhead: Option<f32>,
    /// The size of the waveform, in logical px.
    pub width: f32,
    pub height: f32,
}

/// What the pointer and the keys do on the waveform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrimMessage {
    /// The pointer is at this x, in logical px from the waveform's left: over the waveform,
    /// or anywhere while a press on it holds the pointer (then kept within its width).
    Pointer(f32),
    /// The left button went down over the waveform.
    Press,
    /// The button of a [`TrimMessage::Press`] went up, wherever the pointer is.
    Release,
    /// An arrow key on a focused handle: the start (`end: false`) or the end handle, by
    /// `steps` (negative to the left; ten with Shift).
    Nudge { end: bool, steps: i32 },
}

/// The id of the start handle's keyboard focus.
pub const START_HANDLE_ID: &str = "trim-waveform-start";
/// The id of the end handle's keyboard focus.
pub const END_HANDLE_ID: &str = "trim-waveform-end";
/// How many steps Shift+← and Shift+→ move a handle.
pub const SHIFT_STEPS: i32 = 10;

/// The playhead's width, in logical px.
pub const PLAYHEAD_WIDTH: f32 = 2.0;

/// The id of the playhead's container (tests find it by it).
pub const PLAYHEAD_ID: &str = "trim-waveform-playhead";

/// The waveform of `model`; pointer events go through `on`.
pub fn trim_waveform<'a, M: 'a>(
    model: &TrimWaveform,
    on: impl Fn(TrimMessage) -> M + 'a,
) -> Element<'a, M> {
    let width = model.width;
    let height = model.height;
    let count = model.bar_count.max(1);
    #[allow(clippy::cast_precision_loss)]
    let pitch = width / count as f32;
    let bar_width = (pitch - 1.0).max(1.0);
    let mut bars = Row::new().align_y(Center).height(height);
    for (index, peak) in model.bars.iter().take(count).enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let centre = (index as f32 + 0.5) / count as f32;
        let inside = centre >= model.start && centre <= model.end;
        let bar_height = (peak * (height - 16.0)).max(1.0);
        bars = bars.push(
            container(
                container(Space::new().width(bar_width).height(bar_height)).style(
                    move |theme: &Theme| {
                        let colors = theme.colors();
                        container::Style {
                            background: Some(
                                if inside {
                                    colors.brand_primary
                                } else {
                                    colors.text_tertiary
                                }
                                .into(),
                            ),
                            ..container::Style::default()
                        }
                    },
                ),
            )
            .width(pitch)
            .center_x(pitch),
        );
    }
    let start = model.start * width;
    let end = model.end * width;
    let handle = |x: f32| {
        container(
            container(Space::new().width(4).height(height)).style(|theme: &Theme| {
                container::Style {
                    background: Some(theme.colors().brand_primary.into()),
                    border: border::rounded(2.0),
                    ..container::Style::default()
                }
            }),
        )
        .padding(Padding {
            left: (x - 2.0).clamp(0.0, width - 4.0),
            ..Padding::ZERO
        })
    };
    let selection = container(
        container(Space::new().width((end - start).max(0.0)).height(height)).style(
            |theme: &Theme| container::Style {
                background: Some(
                    Color {
                        a: 0.12,
                        ..theme.colors().brand_primary
                    }
                    .into(),
                ),
                ..container::Style::default()
            },
        ),
    )
    .padding(Padding {
        left: start,
        ..Padding::ZERO
    });
    let mut area = stack![
        container(bars).style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            border: border::rounded(theme.tokens().radii.md),
            ..container::Style::default()
        }),
        selection,
        handle(start),
        handle(end),
    ];
    if let Some(at) = model.playhead {
        area = area.push(playhead(at.clamp(0.0, 1.0) * width, width, height));
    }
    let area = area.width(width).height(height);
    Element::new(TrimArea {
        content: area.into(),
        on: Box::new(on),
        start: model.start.clamp(0.0, 1.0),
        end: model.end.clamp(0.0, 1.0),
        width,
    })
}

/// The waveform drawn by `content`, taking the pointer and the keys.
struct TrimArea<'a, M> {
    content: Element<'a, M>,
    on: Box<dyn Fn(TrimMessage) -> M + 'a>,
    start: f32,
    end: f32,
    width: f32,
}

/// What the waveform keeps between frames.
#[derive(Debug, Default)]
struct AreaState {
    /// A left press on the waveform holds the pointer.
    pressed: bool,
    /// The last pointer position reported.
    reported: Option<Point>,
    start: HandleFocus,
    end: HandleFocus,
}

/// A handle's keyboard focus.
#[derive(Debug, Default)]
struct HandleFocus {
    focused: bool,
}

impl Focusable for HandleFocus {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
    }

    fn unfocus(&mut self) {
        self.focused = false;
    }
}

impl<M> TrimArea<'_, M> {
    /// The bounds of a handle at `at` (0..=1) of the waveform at `bounds`: its 4 px bar.
    fn handle_bounds(&self, bounds: Rectangle, at: f32) -> Rectangle {
        let x = (at * self.width - 2.0).clamp(0.0, (self.width - 4.0).max(0.0));
        Rectangle {
            x: bounds.x + x,
            y: bounds.y,
            width: 4.0,
            height: bounds.height,
        }
    }
}

impl<M> Widget<M, Theme, iced::Renderer> for TrimArea<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<AreaState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(AreaState::default())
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
        let bounds = layout.bounds();
        let start = self.handle_bounds(bounds, self.start);
        let end = self.handle_bounds(bounds, self.end);
        let state = tree.state.downcast_mut::<AreaState>();
        operation.focusable(Some(&Id::new(START_HANDLE_ID)), start, &mut state.start);
        operation.focusable(Some(&Id::new(END_HANDLE_ID)), end, &mut state.end);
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
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<AreaState>();
        let report = |state: &mut AreaState, shell: &mut Shell<'_, M>, at: Point| {
            if state.reported != Some(at) {
                state.reported = Some(at);
                let x = (at.x - bounds.x).clamp(0.0, bounds.width);
                shell.publish((self.on)(TrimMessage::Pointer(x)));
            }
        };
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. })
            | Event::Touch(touch::Event::FingerMoved { .. }) => {
                // Held, the drag follows the pointer wherever it goes.
                if state.pressed {
                    if let Some(at) = cursor.land().position() {
                        report(state, shell, at);
                    }
                } else if let Some(at) = cursor.position_over(bounds) {
                    report(state, shell, at);
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. }) => {
                // A press anywhere is the pointer's: the keyboard focus leaves the handles.
                state.start.unfocus();
                state.end.unfocus();
                if let Some(at) = cursor.position_over(bounds) {
                    report(state, shell, at);
                    state.pressed = true;
                    shell.publish((self.on)(TrimMessage::Press));
                    shell.capture_event();
                }
            }
            // A release the window never hears (the pointer left it, or the window lost
            // the focus while held) ends the drag too.
            Event::Mouse(mouse::Event::CursorLeft)
            | Event::Window(iced::window::Event::Unfocused)
            | Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }) => {
                if std::mem::take(&mut state.pressed) {
                    shell.publish((self.on)(TrimMessage::Release));
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                let end = if state.end.focused {
                    true
                } else if state.start.focused {
                    false
                } else {
                    return;
                };
                let direction = match key {
                    keyboard::Key::Named(key::Named::ArrowLeft | key::Named::ArrowDown) => -1,
                    keyboard::Key::Named(key::Named::ArrowRight | key::Named::ArrowUp) => 1,
                    _ => return,
                };
                let steps = if modifiers.shift() {
                    direction * SHIFT_STEPS
                } else {
                    direction
                };
                shell.publish((self.on)(TrimMessage::Nudge { end, steps }));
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
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<AreaState>().pressed {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::None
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        // The focused handle's ring (`--focus-primary`, as the composer's).
        let state = tree.state.downcast_ref::<AreaState>();
        let focused = if state.start.focused {
            Some(self.start)
        } else if state.end.focused {
            Some(self.end)
        } else {
            None
        };
        if let Some(at) = focused {
            let handle = self.handle_bounds(layout.bounds(), at);
            <iced::Renderer as iced::advanced::Renderer>::fill_quad(
                renderer,
                renderer::Quad {
                    bounds: handle.expand(2.0),
                    border: Border {
                        color: palette::FOCUS_PRIMARY,
                        width: 2.0,
                        radius: 3.0.into(),
                    },
                    ..renderer::Quad::default()
                },
                Color::TRANSPARENT,
            );
        }
    }
}

/// The playhead: a thin line in the primary text colour at `x`.
fn playhead<'a, M: 'a>(x: f32, width: f32, height: f32) -> Element<'a, M> {
    container(
        container(Space::new().width(PLAYHEAD_WIDTH).height(height)).style(|theme: &Theme| {
            container::Style {
                background: Some(theme.colors().text_primary.into()),
                ..container::Style::default()
            }
        }),
    )
    .id(iced::widget::Id::new(PLAYHEAD_ID))
    .padding(Padding {
        left: (x - PLAYHEAD_WIDTH / 2.0).clamp(0.0, width - PLAYHEAD_WIDTH),
        ..Padding::ZERO
    })
    .into()
}
