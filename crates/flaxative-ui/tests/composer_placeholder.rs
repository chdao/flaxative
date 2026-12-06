//! The composer's placeholder (#419): drawn over the empty text area on one line, cut with
//! an ellipsis when wider than the box (the original's `text-overflow: ellipsis`), never
//! wrapped onto a second line the one-line box would clip; gone once there is text; the
//! pointer over it is the text area's.

use flaxative_ui::theme::fonts::FONT_SANS;
use flaxative_ui::theme::tokens::DARK;
use flaxative_ui::widgets::composer::{self as text_area, KeyContext, PADDING_Y, TEXT_SIZE};
use flaxative_ui::widgets::emoji_text::{self, ELLIPSIS, PlacedKind};
use flaxative_ui::widgets::inline_flow::measure_text;
use iced::widget::container;
use iced::widget::text_editor::Content;
use iced::{Point, Rectangle, mouse};

mod headless;
use headless::{Frame, Harness};

/// The thread panel's placeholder of the issue, in a box narrower than it.
const LONG: &str = "Send a message in \"Release checklist\"";
/// The box's width.
const WIDTH: f32 = 180.0;

fn composer<'a>(
    harness: &mut Harness,
    content: &'a Content,
    placeholder: &str,
) -> Frame<'a, text_area::Message> {
    use iced::advanced::text::highlighter::{Format, PlainText};
    let area = text_area::text_area::<PlainText>(
        text_area::EDITOR_ID,
        content,
        KeyContext::default(),
        false,
        ((), |(), _| Format::default()),
    );
    let boxed = text_area::with_placeholder(area.into(), content, placeholder, None);
    harness.frame(container(boxed).width(WIDTH))
}

fn placeholder_bounds(
    harness: &mut Harness,
    frame: &mut Frame<'_, text_area::Message>,
) -> Option<Rectangle> {
    harness
        .placed(frame)
        .into_iter()
        .find(|(text, _)| text == LONG)
        .map(|(_, bounds)| bounds)
}

#[test]
fn a_long_placeholder_stays_on_one_line_cut_with_an_ellipsis() {
    let mut harness = Harness::new();
    let content = Content::new();
    let mut frame = composer(&mut harness, &content, LONG);
    let line = DARK.layout.message_line_height;
    let bounds = placeholder_bounds(&mut harness, &mut frame).expect("the placeholder");
    // One line where the editor's text starts, inside the box.
    assert!((bounds.height - line).abs() < 0.01, "{bounds:?}");
    assert!((bounds.y - PADDING_Y).abs() < 0.01, "{bounds:?}");
    assert!(
        bounds.x.abs() < 0.01 && bounds.width <= WIDTH + 0.01,
        "{bounds:?}"
    );
    // The box stays one line high.
    assert!((frame.node().bounds().height - (line + 2.0 * PADDING_Y)).abs() < 0.01);

    // What is shown at that width: the start of the placeholder and the ellipsis.
    let pieces = emoji_text::pieces(LONG, None);
    let mut measure = |text: &str| measure_text(text, FONT_SANS, TEXT_SIZE);
    let placed = emoji_text::fit(&pieces, WIDTH, TEXT_SIZE, &mut measure);
    let shown: String = placed
        .iter()
        .filter_map(|placed| match &placed.kind {
            PlacedKind::Text(text) => Some(text.as_str()),
            PlacedKind::Emoji(_) => None,
        })
        .collect();
    assert!(shown.ends_with(ELLIPSIS), "{shown}");
    assert!(
        LONG.starts_with(shown.trim_end_matches(ELLIPSIS)),
        "{shown}"
    );
}

#[test]
fn the_placeholder_is_gone_once_there_is_text_and_takes_no_pointer() {
    let mut harness = Harness::new();
    let empty = Content::new();
    let frame = composer(&mut harness, &empty, LONG);
    // The text area's text cursor over the placeholder.
    assert_eq!(
        harness.interaction(&frame, Point::new(20.0, PADDING_Y + 4.0)),
        mouse::Interaction::Text
    );

    let typed = Content::with_text("hi");
    let mut frame = composer(&mut harness, &typed, LONG);
    assert_eq!(placeholder_bounds(&mut harness, &mut frame), None);
}
