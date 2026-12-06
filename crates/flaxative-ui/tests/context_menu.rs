//! The context menu widget (Daily use plan, Task 8; spec §3.2, #367, #443): the card is as
//! wide as its widest row (`width: max-content`) between 13 rem and 21.5 rem and never wider
//! than the window less 1.5 rem, labels stay on one line and end in an ellipsis past the
//! maximum, rows may carry a hint under the label, an icon or be disabled, a submenu row may
//! act when clicked while hovering it opens the submenu, and the menu opens 4 px under the
//! cursor, its submenu 10 px beside its row, both kept 12 px inside the window
//! (`ContextMenu.module.css:18-43,351-369`, `ContextMenu.tsx:66-68,378-620`).
//!
//! The widget runs through iced's widget protocol with the software renderer.

use flaxative_ui::theme::fonts::FONT_SANS_MEDIUM;
use flaxative_ui::theme::icons::IconName;
use flaxative_ui::widgets::context_menu::{self, Item, Menu};
use flaxative_ui::widgets::inline_flow::measure_text;
use iced::widget::{container, space};
use iced::{Event, Fill, Point, Rectangle, mouse};

mod headless;
use headless::{Frame, Harness, SIZE};

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Close,
    Submenu(Option<usize>),
    Act(&'static str),
}

/// `.contextMenu { padding: .375rem; border: .0625rem }` on each side.
const CARD_INSET: f32 = 6.0 + 1.0;
/// `.item { padding: .3125rem .5rem; border: .0625rem }` left and right, and the grid's
/// `gap: .5rem` between the label and its end column.
const ROW_EXTRAS: f32 = 2.0 * (8.0 + 1.0) + 8.0;

fn action(label: &str, name: &'static str) -> Item<'static, Msg> {
    Item::Action {
        label: label.to_owned(),
        on_press: Msg::Act(name),
        danger: false,
        hint: None,
        disabled: false,
        icon: None,
    }
}

fn menu(items: Vec<Item<'static, Msg>>, anchor: Point, open: Option<usize>) -> Menu<'static, Msg> {
    Menu {
        items,
        anchor,
        open_submenu: open,
        on_submenu: Box::new(Msg::Submenu),
        on_close: Msg::Close,
    }
}

fn frame(harness: &mut Harness, menu: Menu<'static, Msg>) -> Frame<'static, Msg> {
    harness.frame(context_menu::view(space().width(Fill).height(Fill), menu))
}

/// The cards of the open menu, main card first, in window coordinates.
fn cards(frame: &Frame<'_, Msg>) -> Vec<Rectangle> {
    cards_in(frame.node())
}

/// The cards of the menu `stack` (what [`context_menu::view`] returns) has open, the stack
/// being at the window's origin.
fn cards_in(stack: &iced::advanced::layout::Node) -> Vec<Rectangle> {
    let anchored = stack.children().last().expect("the anchored menu");
    let origin = anchored.bounds().position();
    anchored
        .children()
        .iter()
        .map(|card| {
            let bounds = card.bounds();
            Rectangle {
                x: origin.x + bounds.x,
                y: origin.y + bounds.y,
                ..bounds
            }
        })
        .collect()
}

fn label_width(label: &str) -> f32 {
    measure_text(label, FONT_SANS_MEDIUM, 13.0).ceil()
}

fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 0.5,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn width_fits_widest_label() {
    let mut harness = Harness::new();
    let long = "Mark as read and keep the channel open";
    let mut first = frame(
        &mut harness,
        menu(
            vec![action("Copy link", "copy"), action(long, "read")],
            Point::new(100.0, 100.0),
            None,
        ),
    );
    let card = cards(&first)[0];
    assert_close(
        card.width,
        label_width(long) + ROW_EXTRAS + 2.0 * CARD_INSET,
    );
    assert!(card.width > context_menu::MIN_WIDTH, "{}", card.width);
    assert!(harness.texts(&mut first).contains(&long.to_owned()));

    // A row's end column counts: the caret of a submenu, the checkbox of a toggle, an icon.
    let label = "Notification settings for this channel";
    for (item, end) in [
        (
            Item::Submenu {
                label: label.to_owned(),
                items: vec![action("For 15 minutes", "15")],
                on_press: None,
            },
            14.0,
        ),
        (
            Item::Toggle {
                label: label.to_owned(),
                checked: true,
                on_toggle: Msg::Act("toggle"),
            },
            18.0,
        ),
        (
            Item::Action {
                label: label.to_owned(),
                on_press: Msg::Act("icon"),
                danger: false,
                hint: None,
                disabled: false,
                icon: Some(IconName::Bell),
            },
            18.0,
        ),
    ] {
        let row = frame(
            &mut harness,
            menu(vec![item], Point::new(100.0, 100.0), None),
        );
        assert_close(
            cards(&row)[0].width,
            label_width(label) + ROW_EXTRAS + end + 2.0 * CARD_INSET,
        );
    }
}

#[test]
fn width_clamped_min_13rem_max_21_5rem() {
    let mut harness = Harness::new();
    let short = frame(
        &mut harness,
        menu(vec![action("Copy", "copy")], Point::new(100.0, 100.0), None),
    );
    assert_close(cards(&short)[0].width, 208.0);
    assert_close(context_menu::MIN_WIDTH, 208.0);
    assert_close(context_menu::MAX_WIDTH, 344.0);

    let long = "A label far longer than twenty-one and a half rem could ever hold on one line";
    let wide = frame(
        &mut harness,
        menu(vec![action(long, "long")], Point::new(100.0, 100.0), None),
    );
    assert_close(cards(&wide)[0].width, 344.0);

    // The window less 1.5 rem when that is narrower, even below 13 rem.
    let narrow = harness.frame(
        container(context_menu::view(
            space().width(Fill).height(Fill),
            menu(vec![action(long, "long")], Point::new(20.0, 20.0), None),
        ))
        .width(200.0)
        .height(Fill),
    );
    assert_close(
        cards_in(&narrow.node().children()[0])[0].width,
        200.0 - 24.0,
    );
}

#[test]
fn long_label_ellipsised_not_wrapped() {
    let mut harness = Harness::new();
    let long = "A label far longer than twenty-one and a half rem could ever hold on one line";
    let mut frame = frame(
        &mut harness,
        menu(vec![action(long, "long")], Point::new(100.0, 100.0), None),
    );
    let card = cards(&frame)[0];
    // One 2 rem row: the label did not wrap.
    assert_close(card.height, 32.0 + 2.0 * CARD_INSET);
    let texts = harness.texts(&mut frame);
    let shown = texts
        .iter()
        .find(|text| text.starts_with("A label far"))
        .expect("the label");
    assert!(shown.ends_with('…'), "{shown}");
    assert!(shown.len() < long.len());
    let room = card.width - 2.0 * CARD_INSET - ROW_EXTRAS;
    assert!(
        measure_text(shown, FONT_SANS_MEDIUM, 13.0) <= room,
        "{shown}"
    );
}

#[test]
fn submenu_trigger_click_emits() {
    let mut harness = Harness::new();
    let items = || {
        vec![
            action("Mark as read", "read"),
            Item::Submenu {
                label: "Mute channel".to_owned(),
                items: vec![action("For 15 minutes", "15")],
                on_press: Some(Msg::Act("mute")),
            },
        ]
    };
    let at = Point::new(100.0, 100.0);
    let mut closed = frame(&mut harness, menu(items(), at, None));
    let card = cards(&closed)[0];
    // The second row's label.
    let row = Point::new(card.x + 40.0, card.y + CARD_INSET + 32.0 + 16.0);
    let hovered = harness.event(
        &mut closed,
        row,
        &Event::Mouse(mouse::Event::CursorMoved { position: row }),
    );
    assert_eq!(hovered, vec![Msg::Submenu(Some(1))]);
    let clicked = harness.click(&mut closed, row, mouse::Button::Left);
    assert_eq!(clicked, vec![Msg::Act("mute")]);

    // Without its own action, a click opens or closes the submenu as before.
    let mut plain = frame(
        &mut harness,
        menu(
            vec![Item::Submenu {
                label: "Remove reaction".to_owned(),
                items: vec![action("👍", "thumbs")],
                on_press: None,
            }],
            at,
            None,
        ),
    );
    let row = Point::new(card.x + 40.0, card.y + CARD_INSET + 16.0);
    let hovered = harness.event(
        &mut plain,
        row,
        &Event::Mouse(mouse::Event::CursorMoved { position: row }),
    );
    assert_eq!(hovered, vec![Msg::Submenu(Some(0))]);
    assert_eq!(
        harness.click(&mut plain, row, mouse::Button::Left),
        vec![Msg::Submenu(Some(0))]
    );

    // With the submenu open and its own action, a click on the caret still closes it.
    let mut open = frame(&mut harness, menu(items(), at, Some(1)));
    let caret = Point::new(
        card.x + card.width - CARD_INSET - 9.0 - 7.0,
        card.y + CARD_INSET + 32.0 + 16.0,
    );
    harness.event(
        &mut open,
        caret,
        &Event::Mouse(mouse::Event::CursorMoved { position: caret }),
    );
    assert_eq!(
        harness.click(&mut open, caret, mouse::Button::Left),
        vec![Msg::Submenu(None)]
    );
}

#[test]
fn disabled_row_emits_nothing() {
    let mut harness = Harness::new();
    let mut frame = frame(
        &mut harness,
        menu(
            vec![Item::Action {
                label: "Mark as read".to_owned(),
                on_press: Msg::Act("read"),
                danger: false,
                hint: None,
                disabled: true,
                icon: None,
            }],
            Point::new(100.0, 100.0),
            None,
        ),
    );
    let card = cards(&frame)[0];
    let row = Point::new(card.x + 40.0, card.y + CARD_INSET + 16.0);
    assert_eq!(
        harness.click(&mut frame, row, mouse::Button::Left),
        Vec::<Msg>::new()
    );
    // Still drawn, and a click on it does not close the menu either.
    assert!(
        harness
            .texts(&mut frame)
            .contains(&"Mark as read".to_owned())
    );
}

#[test]
fn hint_row_height() {
    let mut harness = Harness::new();
    let mut frame = frame(
        &mut harness,
        menu(
            vec![Item::Action {
                label: "Unmute channel".to_owned(),
                on_press: Msg::Act("unmute"),
                danger: false,
                hint: Some("Muted".to_owned()),
                disabled: false,
                icon: None,
            }],
            Point::new(100.0, 100.0),
            None,
        ),
    );
    // Border, padding, the 1.125 rem label, the hint's .0625 rem margin and 1 rem line.
    let row = 1.0 + 5.0 + 18.0 + 1.0 + 16.0 + 5.0 + 1.0;
    assert_close(row, 47.0);
    assert_close(cards(&frame)[0].height, row + 2.0 * CARD_INSET);
    let texts = harness.texts(&mut frame);
    let label = texts.iter().position(|text| text == "Unmute channel");
    let hint = texts.iter().position(|text| text == "Muted");
    assert!(label.is_some() && hint > label, "{texts:?}");

    // A hint longer than the card wraps under the label (`max-width: 20rem`).
    let long = "Muted until Saturday, 14 November 2026 at 18:30, then the channel notifies again";
    let wrapped = frame_with_hint(&mut harness, long);
    let card = cards(&wrapped)[0];
    assert!(card.width <= 344.0 + 0.5);
    assert!(
        card.height >= 47.0 + 16.0 + 2.0 * CARD_INSET - 0.5,
        "{card:?}"
    );
}

fn frame_with_hint(harness: &mut Harness, hint: &str) -> Frame<'static, Msg> {
    frame(
        harness,
        menu(
            vec![Item::Action {
                label: "Unmute channel".to_owned(),
                on_press: Msg::Act("unmute"),
                danger: false,
                hint: Some(hint.to_owned()),
                disabled: false,
                icon: None,
            }],
            Point::new(100.0, 100.0),
            None,
        ),
    )
}

#[test]
fn edge_padding_12() {
    let mut harness = Harness::new();
    let items = || {
        vec![
            action("Mark as read", "read"),
            Item::Submenu {
                label: "Mute channel".to_owned(),
                items: vec![action("For 15 minutes", "15"), action("For 1 hour", "60")],
                on_press: None,
            },
        ]
    };

    // 4 px under the cursor, its left edge at the cursor; the submenu 10 px past the row's
    // right edge, its top on the row's top.
    let at = Point::new(100.0, 100.0);
    let open = frame(&mut harness, menu(items(), at, Some(1)));
    let [main, sub] = cards(&open)[..] else {
        panic!("two cards");
    };
    assert_close(main.x, 100.0);
    assert_close(main.y, 104.0);
    assert_close(sub.x, main.x + main.width - CARD_INSET + 10.0);
    assert_close(sub.y, main.y + CARD_INSET + 32.0);

    // Near the bottom-right corner: kept 12 px inside on the right, flipped above the cursor
    // at the bottom; the submenu goes to the left of its row when it does not fit right.
    let at = Point::new(SIZE.width - 20.0, SIZE.height - 20.0);
    let corner = frame(&mut harness, menu(items(), at, Some(1)));
    let [main, sub] = cards(&corner)[..] else {
        panic!("two cards");
    };
    assert_close(main.x + main.width, SIZE.width - 12.0);
    assert_close(main.y + main.height, at.y - 4.0);
    assert_close(sub.x + sub.width, main.x + CARD_INSET - 10.0);
    assert!(sub.y + sub.height <= SIZE.height - 12.0 + 0.5, "{sub:?}");

    // Near the top-left corner: never closer than 12 px.
    let start = frame(&mut harness, menu(items(), Point::new(2.0, 2.0), None));
    let main = cards(&start)[0];
    assert_close(main.x, 12.0);
    assert_close(main.y, 12.0);
}
