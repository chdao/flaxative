//! The rich form field (Bio editor plan, Task 9; #1098 spec §3.1, §5.4, §5.6, §5.10, §9.2):
//! its layout inside the border, the counter, the keys with and without the popup, the
//! emoji button, the disabled and dimmed looks, the error, the placeholder and the spans.
//! The field is laid out and drawn by the software renderer (`headless`); what it answers is
//! checked as the [`Outcome`] its owner gets.

use flaxative_core::App;
use flaxative_core::chat::EmojiRef;
use flaxative_core::chat::autocomplete::{
    AutocompleteItem, AutocompleteModel, AutocompleteSection, SectionKind,
};
use flaxative_core::chat::port::AutocompleteAction;
use flaxative_core::selectors::profile_edit::BioEditorModel;
use flaxative_ui::screens::main::composer::highlighter::Flavor;
use flaxative_ui::theme::Theme;
use flaxative_ui::widgets::composer::{Key, Wrap};
use flaxative_ui::widgets::rich_field::{
    self, ACTIONS_ID, COUNTER_ID, EMOJI_BUTTON_ID, INPUT_ID, Message, Outcome, State, Texts,
    WRAPPER_ID,
};
use iced::widget::text_editor::{Action, Edit, Motion};
use iced::{Event, Point, Rectangle, Size, mouse};

mod common;
mod headless;
use headless::{Harness, pixel};

const LABEL: &str = "About me";
const DESCRIPTION: &str = "You can use links, emoji, and Markdown.";
const PLACEHOLDER: &str = "Doc, I'm from the future. I came here in a time machine that you invented. Now, I need your help to get back to the year 1985.";
const TEXTS: Texts<'static> = Texts {
    label: LABEL,
    description: DESCRIPTION,
};
/// Inside the frame that is drawn (`headless::SIZE`).
const WINDOW: Size = Size::new(600.0, 400.0);

fn app() -> App {
    common::app_with_history(Vec::new())
}

fn model(text: &str) -> BioEditorModel {
    BioEditorModel {
        text: text.to_owned(),
        cursor: text.len(),
        length: text.encode_utf16().count(),
        max: 160,
        placeholder: PLACEHOLDER.to_owned(),
        ..BioEditorModel::default()
    }
}

fn synced(model: &BioEditorModel) -> State {
    let mut state = State::default();
    state.sync(model);
    state
}

fn popup() -> AutocompleteModel {
    AutocompleteModel {
        sections: vec![AutocompleteSection {
            kind: SectionKind::Emoji,
            items: vec![
                AutocompleteItem::Emoji {
                    emoji: EmojiRef::Unicode("😄".to_owned()),
                    name: "smile".to_owned(),
                },
                AutocompleteItem::Emoji {
                    emoji: EmojiRef::Unicode("😃".to_owned()),
                    name: "smiley".to_owned(),
                },
            ],
        }],
        selected: 1,
    }
}

fn paste(text: &str) -> Message {
    Message::Edit(Action::Edit(Edit::Paste(std::sync::Arc::new(
        text.to_owned(),
    ))))
}

fn one(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, Message>,
    id: &'static str,
) -> Rectangle {
    let found = harness.containers(frame, id);
    assert_eq!(found.len(), 1, "one {id}: {found:?}");
    found[0]
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.51
}

#[test]
fn layout() {
    let app = app();
    let model = model("");
    let state = synced(&model);
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(rich_field::view(&app, &state, &model, TEXTS, false, None));
    let wrapper = one(&mut harness, &mut frame, WRAPPER_ID);
    let input = one(&mut harness, &mut frame, INPUT_ID);
    let actions = one(&mut harness, &mut frame, ACTIONS_ID);
    let button = one(&mut harness, &mut frame, EMOJI_BUTTON_ID);
    let counter = one(&mut harness, &mut frame, COUNTER_ID);
    // The wrapper: the input's 100 px and the 1 px border above and under.
    assert!(near(wrapper.height, 100.0 + 2.0), "{wrapper:?}");
    assert!(near(wrapper.width, WINDOW.width), "{wrapper:?}");
    // The input: inside the border, 100 px high.
    assert!(near(input.x, wrapper.x + 1.0), "{input:?}");
    assert!(near(input.y, wrapper.y + 1.0), "{input:?}");
    assert!(near(input.height, 100.0), "{input:?}");
    // The actions column: right of the input, inside the border, at least 48 px wide.
    assert!(
        near(actions.x, input.x + input.width),
        "{actions:?} {input:?}"
    );
    assert!(
        near(actions.x + actions.width, wrapper.x + wrapper.width - 1.0),
        "{actions:?}"
    );
    assert!(actions.width >= 48.0, "{actions:?}");
    assert!(near(actions.height, 100.0), "{actions:?}");
    // The emoji button: 32 px square at the top right, inside the 10 × 12 padding.
    assert!(
        near(button.width, 32.0) && near(button.height, 32.0),
        "{button:?}"
    );
    assert!(near(button.y, wrapper.y + 1.0 + 10.0), "{button:?}");
    assert!(
        near(
            button.x + button.width,
            wrapper.x + wrapper.width - 1.0 - 12.0
        ),
        "{button:?} {wrapper:?}"
    );
    // The counter: centred under the button, at the bottom inside the padding.
    assert!(
        near(counter.center_x(), button.center_x()),
        "{counter:?} {button:?}"
    );
    assert!(
        near(
            counter.y + counter.height,
            wrapper.y + wrapper.height - 1.0 - 10.0
        ),
        "{counter:?} {wrapper:?}"
    );
    let placed = harness.placed(&mut frame);
    let at = |text: &str| {
        placed
            .iter()
            .find(|(shown, _)| shown == text)
            .map(|(_, bounds)| *bounds)
            .unwrap_or_else(|| panic!("{text} in {placed:?}"))
    };
    // The text starts 16 px from the left (the placeholder is drawn where it is).
    let placeholder = at(PLACEHOLDER);
    assert!(
        near(placeholder.x, wrapper.x + 1.0 + 16.0),
        "{placeholder:?}"
    );
    assert!(
        near(placeholder.y, wrapper.y + 1.0 + 10.0),
        "{placeholder:?}"
    );
    // The label above, the description 8 px under the wrapper.
    let label = at(LABEL);
    assert!(
        near(label.y + label.height + 8.0, wrapper.y),
        "{label:?} {wrapper:?}"
    );
    let description = at(DESCRIPTION);
    assert!(
        near(description.y, wrapper.y + wrapper.height + 8.0),
        "{description:?}"
    );
    // The counter says the characters left.
    assert!(placed.iter().any(|(shown, _)| shown == "160"), "{placed:?}");
}

#[test]
fn counter_colour_at_50_and_49() {
    let theme = Theme::DARK;
    let colors = theme.colors();
    assert_eq!(rich_field::counter_color(&theme, 50), colors.text_tertiary);
    assert_eq!(rich_field::counter_color(&theme, 49), colors.status_danger);
    assert_eq!(rich_field::counter_color(&theme, 0), colors.status_danger);
    // Left is never negative.
    let mut over = model("abc");
    over.length = 200;
    assert_eq!(rich_field::left(&over), 0);
    let mut at_50 = model("");
    at_50.length = 110;
    assert_eq!(rich_field::left(&at_50), 50);
}

#[test]
fn counter_tooltip() {
    let mut model = model("");
    assert_eq!(rich_field::counter_tooltip(&model), "160 characters left");
    model.length = 159;
    assert_eq!(rich_field::counter_tooltip(&model), "1 character left");
    // Hovering the counter opens the tooltip.
    let app = app();
    let state = synced(&model);
    let mut harness = Harness::sized(WINDOW);
    let view = || rich_field::view(&app, &state, &model, TEXTS, false, None);
    let mut frame = harness.frame(view());
    assert!(harness.overlay(&mut frame).is_none(), "no tooltip yet");
    let counter = one(&mut harness, &mut frame, COUNTER_ID);
    let at = Point::new(counter.center_x(), counter.center_y());
    let _ = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(), tree);
    assert!(harness.overlay(&mut frame).is_some(), "the tooltip is open");
}

#[test]
fn typing_reports_edited() {
    let model = model("hi");
    let mut state = synced(&model);
    let outcome = rich_field::update(&mut state, paste("!"), &model);
    assert_eq!(
        outcome,
        Outcome::Edited {
            text: "hi!".to_owned(),
            cursor: 3
        }
    );
    // A second change, a second outcome.
    let outcome = rich_field::update(&mut state, paste("?"), &model);
    assert_eq!(
        outcome,
        Outcome::Edited {
            text: "hi!?".to_owned(),
            cursor: 4
        }
    );
    // The store's echoes (late, then current) leave the box alone.
    let mut echo = model.clone();
    echo.text = "hi!".to_owned();
    echo.cursor = 3;
    state.sync(&echo);
    assert_eq!(state.text(), "hi!?");
    echo.text = "hi!?".to_owned();
    echo.cursor = 4;
    state.sync(&echo);
    assert_eq!(state.text(), "hi!?");
    // An action that changes nothing reports nothing.
    let outcome = rich_field::update(
        &mut state,
        Message::Edit(Action::Move(Motion::Right)),
        &echo,
    );
    assert_eq!(outcome, Outcome::Nothing);
    // A cursor move is told (the store keeps the cursor for completion).
    let outcome = rich_field::update(&mut state, Message::Edit(Action::Move(Motion::Left)), &echo);
    assert_eq!(
        outcome,
        Outcome::Edited {
            text: "hi!?".to_owned(),
            cursor: 3
        }
    );
}

#[test]
fn a_store_cut_puts_the_stores_text_back() {
    let model = model("ab");
    let mut state = synced(&model);
    let _ = rich_field::update(&mut state, paste("cdef"), &model);
    assert_eq!(state.text(), "abcdef");
    // The store cut the run at the limit.
    let mut cut = model.clone();
    cut.text = "abcd".to_owned();
    cut.cursor = 4;
    state.sync(&cut);
    assert_eq!(state.text(), "abcd");
    // A refill (Reset) replaces the box too.
    let reset = self::model("saved bio");
    state.sync(&reset);
    assert_eq!(state.text(), "saved bio");
}

/// The store refused a character past the limit and answered with the text it had: the box
/// saw that text before, so the echo rule alone would keep the refused character; the
/// store's new revision puts its text back. Without a new revision the echo rule holds.
#[test]
fn a_new_revision_puts_the_stores_text_back() {
    let model = model("abcde");
    let mut state = synced(&model);
    let typed = rich_field::update(&mut state, paste("f"), &model);
    assert!(matches!(typed, Outcome::Edited { .. }), "{typed:?}");
    assert_eq!(state.text(), "abcdef");
    // A late snapshot of the same revision: an echo, the box keeps what was typed.
    state.sync(&model);
    assert_eq!(state.text(), "abcdef");
    // The store's answer: the same text, a new revision.
    let refused = BioEditorModel {
        revision: model.revision + 1,
        ..model.clone()
    };
    state.sync(&refused);
    assert_eq!(state.text(), "abcde");
    assert_eq!(state.cursor(), 5);
    // Typing goes on from there.
    let _ = rich_field::update(&mut state, paste("x"), &refused);
    assert_eq!(state.text(), "abcdex");
}

#[test]
fn keys_with_the_popup() {
    let mut model = model(":smi");
    model.autocomplete = Some(popup());
    let mut state = synced(&model);
    let mut key = |key: Key| rich_field::update(&mut state, Message::Key(key), &model);
    assert_eq!(
        key(Key::PopupUp),
        Outcome::Autocomplete(AutocompleteAction::Up)
    );
    assert_eq!(
        key(Key::PopupDown),
        Outcome::Autocomplete(AutocompleteAction::Down)
    );
    assert_eq!(
        key(Key::PopupSelect),
        Outcome::Autocomplete(AutocompleteAction::Select(1))
    );
    assert_eq!(
        key(Key::Escape),
        Outcome::Autocomplete(AutocompleteAction::Dismiss)
    );
    // A click on a row picks it.
    assert_eq!(
        rich_field::update(&mut state, Message::Select(0), &model),
        Outcome::Autocomplete(AutocompleteAction::Select(0))
    );
    // The key context: a form field with its popup.
    let ctx = rich_field::key_context(&state, &model);
    assert!(ctx.form && ctx.popup_open, "{ctx:?}");
    // Without the popup: Escape is the window's, the popup keys do nothing.
    let model = self::model(":smi");
    let mut state = synced(&model);
    let mut key = |key: Key| rich_field::update(&mut state, Message::Key(key), &model);
    assert_eq!(key(Key::Escape), Outcome::Nothing);
    assert_eq!(key(Key::PopupSelect), Outcome::Nothing);
    assert_eq!(key(Key::Send), Outcome::Nothing);
    assert_eq!(key(Key::EditLast), Outcome::Nothing);
    assert_eq!(key(Key::Paste), Outcome::Nothing);
    let ctx = rich_field::key_context(&state, &model);
    assert!(ctx.form && !ctx.popup_open, "{ctx:?}");
}

#[test]
fn a_pick_from_the_popup_replaces_the_box() {
    let mut model = model(":smi");
    model.autocomplete = Some(popup());
    let mut state = synced(&model);
    let _ = rich_field::update(&mut state, Message::Key(Key::PopupSelect), &model);
    // The store inserted the emoji: the box takes it even though the text is one it saw.
    let mut picked = self::model("😃 ");
    picked.cursor = picked.text.len();
    state.sync(&picked);
    assert_eq!(state.text(), "😃 ");
    // `expect_store_change` before a picker's pick does the same.
    state.expect_store_change();
    let again = self::model("😃 ");
    state.sync(&again);
    assert_eq!(state.text(), "😃 ");
}

#[test]
fn wrap_keys_change_the_text() {
    for (wrap, marker) in [
        (Wrap::Bold, "**"),
        (Wrap::Italic, "*"),
        (Wrap::Underline, "__"),
        (Wrap::Strikethrough, "~~"),
    ] {
        let model = model("");
        let mut state = synced(&model);
        let outcome = rich_field::update(&mut state, Message::Key(Key::Wrap(wrap)), &model);
        assert_eq!(
            outcome,
            Outcome::Edited {
                text: format!("{marker}{marker}"),
                cursor: marker.len()
            },
            "{wrap:?}"
        );
    }
    // Ctrl+Backspace deletes a word.
    let model = model("hello world");
    let mut state = synced(&model);
    let outcome = rich_field::update(&mut state, Message::Key(Key::DeleteWordBackward), &model);
    assert_eq!(
        outcome,
        Outcome::Edited {
            text: "hello ".to_owned(),
            cursor: 6
        }
    );
}

#[test]
fn emoji_button_reports_its_bounds() {
    let app = app();
    let model = model("");
    let mut state = synced(&model);
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(rich_field::view(&app, &state, &model, TEXTS, false, None));
    let button = one(&mut harness, &mut frame, EMOJI_BUTTON_ID);
    let published = harness.click(
        &mut frame,
        Point::new(button.center_x(), button.center_y()),
        mouse::Button::Left,
    );
    assert_eq!(published.len(), 1, "{published:?}");
    let Message::EmojiButton(bounds) = published[0] else {
        panic!("{published:?}");
    };
    assert!(
        near(bounds.x, button.x) && near(bounds.y, button.y),
        "{bounds:?}"
    );
    assert!(near(bounds.width, 32.0), "{bounds:?}");
    drop(frame);
    assert_eq!(
        rich_field::update(&mut state, Message::EmojiButton(bounds), &model),
        Outcome::OpenPicker(bounds)
    );
}

/// The sum of the red, green and blue of the pixels inside `bounds`.
fn brightness(pixels: &[u8], bounds: Rectangle) -> u64 {
    let mut sum = 0;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small positive coordinates"
    )]
    for y in bounds.y as usize..(bounds.y + bounds.height) as usize {
        for x in bounds.x as usize..(bounds.x + bounds.width) as usize {
            let [r, g, b, _] = pixel(pixels, x, y);
            sum += u64::from(r) + u64::from(g) + u64::from(b);
        }
    }
    sum
}

#[test]
fn emoji_button_is_lit_while_the_picker_is_open() {
    let theme = Theme::DARK;
    let colors = theme.colors();
    assert_eq!(
        rich_field::emoji_button_color(&theme, false, false, false),
        colors.text_tertiary
    );
    assert_eq!(
        rich_field::emoji_button_color(&theme, false, true, false),
        colors.text_primary
    );
    assert_eq!(
        rich_field::emoji_button_color(&theme, true, false, false),
        colors.text_primary
    );
    assert_eq!(
        rich_field::emoji_button_color(&theme, true, false, true),
        colors.text_tertiary
    );
    // Drawn: the icon is brighter with the picker open.
    let app = app();
    let model = model("");
    let state = synced(&model);
    let mut harness = Harness::sized(WINDOW);
    let away = Point::new(5.0, 395.0);
    let mut closed = harness.frame(rich_field::view(&app, &state, &model, TEXTS, false, None));
    let button = one(&mut harness, &mut closed, EMOJI_BUTTON_ID);
    let dark = brightness(&harness.draw(&closed, away, "rich_field_closed"), button);
    let open = harness.frame(rich_field::view(&app, &state, &model, TEXTS, true, None));
    let lit = brightness(&harness.draw(&open, away, "rich_field_open"), button);
    assert!(lit > dark, "lit {lit} > {dark}");
}

#[test]
fn disabled_takes_no_input_and_no_button() {
    let app = app();
    let mut model = model("hi");
    model.disabled = true;
    let mut state = synced(&model);
    assert_eq!(
        rich_field::update(&mut state, paste("!"), &model),
        Outcome::Nothing
    );
    assert_eq!(state.text(), "hi");
    assert_eq!(
        rich_field::update(
            &mut state,
            Message::EmojiButton(Rectangle::default()),
            &model
        ),
        Outcome::Nothing
    );
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(rich_field::view(&app, &state, &model, TEXTS, false, None));
    let button = one(&mut harness, &mut frame, EMOJI_BUTTON_ID);
    let input = one(&mut harness, &mut frame, INPUT_ID);
    // Neither the button nor the text box answers a click.
    let published = harness.click(
        &mut frame,
        Point::new(button.center_x(), button.center_y()),
        mouse::Button::Left,
    );
    assert!(published.is_empty(), "{published:?}");
    let published = harness.click(
        &mut frame,
        Point::new(input.center_x(), input.center_y()),
        mouse::Button::Left,
    );
    assert!(published.is_empty(), "{published:?}");
    // No focus border in a disabled field.
    let theme = Theme::DARK;
    assert_eq!(
        rich_field::border_color(&theme, &model, true),
        theme.colors().background_modifier_accent
    );
    // The counter still shows.
    let placed = harness.placed(&mut frame);
    assert!(placed.iter().any(|(shown, _)| shown == "158"), "{placed:?}");
}

#[test]
fn dimmed_is_half_opacity() {
    let mut model = model("hi");
    assert!((rich_field::alpha(&model) - 1.0).abs() < f32::EPSILON);
    model.dimmed = true;
    assert!((rich_field::alpha(&model) - 0.5).abs() < f32::EPSILON);
    // Drawn: the label is dimmer.
    let app = app();
    let bright = self::model("hi");
    let state = synced(&bright);
    let mut harness = Harness::sized(WINDOW);
    let away = Point::new(5.0, 395.0);
    let mut frame = harness.frame(rich_field::view(&app, &state, &bright, TEXTS, false, None));
    let label = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(shown, _)| shown == LABEL)
        .map(|(_, bounds)| bounds)
        .expect("the label");
    let full = brightness(&harness.draw(&frame, away, "rich_field_bright"), label);
    let dim_frame = harness.frame(rich_field::view(&app, &state, &model, TEXTS, false, None));
    let dim = brightness(&harness.draw(&dim_frame, away, "rich_field_dimmed"), label);
    assert!(dim * 10 < full * 7, "dimmed {dim} against {full}");
}

#[test]
fn error_border_and_text() {
    let theme = Theme::DARK;
    let colors = theme.colors();
    let plain = model("hi");
    assert_eq!(
        rich_field::border_color(&theme, &plain, false),
        colors.background_modifier_accent
    );
    assert_eq!(
        rich_field::border_color(&theme, &plain, true),
        colors.background_modifier_accent_focus
    );
    let mut refused = model("hi");
    refused.error = Some("Bio contains blocked content".to_owned());
    assert_eq!(
        rich_field::border_color(&theme, &refused, false),
        colors.status_danger
    );
    assert_eq!(
        rich_field::border_color(&theme, &refused, true),
        colors.status_danger
    );
    // The error shows between the field and the description.
    let app = app();
    let state = synced(&refused);
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(rich_field::view(&app, &state, &refused, TEXTS, false, None));
    let wrapper = one(&mut harness, &mut frame, WRAPPER_ID);
    let placed = harness.placed(&mut frame);
    let error = placed
        .iter()
        .find(|(shown, _)| shown == "Bio contains blocked content")
        .map(|(_, bounds)| *bounds)
        .expect("the error");
    let description = placed
        .iter()
        .find(|(shown, _)| shown == DESCRIPTION)
        .map(|(_, bounds)| *bounds)
        .expect("the description");
    assert!(error.y >= wrapper.y + wrapper.height, "{error:?}");
    assert!(description.y >= error.y + error.height, "{description:?}");
}

#[test]
fn focus_lights_the_border() {
    let app = app();
    let model = model("");
    let state = synced(&model);
    let mut harness = Harness::sized(WINDOW);
    let away = Point::new(5.0, 395.0);
    let view = || rich_field::view(&app, &state, &model, TEXTS, false, None);
    let mut frame = harness.frame(view());
    let wrapper = one(&mut harness, &mut frame, WRAPPER_ID);
    let input = one(&mut harness, &mut frame, INPUT_ID);
    // A thin band along the wrapper's bottom edge, away from the corners.
    let edge = Rectangle::new(
        Point::new(wrapper.x + 20.0, wrapper.y + wrapper.height - 1.0),
        Size::new(100.0, 1.0),
    );
    let before = brightness(&harness.draw(&frame, away, "rich_field_blurred"), edge);
    let _ = harness.click(
        &mut frame,
        Point::new(input.center_x(), input.center_y()),
        mouse::Button::Left,
    );
    let after = brightness(&harness.draw(&frame, away, "rich_field_focused"), edge);
    assert_ne!(before, after, "the border changes with the focus");
}

#[test]
fn placeholder_wraps_and_shows_only_when_empty() {
    let app = app();
    let empty = model("");
    let state = synced(&empty);
    let mut harness = Harness::sized(Size::new(360.0, 400.0));
    let mut frame = harness.frame(rich_field::view(&app, &state, &empty, TEXTS, false, None));
    let placed = harness.placed(&mut frame);
    let placeholder = placed
        .iter()
        .find(|(shown, _)| shown == PLACEHOLDER)
        .map(|(_, bounds)| *bounds)
        .expect("the placeholder while empty");
    // On several 20 px lines, inside the input.
    assert!(placeholder.height >= 40.0, "{placeholder:?}");
    let input = one(&mut harness, &mut frame, INPUT_ID);
    assert!(
        placeholder.x + placeholder.width <= input.x + input.width + 0.5,
        "{placeholder:?}"
    );
    // Not once something is typed.
    let typed = model("x");
    let state = synced(&typed);
    let mut frame = harness.frame(rich_field::view(&app, &state, &typed, TEXTS, false, None));
    let placed = harness.placed(&mut frame);
    assert!(
        !placed.iter().any(|(shown, _)| shown == PLACEHOLDER),
        "{placed:?}"
    );
}

/// A dimmed field's placeholder is at half opacity too (#1098 spec §5.10, community profiles
/// spec §5.5), as its label and its text are.
#[test]
fn a_dimmed_placeholder_is_half_opacity() {
    let app = app();
    let bright = model("");
    let mut dimmed = model("");
    dimmed.dimmed = true;
    let state = synced(&bright);
    let mut harness = Harness::sized(WINDOW);
    let away = Point::new(5.0, 395.0);
    let mut frame = harness.frame(rich_field::view(&app, &state, &bright, TEXTS, false, None));
    let placeholder = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(shown, _)| shown == PLACEHOLDER)
        .map(|(_, bounds)| bounds)
        .expect("the placeholder");
    let full = brightness(
        &harness.draw(&frame, away, "rich_field_placeholder"),
        placeholder,
    );
    let dim_frame = harness.frame(rich_field::view(&app, &state, &dimmed, TEXTS, false, None));
    let dim = brightness(
        &harness.draw(&dim_frame, away, "rich_field_placeholder_dimmed"),
        placeholder,
    );
    assert!(dim * 10 < full * 8, "dimmed {dim} against {full}");
}

#[test]
fn spans_are_in_the_link_colour() {
    let mut model = model("hi @ada and :wave:");
    model.spans = vec![3..7, 12..18];
    let state = synced(&model);
    let settings = rich_field::highlight(&state, &model);
    assert_eq!(settings.flavor, Flavor::Bio);
    assert_eq!(settings.mentions, vec![(0, 3..7), (0, 12..18)]);
    // A box that is ahead of the store draws no spans (they would be off), still a bio.
    let mut ahead = synced(&model);
    let _ = rich_field::update(&mut ahead, paste("!"), &model);
    let settings = rich_field::highlight(&ahead, &model);
    assert!(settings.mentions.is_empty(), "{settings:?}");
    assert_eq!(settings.flavor, Flavor::Bio);
    // Spans on a second line.
    let mut lines = self::model("first\n@ada");
    lines.spans = std::iter::once(6..10).collect();
    let state = synced(&lines);
    assert_eq!(
        rich_field::highlight(&state, &lines).mentions,
        vec![(1, 0..4)]
    );
}

#[test]
fn popup_shows_with_the_model() {
    let app = app();
    let model = model(":smi");
    assert!(rich_field::popup(&app, &model, None).is_none());
    let mut open = model.clone();
    open.autocomplete = Some(popup());
    let popup = rich_field::popup(&app, &open, None).expect("the popup");
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(popup);
    let texts = harness.texts(&mut frame);
    assert!(
        texts.iter().any(|text| text.contains("smiley")),
        "{texts:?}"
    );
}

#[test]
fn debug_hides_the_texts() {
    let secret = "my secret bio";
    let message = paste(secret);
    assert!(!format!("{message:?}").contains("secret"), "{message:?}");
    let outcome = Outcome::Edited {
        text: secret.to_owned(),
        cursor: 3,
    };
    assert!(!format!("{outcome:?}").contains("secret"), "{outcome:?}");
    let state = synced(&model(secret));
    assert!(!format!("{state:?}").contains("secret"), "{state:?}");
}
