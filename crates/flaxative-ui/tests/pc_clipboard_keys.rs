//! The clipboard keys of PC keyboards in every text box: Shift+Insert pastes the clipboard
//! (the CLIPBOARD selection, as Ctrl+V; never PRIMARY), Ctrl+Insert copies the selection,
//! Shift+Delete cuts it or, without one, deletes the next character, as in GTK, Qt and
//! Windows. iced's widgets bind Ctrl+C/X/V only; `third_party/iced_widget` (`PATCHES.md`, a)
//! adds these to its text input and text editor, so every single-line field (the settings
//! search, a store-synced settings field, a plain form input), the multi-line field and the
//! composer take them. Driven through iced's widget protocol with the software renderer and
//! a clipboard of the test's own; Ctrl+V, Insert and Delete are checked unchanged.

use flaxative_ui::screens::settings::{self, search};
use flaxative_ui::widgets::composer::{self as text_area, Key, KeyContext};
use flaxative_ui::widgets::text_input;
use iced::advanced::clipboard::{Clipboard, Kind};
use iced::advanced::widget::Operation;
use iced::advanced::widget::operation::{Focusable, Outcome};
use iced::keyboard::{self, Modifiers, key};
use iced::widget::text_editor::{Action, Content, Edit};
use iced::{Event, Point, Rectangle, mouse};

mod headless;
use headless::{Frame, Harness};

/// What the clipboard holds: the CLIPBOARD selection (`Kind::Standard`) and the PRIMARY one.
#[derive(Debug, Default)]
struct Board {
    standard: Option<String>,
    primary: Option<String>,
}

impl Board {
    /// "CLIPBOARD" in the clipboard and "PRIMARY" in the primary selection.
    fn both() -> Self {
        Self {
            standard: Some("CLIPBOARD".to_owned()),
            primary: Some("PRIMARY".to_owned()),
        }
    }
}

impl Clipboard for Board {
    fn read(&self, kind: Kind) -> Option<String> {
        match kind {
            Kind::Standard => self.standard.clone(),
            Kind::Primary => self.primary.clone(),
        }
    }

    fn write(&mut self, kind: Kind, contents: String) {
        match kind {
            Kind::Standard => self.standard = Some(contents),
            Kind::Primary => self.primary = Some(contents),
        }
    }
}

const SHIFT: Modifiers = Modifiers::SHIFT;
const CTRL: Modifiers = Modifiers::CTRL;
const NONE: Modifiers = Modifiers::empty();

fn named(named: key::Named) -> keyboard::Key {
    keyboard::Key::Named(named)
}

fn character(c: &str) -> keyboard::Key {
    keyboard::Key::Character(c.into())
}

/// A press of `key` with `modifiers`, as winit sends it: the modifiers first (iced's text
/// input follows them from their own event), then the key; the modifiers let go after.
fn chord(key: keyboard::Key, modifiers: Modifiers) -> [Event; 3] {
    let physical = match &key {
        keyboard::Key::Named(key::Named::Insert) => key::Physical::Code(key::Code::Insert),
        keyboard::Key::Named(key::Named::Delete) => key::Physical::Code(key::Code::Delete),
        keyboard::Key::Character(c) if c.as_str() == "v" => key::Physical::Code(key::Code::KeyV),
        keyboard::Key::Character(c) if c.as_str() == "a" => key::Physical::Code(key::Code::KeyA),
        _ => key::Physical::Unidentified(key::NativeCode::Unidentified),
    };
    [
        Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)),
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: physical,
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }),
        Event::Keyboard(keyboard::Event::ModifiersChanged(NONE)),
    ]
}

/// The bounds of each focusable widget (text input, text editor) of the frame.
#[derive(Default)]
struct Focusables(Vec<Rectangle>);

impl Operation<Vec<Rectangle>> for Focusables {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Vec<Rectangle>>)) {
        operate(self);
    }

    fn focusable(
        &mut self,
        _id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        _state: &mut dyn Focusable,
    ) {
        self.0.push(bounds);
    }

    fn finish(&self) -> Outcome<Vec<Rectangle>> {
        Outcome::Some(self.0.clone())
    }
}

/// A frame of `view` with its only text box focused by a click at its right end (the cursor
/// after the text), and where that click was.
fn focused<'a, M>(
    harness: &mut Harness,
    view: flaxative_ui::Element<'a, M>,
) -> (Frame<'a, M>, Point) {
    let mut frame = harness.frame(view);
    let boxes = harness
        .run(&mut frame, Focusables::default())
        .expect("the frame's text boxes");
    assert_eq!(boxes.len(), 1, "one text box: {boxes:?}");
    let bounds = boxes[0];
    let at = Point::new(bounds.x + bounds.width - 4.0, bounds.center_y());
    let _ = harness.click(&mut frame, at, mouse::Button::Left);
    (frame, at)
}

/// Sends `events` to `frame` with `board` as the clipboard; returns what was published.
fn send<M>(
    harness: &mut Harness,
    frame: &mut Frame<'_, M>,
    at: Point,
    board: &mut Board,
    events: impl IntoIterator<Item = Event>,
) -> Vec<M> {
    let mut published = Vec::new();
    for event in events {
        published.extend(harness.event_with_clipboard(frame, at, &event, board));
    }
    published
}

// ---------------------------------------------------------------------------------------
// Single-line: the settings search (iced's text input over the view's state)

fn search_field(query: &str) -> flaxative_ui::Element<'static, settings::Message> {
    search::field(&search::State {
        query: query.to_owned(),
        ..search::State::default()
    })
}

fn queries(published: Vec<settings::Message>) -> Vec<String> {
    published
        .into_iter()
        .filter_map(|message| match message {
            settings::Message::Search(search::Message::Query(query)) => Some(query),
            _ => None,
        })
        .collect()
}

#[test]
fn shift_insert_pastes_the_clipboard_into_the_settings_search() {
    let mut harness = Harness::new();
    let (mut frame, at) = focused(&mut harness, search_field("voice "));
    let mut board = Board::both();
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Insert), SHIFT),
    );
    assert_eq!(
        queries(published),
        ["voice CLIPBOARD"],
        "CLIPBOARD, not PRIMARY"
    );
}

#[test]
fn ctrl_v_still_pastes_into_the_settings_search() {
    let mut harness = Harness::new();
    let (mut frame, at) = focused(&mut harness, search_field("voice "));
    let mut board = Board::both();
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(character("v"), CTRL),
    );
    assert_eq!(queries(published), ["voice CLIPBOARD"]);
}

#[test]
fn plain_insert_does_nothing_and_shift_insert_needs_focus() {
    let mut harness = Harness::new();
    let (mut frame, at) = focused(&mut harness, search_field("voice"));
    let mut board = Board::both();
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Insert), NONE),
    );
    assert!(queries(published).is_empty());
    // Ctrl+Shift+Insert and Alt+Shift+Insert are not Shift+Insert.
    for modifiers in [SHIFT | CTRL, SHIFT | Modifiers::ALT] {
        let published = send(
            &mut harness,
            &mut frame,
            at,
            &mut board,
            chord(named(key::Named::Insert), modifiers),
        );
        assert!(queries(published).is_empty(), "{modifiers:?}");
    }
    // An unfocused field takes nothing.
    let mut unfocused = harness.frame(search_field("voice"));
    let published = send(
        &mut harness,
        &mut unfocused,
        at,
        &mut board,
        chord(named(key::Named::Insert), SHIFT),
    );
    assert!(queries(published).is_empty());
}

// ---------------------------------------------------------------------------------------
// Single-line: a settings field synced with the store (`text_input::synced`), and a plain
// form input (`text_input::input`)

#[derive(Clone, Debug, PartialEq)]
enum Msg {
    Text(String),
}

fn synced_field(value: &str) -> flaxative_ui::Element<'static, Msg> {
    text_input::field(
        "Display name",
        text_input::synced("", value).on_input(Msg::Text),
        None,
    )
}

fn plain_field(value: &str, secure: bool) -> flaxative_ui::Element<'static, Msg> {
    text_input::field(
        "Password",
        text_input::input("", value)
            .on_input(Msg::Text)
            .secure(secure),
        None,
    )
}

/// Selects all of the focused text input (Ctrl+A).
fn select_all<M>(harness: &mut Harness, frame: &mut Frame<'_, M>, at: Point) {
    let published = send(
        harness,
        frame,
        at,
        &mut Board::default(),
        chord(character("a"), CTRL),
    );
    assert!(published.is_empty());
}

#[test]
fn shift_insert_pastes_into_a_synced_settings_field_and_a_plain_input() {
    let mut harness = Harness::new();
    for view in [synced_field("Ada "), plain_field("Ada ", false)] {
        let (mut frame, at) = focused(&mut harness, view);
        let mut board = Board::both();
        let published = send(
            &mut harness,
            &mut frame,
            at,
            &mut board,
            chord(named(key::Named::Insert), SHIFT),
        );
        assert_eq!(published, [Msg::Text("Ada CLIPBOARD".to_owned())]);
    }
}

#[test]
fn ctrl_insert_copies_the_selection_of_a_single_line_input() {
    let mut harness = Harness::new();
    for view in [
        synced_field("Ada Lovelace"),
        plain_field("Ada Lovelace", false),
    ] {
        let (mut frame, at) = focused(&mut harness, view);
        select_all(&mut harness, &mut frame, at);
        let mut board = Board::both();
        let published = send(
            &mut harness,
            &mut frame,
            at,
            &mut board,
            chord(named(key::Named::Insert), CTRL),
        );
        assert!(published.is_empty(), "a copy edits nothing: {published:?}");
        assert_eq!(board.standard.as_deref(), Some("Ada Lovelace"));
        assert_eq!(
            board.primary.as_deref(),
            Some("PRIMARY"),
            "PRIMARY untouched"
        );
    }
}

#[test]
fn shift_delete_cuts_the_selection_of_a_single_line_input() {
    let mut harness = Harness::new();
    for view in [
        synced_field("Ada Lovelace"),
        plain_field("Ada Lovelace", false),
    ] {
        let (mut frame, at) = focused(&mut harness, view);
        select_all(&mut harness, &mut frame, at);
        let mut board = Board::both();
        let published = send(
            &mut harness,
            &mut frame,
            at,
            &mut board,
            chord(named(key::Named::Delete), SHIFT),
        );
        assert_eq!(published, [Msg::Text(String::new())]);
        assert_eq!(board.standard.as_deref(), Some("Ada Lovelace"));
    }
}

#[test]
fn shift_delete_without_a_selection_deletes_the_next_character() {
    let mut harness = Harness::new();
    for view in [synced_field("Ada"), plain_field("Ada", false)] {
        let (mut frame, at) = focused(&mut harness, view);
        let mut board = Board::both();
        let mut published = send(
            &mut harness,
            &mut frame,
            at,
            &mut board,
            chord(named(key::Named::Home), NONE),
        );
        published.extend(send(
            &mut harness,
            &mut frame,
            at,
            &mut board,
            chord(named(key::Named::Delete), SHIFT),
        ));
        assert_eq!(published, [Msg::Text("da".to_owned())]);
        assert_eq!(
            board.standard.as_deref(),
            Some("CLIPBOARD"),
            "nothing copied"
        );
    }
}

#[test]
fn plain_delete_and_ctrl_v_are_unchanged_in_a_single_line_input() {
    let mut harness = Harness::new();
    let (mut frame, at) = focused(&mut harness, plain_field("Ada", false));
    let mut board = Board::both();
    let mut published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Home), NONE),
    );
    published.extend(send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Delete), NONE),
    ));
    assert_eq!(published, [Msg::Text("da".to_owned())]);
    assert_eq!(board.standard.as_deref(), Some("CLIPBOARD"));

    let (mut frame, at) = focused(&mut harness, plain_field("Ada ", false));
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(character("v"), CTRL),
    );
    assert_eq!(published, [Msg::Text("Ada CLIPBOARD".to_owned())]);
}

/// A password field copies nothing (as with Ctrl+C and Ctrl+X); Shift+Delete deletes the
/// selection without copying it, and Shift+Insert pastes.
#[test]
fn a_password_field_never_gives_its_text_to_the_clipboard() {
    let mut harness = Harness::new();
    let (mut frame, at) = focused(&mut harness, plain_field("hunter2", true));
    select_all(&mut harness, &mut frame, at);
    let mut board = Board::both();
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Insert), CTRL),
    );
    assert!(published.is_empty());
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Delete), SHIFT),
    );
    assert_eq!(published, [Msg::Text(String::new())]);
    assert_eq!(
        board.standard.as_deref(),
        Some("CLIPBOARD"),
        "the password was not copied"
    );

    let (mut frame, at) = focused(&mut harness, plain_field("pass", true));
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Insert), SHIFT),
    );
    assert_eq!(published, [Msg::Text("passCLIPBOARD".to_owned())]);
}

// ---------------------------------------------------------------------------------------
// Multi-line: the form's multi-line field (`text_input::multiline`, an iced text editor)

fn multiline(value: &str) -> flaxative_ui::Element<'static, Msg> {
    text_input::multiline(value, 1024, Msg::Text).into()
}

#[test]
fn shift_insert_pastes_into_the_multiline_field() {
    let mut harness = Harness::new();
    let (mut frame, at) = focused(&mut harness, multiline("topic "));
    let mut board = Board::both();
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Insert), SHIFT),
    );
    assert_eq!(published, [Msg::Text("topic CLIPBOARD".to_owned())]);
}

#[test]
fn ctrl_insert_and_shift_delete_in_the_multiline_field() {
    let mut harness = Harness::new();
    let (mut frame, at) = focused(&mut harness, multiline("the topic"));
    let mut board = Board::both();
    let select_all = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(character("a"), CTRL),
    );
    assert!(select_all.is_empty());
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Insert), CTRL),
    );
    assert!(published.is_empty());
    assert_eq!(board.standard.as_deref(), Some("the topic"));

    board.standard = Some("CLIPBOARD".to_owned());
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Delete), SHIFT),
    );
    assert_eq!(published, [Msg::Text(String::new())]);
    assert_eq!(board.standard.as_deref(), Some("the topic"), "cut");

    // Without a selection Shift+Delete deletes the next character, copying nothing.
    let (mut frame, at) = focused(&mut harness, multiline("abc"));
    let mut board = Board::both();
    let mut published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Home), NONE),
    );
    published.extend(send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Delete), SHIFT),
    ));
    assert_eq!(published, [Msg::Text("bc".to_owned())]);
    assert_eq!(board.standard.as_deref(), Some("CLIPBOARD"));
}

// ---------------------------------------------------------------------------------------
// The composer's text area

fn composer<'a>(
    content: &'a Content,
    ctx: KeyContext,
) -> flaxative_ui::Element<'a, text_area::Message> {
    use iced::advanced::text::highlighter::{Format, PlainText};
    text_area::text_area::<PlainText>(
        text_area::EDITOR_ID,
        content,
        ctx,
        false,
        ((), |(), _| Format::default()),
    )
    .into()
}

fn edits(published: Vec<text_area::Message>) -> Vec<text_area::Message> {
    published
        .into_iter()
        .filter(|message| !matches!(message, text_area::Message::Edit(action) if !action.is_edit()))
        .collect()
}

/// Shift+Insert in the composer is its Ctrl+V: the shell reads the clipboard for an image,
/// else the text (Text chat 26). In the inline edit box it pastes the clipboard's text, as
/// Ctrl+V does there.
#[test]
fn shift_insert_in_the_composer_is_its_paste() {
    let mut harness = Harness::new();
    let content = Content::with_text("hi ");
    let mut board = Board::both();
    for modifiers_key in [(SHIFT, named(key::Named::Insert)), (CTRL, character("v"))] {
        let (mut frame, at) = focused(&mut harness, composer(&content, KeyContext::default()));
        let published = send(
            &mut harness,
            &mut frame,
            at,
            &mut board,
            chord(modifiers_key.1, modifiers_key.0),
        );
        assert_eq!(edits(published), [text_area::Message::Key(Key::Paste)]);
    }
    let inline = KeyContext {
        inline_edit: true,
        ..KeyContext::default()
    };
    let (mut frame, at) = focused(&mut harness, composer(&content, inline));
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Insert), SHIFT),
    );
    assert_eq!(
        edits(published),
        [text_area::Message::Edit(Action::Edit(Edit::Paste(
            std::sync::Arc::new("CLIPBOARD".to_owned())
        )))]
    );
}

#[test]
fn ctrl_insert_and_shift_delete_in_the_composer() {
    let mut harness = Harness::new();
    let mut content = Content::with_text("hello there");
    content.perform(Action::SelectAll);
    let mut board = Board::both();
    let (mut frame, at) = focused(&mut harness, composer(&content, KeyContext::default()));
    // The click to focus moved the cursor in the widget's messages only; the content keeps
    // its selection.
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Insert), CTRL),
    );
    assert!(edits(published).is_empty());
    assert_eq!(board.standard.as_deref(), Some("hello there"));

    board.standard = Some("CLIPBOARD".to_owned());
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Delete), SHIFT),
    );
    assert_eq!(
        edits(published),
        [text_area::Message::Edit(Action::Edit(Edit::Delete))]
    );
    assert_eq!(board.standard.as_deref(), Some("hello there"), "cut");

    // No selection: Delete, nothing copied.
    let content = Content::with_text("hello");
    let (mut frame, at) = focused(&mut harness, composer(&content, KeyContext::default()));
    let mut board = Board::both();
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Delete), SHIFT),
    );
    assert_eq!(
        edits(published),
        [text_area::Message::Edit(Action::Edit(Edit::Delete))]
    );
    assert_eq!(board.standard.as_deref(), Some("CLIPBOARD"));

    // Plain Insert does nothing; plain Delete is Delete.
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Insert), NONE),
    );
    assert!(edits(published).is_empty());
    let published = send(
        &mut harness,
        &mut frame,
        at,
        &mut board,
        chord(named(key::Named::Delete), NONE),
    );
    assert_eq!(
        edits(published),
        [text_area::Message::Edit(Action::Edit(Edit::Delete))]
    );
}
