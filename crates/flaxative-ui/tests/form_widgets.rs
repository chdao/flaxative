//! The form widgets of the administration screens (Server administration plan, Task 8):
//! the colour field, the tri-state permission buttons, the stop slider, the multi-line
//! field, the searchable select and the radio options, driven through iced's widget protocol with the
//! software renderer (no window, no GPU); and the user settings' rows, which moved into
//! `widgets::form`, laid out as before.

use flaxative_core::{SettingsTab, UserAction};
use flaxative_ui::screens::settings;
use flaxative_ui::widgets::color_field;
use flaxative_ui::widgets::form::{self, Choice, ChoicePicture, RadioOption};
use flaxative_ui::widgets::slider;
use flaxative_ui::widgets::text_input;
use flaxative_ui::widgets::tri_state::{self, TriState};
use iced::keyboard::{self, key};
use iced::widget::container;
use iced::{Event, Point, mouse};

mod common;
mod headless;
use headless::Harness;

#[derive(Clone, Debug, PartialEq)]
enum Msg {
    Color(u32),
    Permission(TriState),
    Stop(u32),
    Text(String),
    Pick(u32),
}

/// A key press that types `character`.
fn type_char(character: char) -> Event {
    let text = character.to_string();
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Character(text.as_str().into()),
        modified_key: keyboard::Key::Character(text.as_str().into()),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: Some(text.as_str().into()),
        repeat: false,
    })
}

/// A press of the named key `named`.
fn press(named: key::Named) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(named),
        modified_key: keyboard::Key::Named(named),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

/// Ctrl+A: select everything in the focused field (the field follows the modifiers from
/// their own events).
fn select_all(harness: &mut Harness, frame: &mut headless::Frame<'_, Msg>, at: Point) {
    let modifiers = |modifiers| Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers));
    let mut published = harness.event(frame, at, &modifiers(keyboard::Modifiers::CTRL));
    published.extend(harness.event(frame, at, &ctrl_a()));
    published.extend(harness.event(frame, at, &modifiers(keyboard::Modifiers::empty())));
    assert!(published.is_empty(), "{published:?}");
}

fn ctrl_a() -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Character("a".into()),
        modified_key: keyboard::Key::Character("a".into()),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::CTRL,
        text: None,
        repeat: false,
    })
}

const LEFT: mouse::Button = mouse::Button::Left;

#[test]
fn hex_and_css_colour_parsing_table() {
    let valid: &[(&str, u32)] = &[
        ("#fff", 0xFF_FFFF),
        ("#FFF", 0xFF_FFFF),
        ("#1a2B3c", 0x1A_2B3C),
        // An alpha channel is dropped, as `parseColor` slices `#rrggbbaa` to `#rrggbb`.
        ("#1a2b3c80", 0x1A_2B3C),
        ("#abcd", 0xAA_BBCC),
        ("  #00ff00  ", 0x00_FF00),
        ("rgb(255, 0, 0)", 0xFF_0000),
        ("rgb(0 128 255)", 0x00_80FF),
        ("rgba(10,20,30,0.5)", 0x0A_141E),
        ("RGB(100%, 0%, 50%)", 0xFF_0080),
        ("rgb(300, -5, 0)", 0xFF_0000),
        ("hsl(0, 100%, 50%)", 0xFF_0000),
        ("hsl(120deg 100% 25%)", 0x00_8000),
        ("hsl(240, 100%, 50%)", 0x00_00FF),
        ("hsla(0.5turn, 100%, 50%, 0.3)", 0x00_FFFF),
        ("red", 0xFF_0000),
        ("RebeccaPurple", 0x66_3399),
        ("  teal  ", 0x00_8080),
        ("transparent", 0),
    ];
    for (input, expected) in valid {
        assert_eq!(color_field::parse(input), Some(*expected), "{input:?}");
    }
    let invalid = [
        "",
        "#",
        "#12",
        "#ggg",
        "#12345",
        "#1234567",
        "notacolor",
        "rgb(1,2)",
        "hsl(0,0)",
        "rgb(a, b, c)",
        "#fff fff",
    ];
    for input in invalid {
        assert_eq!(color_field::parse(input), None, "{input:?}");
    }
    assert_eq!(color_field::hex(0x1A_2B3C), "#1A2B3C");
    assert_eq!(color_field::hex(0), "#000000");
}

#[test]
fn invalid_colour_keeps_last_value() {
    // The commit rule on its own: an invalid entry keeps the value and shows the error.
    let kept = color_field::commit("nope", 0x12_3456);
    assert_eq!(kept.changed, None);
    assert_eq!(kept.text, "#123456");
    assert!(kept.error);
    let changed = color_field::commit("red", 0x12_3456);
    assert_eq!(changed.changed, Some(0xFF_0000));
    assert_eq!(changed.text, "#FF0000");
    assert!(!changed.error);
    let same = color_field::commit("#123456", 0x12_3456);
    assert_eq!(same.changed, None);
    assert!(!same.error);

    // Through the widget: typing nonsense and Enter sends nothing and shows the error.
    let mut harness = Harness::new();
    let view = || -> flaxative_ui::Element<'static, Msg> {
        container(color_field::view(0x12_3456, Msg::Color))
            .width(400)
            .into()
    };
    let mut frame = harness.frame(view());
    let input = Point::new(40.0, 22.0);
    let mut published = harness.click(&mut frame, input, LEFT);
    select_all(&mut harness, &mut frame, input);
    for character in "nope".chars() {
        published.extend(harness.event(&mut frame, input, &type_char(character)));
    }
    published.extend(harness.event(&mut frame, input, &press(key::Named::Enter)));
    assert!(published.is_empty(), "{published:?}");
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(), tree);
    let texts = harness.texts(&mut frame);
    assert!(
        texts.contains(&color_field::INVALID.to_owned()),
        "the error shows: {texts:?}"
    );

    // A valid colour then goes through, and the error goes away.
    let mut published = harness.click(&mut frame, input, LEFT);
    select_all(&mut harness, &mut frame, input);
    for character in "#00ff00".chars() {
        published.extend(harness.event(&mut frame, input, &type_char(character)));
    }
    published.extend(harness.event(&mut frame, input, &press(key::Named::Enter)));
    assert_eq!(published, vec![Msg::Color(0x00_FF00)]);
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(
        container(color_field::view(0x00_FF00, Msg::Color)).width(400),
        tree,
    );
    let texts = harness.texts(&mut frame);
    assert!(
        !texts.contains(&color_field::INVALID.to_owned()),
        "{texts:?}"
    );
}

/// The centres of the Deny, Neutral and Allow buttons: 32 px squares between a 1 px border
/// and 1 px dividers.
const DENY_AT: Point = Point::new(17.0, 17.0);
const NEUTRAL_AT: Point = Point::new(50.0, 17.0);
const ALLOW_AT: Point = Point::new(83.0, 17.0);

#[test]
fn tri_state_click_cycles_to_the_clicked_state() {
    let mut harness = Harness::new();
    let mut frame = harness.frame(tri_state::view(TriState::Neutral, None, Msg::Permission));
    let bounds = frame.node().bounds();
    assert_eq!((bounds.width, bounds.height), (100.0, 34.0), "{bounds:?}");
    for (at, state) in [
        (DENY_AT, TriState::Deny),
        (NEUTRAL_AT, TriState::Neutral),
        (ALLOW_AT, TriState::Allow),
    ] {
        assert_eq!(
            harness.click(&mut frame, at, LEFT),
            vec![Msg::Permission(state)],
            "{state:?}"
        );
    }
}

#[test]
fn disabled_tri_state_emits_nothing_and_has_tooltip() {
    const REASON: &str = "You can't change a permission you don't have.";
    let mut harness = Harness::new();
    let mut frame = harness.frame(tri_state::view(
        TriState::Allow,
        Some(REASON),
        Msg::Permission,
    ));
    for at in [DENY_AT, NEUTRAL_AT, ALLOW_AT] {
        assert!(harness.click(&mut frame, at, LEFT).is_empty());
    }
    let moved = Event::Mouse(mouse::Event::CursorMoved {
        position: NEUTRAL_AT,
    });
    harness.event(&mut frame, NEUTRAL_AT, &moved);
    // iced's tooltip card takes no part in operations, so its text cannot be read here;
    // that it floats can.
    assert!(harness.overlay(&mut frame).is_some(), "the tooltip is open");

    // Enabled, or disabled without a reason, the buttons have no tooltip.
    for disabled in [None, Some("")] {
        let mut frame = harness.frame(tri_state::view(TriState::Allow, disabled, Msg::Permission));
        harness.event(&mut frame, NEUTRAL_AT, &moved);
        assert!(harness.overlay(&mut frame).is_none(), "{disabled:?}");
    }
}

/// Slowmode's stops (`SlowmodeControl.tsx` `SLOWMODE_STOP_SECONDS`).
const SLOWMODE: [u32; 14] = [
    0, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600,
];

#[test]
fn stop_slider_snaps() {
    assert_eq!(slider::nearest_stop(0, &SLOWMODE), 0);
    assert_eq!(slider::nearest_stop(7, &SLOWMODE), 1);
    assert_eq!(slider::nearest_stop(8, &SLOWMODE), 2);
    assert_eq!(slider::nearest_stop(25_000, &SLOWMODE), 13);
    assert_eq!(slider::nearest_stop(3600, &SLOWMODE), 11);
    assert_eq!(slider::nearest_stop(5, &[]), 0);

    let mut harness = Harness::new();
    let mut frame = harness.frame(
        container(slider::stops(
            300,
            &SLOWMODE,
            |s| format!("{s}s"),
            Msg::Stop,
        ))
        .width(400),
    );
    // The track runs from the left edge to the value label's column.
    let track_end = 400.0 - slider::VALUE_WIDTH - slider::VALUE_GAP;
    assert_eq!(
        harness.click(&mut frame, Point::new(1.0, 8.0), LEFT),
        vec![Msg::Stop(0)]
    );
    let mut frame = harness.frame(
        container(slider::stops(
            300,
            &SLOWMODE,
            |s| format!("{s}s"),
            Msg::Stop,
        ))
        .width(400),
    );
    assert_eq!(
        harness.click(&mut frame, Point::new(track_end - 1.0, 8.0), LEFT),
        vec![Msg::Stop(21600)]
    );
    // Anywhere in between lands on a stop.
    let mut frame = harness
        .frame(container(slider::stops(0, &SLOWMODE, |s| format!("{s}s"), Msg::Stop)).width(400));
    for message in harness.click(&mut frame, Point::new(track_end * 0.37, 8.0), LEFT) {
        let Msg::Stop(seconds) = message else {
            panic!("{message:?}")
        };
        assert!(SLOWMODE.contains(&seconds), "{seconds}");
    }
    // The value is shown through `format` as it is: one off the stops (set elsewhere) is not
    // shown as its nearest stop, as the original's slider shows the value it holds.
    let mut frame = harness.frame(
        container(slider::stops(
            301,
            &SLOWMODE,
            |s| format!("{s}s"),
            Msg::Stop,
        ))
        .width(400),
    );
    let texts = harness.texts(&mut frame);
    assert!(texts.contains(&"301s".to_owned()), "{texts:?}");
}

#[test]
fn multiline_counter_and_max() {
    let mut harness = Harness::new();
    let view = |value: &str| -> flaxative_ui::Element<'static, Msg> {
        container(text_input::multiline(value, 10, Msg::Text))
            .width(400)
            .into()
    };
    let mut frame = harness.frame(view("hello"));
    assert!(
        harness.texts(&mut frame).contains(&"5/10".to_owned()),
        "{:?}",
        harness.texts(&mut frame)
    );
    // Both numbers are grouped as the original's `numberFormat` does.
    let mut long = harness
        .frame(container(text_input::multiline(&"x".repeat(1234), 2000, Msg::Text)).width(400));
    assert!(
        harness.texts(&mut long).contains(&"1,234/2,000".to_owned()),
        "{:?}",
        harness.texts(&mut long)
    );
    // The end of the first line, under the counter: the cursor goes after "hello".
    let inside = Point::new(380.0, 40.0);
    let mut published = harness.click(&mut frame, inside, LEFT);
    for character in "abcdefg".chars() {
        published.extend(harness.event(&mut frame, inside, &type_char(character)));
    }
    let Some(Msg::Text(last)) = published.last().cloned() else {
        panic!("typing publishes the text: {published:?}")
    };
    assert_eq!(last.chars().count(), 10, "{last:?}");
    assert!(last.contains("hello"), "{last:?}");
    // Every text sent is within the limit.
    for message in &published {
        let Msg::Text(text) = message else {
            panic!("{message:?}")
        };
        assert!(text.chars().count() <= 10, "{text:?}");
    }
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(&last), tree);
    assert!(harness.texts(&mut frame).contains(&"10/10".to_owned()));
    // At the limit, typing sends nothing.
    let more = harness.event(&mut frame, inside, &type_char('z'));
    assert!(more.is_empty(), "{more:?}");
}

/// #1251, for every field built on `multiline`: the caller's value comes back a frame late
/// (the view is drawn again before the store has taken the edit, then with the store's
/// answer). The field keeps its cursor through both frames, also with keys typed faster
/// than the answers; a value the caller changes itself (a reset) replaces the text.
#[test]
fn multiline_keeps_its_cursor_while_the_value_comes_back_late() {
    let mut harness = Harness::new();
    let view = |value: &str| -> flaxative_ui::Element<'static, Msg> {
        container(text_input::multiline(value, 100, Msg::Text))
            .width(400)
            .into()
    };
    let inside = Point::new(380.0, 40.0);
    let mut shown = String::new();
    let mut frame = harness.frame(view(&shown));
    assert!(harness.click(&mut frame, inside, LEFT).is_empty());
    // One answer per key.
    for character in "abc".chars() {
        let published = harness.event(&mut frame, inside, &type_char(character));
        let stale = harness.frame_after(view(&shown), frame.into_tree());
        let Some(Msg::Text(text)) = published.last() else {
            panic!("typing publishes the text: {published:?}")
        };
        shown.clone_from(text);
        frame = harness.frame_after(view(&shown), stale.into_tree());
    }
    assert_eq!(shown, "abc");
    // Two keys before the first answer; the answers then come one by one.
    let mut sent = Vec::new();
    for character in "de".chars() {
        sent.extend(harness.event(&mut frame, inside, &type_char(character)));
        frame = harness.frame_after(view(&shown), frame.into_tree());
    }
    for message in sent {
        let Msg::Text(text) = message else {
            panic!("{message:?}")
        };
        shown = text;
        frame = harness.frame_after(view(&shown), frame.into_tree());
    }
    assert_eq!(shown, "abcde");
    let published = harness.event(&mut frame, inside, &type_char('f'));
    assert_eq!(published, [Msg::Text("abcdef".to_owned())]);
    frame = harness.frame_after(view(&shown), frame.into_tree());
    frame = harness.frame_after(view("abcdef"), frame.into_tree());
    // The caller resets the value: the field shows it, and typing goes on from there.
    frame = harness.frame_after(view("xy"), frame.into_tree());
    assert!(harness.texts(&mut frame).contains(&"2/100".to_owned()));
    let published = harness.event(&mut frame, inside, &type_char('z'));
    assert_eq!(published, [Msg::Text("xyz".to_owned())]);
}

/// #1254, for every single-line field built on `text_input::synced` (the fields whose value
/// is the store's): the caller's value comes back a frame late (the view is drawn again
/// before the store has taken the edit, then with the store's answer). No key is lost, also
/// with keys typed faster than the answers; the cursor and the selection survive both
/// frames; a value the caller changes itself (a reset) replaces the text.
#[test]
fn synced_keeps_every_key_while_the_value_comes_back_late() {
    let mut harness = Harness::new();
    let view = |value: &str| -> flaxative_ui::Element<'static, Msg> {
        container(text_input::synced("", value).on_input(Msg::Text))
            .width(400)
            .into()
    };
    let inside = Point::new(380.0, 20.0);
    let mut shown = "Charlie".to_owned();
    let mut frame = harness.frame(view(&shown));
    assert!(harness.click(&mut frame, inside, LEFT).is_empty());
    // Two keys before the first answer; the answers then come one by one.
    let mut sent = Vec::new();
    for character in "ab".chars() {
        sent.extend(harness.event(&mut frame, inside, &type_char(character)));
        frame = harness.frame_after(view(&shown), frame.into_tree());
    }
    assert_eq!(
        sent,
        [
            Msg::Text("Charliea".to_owned()),
            Msg::Text("Charlieab".to_owned())
        ]
    );
    for message in sent {
        let Msg::Text(text) = message else {
            panic!("{message:?}")
        };
        shown = text;
        frame = harness.frame_after(view(&shown), frame.into_tree());
    }
    assert_eq!(shown, "Charlieab");
    // One answer per key, typed in the middle: the cursor stays where the keys left it.
    for _ in 0.."ab".len() {
        assert!(
            harness
                .event(&mut frame, inside, &press(key::Named::ArrowLeft))
                .is_empty()
        );
    }
    for character in "-x".chars() {
        let published = harness.event(&mut frame, inside, &type_char(character));
        let stale = harness.frame_after(view(&shown), frame.into_tree());
        let Some(Msg::Text(text)) = published.last() else {
            panic!("typing publishes the text: {published:?}")
        };
        shown.clone_from(text);
        frame = harness.frame_after(view(&shown), stale.into_tree());
    }
    assert_eq!(shown, "Charlie-xab");
    // A selection survives a late frame: what is typed replaces it.
    select_all(&mut harness, &mut frame, inside);
    frame = harness.frame_after(view(&shown), frame.into_tree());
    let published = harness.event(&mut frame, inside, &type_char('Q'));
    assert_eq!(published, [Msg::Text("Q".to_owned())]);
    frame = harness.frame_after(view(&shown), frame.into_tree());
    let published = harness.event(&mut frame, inside, &type_char('r'));
    assert_eq!(published, [Msg::Text("Qr".to_owned())]);
    frame = harness.frame_after(view("Q"), frame.into_tree());
    frame = harness.frame_after(view("Qr"), frame.into_tree());
    // The caller resets the value: the field shows it, and typing goes on from there.
    frame = harness.frame_after(view("xy"), frame.into_tree());
    let published = harness.event(&mut frame, inside, &type_char('z'));
    assert_eq!(published, [Msg::Text("xyz".to_owned())]);
}

#[test]
fn select_filters_by_query() {
    let choices = vec![
        Choice::new(1, "general"),
        Choice::new(2, "voice-chat"),
        Choice::new(3, "off-topic"),
        Choice::new(4, "General Voice"),
    ];
    let labels = |found: Vec<&Choice<u32>>| -> Vec<String> {
        found
            .into_iter()
            .map(|choice| choice.label.clone())
            .collect()
    };
    assert_eq!(
        labels(form::filter(&choices, "GEN")),
        ["general", "General Voice"]
    );
    assert_eq!(
        labels(form::filter(&choices, " voice ")),
        ["voice-chat", "General Voice"]
    );
    assert_eq!(labels(form::filter(&choices, "")).len(), 4);
    assert!(form::filter(&choices, "nothing").is_empty());

    // Through the widget: a click opens the list, typing filters it, a click picks.
    let mut harness = Harness::new();
    let view = || -> flaxative_ui::Element<'static, Msg> {
        container(form::select(&choices, Some(&1), Msg::Pick))
            .width(300)
            .into()
    };
    let mut frame = harness.frame(view());
    assert!(harness.overlay(&mut frame).is_none(), "closed at first");
    let field = Point::new(40.0, 20.0);
    let mut published = harness.click(&mut frame, field, LEFT);
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(), tree);
    let shown = harness.overlay(&mut frame).expect("the list is open");
    let shown: Vec<&str> = shown.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(
        shown,
        ["general", "voice-chat", "off-topic", "General Voice"]
    );
    for character in "off".chars() {
        published.extend(harness.event(&mut frame, field, &type_char(character)));
    }
    assert!(published.is_empty(), "{published:?}");
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(), tree);
    let shown = harness.overlay(&mut frame).expect("the list is open");
    assert_eq!(
        shown
            .iter()
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>(),
        ["off-topic"]
    );
    let row = shown[0].1;
    let at = Point::new(row.x + 4.0, row.center_y());
    let mut picked = harness.overlay_event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::ButtonPressed(LEFT)),
    );
    picked.extend(harness.overlay_event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::ButtonReleased(LEFT)),
    ));
    assert_eq!(picked, vec![Msg::Pick(3)]);
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(), tree);
    assert!(
        harness.overlay(&mut frame).is_none(),
        "picking closes the list"
    );
}

/// The select's open list drawn as the runtime draws it (the overlay is asked for again
/// before drawing): the row under the cursor shows its hover (the review of #674: a list
/// built anew for the drawing never saw `RedrawRequested` and drew no hover).
#[test]
fn select_list_hover_survives_the_runtime_redraw() {
    let choices = vec![Choice::new(1, "general"), Choice::new(2, "voice-chat")];
    let mut harness = Harness::new();
    let view = || -> flaxative_ui::Element<'static, Msg> {
        container(form::select(&choices, Some(&1), Msg::Pick))
            .width(300)
            .into()
    };
    let mut frame = harness.frame(view());
    let opened = harness.click(&mut frame, Point::new(40.0, 20.0), LEFT);
    assert!(opened.is_empty(), "{opened:?}");
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(), tree);
    let rows = harness.overlay(&mut frame).expect("the list is open");
    let (first, second) = (rows[0].1, rows[1].1);
    // Right of the labels, inside the rows.
    let x = 280.0;
    let pixels = harness
        .overlay_frame(&mut frame, Point::new(x, second.center_y()))
        .expect("the list is open");
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "positions inside the frame"
    )]
    let at = |y: f32| headless::pixel(&pixels, x as usize, y as usize);
    assert_ne!(
        at(second.center_y()),
        at(first.center_y()),
        "the hovered row is highlighted"
    );
}

/// "Select…" stands in the field while nothing is chosen, and "No results found" in the
/// list when nothing matches (`FormCombobox`).
#[test]
fn select_placeholder_and_empty_list() {
    let choices = vec![Choice::new(1, "general")];
    let mut harness = Harness::new();
    let view = || -> flaxative_ui::Element<'static, Msg> {
        container(form::select(&choices, None, Msg::Pick))
            .width(300)
            .into()
    };
    let mut frame = harness.frame(view());
    let field = Point::new(40.0, 20.0);
    let mut published = harness.click(&mut frame, field, LEFT);
    for character in "zzz".chars() {
        published.extend(harness.event(&mut frame, field, &type_char(character)));
    }
    assert!(published.is_empty(), "{published:?}");
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(), tree);
    let shown = harness.overlay(&mut frame).expect("the list is open");
    assert_eq!(
        shown
            .iter()
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>(),
        [form::NO_RESULTS]
    );
    assert_eq!(form::NO_RESULTS, "No results found");
    assert_eq!(form::SELECT_PLACEHOLDER, "Select…");
}

/// A click on the swatch commits the typed text before opening the picker, as the
/// original's blur does.
#[test]
fn swatch_click_commits_the_typed_text() {
    let mut harness = Harness::new();
    let view = || -> flaxative_ui::Element<'static, Msg> {
        container(color_field::view(0x12_3456, Msg::Color))
            .width(400)
            .into()
    };
    let mut frame = harness.frame(view());
    let input = Point::new(40.0, 22.0);
    let mut published = harness.click(&mut frame, input, LEFT);
    select_all(&mut harness, &mut frame, input);
    for character in "red".chars() {
        published.extend(harness.event(&mut frame, input, &type_char(character)));
    }
    assert!(published.is_empty(), "{published:?}");
    let swatch = Point::new(400.0 - color_field::SWATCH_WIDTH / 2.0, 22.0);
    let published = harness.click(&mut frame, swatch, LEFT);
    assert_eq!(published, vec![Msg::Color(0xFF_0000)]);
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(), tree);
    assert!(harness.overlay(&mut frame).is_some(), "the picker opens");
}

/// The rows of user settings pages, each text with its bounds, as they were laid out before
/// the rows moved into `widgets::form` (`tests/form_widgets_settings_rows.txt`). With
/// `UPDATE_SETTINGS_ROWS=1` the file is written instead.
#[test]
fn user_settings_rows_unchanged() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/form_widgets_settings_rows.txt");
    let mut harness = Harness::new();
    let mut lines = Vec::new();
    for tab in [
        SettingsTab::ChatSettings,
        SettingsTab::AdvancedSettings,
        SettingsTab::Notifications,
        SettingsTab::Appearance,
        SettingsTab::AccountSecurity,
    ] {
        let mut app = common::app_with_history(Vec::new());
        common::user(&mut app, UserAction::OpenSettings(Some(tab)));
        let mut frame = harness.frame(settings::view(&app));
        lines.push(format!("== {tab:?}"));
        for (text, bounds) in harness.placed(&mut frame) {
            lines.push(format!(
                "{text:?} {} {} {} {}",
                bounds.x, bounds.y, bounds.width, bounds.height
            ));
        }
    }
    let actual = lines.join("\n") + "\n";
    if std::env::var_os("UPDATE_SETTINGS_ROWS").is_some_and(|value| value == "1") {
        std::fs::write(&path, &actual).expect("write the settings rows");
        return;
    }
    let expected = std::fs::read_to_string(&path).expect("the recorded settings rows");
    assert_eq!(actual, expected);
}

/// Three radios, the middle one disabled when `disabled`, the whole group when `group`.
fn radios(
    selected: Option<u32>,
    disabled: bool,
    group: bool,
) -> flaxative_ui::Element<'static, Msg> {
    let options = [
        RadioOption {
            value: 1,
            label: "Use global profile",
            description: Some("Show your global profile avatar in this community"),
            disabled: false,
        },
        RadioOption {
            value: 2,
            label: "Use custom image",
            description: Some("Upload a custom avatar for this community"),
            disabled,
        },
        RadioOption {
            value: 3,
            label: "Don't show",
            description: None,
            disabled: false,
        },
    ];
    container(form::radio_options(&options, selected, group, Msg::Pick))
        .width(500)
        .into()
}

/// The bounds of each radio (its circle and its label) of a [`radios`] frame, in order: the
/// container's column holds one column per option, the radio first.
fn radio_bounds(frame: &headless::Frame<'_, Msg>) -> Vec<iced::Rectangle> {
    let layout = iced::advanced::Layout::new(frame.node());
    let group = layout.children().next().expect("the group");
    group
        .children()
        .map(|item| item.children().next().expect("the radio").bounds())
        .collect()
}

/// The centre of the `index`th radio's label (right of the 18 px circle).
fn label_of(frame: &headless::Frame<'_, Msg>, index: usize) -> Point {
    let bounds = radio_bounds(frame)[index];
    Point::new(bounds.x + 40.0, bounds.center_y())
}

/// The centre of the `index`th radio's 18 px circle.
fn circle_of(frame: &headless::Frame<'_, Msg>, index: usize) -> Point {
    let bounds = radio_bounds(frame)[index];
    Point::new(bounds.x + 9.0, bounds.center_y())
}

#[test]
fn a_disabled_radio_cannot_be_picked() {
    let mut harness = Harness::new();
    let mut frame = harness.frame(radios(Some(1), true, false));
    let disabled = label_of(&frame, 1);
    assert!(
        harness.click(&mut frame, disabled, LEFT).is_empty(),
        "the disabled radio sends nothing"
    );
    let circle = circle_of(&frame, 1);
    assert!(harness.click(&mut frame, circle, LEFT).is_empty());
    let neighbour = label_of(&frame, 2);
    assert_eq!(
        harness.click(&mut frame, neighbour, LEFT),
        vec![Msg::Pick(3)]
    );
    // Enabled, the same radio is picked.
    let mut frame = harness.frame(radios(Some(1), false, false));
    assert_eq!(
        harness.click(&mut frame, disabled, LEFT),
        vec![Msg::Pick(2)]
    );
}

#[test]
fn a_disabled_selected_radio_stays_checked() {
    let mut harness = Harness::new();
    let at = |harness: &mut Harness, selected: Option<u32>| {
        let frame = harness.frame(radios(selected, true, false));
        let circle = circle_of(&frame, 1);
        let pixels = harness.draw(&frame, Point::ORIGIN, "disabled_radio");
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "positions inside the frame"
        )]
        headless::pixel(&pixels, circle.x as usize, circle.y as usize)
    };
    let checked = at(&mut harness, Some(2));
    let unchecked = at(&mut harness, Some(1));
    assert_ne!(checked, unchecked, "the disabled radio shows its dot");
    // And it still cannot be picked away from by clicking on it.
    let mut frame = harness.frame(radios(Some(2), true, false));
    let disabled = label_of(&frame, 1);
    assert!(harness.click(&mut frame, disabled, LEFT).is_empty());
}

#[test]
fn a_disabled_group_sends_nothing() {
    let mut harness = Harness::new();
    let mut frame = harness.frame(radios(Some(1), false, true));
    for index in 0..3 {
        let at = label_of(&frame, index);
        assert!(harness.click(&mut frame, at, LEFT).is_empty(), "{index}");
    }
}

/// An existing caller's group (the ban modal's history choice) is laid out and drawn as
/// before: `radio_group` is `radio_options` with nothing disabled, and greying an option
/// moves nothing.
#[test]
fn radio_group_is_unchanged() {
    let tuples: [(u32, &str, Option<&str>); 3] = [
        (
            1,
            "Use global profile",
            Some("Show your global profile avatar in this community"),
        ),
        (
            2,
            "Use custom image",
            Some("Upload a custom avatar for this community"),
        ),
        (3, "Don't show", None),
    ];
    let mut harness = Harness::new();
    let mut group =
        harness.frame(container(form::radio_group(&tuples, Some(1), Msg::Pick)).width(500));
    let mut options = harness.frame(radios(Some(1), false, false));
    let placed = harness.placed(&mut group);
    assert_eq!(placed, harness.placed(&mut options));
    let bounds = radio_bounds(&group);
    assert_eq!(bounds, radio_bounds(&options));
    assert_eq!(
        harness.draw(&group, Point::ORIGIN, "radio_group"),
        harness.draw(&options, Point::ORIGIN, "radio_options"),
    );
    // The radios start at the left edge; the descriptions past the 26 px indent.
    assert!(bounds.iter().all(|radio| radio.x == 0.0), "{bounds:?}");
    let description = placed
        .iter()
        .find(|(text, _)| text == "Show your global profile avatar in this community")
        .map(|(_, bounds)| *bounds)
        .expect("placed");
    assert_eq!(description.x, 26.0);
    // Greying an option, or the group, moves nothing.
    let mut greyed = harness.frame(radios(Some(1), true, false));
    assert_eq!(placed, harness.placed(&mut greyed));
    assert_eq!(bounds, radio_bounds(&greyed));
    let mut all = harness.frame(radios(Some(1), false, true));
    assert_eq!(placed, harness.placed(&mut all));
    assert_eq!(bounds, radio_bounds(&all));
}

/// The "Profile type" choices: the global profile without a picture, a community with its
/// acronym, one with its icon.
fn pictured_choices() -> Vec<Choice<u32>> {
    vec![
        Choice::new(0, "Global profile"),
        Choice::new(1, "Rust Lounge").picture(Some(ChoicePicture::Acronym("RL".to_owned()))),
        Choice::new(2, "Pictured").picture(Some(ChoicePicture::Image(
            iced::widget::image::Handle::from_rgba(2, 2, vec![200; 16]),
        ))),
    ]
}

#[test]
fn select_entries_draw_their_picture() {
    let field = Point::new(40.0, 20.0);
    let mut harness = Harness::new();
    let pictured = pictured_choices();
    let view = |choices: &[Choice<u32>], selected: u32| -> flaxative_ui::Element<'static, Msg> {
        container(form::select(choices, Some(&selected), Msg::Pick))
            .width(300)
            .into()
    };

    // The field: the chosen community's picture, 28 px, centred in the 40 px field.
    let mut frame = harness.frame(view(&pictured, 2));
    let pictures = harness.containers(&mut frame, form::CHOICE_PICTURE_ID);
    assert_eq!(pictures.len(), 1, "{pictures:?}");
    assert_eq!((pictures[0].width, pictures[0].height), (28.0, 28.0));
    assert_eq!((pictures[0].x, pictures[0].y), (16.0, 6.0));
    // An acronym's letters stand in the picture.
    let mut frame = harness.frame(view(&pictured, 1));
    let pictures = harness.containers(&mut frame, form::CHOICE_PICTURE_ID);
    assert_eq!(pictures.len(), 1, "{pictures:?}");
    let letters = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == "RL")
        .map(|(_, bounds)| bounds)
        .expect("the acronym is placed");
    assert!(pictures[0].contains(letters.center()), "{letters:?}");
    // No picture for the global profile.
    let mut frame = harness.frame(view(&pictured, 0));
    assert!(
        harness
            .containers(&mut frame, form::CHOICE_PICTURE_ID)
            .is_empty()
    );

    // The list: a picture before each community's label.
    let mut frame = harness.frame(view(&pictured, 0));
    assert!(harness.click(&mut frame, field, LEFT).is_empty());
    let mut frame = harness.frame_after(view(&pictured, 0), frame.into_tree());
    let pictures = harness
        .overlay_containers(&mut frame, form::CHOICE_PICTURE_ID)
        .expect("the list is open");
    assert_eq!(pictures.len(), 2, "{pictures:?}");
    let placed = harness.overlay(&mut frame).expect("the list is open");
    let label = |text: &str| {
        placed
            .iter()
            .find(|(placed, _)| placed == text)
            .map(|(_, bounds)| *bounds)
            .unwrap_or_else(|| panic!("{text:?} in {placed:?}"))
    };
    for (picture, name) in pictures.iter().zip(["Rust Lounge", "Pictured"]) {
        assert_eq!((picture.width, picture.height), (28.0, 28.0), "{name}");
        let label = label(name);
        assert_eq!(
            label.x,
            picture.x + 28.0 + 4.0,
            "{name}: 4 px after the picture"
        );
        assert!(
            (label.center_y() - picture.center_y()).abs() < 1.0,
            "{name}: {label:?} beside {picture:?}"
        );
    }
    assert!(
        pictures[0].contains(label("RL").center()),
        "the acronym in its disc"
    );

    // An entry without a picture is laid out as in a list without pictures.
    let plain: Vec<Choice<u32>> = pictured
        .iter()
        .map(|choice| Choice::new(choice.value, choice.label.clone()))
        .collect();
    let mut frame = harness.frame(view(&plain, 0));
    assert!(harness.click(&mut frame, field, LEFT).is_empty());
    let mut frame = harness.frame_after(view(&plain, 0), frame.into_tree());
    let before = harness.overlay(&mut frame).expect("the list is open");
    let global = |placed: &[(String, iced::Rectangle)]| {
        placed
            .iter()
            .find(|(text, _)| text == "Global profile")
            .map(|(_, bounds)| *bounds)
            .expect("listed")
    };
    assert_eq!(global(&placed), global(&before));
}

#[test]
fn a_disabled_select_does_not_open() {
    let choices = pictured_choices();
    let mut harness = Harness::new();
    let view = || -> flaxative_ui::Element<'static, Msg> {
        container(form::select(&choices, Some(&1), Msg::Pick).disabled(true))
            .width(300)
            .into()
    };
    let field = Point::new(40.0, 20.0);
    let mut frame = harness.frame(view());
    let mut published = harness.click(&mut frame, field, LEFT);
    for character in "rust".chars() {
        published.extend(harness.event(&mut frame, field, &type_char(character)));
    }
    assert!(published.is_empty(), "{published:?}");
    let mut frame = harness.frame_after(view(), frame.into_tree());
    assert!(harness.overlay(&mut frame).is_none(), "no list");
    // Still shows the chosen entry's picture, greyed.
    assert_eq!(
        harness
            .containers(&mut frame, form::CHOICE_PICTURE_ID)
            .len(),
        1
    );
    // Enabled, the same click opens it.
    let enabled = || -> flaxative_ui::Element<'static, Msg> {
        container(form::select(&choices, Some(&1), Msg::Pick).disabled(false))
            .width(300)
            .into()
    };
    let mut frame = harness.frame(enabled());
    assert!(harness.click(&mut frame, field, LEFT).is_empty());
    let mut frame = harness.frame_after(enabled(), frame.into_tree());
    assert!(harness.overlay(&mut frame).is_some(), "the list opens");
}
