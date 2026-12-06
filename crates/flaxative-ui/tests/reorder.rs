//! `widgets::reorder` (Server administration plan, Task 6; spec §8, §17 Q6) driven by
//! synthetic pointer and keyboard events through the headless harness: what a press, a move
//! past the threshold, a release and Escape do to a list of rows, and the scroll near the
//! list's bottom edge while a row is dragged.

use std::time::{Duration, Instant};

use flaxative_ui::widgets::reorder::{self, Accepts, Drop, DropTarget, Row};
use iced::keyboard::{self, key};
use iced::widget::{button, container, text};
use iced::{Event, Length, Point, mouse, window};

mod headless;
use headless::Harness;

#[derive(Clone, Debug, PartialEq)]
enum Msg {
    Clicked(u32),
    Dropped(Drop<u32>),
}

/// The height of every row; the list starts at the top of the window, so row `i` spans
/// `i * ROW_HEIGHT .. (i + 1) * ROW_HEIGHT`.
const ROW_HEIGHT: f32 = 32.0;
/// Where the pointer is across the rows.
const X: f32 = 100.0;

/// A row that is a button (a click publishes `Clicked(id)`).
fn row(id: u32, draggable: bool, accepts: Accepts) -> Row<'static, u32, Msg> {
    Row {
        id,
        content: button(text(format!("row {id}")))
            .on_press(Msg::Clicked(id))
            .width(Length::Fill)
            .height(ROW_HEIGHT)
            .into(),
        draggable,
        accepts,
        depth: 0,
    }
}

/// `count` draggable rows that accept a drop in the gaps around them.
fn rows(count: u32) -> Vec<Row<'static, u32, Msg>> {
    (0..count).map(|id| row(id, true, Accepts::Gap)).collect()
}

fn list(rows: Vec<Row<'static, u32, Msg>>) -> flaxative_ui::Element<'static, Msg> {
    reorder::list(rows, Msg::Dropped)
}

/// A point `offset` pixels below the top of row `index`.
fn at(index: u32, offset: f32) -> Point {
    Point::new(X, index as f32 * ROW_HEIGHT + offset)
}

/// The middle of row `index`.
fn middle(index: u32) -> Point {
    at(index, ROW_HEIGHT / 2.0)
}

fn press() -> Event {
    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
}

fn release() -> Event {
    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
}

fn moved(position: Point) -> Event {
    Event::Mouse(mouse::Event::CursorMoved { position })
}

fn escape() -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(key::Named::Escape),
        modified_key: keyboard::Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

/// Presses at `from`, moves through `path` and releases at its last point (or at `from`);
/// returns everything the widgets published.
fn gesture(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, Msg>,
    from: Point,
    path: &[Point],
) -> Vec<Msg> {
    let mut published = harness.event(frame, from, &press());
    for point in path {
        published.extend(harness.event(frame, *point, &moved(*point)));
    }
    let end = path.last().copied().unwrap_or(from);
    published.extend(harness.event(frame, end, &release()));
    published
}

fn dropped(dragged: u32, target: DropTarget<u32>) -> Msg {
    Msg::Dropped(Drop { dragged, target })
}

#[test]
fn click_without_move_is_a_click() {
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(rows(10)));
    assert_eq!(
        gesture(&mut harness, &mut frame, middle(3), &[]),
        [Msg::Clicked(3)]
    );
    // A tremble within the threshold is still a click.
    let start = middle(4);
    let tremble = Point::new(start.x + 3.0, start.y + 3.0);
    assert_eq!(
        gesture(&mut harness, &mut frame, start, &[tremble]),
        [Msg::Clicked(4)]
    );
}

#[test]
fn drag_past_threshold_starts() {
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(rows(10)));
    // 5 px is not past the threshold: still a click.
    let start = middle(2);
    let five = Point::new(start.x, start.y + 5.0);
    assert_eq!(
        gesture(&mut harness, &mut frame, start, &[five]),
        [Msg::Clicked(2)]
    );
    // 6 px starts the drag; the release in the lower half of row 6 drops after it, and
    // the row's button does not see a click.
    let six = Point::new(start.x, start.y + 6.0);
    assert_eq!(
        gesture(&mut harness, &mut frame, start, &[six, at(6, 24.0)]),
        [dropped(2, DropTarget::After(6))]
    );
}

#[test]
fn drop_before_after_and_onto() {
    let mut harness = Harness::new();
    let mut view_rows = rows(10);
    view_rows[5].accepts = Accepts::Onto;
    view_rows[7].accepts = Accepts::Both;
    let mut frame = harness.frame(list(view_rows));
    let mut drag_to = |to: Point| {
        let start = middle(1);
        gesture(
            &mut harness,
            &mut frame,
            start,
            &[Point::new(start.x, start.y + 10.0), to],
        )
    };

    // A row that takes gaps: its upper half is before it, its lower half after it.
    assert_eq!(drag_to(at(3, 4.0)), [dropped(1, DropTarget::Before(3))]);
    assert_eq!(drag_to(at(3, 28.0)), [dropped(1, DropTarget::After(3))]);
    // A row that takes a drop onto it takes it anywhere.
    assert_eq!(drag_to(at(5, 2.0)), [dropped(1, DropTarget::Onto(5))]);
    assert_eq!(drag_to(at(5, 30.0)), [dropped(1, DropTarget::Onto(5))]);
    // A row that takes both: its top quarter is before, its bottom quarter after, the
    // middle onto it.
    assert_eq!(drag_to(at(7, 3.0)), [dropped(1, DropTarget::Before(7))]);
    assert_eq!(drag_to(at(7, 16.0)), [dropped(1, DropTarget::Onto(7))]);
    assert_eq!(drag_to(at(7, 29.0)), [dropped(1, DropTarget::After(7))]);
    // Below the last row: the end of the list.
    assert_eq!(drag_to(at(12, 0.0)), [dropped(1, DropTarget::End)]);
}

#[test]
fn non_draggable_row_never_starts() {
    let mut harness = Harness::new();
    let mut view_rows = rows(10);
    view_rows[4].draggable = false;
    let mut frame = harness.frame(list(view_rows));
    let published = gesture(
        &mut harness,
        &mut frame,
        middle(4),
        &[at(4, 30.0), middle(6), at(8, 4.0)],
    );
    assert!(
        !published
            .iter()
            .any(|message| matches!(message, Msg::Dropped(_))),
        "a row that is not draggable dropped: {published:?}"
    );
}

#[test]
fn refused_target_cancels() {
    let mut harness = Harness::new();
    let mut view_rows = rows(10);
    view_rows[6].accepts = Accepts::None;
    // The list is 200 px high in a 600 px window: below it is outside.
    let mut frame = harness.frame(container(list(view_rows)).height(200));
    let start = middle(1);
    let begin = Point::new(start.x, start.y + 10.0);

    // A row that accepts nothing.
    assert_eq!(
        gesture(&mut harness, &mut frame, start, &[begin, middle(6)]),
        []
    );
    // The dragged row itself.
    assert_eq!(
        gesture(&mut harness, &mut frame, start, &[begin, at(1, 4.0)]),
        []
    );
    // Outside the list.
    assert_eq!(
        gesture(
            &mut harness,
            &mut frame,
            start,
            &[begin, Point::new(X, 400.0)]
        ),
        []
    );
    // A filter that refuses what the rows would take.
    let mut frame = harness.frame(
        reorder::List::new(rows(10), Msg::Dropped)
            .can_drop(|dragged, target| *dragged != 1 || *target != DropTarget::Before(3)),
    );
    assert_eq!(
        gesture(&mut harness, &mut frame, start, &[begin, at(3, 4.0)]),
        []
    );
    assert_eq!(
        gesture(&mut harness, &mut frame, start, &[begin, at(3, 28.0)]),
        [dropped(1, DropTarget::After(3))]
    );
}

#[test]
fn escape_cancels() {
    let mut harness = Harness::new();
    let mut frame = harness.frame(list(rows(10)));
    let start = middle(1);
    let mut published = harness.event(&mut frame, start, &press());
    for point in [Point::new(start.x, start.y + 10.0), at(4, 4.0)] {
        published.extend(harness.event(&mut frame, point, &moved(point)));
    }
    published.extend(harness.event(&mut frame, at(4, 4.0), &escape()));
    published.extend(harness.event(&mut frame, at(4, 4.0), &release()));
    assert_eq!(published, []);
    // The list is back to normal: a click is a click.
    assert_eq!(
        gesture(&mut harness, &mut frame, middle(2), &[]),
        [Msg::Clicked(2)]
    );
}

#[test]
fn edge_scroll_while_dragging() {
    let mut harness = Harness::new();
    // 30 rows of 32 px (960 px) in the 600 px window.
    let mut frame = harness.frame(list(rows(30)));
    let start = middle(1);
    let mut published = harness.event(&mut frame, start, &press());
    // Within 32 px of the list's bottom edge (600).
    let edge = Point::new(X, 590.0);
    for point in [Point::new(start.x, start.y + 10.0), edge] {
        published.extend(harness.event(&mut frame, point, &moved(point)));
    }
    let t0 = Instant::now();
    for index in 0..20 {
        let frame_at = t0 + Duration::from_millis(16 * index);
        published.extend(harness.event(
            &mut frame,
            edge,
            &Event::Window(window::Event::RedrawRequested(frame_at)),
        ));
    }
    // Back in the middle of the list, where row 9 was before the list scrolled.
    let back = Point::new(X, 300.0);
    published.extend(harness.event(&mut frame, back, &moved(back)));
    published.extend(harness.event(&mut frame, back, &release()));
    let [Msg::Dropped(Drop { dragged: 1, target })] = published.as_slice() else {
        panic!("expected one drop of row 1, got {published:?}");
    };
    let row = match target {
        DropTarget::Before(row) | DropTarget::After(row) => *row,
        other => panic!("expected a gap, got {other:?}"),
    };
    assert!(
        row >= 12,
        "the list did not scroll while the pointer was at its bottom edge: dropped at row {row}"
    );

    // And without the frames, nothing scrolls: the same release lands at row 9.
    let mut frame = harness.frame(list(rows(30)));
    let published = gesture(
        &mut harness,
        &mut frame,
        start,
        &[Point::new(start.x, start.y + 10.0), edge, back],
    );
    assert_eq!(published, [dropped(1, DropTarget::Before(9))]);
}
