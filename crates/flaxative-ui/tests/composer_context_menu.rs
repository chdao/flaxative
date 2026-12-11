//! The text boxes' context menu (i18n Task 33, spec §8.6): a right-click in the composer or the
//! inline edit box opens it on the word under the pointer, with corrections asked of the
//! `Speller` (shown as they come), the personal dictionary, the clipboard rows and the
//! spellcheck preferences.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "the ranges are misspelled words, one of them"
)]

use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::spellcheck::SpellcheckAction;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::screens::main::composer::context_menu::{
    self, Action, Open, Row, SubRow, Suggestions, WordKind,
};
use flaxative_ui::screens::main::composer::{
    self, ComposerOptions, Message as ComposerMessage, SpellBox, SpellRequest, Spelling, State,
};
use flaxative_ui::spell::{DEBOUNCE, DictionaryState, DictionaryStatus, SpellLanguages, Speller};
use flaxative_ui::widgets::composer::{self as text_area, Metrics};
use fluxer_proto::prefs::SpellcheckPrefs;
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::futures::future::BoxFuture;
use iced::widget::{container, text_editor};
use iced::{Point, mouse};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod headless;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const CHARLIE: u64 = 1_554_240_000_000_000_001;
const MINE: Snowflake = Snowflake(1_554_260_000_000_000_001);

/// Logged in with the textchat READY, #general open with one message of the user's.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let frame: Value = serde_json::from_str(READY).expect("fixture frame");
    let ready = GatewayEvent::from_dispatch(
        frame["t"].as_str().expect("dispatch name"),
        frame["d"].clone(),
    )
    .expect("typed dispatch");
    app.apply(CoreEvent::Gateway(ready));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    let mine: fluxer_proto::Message = serde_json::from_value(json!({
        "id": MINE.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": { "id": CHARLIE.to_string(), "username": "charlie", "discriminator": "0000" },
        "type": 0,
        "content": "first draft",
        "timestamp": "2026-11-11T13:50:00Z",
    }))
    .expect("message");
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![mine],
    }));
    app
}

/// Runs `message` through the composer of #general and the store, as the shell does; returns
/// what the store was told.
fn run(
    state: &mut State,
    app: &mut App,
    message: ComposerMessage,
    now: Instant,
) -> Vec<UserAction> {
    let actions = composer::update(state, message, app, GENERAL, now);
    for action in &actions {
        app.apply(CoreEvent::User(action.clone()));
    }
    state.sync(app, GENERAL);
    actions
}

fn paste(text: &str) -> text_area::Message {
    text_area::Message::Edit(text_editor::Action::Edit(text_editor::Edit::Paste(
        Arc::new(text.to_owned()),
    )))
}

fn spellcheck(app: &mut App, action: SpellcheckAction) {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Spellcheck(action),
    )));
}

/// A speller that marks every occurrence of its words, answers `suggestions` for any word and
/// reports `status`; it records the words it is asked to correct.
#[derive(Default)]
struct Fake {
    marked: Vec<&'static str>,
    suggestions: Vec<&'static str>,
    status: Vec<DictionaryStatus>,
    asked: Mutex<Vec<String>>,
}

impl Speller for Fake {
    fn check(&self, text: String, _: SpellLanguages) -> BoxFuture<'static, Vec<Range<usize>>> {
        let mut ranges: Vec<Range<usize>> = self
            .marked
            .iter()
            .flat_map(|word| {
                text.match_indices(word)
                    .map(|(at, _)| at..at + word.len())
                    .collect::<Vec<_>>()
            })
            .collect();
        ranges.sort_by_key(|range| range.start);
        Box::pin(async move { ranges })
    }

    fn suggest(&self, word: String, _: SpellLanguages) -> BoxFuture<'static, Vec<String>> {
        self.asked.lock().expect("not poisoned").push(word);
        let suggestions: Vec<String> = self
            .suggestions
            .iter()
            .map(|word| (*word).to_owned())
            .collect();
        Box::pin(async move { suggestions })
    }

    fn status(&self) -> Vec<DictionaryStatus> {
        self.status.clone()
    }

    fn ensure(&self, _: String) {}
}

/// What the shell does at `now` for `state`'s spellcheck with `speller`, as `follow_spelling`
/// does, each future run to its answer at once. Returns the requests.
fn spell(state: &mut State, speller: &dyn Speller, now: Instant) -> Vec<SpellRequest> {
    if state.wants_dictionaries() {
        state.set_dictionaries(speller.status());
    }
    let requests = state.spell_requests(now, true);
    for request in &requests {
        match request {
            SpellRequest::Check {
                target,
                revision,
                text,
            } => {
                let ranges = iced::futures::executor::block_on(
                    speller.check(text.clone(), SpellLanguages::default()),
                );
                state.spelling(Spelling::Checked {
                    target: *target,
                    revision: *revision,
                    ranges,
                });
            }
            SpellRequest::Suggest { .. } | SpellRequest::Wait { .. } => {}
        }
    }
    requests
}

/// The answers to the `Suggest` requests of `requests`.
fn answer_suggestions(state: &mut State, speller: &dyn Speller, requests: Vec<SpellRequest>) {
    for request in requests {
        if let SpellRequest::Suggest {
            target,
            revision,
            word,
        } = request
        {
            let suggestions = iced::futures::executor::block_on(
                speller.suggest(word.clone(), SpellLanguages::default()),
            );
            state.spelling(Spelling::Suggested {
                target,
                revision,
                word,
                suggestions,
            });
        }
    }
}

/// `text` typed into the composer, the cursor sent home, and checked with `speller`.
fn typed_and_checked(state: &mut State, app: &mut App, speller: &dyn Speller, text: &str) {
    let start = Instant::now();
    run(state, app, ComposerMessage::TextArea(paste(text)), start);
    run(
        state,
        app,
        ComposerMessage::TextArea(text_area::Message::Edit(text_editor::Action::Move(
            text_editor::Motion::DocumentStart,
        ))),
        start,
    );
    let _ = spell(state, speller, start);
    let _ = spell(state, speller, start + DEBOUNCE);
}

/// The composer's text box as the channel's composer draws it (with the right press), in a
/// box 400 wide.
fn composer_box<'a>(app: &'a App, state: &'a State) -> flaxative_ui::Element<'a, ComposerMessage> {
    let view = composer::model(app, GENERAL, &ComposerOptions::default());
    let editor = context_menu::right_press(
        composer::editor(app, state, &view, text_area::EDITOR_ID),
        Metrics::CHAT.padding_y,
        |anchor, at| ComposerMessage::TextArea(text_area::Message::Menu { anchor, at }),
    );
    container(editor).width(400).into()
}

/// A right-click at `point` of the composer's box: what it publishes, run through the
/// composer.
fn right_click(state: &mut State, app: &mut App, point: Point) -> Vec<UserAction> {
    let published = {
        let mut harness = headless::Harness::new();
        let mut frame = harness.frame(composer_box(app, state));
        harness.click(&mut frame, point, mouse::Button::Right)
    };
    assert_eq!(published.len(), 1, "{published:?}");
    let message = published.into_iter().next().expect("one message");
    assert!(
        matches!(
            message,
            ComposerMessage::TextArea(text_area::Message::Menu { .. })
        ),
        "{message:?}"
    );
    run(state, app, message, Instant::now())
}

/// A point on the first word of the composer's first line.
const ON_FIRST_WORD: Point = Point::new(12.0, 14.0);

fn menu(state: &State) -> &Open {
    state.text_menu().expect("the menu is open")
}

fn rows(state: &State, app: &App) -> Vec<Row> {
    context_menu::rows(menu(state), &flaxative_core::selectors::spellcheck(app))
}

fn submenu(rows: &[Row]) -> Vec<SubRow> {
    rows.iter()
        .find_map(|row| match row {
            Row::Spellcheck(rows) => Some(rows.clone()),
            _ => None,
        })
        .expect("the Spellcheck submenu")
}

fn suggestions_speller() -> Fake {
    Fake {
        marked: vec!["helo"],
        suggestions: vec![
            "hello", "help", "hero", "halo", "held", "hell", "helot", "hole",
        ],
        ..Fake::default()
    }
}

#[test]
fn right_click_on_a_misspelled_word_lists_six_suggestions() {
    let speller = suggestions_speller();
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    typed_and_checked(&mut state, &mut app, &speller, "helo there");
    assert_eq!(state.misspelled(SpellBox::Main), &[0..4]);

    right_click(&mut state, &mut app, ON_FIRST_WORD);
    let open = menu(&state);
    assert_eq!(open.target, SpellBox::Main);
    let word = open.word.as_ref().expect("the word under the pointer");
    assert_eq!((word.range.clone(), word.text.as_str()), (0..4, "helo"));
    assert_eq!(word.kind, WordKind::Misspelled);
    // The menu is open before the corrections come: dots in their place, never a wait.
    assert_eq!(
        rows(&state, &app)[..3],
        [Row::Loading, Row::AddToDictionary, Row::Separator]
    );

    let requests = spell(&mut state, &speller, Instant::now());
    assert!(
        requests
            .iter()
            .any(|request| matches!(request, SpellRequest::Suggest { word, .. } if word == "helo")),
        "{requests:?}"
    );
    // Asked once.
    assert!(
        !spell(&mut state, &speller, Instant::now())
            .iter()
            .any(|request| matches!(request, SpellRequest::Suggest { .. }))
    );
    assert_eq!(menu(&state).suggestions, Suggestions::Asked);
    answer_suggestions(&mut state, &speller, requests);
    let rows = rows(&state, &app);
    let shown: Vec<&str> = rows
        .iter()
        .filter_map(|row| match row {
            Row::Suggestion(word) => Some(word.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(shown, ["hello", "help", "hero", "halo", "held", "hell"]);
    assert_eq!(rows[6], Row::AddToDictionary);
}

#[test]
fn an_answer_for_another_word_or_text_is_dropped() {
    let speller = suggestions_speller();
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    typed_and_checked(&mut state, &mut app, &speller, "helo there");
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    let revision = menu(&state).revision;
    state.spelling(Spelling::Suggested {
        target: SpellBox::Main,
        revision: revision + 1,
        word: "helo".to_owned(),
        suggestions: vec!["hello".to_owned()],
    });
    state.spelling(Spelling::Suggested {
        target: SpellBox::Main,
        revision,
        word: "there".to_owned(),
        suggestions: vec!["three".to_owned()],
    });
    state.spelling(Spelling::Suggested {
        target: SpellBox::Edit,
        revision,
        word: "helo".to_owned(),
        suggestions: vec!["hello".to_owned()],
    });
    assert_eq!(menu(&state).suggestions, Suggestions::Wanted);
}

#[test]
fn a_suggestion_replaces_the_word_and_keeps_the_cursor_after_it() {
    let speller = suggestions_speller();
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    typed_and_checked(&mut state, &mut app, &speller, "helo there");
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    let requests = spell(&mut state, &speller, Instant::now());
    answer_suggestions(&mut state, &speller, requests);

    let told = run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::Suggestion(0)),
        Instant::now(),
    );
    assert_eq!(state.text(), "hello there");
    assert!(state.text_menu().is_none());
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::ComposerEdited { channel_id, text, cursor: 5 }]
                if *channel_id == GENERAL && text == "hello there"
        ),
        "{told:?}"
    );
    // The store's draft follows.
    assert_eq!(
        app.chat
            .composer
            .by_channel
            .get(&GENERAL)
            .map(|draft| (draft.text.as_str(), draft.cursor)),
        Some(("hello there", 5))
    );
    assert!(state.misspelled(SpellBox::Main).is_empty());
}

#[test]
fn add_to_dictionary_emits_add_word_and_clears_the_mark() {
    let speller = Fake {
        marked: vec!["helo"],
        ..Fake::default()
    };
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    typed_and_checked(&mut state, &mut app, &speller, "helo there, helo");
    assert_eq!(state.misspelled(SpellBox::Main), &[0..4, 12..16]);
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    let told = composer::update(
        &mut state,
        ComposerMessage::TextMenu(Action::AddWord),
        &app,
        GENERAL,
        Instant::now(),
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Settings(SettingsAction::Spellcheck(SpellcheckAction::AddWord(value)))] if value == "helo"
        ),
        "{told:?}"
    );
    // Every mark of the word goes at once, and the text is checked again.
    assert!(state.misspelled(SpellBox::Main).is_empty());
    assert!(state.text_menu().is_none());
    let start = Instant::now();
    let _ = spell(&mut state, &Fake::default(), start);
    assert!(
        spell(&mut state, &Fake::default(), start + DEBOUNCE)
            .iter()
            .any(|request| matches!(request, SpellRequest::Check { .. }))
    );
}

#[test]
fn a_personal_word_offers_remove() {
    let speller = Fake::default();
    let mut app = app();
    spellcheck(&mut app, SpellcheckAction::AddWord("Flaxative".to_owned()));
    assert_eq!(
        flaxative_core::selectors::spellcheck(&app).personal_dictionary,
        ["Flaxative"]
    );
    let mut state = State::default();
    state.sync(&app, GENERAL);
    typed_and_checked(&mut state, &mut app, &speller, "Flaxative rocks");
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    let word = menu(&state).word.clone().expect("the personal word");
    assert_eq!((word.range, word.kind), (0..9, WordKind::Personal));
    assert_eq!(
        rows(&state, &app)[..2],
        [Row::RemoveFromDictionary, Row::Separator]
    );
    // No corrections are asked for a correct word.
    assert!(
        !spell(&mut state, &speller, Instant::now())
            .iter()
            .any(|request| matches!(request, SpellRequest::Suggest { .. }))
    );
    let told = composer::update(
        &mut state,
        ComposerMessage::TextMenu(Action::RemoveWord),
        &app,
        GENERAL,
        Instant::now(),
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Settings(SettingsAction::Spellcheck(SpellcheckAction::RemoveWord(value)))] if value == "Flaxative"
        ),
        "{told:?}"
    );

    // A plain word offers neither.
    let mut state = State::default();
    state.sync(&app, GENERAL);
    typed_and_checked(&mut state, &mut app, &speller, "ordinary words");
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    assert_eq!(menu(&state).word, None);
    assert!(matches!(rows(&state, &app)[0], Row::Cut { .. }));
}

#[test]
fn cut_and_copy_are_disabled_without_a_selection() {
    let speller = Fake::default();
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    typed_and_checked(&mut state, &mut app, &speller, "some words here");
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    assert_eq!(
        rows(&state, &app)[..4],
        [
            Row::Cut { enabled: false },
            Row::Copy { enabled: false },
            Row::Paste { enabled: true },
            Row::SelectAll { enabled: true },
        ]
    );
    // Copy without a selection puts nothing on the clipboard.
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::Copy),
        Instant::now(),
    );
    assert_eq!(state.take_copy(), None);

    // "Select all", then the menu again: inside the selection, which stays.
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::SelectAll),
        Instant::now(),
    );
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    assert_eq!(
        rows(&state, &app)[..2],
        [Row::Cut { enabled: true }, Row::Copy { enabled: true }]
    );
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::Copy),
        Instant::now(),
    );
    assert_eq!(state.take_copy().as_deref(), Some("some words here"));
    assert_eq!(state.text(), "some words here");
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    let told = run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::Cut),
        Instant::now(),
    );
    assert_eq!(state.take_copy().as_deref(), Some("some words here"));
    assert_eq!(state.text(), "");
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::ComposerEdited { channel_id, text, cursor: 0 }]
                if *channel_id == GENERAL && text.is_empty()
        ),
        "{told:?}"
    );

    // Paste asks the shell for the clipboard, as Ctrl+V does.
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    assert_eq!(rows(&state, &app)[3], Row::SelectAll { enabled: false });
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::Paste),
        Instant::now(),
    );
    assert_eq!(state.take_paste_request(), Some(GENERAL));
}

#[test]
fn the_submenu_toggles_enabled_and_detect() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::Submenu(true)),
        Instant::now(),
    );
    assert!(menu(&state).spellcheck_open);
    assert_eq!(
        submenu(&rows(&state, &app)),
        [
            SubRow::Enabled(true),
            SubRow::Separator,
            SubRow::DetectWhileTyping(true),
            SubRow::Separator,
            SubRow::Settings,
        ]
    );
    let told = run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::ToggleDetect),
        Instant::now(),
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Settings(SettingsAction::Spellcheck(
                SpellcheckAction::SetAutoDetect(false)
            ))]
        ),
        "{told:?}"
    );
    assert!(!flaxative_core::selectors::spellcheck(&app).auto_detect);
    assert!(state.text_menu().is_none());

    right_click(&mut state, &mut app, ON_FIRST_WORD);
    let told = run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::ToggleEnabled),
        Instant::now(),
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Settings(SettingsAction::Spellcheck(
                SpellcheckAction::SetEnabled(false)
            ))]
        ),
        "{told:?}"
    );
    // Off: "Enabled" and the settings row only.
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    assert_eq!(
        submenu(&rows(&state, &app)),
        [SubRow::Enabled(false), SubRow::Separator, SubRow::Settings]
    );
}

#[test]
fn languages_lists_selected_and_available() {
    let speller = Fake {
        status: vec![
            DictionaryStatus {
                tag: "en-US".to_owned(),
                state: DictionaryState::Bundled,
            },
            DictionaryStatus {
                tag: "de".to_owned(),
                state: DictionaryState::Installed,
            },
            DictionaryStatus {
                tag: "es".to_owned(),
                state: DictionaryState::Absent,
            },
            DictionaryStatus {
                tag: "it".to_owned(),
                state: DictionaryState::Downloading(40),
            },
            DictionaryStatus {
                tag: "nl".to_owned(),
                state: DictionaryState::Ready,
            },
        ],
        ..Fake::default()
    };
    let mut app = app();
    spellcheck(&mut app, SpellcheckAction::SetAutoDetect(false));
    spellcheck(&mut app, SpellcheckAction::ToggleLanguage("fr".to_owned()));
    let mut state = State::default();
    state.sync(&app, GENERAL);
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    // Detection off and no dictionaries known yet: the picked language only.
    assert_eq!(
        submenu(&rows(&state, &app))
            .iter()
            .filter(|row| matches!(row, SubRow::Language { .. }))
            .count(),
        1
    );
    let _ = spell(&mut state, &speller, Instant::now());
    let languages: Vec<(String, String, bool)> = submenu(&rows(&state, &app))
        .into_iter()
        .filter_map(|row| match row {
            SubRow::Language {
                tag,
                label,
                checked,
            } => Some((tag, label, checked)),
            _ => None,
        })
        .collect();
    let expected = [
        ("de", "Deutsch (de)", false),
        ("en-US", "English (United States) (en-US)", false),
        ("fr", "Français (fr)", true),
        ("nl", "Nederlands (nl)", false),
    ];
    let order = |tag: &str| {
        flaxative_spell::LANGUAGES
            .iter()
            .position(|language| language.tag == tag)
    };
    let mut expected: Vec<(String, String, bool)> = expected
        .iter()
        .map(|(tag, _, checked)| {
            let language = flaxative_spell::language_for(tag).expect("a known tag");
            (
                (*tag).to_owned(),
                format!("{} ({tag})", language.native_name),
                *checked,
            )
        })
        .collect();
    expected.sort_by_key(|(tag, _, _)| order(tag));
    assert_eq!(languages, expected);
    // Under the heading, after "Detect while typing".
    let rows = submenu(&rows(&state, &app));
    let heading = rows
        .iter()
        .position(|row| *row == SubRow::Languages)
        .expect("the heading");
    assert_eq!(rows[heading - 1], SubRow::DetectWhileTyping(false));

    let told = run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::ToggleLanguage("de".to_owned())),
        Instant::now(),
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Settings(SettingsAction::Spellcheck(SpellcheckAction::ToggleLanguage(value)))] if value == "de"
        ),
        "{told:?}"
    );
    assert_eq!(
        flaxative_core::selectors::spellcheck(&app).languages,
        ["fr", "de"]
    );
}

#[test]
fn settings_item_opens_language_at_spellcheck() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    let told = composer::update(
        &mut state,
        ComposerMessage::TextMenu(Action::Settings),
        &app,
        GENERAL,
        Instant::now(),
    );
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::OpenSettings(Some(SettingsTab::Language))]
        ),
        "{told:?}"
    );
    assert_eq!(
        context_menu::spellcheck_settings(),
        "Fluxer spellcheck settings…"
    );
}

#[test]
fn no_undo_redo_or_send_button_rows() {
    let speller = suggestions_speller();
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    typed_and_checked(&mut state, &mut app, &speller, "helo there");
    right_click(&mut state, &mut app, ON_FIRST_WORD);
    let requests = spell(&mut state, &speller, Instant::now());
    answer_suggestions(&mut state, &speller, requests);
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::Submenu(true)),
        Instant::now(),
    );
    let view = composer::model(&app, GENERAL, &ComposerOptions::default());
    let mut harness = headless::Harness::new();
    let base: flaxative_ui::Element<'_, ComposerMessage> = iced::widget::space().into();
    let mut frame = harness.frame(composer::with_plus_menu(
        base,
        &app,
        &state,
        &view,
        |message| message,
    ));
    let texts = harness.texts(&mut frame);
    for shown in [
        "hello",
        "Add to dictionary",
        "Cut",
        "Copy",
        "Paste",
        "Select all",
        "Spellcheck",
        "Enabled",
        "Detect while typing",
        "Fluxer spellcheck settings…",
    ] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }
    for absent in [
        "Undo",
        "Redo",
        "Show send button",
        "Recommended",
        "In-app dictionaries",
        "Operating system",
    ] {
        assert!(!texts.iter().any(|text| text == absent), "{absent}");
    }
    // Escape closes it.
    assert!(state.close_menu());
    assert!(state.text_menu().is_none());
}

#[test]
fn the_edit_box_has_the_menu_too() {
    let speller = Fake {
        marked: vec!["drfat"],
        suggestions: vec!["draft", "drat"],
        ..Fake::default()
    };
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    app.apply(CoreEvent::User(UserAction::StartEdit {
        channel_id: GENERAL,
        message_id: MINE,
    }));
    state.sync(&app, GENERAL);
    let start = Instant::now();
    run(
        &mut state,
        &mut app,
        ComposerMessage::EditArea(paste(" drfat")),
        start,
    );
    let _ = spell(&mut state, &speller, start);
    let _ = spell(&mut state, &speller, start + DEBOUNCE);
    assert_eq!(state.misspelled(SpellBox::Edit), &[12..17]);

    let view = composer::model(&app, GENERAL, &ComposerOptions::default());
    // Right of "first draft ": on "drfat".
    let published = {
        let mut harness = headless::Harness::new();
        let edit = composer::edit_box(&app, &state, &view).expect("the edit box");
        let mut frame = harness.frame(container(edit).width(500));
        harness.click(&mut frame, Point::new(110.0, 20.0), mouse::Button::Right)
    };
    let [message] = published.as_slice() else {
        panic!("one message: {published:?}");
    };
    assert!(matches!(message, text_area::Message::Menu { .. }));
    run(
        &mut state,
        &mut app,
        ComposerMessage::EditArea(message.clone()),
        Instant::now(),
    );
    let open = menu(&state);
    assert_eq!(open.target, SpellBox::Edit);
    assert_eq!(
        open.word.as_ref().map(|word| word.range.clone()),
        Some(12..17)
    );
    let requests = spell(&mut state, &speller, Instant::now());
    answer_suggestions(&mut state, &speller, requests);
    let told = run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::Suggestion(0)),
        Instant::now(),
    );
    assert_eq!(state.edit_text().as_deref(), Some("first draft draft"));
    assert_eq!(state.text(), "");
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::ComposerEdited { channel_id, text, cursor: 17 }]
                if *channel_id == GENERAL && text == "first draft draft"
        ),
        "{told:?}"
    );

    // Paste from the edit box's menu goes into the edit box, as text.
    right_click_edit(&mut state, &mut app);
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextMenu(Action::Paste),
        Instant::now(),
    );
    assert_eq!(state.take_paste_request(), Some(GENERAL));
    run(
        &mut state,
        &mut app,
        ComposerMessage::Pasted(composer::Pasted::Text(Some("!".to_owned()))),
        Instant::now(),
    );
    assert!(
        state.edit_text().is_some_and(|text| text.contains('!')),
        "{:?}",
        state.edit_text()
    );
    assert_eq!(state.text(), "");

    // Escape in the edit box closes the menu before it cancels the edit.
    right_click_edit(&mut state, &mut app);
    let told = run(
        &mut state,
        &mut app,
        ComposerMessage::EditArea(text_area::Message::Key(text_area::Key::Escape)),
        Instant::now(),
    );
    assert!(told.is_empty());
    assert!(state.text_menu().is_none());
    assert!(state.editing().is_some());
}

/// A right-click at the start of the edit box.
fn right_click_edit(state: &mut State, app: &mut App) {
    run(
        state,
        app,
        ComposerMessage::EditArea(text_area::Message::Menu {
            anchor: Point::new(300.0, 300.0),
            at: Point::ORIGIN,
        }),
        Instant::now(),
    );
    assert_eq!(menu(state).target, SpellBox::Edit);
}

/// The word under the pointer: letters with the apostrophes and hyphens inside them.
#[test]
fn the_word_under_the_pointer() {
    let text = "it's a well-known 'quote', ok";
    let word = |at: usize| context_menu::word_at(text, at).map(|range| &text[range]);
    assert_eq!(word(1), Some("it's"));
    assert_eq!(word(4), Some("it's"));
    assert_eq!(word(9), Some("well-known"));
    assert_eq!(word(20), Some("quote"));
    assert_eq!(word(5), Some("a"));
    assert_eq!(word(26), None);
    let prefs = SpellcheckPrefs {
        enabled: false,
        ..SpellcheckPrefs::default()
    };
    // Spellcheck off: no word is the menu's.
    assert_eq!(context_menu::word("helo", 1, &[0..4], &prefs), None);
}

/// The shell asks the injected `Speller` for the corrections of the word the menu opened on,
/// and for where the dictionaries stand.
#[test]
fn the_shell_asks_the_injected_speller() {
    use flaxative_ui::UiMessage;
    use flaxative_ui::app::{Services, TestDaemon};
    use flaxative_ui::screens::main::ComposerAt;
    use flaxative_ui::shell::WindowSystem;
    use tokio::sync::{mpsc, watch};

    let speller = Arc::new(Fake {
        status: vec![DictionaryStatus {
            tag: "en-US".to_owned(),
            state: DictionaryState::Bundled,
        }],
        ..Fake::default()
    });
    let (_snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app()));
    let (events, _received) = mpsc::channel(64);
    let mut services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
    services.speller = Some(Arc::clone(&speller) as Arc<dyn Speller>);
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::Wayland);
    let composer_message =
        |message: ComposerMessage| UiMessage::Main(ComposerAt::Channel.message(message));
    daemon.update(composer_message(ComposerMessage::TextArea(paste("helo"))));
    // The check's answer, as the speller would give it.
    let state = &mut daemon.local_mut().account.messages.composer;
    let requests = state.spell_requests(Instant::now() + DEBOUNCE, true);
    let Some(SpellRequest::Check { revision, .. }) = requests.first() else {
        panic!("a check: {requests:?}");
    };
    state.spelling(Spelling::Checked {
        target: SpellBox::Main,
        revision: *revision,
        ranges: vec![0..4],
    });
    daemon.update(composer_message(ComposerMessage::TextArea(
        text_area::Message::Menu {
            anchor: Point::new(100.0, 500.0),
            at: Point::ORIGIN,
        },
    )));
    assert_eq!(*speller.asked.lock().expect("not poisoned"), ["helo"]);
    let open = daemon
        .local()
        .account
        .messages
        .composer
        .text_menu()
        .expect("the menu");
    assert_eq!(open.suggestions, Suggestions::Asked);
    assert_eq!(
        open.dictionaries.as_deref(),
        Some(speller.status.as_slice())
    );
}

struct NoFiles;

impl flaxative_ui::files::SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>>
    {
        Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
    }
}
