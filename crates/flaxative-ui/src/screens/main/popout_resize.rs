//! The resizable header popouts (`useResizablePane.ts`, `ResizablePaneHandles.tsx`, #395):
//! the pins popout (480 × 640, min 320 × 200) and the inbox popout (600 × 900, min
//! 440 × 400). They open under the header, right-aligned with their button
//! (`position="bottom-end"`), so the edges away from the button are dragged: the bottom, the
//! left and the bottom-left corner. The size is kept on this machine (`[chat]
//! pins_popout_width`, `_height`, `inbox_popout_*`; `AppStorageKey.UI_*_POPOUT_SIZE`), written
//! when a drag ends; the view shrinks it to the window as before.

use flaxative_core::App;
use flaxative_core::UserAction;
use flaxative_core::settings::{LocalChange, Popout, SettingsAction};
use iced::widget::{container, mouse_area, space, stack};
use iced::{Fill, Point, Size, mouse};

use super::{inbox, pins};
use crate::Element;

/// The handles' thickness (`.handle`: 0.375 rem), and a corner's side.
const HANDLE: f32 = 6.0;
const CORNER: f32 = 12.0;

/// An edge or a corner dragged: those away from the button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    Bottom,
    Left,
    BottomLeft,
}

/// The sizes chosen in this session (until the store has them) and the drag on its way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pins: Option<Size>,
    inbox: Option<Size>,
    drag: Option<Drag>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    popout: Popout,
    edge: Edge,
    from: Size,
    /// The pointer at the first move.
    origin: Option<Point>,
}

/// What the user did with a handle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Message {
    /// A handle of `popout`, drawn at `size`, was pressed.
    Start {
        popout: Popout,
        edge: Edge,
        size: Size,
    },
    /// The pointer moved while dragging.
    Move(Point),
    /// The button was let go.
    End,
}

/// A popout's default and minimum size.
#[must_use]
pub const fn bounds(popout: Popout) -> (Size, Size) {
    match popout {
        Popout::Pins => (
            Size::new(pins::WIDTH, pins::HEIGHT),
            Size::new(pins::MIN_WIDTH, pins::MIN_HEIGHT),
        ),
        Popout::Inbox => (
            Size::new(inbox::WIDTH, inbox::HEIGHT),
            Size::new(inbox::MIN_WIDTH, inbox::MIN_HEIGHT),
        ),
        Popout::ExpressionPicker => (
            super::expressions::DEFAULT_SIZE,
            super::expressions::MIN_SIZE,
        ),
    }
}

/// The size `popout` opens at: the one dragged to in this session, else the stored one, else
/// its default.
#[must_use]
pub fn size(state: &State, app: &App, popout: Popout) -> Size {
    let session = match popout {
        Popout::Pins => state.pins,
        Popout::Inbox => state.inbox,
        Popout::ExpressionPicker => None,
    };
    session
        .or_else(|| {
            app.machine
                .settings
                .as_ref()
                .and_then(|settings| settings.chat_local.popout_sizes.get(popout))
                .map(|(width, height)| Size::new(f32::from(width), f32::from(height)))
        })
        .unwrap_or_else(|| bounds(popout).0)
}

/// Whether a handle is being dragged.
#[must_use]
pub const fn dragging(state: &State) -> bool {
    state.drag.is_some()
}

/// Applies `message`; the end of a drag that changed the size writes it.
pub fn update(state: &mut State, message: Message) -> Vec<UserAction> {
    match message {
        Message::Start { popout, edge, size } => {
            state.drag = Some(Drag {
                popout,
                edge,
                from: size,
                origin: None,
            });
            Vec::new()
        }
        Message::Move(pointer) => {
            if let Some(drag) = &mut state.drag {
                let origin = *drag.origin.get_or_insert(pointer);
                // Anchored at the top right: left grows it, down grows it.
                let (dx, dy) = match drag.edge {
                    Edge::Bottom => (0.0, pointer.y - origin.y),
                    Edge::Left => (origin.x - pointer.x, 0.0),
                    Edge::BottomLeft => (origin.x - pointer.x, pointer.y - origin.y),
                };
                let min = bounds(drag.popout).1;
                let size = Size::new(
                    (drag.from.width + dx).round().max(min.width),
                    (drag.from.height + dy).round().max(min.height),
                );
                match drag.popout {
                    Popout::Pins => state.pins = Some(size),
                    Popout::Inbox => state.inbox = Some(size),
                    Popout::ExpressionPicker => {}
                }
            }
            Vec::new()
        }
        Message::End => {
            let Some(drag) = state.drag.take() else {
                return Vec::new();
            };
            let size = match drag.popout {
                Popout::Pins => state.pins,
                Popout::Inbox => state.inbox,
                Popout::ExpressionPicker => None,
            };
            let Some(size) = size.filter(|size| *size != drag.from) else {
                return Vec::new();
            };
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a rounded size of at least the minimum"
            )]
            let side = |value: f32| value.clamp(1.0, f32::from(u16::MAX)) as u16;
            vec![UserAction::Settings(SettingsAction::Local(
                LocalChange::PopoutSize(drag.popout, side(size.width), side(size.height)),
            ))]
        }
    }
}

/// `card` (drawn at `size`) with its handles on the bottom, the left and the bottom-left
/// corner.
pub fn with_handles<'a, M: Clone + 'a>(
    card: Element<'a, M>,
    popout: Popout,
    size: Size,
    map: impl Fn(Message) -> M,
) -> Element<'a, M> {
    // The card is never smaller than its minimum.
    let min = bounds(popout).1;
    let size = Size::new(size.width.max(min.width), size.height.max(min.height));
    let start = |edge| map(Message::Start { popout, edge, size });
    let bottom = container(
        mouse_area(space().width(Fill).height(HANDLE))
            .on_press(start(Edge::Bottom))
            .interaction(mouse::Interaction::ResizingVertically),
    )
    .width(Fill)
    .height(Fill)
    .align_bottom(Fill);
    let left = mouse_area(space().width(HANDLE).height(Fill))
        .on_press(start(Edge::Left))
        .interaction(mouse::Interaction::ResizingHorizontally);
    let corner = container(
        mouse_area(space().width(CORNER).height(CORNER))
            .on_press(start(Edge::BottomLeft))
            .interaction(mouse::Interaction::ResizingDiagonallyUp),
    )
    .width(Fill)
    .height(Fill)
    .align_bottom(Fill);
    stack![card, bottom, left, corner]
        .width(size.width)
        .height(size.height)
        .into()
}

/// While a handle is dragged, a layer over the whole window that follows the pointer.
pub fn drag_layer<'a, M: Clone + 'a>(
    state: &State,
    map: impl Fn(Message) -> M + 'a,
) -> Option<Element<'a, M>> {
    let drag = state.drag?;
    let end = map(Message::End);
    let cursor = match drag.edge {
        Edge::Bottom => mouse::Interaction::ResizingVertically,
        Edge::Left => mouse::Interaction::ResizingHorizontally,
        Edge::BottomLeft => mouse::Interaction::ResizingDiagonallyUp,
    };
    Some(
        mouse_area(space().width(Fill).height(Fill))
            .on_move(move |point| map(Message::Move(point)))
            .on_release(end)
            .interaction(cursor)
            .into(),
    )
}
