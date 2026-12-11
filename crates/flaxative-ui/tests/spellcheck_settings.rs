//! Settings → Language → Spellcheck (i18n plan Task 34, spec §8.7, §3.6): under "Date format",
//! "Enable spellcheck"; while it is on, "Languages" with "Detect while typing" and, while that
//! is off, the hint and the grid of the original's language tags (native name, tag, a check
//! box, the dictionary's state); then "Personal dictionary" with its field, "Add" and the
//! words. No "Spellcheck engine" choice. A tag picked asks the speller for its dictionary.
//!
//! The store is driven through `App::apply` with the fixtures; the views run through iced's
//! widget protocol with the software renderer.

use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::spellcheck::SpellcheckAction;
use flaxative_core::{ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect};
use flaxative_core::{SettingsTab, UserAction};
use flaxative_ui::screens::settings::spellcheck::{self, Fetch, SpellcheckModel};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel, State, search};
use flaxative_ui::spell::{DictionaryState, DictionaryStatus};
use fluxer_proto::GatewayEvent;
use iced::keyboard::{self, key};
use iced::widget::container;
use iced::{Event, Point, Rectangle, mouse};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

mod headless;
use headless::Harness;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const LEFT: mouse::Button = mouse::Button::Left;
/// The page's content width (`settings::CONTENT_MAX_WIDTH`).
const WIDTH: f32 = 740.0;

/// Logged in as charlie with the local settings loaded, the settings open on Language.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("made up"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let frame: Value = serde_json::from_str(READY).expect("fixture frame");
    let ready = GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("typed dispatch");
    app.apply(CoreEvent::Gateway(ready));
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Language,
    ))));
    app
}

/// [`app`] after `actions`, each written and taken by the server.
fn app_after(actions: &[SpellcheckAction]) -> App {
    let mut app = app();
    for action in actions {
        let effects = act(&mut app, action.clone());
        saved(&mut app, &effects);
    }
    app
}

fn act(app: &mut App, action: SpellcheckAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Spellcheck(action),
    )))
}

/// The server takes the write in `effects`, so the next one goes out.
fn saved(app: &mut App, effects: &[Effect]) {
    for effect in effects {
        if let Effect::Api {
            req: ApiRequest::WriteUserSettings { seq, .. },
            ..
        } = effect
        {
            let settings = app
                .user_settings
                .queue
                .settings()
                .cloned()
                .expect("the account's settings");
            app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
                seq: *seq,
                settings: Box::new(settings),
            }));
        }
    }
    for effect in effects {
        if let Effect::Schedule { id, .. } = effect {
            app.apply(CoreEvent::Timer(*id));
        }
    }
}

/// Spellcheck's panel of the Language page.
fn section(app: &App) -> SpellcheckModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Spellcheck(model) => Some(*model),
            _ => None,
        })
        .expect("the Spellcheck panel")
}

/// The texts of the whole settings screen with `state`.
fn screen_texts(app: &App, state: &State) -> Vec<String> {
    let mut harness = Harness::sized(iced::Size::new(1280.0, 4000.0));
    let mut frame = harness.frame(settings::view_with(app, state));
    harness.texts(&mut frame)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

/// The section on its own, [`WIDTH`] wide.
fn view(
    model: &SpellcheckModel,
    state: &spellcheck::State,
) -> flaxative_ui::Element<'static, spellcheck::Message> {
    container(spellcheck::view(model, state))
        .width(WIDTH)
        .into()
}

/// Where `wanted` is drawn in the section.
fn placed(model: &SpellcheckModel, state: &spellcheck::State, wanted: &str) -> Rectangle {
    let mut harness = Harness::sized(iced::Size::new(WIDTH, 2000.0));
    let mut frame = harness.frame(view(model, state));
    harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == wanted)
        .map(|(_, bounds)| bounds)
        .unwrap_or_else(|| panic!("{wanted:?} is drawn"))
}

/// What a click at `at` in the section publishes.
fn click(
    model: &SpellcheckModel,
    state: &spellcheck::State,
    at: Point,
) -> Vec<spellcheck::Message> {
    let mut harness = Harness::sized(iced::Size::new(WIDTH, 2000.0));
    let mut frame = harness.frame(view(model, state));
    harness.click(&mut frame, at, LEFT)
}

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

/// Runs a section message through the settings screen with `state`.
fn update(state: &mut State, app: &App, message: spellcheck::Message) -> Outcome {
    settings::apply_local(state, &Message::Spellcheck(message.clone()));
    settings::update_with(state, Message::Spellcheck(message), app)
}

/// The spellcheck change `action` is.
fn spell_of(action: &UserAction) -> &SpellcheckAction {
    match action {
        UserAction::Settings(SettingsAction::Spellcheck(action)) => action,
        other => panic!("a spellcheck change: {other:?}"),
    }
}

fn status(tag: &str, state: DictionaryState) -> DictionaryStatus {
    DictionaryStatus {
        tag: tag.to_owned(),
        state,
    }
}

fn manual() -> SpellcheckAction {
    SpellcheckAction::SetAutoDetect(false)
}

#[test]
fn the_section_is_under_date_format() {
    let app = app();
    let panels = settings::model(&app).panels;
    let order: Vec<&str> = panels
        .iter()
        .map(|panel| match panel {
            Panel::LanguagePickers(_) => "pickers",
            Panel::Language(_) => "time and date",
            Panel::Spellcheck(_) => "spellcheck",
            Panel::Placeholder { .. } => "placeholder",
            _ => "other",
        })
        .collect();
    // The page is whole: no placeholder for Spellcheck or for the rest of the tab.
    assert_eq!(order, ["pickers", "time and date", "spellcheck"]);

    let texts = screen_texts(&app, &State::default());
    let date = texts
        .iter()
        .position(|text| text == "Date format")
        .expect("Date format");
    let title = texts
        .iter()
        .position(|text| text == spellcheck::SPELLCHECK)
        .expect("Spellcheck");
    assert!(date < title, "{texts:?}");
    // On by default, detecting while typing (`Spellcheck.ts` defaults).
    for wanted in [
        spellcheck::ENABLE_SPELLCHECK,
        spellcheck::LANGUAGES,
        spellcheck::DETECT_WHILE_TYPING,
        spellcheck::PERSONAL_DICTIONARY,
        spellcheck::ADD,
        spellcheck::NO_PERSONAL_WORDS,
    ] {
        assert!(has(&texts, wanted), "{wanted}: {texts:?}");
    }
    assert!(!has(&texts, "Not available in Flaxative yet."), "{texts:?}");
    let model = section(&app);
    assert!(model.enabled && model.auto_detect);
}

#[test]
fn off_hides_languages_and_dictionary() {
    let app = app_after(&[SpellcheckAction::SetEnabled(false)]);
    assert!(!section(&app).enabled);
    let texts = screen_texts(&app, &State::default());
    assert!(has(&texts, spellcheck::ENABLE_SPELLCHECK), "{texts:?}");
    for hidden in [
        spellcheck::LANGUAGES,
        spellcheck::DETECT_WHILE_TYPING,
        spellcheck::PERSONAL_DICTIONARY,
        spellcheck::ADD,
        spellcheck::NO_PERSONAL_WORDS,
    ] {
        assert!(!has(&texts, hidden), "{hidden}: {texts:?}");
    }

    // The switch writes the account's member, and only a change does.
    let mut state = State::default();
    match update(&mut state, &app, spellcheck::Message::Enabled(true)) {
        Outcome::Action(action) => {
            assert_eq!(spell_of(&action), &SpellcheckAction::SetEnabled(true))
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        update(&mut state, &app, spellcheck::Message::Enabled(false)),
        Outcome::None
    ));
}

#[test]
fn detect_on_hides_the_grid() {
    let app = app();
    let texts = screen_texts(&app, &State::default());
    assert!(!has(&texts, spellcheck::PICK_DICTIONARIES), "{texts:?}");
    assert!(!has(&texts, "Deutsch"), "{texts:?}");

    let mut state = State::default();
    match update(&mut state, &app, spellcheck::Message::AutoDetect(false)) {
        Outcome::Action(action) => assert_eq!(spell_of(&action), &manual()),
        other => panic!("{other:?}"),
    }
    let app = app_after(&[manual()]);
    let texts = screen_texts(&app, &State::default());
    assert!(has(&texts, spellcheck::PICK_DICTIONARIES), "{texts:?}");
    assert!(has(&texts, "Deutsch") && has(&texts, "de"), "{texts:?}");
}

#[test]
fn the_grid_lists_the_43_tags_with_native_names() {
    let app = app_after(&[manual(), SpellcheckAction::ToggleLanguage("FR".to_owned())]);
    let model = section(&app);
    let grid = spellcheck::grid(&model, &[]);
    // The original's table: 43 tags over 39 dictionaries (the plan's "44" counted the
    // interface's languages).
    assert_eq!(grid.len(), 43);
    assert_eq!(grid.first().map(|row| row.tag), Some("be"));
    assert_eq!(grid.last().map(|row| row.tag), Some("vi"));
    // Picked ignoring case, as `ToggleLanguage` compares.
    let checked: Vec<&str> = grid
        .iter()
        .filter(|row| row.checked)
        .map(|row| row.tag)
        .collect();
    assert_eq!(checked, ["fr"]);

    let texts = screen_texts(&app, &State::default());
    for row in &grid {
        assert!(
            has(&texts, row.native_name),
            "{}: {texts:?}",
            row.native_name
        );
        assert!(has(&texts, row.tag), "{}: {texts:?}", row.tag);
    }
    // Right-to-left names keep their glyphs in the grid.
    for native in ["עברית", "فارسی", "Ελληνικά", "한국어"] {
        assert!(has(&texts, native), "{native}");
    }
    // Three to a row: Беларуская, Български and Català share a line.
    let state = spellcheck::State::default();
    let be = placed(&model, &state, "Беларуская");
    let bg = placed(&model, &state, "Български");
    let ca = placed(&model, &state, "Català");
    let cs = placed(&model, &state, "Čeština");
    assert!((be.y - bg.y).abs() < 1.0 && (bg.y - ca.y).abs() < 1.0);
    assert!(be.x < bg.x && bg.x < ca.x);
    assert!(cs.y > be.y && (cs.x - be.x).abs() < 1.0);
}

#[test]
fn a_click_toggles_and_ensures_the_dictionary() {
    let mut app = app_after(&[manual()]);
    let model = section(&app);
    let mut state = State::default();
    // A click on the row (its name) or on its box toggles the tag.
    let name = placed(&model, &state.spellcheck, "Deutsch");
    let published = click(&model, &state.spellcheck, name.center());
    assert_eq!(published, [spellcheck::Message::Toggle("de")]);
    let published = click(
        &model,
        &state.spellcheck,
        Point::new(name.x - 16.0, name.center_y()),
    );
    assert_eq!(published, [spellcheck::Message::Toggle("de")]);

    // Picked: the store's action, and the speller is asked for its dictionary.
    let Outcome::Spellcheck(Fetch {
        action,
        ensure,
        after,
        asked,
    }) = update(&mut state, &app, spellcheck::Message::Toggle("de"))
    else {
        panic!("a fetch");
    };
    let action = action.expect("the action");
    assert_eq!(
        spell_of(&action),
        &SpellcheckAction::ToggleLanguage("de".to_owned())
    );
    assert_eq!(ensure.as_deref(), Some("de"));
    assert!(after.is_zero());
    assert_eq!(asked, state.spellcheck.asked);
    let effects = app.apply(CoreEvent::User(action));
    saved(&mut app, &effects);
    assert_eq!(section(&app).languages, ["de"]);
    let grid = spellcheck::grid(&section(&app), &[]);
    assert!(grid.iter().any(|row| row.tag == "de" && row.checked));

    // Unpicked: the action alone.
    match update(&mut state, &app, spellcheck::Message::Toggle("de")) {
        Outcome::Action(action) => assert_eq!(
            spell_of(&action),
            &SpellcheckAction::ToggleLanguage("de".to_owned())
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn downloading_shows_percent_and_failed_offers_retry() {
    let app = app_after(&[
        manual(),
        SpellcheckAction::ToggleLanguage("de".to_owned()),
        SpellcheckAction::ToggleLanguage("fr".to_owned()),
    ]);
    let model = section(&app);
    let mut state = State::default();
    state.spellcheck.dictionaries = vec![
        status("en-US", DictionaryState::Bundled),
        status("de", DictionaryState::Downloading(42)),
        status("fr", DictionaryState::Failed),
        status("sv", DictionaryState::Installed),
        status("it", DictionaryState::Ready),
    ];
    let texts = screen_texts(&app, &state);
    assert!(has(&texts, "Downloading… 42%"), "{texts:?}");
    assert!(has(&texts, spellcheck::DOWNLOAD_FAILED), "{texts:?}");
    assert_eq!(
        texts
            .iter()
            .filter(|text| *text == spellcheck::INSTALLED)
            .count(),
        1,
        "only the system's dictionary is marked: {texts:?}"
    );
    assert_eq!(spellcheck::note(Some(DictionaryState::Ready)), None);
    assert_eq!(spellcheck::note(Some(DictionaryState::Bundled)), None);
    assert_eq!(spellcheck::note(None), None);

    // "Couldn't download. Try again." retries that tag, and nothing else.
    let failed = placed(&model, &state.spellcheck, spellcheck::DOWNLOAD_FAILED);
    let published = click(&model, &state.spellcheck, failed.center());
    assert_eq!(published, [spellcheck::Message::Retry("fr")]);
    let Outcome::Spellcheck(fetch) = update(&mut state, &app, spellcheck::Message::Retry("fr"))
    else {
        panic!("a fetch");
    };
    assert!(fetch.action.is_none());
    assert_eq!(fetch.ensure.as_deref(), Some("fr"));

    // While one downloads and the tab is open, the answer to the last question asks again
    // after a while; an older answer, or one with nothing downloading, does not.
    let asked = state.spellcheck.asked;
    let downloading = vec![status("de", DictionaryState::Downloading(60))];
    let Outcome::Spellcheck(again) = update(
        &mut state,
        &app,
        spellcheck::Message::Dictionaries(asked, downloading.clone()),
    ) else {
        panic!("asks again");
    };
    assert_eq!(again.after, spellcheck::POLL);
    assert!(again.action.is_none() && again.ensure.is_none());
    assert_eq!(state.spellcheck.dictionaries, downloading);
    assert!(matches!(
        update(
            &mut state,
            &app,
            spellcheck::Message::Dictionaries(asked, downloading.clone()),
        ),
        Outcome::None
    ));
    let done = vec![status("de", DictionaryState::Ready)];
    let latest = state.spellcheck.asked;
    assert!(matches!(
        update(
            &mut state,
            &app,
            spellcheck::Message::Dictionaries(latest, done),
        ),
        Outcome::None
    ));
}

#[test]
fn the_tab_opening_asks_where_the_dictionaries_stand() {
    let mut state = spellcheck::State::default();
    let fetch = spellcheck::opened(&mut state, true).expect("asked on opening");
    assert!(fetch.action.is_none() && fetch.ensure.is_none() && fetch.after.is_zero());
    assert!(spellcheck::opened(&mut state, true).is_none());
    assert!(spellcheck::opened(&mut state, false).is_none());
    assert!(spellcheck::opened(&mut state, true).is_some());
}

#[test]
fn add_word_on_enter_and_on_the_button() {
    let mut app = app();
    let model = section(&app);
    let mut state = State::default();

    // "Add" does nothing while the field is empty.
    let add = placed(&model, &state.spellcheck, spellcheck::ADD);
    assert!(click(&model, &state.spellcheck, add.center()).is_empty());

    // Typed, then Enter.
    let mut harness = Harness::sized(iced::Size::new(WIDTH, 2000.0));
    let mut frame = harness.frame(view(&model, &state.spellcheck));
    let field = Point::new(40.0, add.center_y());
    let mut published = harness.click(&mut frame, field, LEFT);
    for character in "Fluxer".chars() {
        published.extend(harness.event(&mut frame, field, &type_char(character)));
    }
    // The field reports what it holds (the view is not rebuilt between keys here).
    assert_eq!(
        published.first(),
        Some(&spellcheck::Message::Word("F".to_owned())),
        "{published:?}"
    );
    drop(frame);
    for message in [
        spellcheck::Message::Word("  Fluxer ".to_owned()),
        spellcheck::Message::AddWord,
    ] {
        match update(&mut state, &app, message) {
            Outcome::None => {}
            Outcome::Action(action) => {
                assert_eq!(
                    spell_of(&action),
                    &SpellcheckAction::AddWord("Fluxer".to_owned())
                );
                let effects = app.apply(CoreEvent::User(action));
                saved(&mut app, &effects);
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(state.spellcheck.word.is_empty(), "the field empties");
    assert_eq!(section(&app).words, ["Fluxer"]);

    // Enter in the field is the same message as the button.
    state.spellcheck.word = "flaxative".to_owned();
    let model = section(&app);
    let mut harness = Harness::sized(iced::Size::new(WIDTH, 2000.0));
    let mut frame = harness.frame(view(&model, &state.spellcheck));
    let mut published = harness.click(&mut frame, field, LEFT);
    published.extend(harness.event(&mut frame, field, &press(key::Named::Enter)));
    assert_eq!(published, [spellcheck::Message::AddWord]);
    let add = placed(&model, &state.spellcheck, spellcheck::ADD);
    assert_eq!(
        click(&model, &state.spellcheck, add.center()),
        [spellcheck::Message::AddWord]
    );
    // Blank is not a word.
    state.spellcheck.word = "   ".to_owned();
    assert!(matches!(
        update(&mut state, &app, spellcheck::Message::AddWord),
        Outcome::None
    ));
}

#[test]
fn remove_word() {
    let mut app = app_after(&[
        SpellcheckAction::AddWord("Fluxer".to_owned()),
        SpellcheckAction::AddWord("Hampus".to_owned()),
    ]);
    let model = section(&app);
    assert_eq!(model.words, ["Fluxer", "Hampus"]);
    let state = State::default();
    let texts = screen_texts(&app, &state);
    assert!(has(&texts, "Fluxer") && has(&texts, "Hampus"), "{texts:?}");
    assert!(!has(&texts, spellcheck::NO_PERSONAL_WORDS), "{texts:?}");

    // The cross after a word removes it.
    let word = placed(&model, &state.spellcheck, "Hampus");
    let published = click(
        &model,
        &state.spellcheck,
        Point::new(word.x + word.width + 9.0, word.center_y()),
    );
    assert_eq!(
        published,
        [spellcheck::Message::RemoveWord("Hampus".to_owned())]
    );
    let mut state = State::default();
    let Outcome::Action(action) = update(
        &mut state,
        &app,
        spellcheck::Message::RemoveWord("Hampus".to_owned()),
    ) else {
        panic!("an action");
    };
    assert_eq!(
        spell_of(&action),
        &SpellcheckAction::RemoveWord("Hampus".to_owned())
    );
    let effects = app.apply(CoreEvent::User(action));
    saved(&mut app, &effects);
    assert_eq!(section(&app).words, ["Fluxer"]);
    // The words stay out of the messages' and the state's `Debug`.
    let debug = format!(
        "{:?} {:?}",
        spellcheck::Message::RemoveWord("Hampus".to_owned()),
        spellcheck::State {
            word: "Hampus".to_owned(),
            ..spellcheck::State::default()
        }
    );
    assert!(!debug.contains("Hampus"), "{debug}");
}

#[test]
fn no_engine_choice_is_drawn() {
    let app = app_after(&[manual()]);
    let texts = screen_texts(&app, &State::default());
    for engine in [
        "Spellcheck engine",
        "Recommended",
        "In-app dictionaries",
        "Operating system",
    ] {
        assert!(!has(&texts, engine), "{engine}: {texts:?}");
    }
}

#[test]
fn search_finds_spellcheck_rows() {
    let app = app();
    let items = search::index(&app);
    let language: Vec<&str> = items
        .iter()
        .filter(|item| item.tab == SettingsTab::Language)
        .map(|item| item.label.as_str())
        .collect();
    for wanted in [
        spellcheck::SPELLCHECK,
        spellcheck::ENABLE_SPELLCHECK,
        spellcheck::LANGUAGES,
        spellcheck::DETECT_WHILE_TYPING,
        spellcheck::PERSONAL_DICTIONARY,
    ] {
        assert!(language.contains(&wanted), "{wanted}: {language:?}");
    }
    let found = flaxative_core::settings_search::search(items, "detect while");
    assert!(
        found.iter().any(|tab| tab.tab == SettingsTab::Language),
        "{found:?}"
    );
    // With the grid shown, a language's native name finds "Languages".
    let app = app_after(&[manual()]);
    let found = flaxative_core::settings_search::search(search::index(&app), "Deutsch");
    assert!(
        found.iter().any(|tab| tab.tab == SettingsTab::Language),
        "{found:?}"
    );
    // Off, only the switch is found.
    let app = app_after(&[SpellcheckAction::SetEnabled(false)]);
    let items = search::index(&app);
    assert!(
        !items
            .iter()
            .any(|item| item.label == spellcheck::PERSONAL_DICTIONARY)
    );
    assert!(
        items
            .iter()
            .any(|item| item.label == spellcheck::ENABLE_SPELLCHECK)
    );
}

/// A speller that records the tags it is asked to fetch.
#[derive(Default)]
struct Ensuring(std::sync::Mutex<Vec<String>>);

impl flaxative_ui::spell::Speller for Ensuring {
    fn check(
        &self,
        _: String,
        _: flaxative_ui::spell::SpellLanguages,
    ) -> iced::futures::future::BoxFuture<'static, Vec<std::ops::Range<usize>>> {
        Box::pin(async { Vec::new() })
    }

    fn suggest(
        &self,
        _: String,
        _: flaxative_ui::spell::SpellLanguages,
    ) -> iced::futures::future::BoxFuture<'static, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn status(&self) -> Vec<DictionaryStatus> {
        Vec::new()
    }

    fn ensure(&self, tag: String) {
        self.0.lock().expect("not poisoned").push(tag);
    }
}

struct NoFiles;

impl flaxative_ui::files::SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> iced::futures::future::BoxFuture<
        'static,
        Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>,
    > {
        Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
    }
}

/// The window fetches a picked tag's dictionary through the injected `Speller`, and only a
/// pick or "Try again" does.
#[test]
fn the_shell_ensures_through_the_injected_speller() {
    use std::sync::Arc;

    use flaxative_ui::UiMessage;
    use flaxative_ui::app::{Services, TestDaemon};
    use flaxative_ui::shell::WindowSystem;
    use tokio::sync::{mpsc, watch};

    let speller = Arc::new(Ensuring::default());
    let (_snapshots_tx, snapshots) =
        watch::channel(flaxative_ui::testing::solo(app_after(&[manual()])));
    let (events, _received) = mpsc::channel(64);
    let mut services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
    services.speller = Some(Arc::clone(&speller) as Arc<dyn flaxative_ui::spell::Speller>);
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::Wayland);
    let page = |message| UiMessage::Settings(Message::Spellcheck(message));
    daemon.update(page(spellcheck::Message::Enabled(false)));
    daemon.update(page(spellcheck::Message::Toggle("de")));
    daemon.update(page(spellcheck::Message::Retry("fr")));
    assert_eq!(*speller.0.lock().expect("not poisoned"), ["de", "fr"]);
}
