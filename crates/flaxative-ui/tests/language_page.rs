//! Settings → Language's pickers (i18n plan Task 10, spec §5.6, §3.5): "Interface language"
//! (everyone's since Task 28; developer mode only before) lists the 44 languages with their native names, names
//! and flags, searched by name, native name and code ignoring case and accents, and a pick
//! sends `LanguageAction::Choose`; "Regional format" lists "Same as language", "System format"
//! and the 72 tags, each with its sample, and writes the account's `regional_format`. The
//! "Time format" and "Date format" sections under them are as before.
//!
//! The store is driven through `App::apply` with the fixtures; the views run through iced's
//! widget protocol with the software renderer.

use flaxative_core::language::LanguageAction;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::selectors::language_page::{self, LanguageOption};
use flaxative_core::settings::developer_mode_change;
use flaxative_core::{ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect};
use flaxative_core::{SettingsTab, UserAction};
use flaxative_ui::screens::settings::language::{self, InterfaceLanguage, PickersModel};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel, State};
use fluxer_proto::GatewayEvent;
use fluxer_proto::RegionalFormat;
use fluxer_proto::models::UserSettingsPatch;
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
/// The width the pickers are drawn at on their own.
const WIDTH: f32 = 640.0;

/// Logged in as charlie with the local settings loaded, the settings open on Language;
/// developer mode on when `developer`.
fn app(developer: bool) -> App {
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
    if developer {
        let effects = app.apply(CoreEvent::User(UserAction::Settings(
            developer_mode_change(true),
        )));
        saved(&mut app, &effects);
    }
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Language,
    ))));
    app
}

/// The pickers' panel of the Language page.
fn pickers(app: &App) -> PickersModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::LanguagePickers(model) => Some(*model),
            _ => None,
        })
        .expect("the pickers' panel")
}

fn screen_texts(app: &App) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(app, &State::default()));
    harness.texts(&mut frame)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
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

/// The pickers on their own, [`WIDTH`] wide.
fn view(model: &PickersModel) -> flaxative_ui::Element<'static, language::Message> {
    container(language::pickers_view(model)).width(WIDTH).into()
}

/// What the open list of the picker whose field shows `field_text` lists after `query` is
/// typed in it: each entry's texts, with the frame's harness and messages published.
struct Opened {
    rows: Vec<(String, Rectangle)>,
    published: Vec<language::Message>,
}

/// Opens the picker whose closed field shows `field_text` (its detail), types `query`, and
/// returns what the list shows; then clicks the row whose first text is `pick`, if any.
fn open_and_pick(
    model: &PickersModel,
    field_text: &str,
    query: &str,
    pick: Option<&str>,
) -> Opened {
    let mut harness = Harness::sized(iced::Size::new(WIDTH, 2000.0));
    let mut frame = harness.frame(view(model));
    let field = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == field_text)
        .map(|(_, bounds)| bounds)
        .unwrap_or_else(|| panic!("{field_text:?} is drawn in a field"));
    let at = Point::new(40.0, field.center_y());
    let mut published = harness.click(&mut frame, at, LEFT);
    for character in query.chars() {
        published.extend(harness.event(&mut frame, at, &type_char(character)));
    }
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(view(model), tree);
    let rows = harness.overlay(&mut frame).expect("the list is open");
    if let Some(pick) = pick {
        let row = rows
            .iter()
            .find(|(text, _)| text == pick)
            .unwrap_or_else(|| panic!("{pick:?} is listed: {rows:?}"))
            .1;
        let at = Point::new(row.x + 4.0, row.center_y());
        for event in [
            mouse::Event::ButtonPressed(LEFT),
            mouse::Event::ButtonReleased(LEFT),
        ] {
            published.extend(harness.overlay_event(&mut frame, at, &Event::Mouse(event)));
        }
    }
    Opened { rows, published }
}

/// The account writes among `effects`.
fn writes(effects: &[Effect]) -> Vec<&UserSettingsPatch> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::WriteUserSettings { patch, .. },
                ..
            } => Some(&**patch),
            _ => None,
        })
        .collect()
}

/// Runs a page message through the settings screen and the store; returns the effects.
fn act(app: &mut App, message: language::Message) -> Vec<Effect> {
    match settings::update(Message::Language(message), app) {
        Outcome::Action(action) => app.apply(CoreEvent::User(action)),
        Outcome::None => Vec::new(),
        other => panic!("expected an action, got {other:?}"),
    }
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

#[test]
fn the_picker_lists_44_languages_with_native_names() {
    let app = app(true);
    let model = pickers(&app);
    let interface = model
        .interface_language
        .as_ref()
        .expect("drawn in developer mode");
    assert_eq!(interface.current, "en-US");
    assert_eq!(interface.options.len(), 44);
    // Every language has a mark: its flag, the Arab League's, or the translate icon.
    for option in &interface.options {
        assert!(language::mark_of(option.code).is_some(), "{}", option.code);
    }
    assert_eq!(language::flag_code("🇫🇷").as_deref(), Some("FR"));
    assert_eq!(language::flag_code("🇬🇧").as_deref(), Some("GB"));
    assert_eq!(language::flag_code("fr"), None);

    // The field shows the current language; the open list every native name, each with its
    // name in the current language.
    let opened = open_and_pick(&model, "English (US)", "", None);
    let texts: Vec<&str> = opened.rows.iter().map(|(text, _)| text.as_str()).collect();
    for native in [
        "العربية",
        "Français",
        "Deutsch",
        "日本語",
        "עברית",
        "Čeština",
    ] {
        assert!(texts.contains(&native), "{native}: {texts:?}");
    }
    for name in ["Arabic", "French", "German", "Japanese", "Hebrew", "Czech"] {
        assert!(texts.contains(&name), "{name}: {texts:?}");
    }
    // By code: `ar` first, `zh-TW` last.
    let natives: Vec<&str> = interface
        .options
        .iter()
        .map(|option| option.native_name)
        .collect();
    assert_eq!(natives.first(), Some(&"العربية"));
    let first_row = texts
        .iter()
        .position(|text| *text == "العربية")
        .expect("Arabic");
    let french_row = texts
        .iter()
        .position(|text| *text == "Français")
        .expect("French");
    assert!(first_row < french_row, "{texts:?}");
}

/// The right-to-left names are drawn in their rows (iced 0.14 draws nothing for a one-line
/// right-to-left text aligned right or centre: the rows keep the default alignment).
#[test]
fn right_to_left_names_are_drawn_in_their_rows() {
    flaxative_ui::testing::load_fonts();
    let app = app(true);
    let model = pickers(&app);
    for (query, native) in [("arabic", "العربية"), ("hebrew", "עברית")] {
        // The harness's default size: what `headless::pixel` reads.
        let mut harness = Harness::new();
        let mut frame = harness.frame(view(&model));
        let field = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == "English (US)")
            .map(|(_, bounds)| bounds)
            .expect("the field");
        let at = Point::new(40.0, field.center_y());
        harness.click(&mut frame, at, LEFT);
        for character in query.chars() {
            harness.event(&mut frame, at, &type_char(character));
        }
        let tree = frame.into_tree();
        let mut frame = harness.frame_after(view(&model), tree);
        let rows = harness.overlay(&mut frame).expect("the list is open");
        let bounds = rows
            .iter()
            .find(|(text, _)| text == native)
            .map(|(_, bounds)| *bounds)
            .unwrap_or_else(|| panic!("{native} listed: {rows:?}"));
        let pixels = harness
            .overlay_frame(&mut frame, Point::new(1.0, 1.0))
            .expect("the list is open");
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "positions inside the frame"
        )]
        let inked = (bounds.x as usize..(bounds.x + bounds.width) as usize)
            .flat_map(|x| {
                (bounds.y as usize..(bounds.y + bounds.height) as usize).map(move |y| (x, y))
            })
            .filter(|&(x, y)| {
                let [r, g, b, _] = headless::pixel(&pixels, x, y);
                u16::from(r) + u16::from(g) + u16::from(b) > 300
            })
            .count();
        assert!(inked > 20, "{native}: {inked} light pixels in {bounds:?}");
    }
}

#[test]
fn search_matches_name_native_name_and_code() {
    let app = app(true);
    let model = pickers(&app);
    let natives = |query: &str| -> Vec<String> {
        let opened = open_and_pick(&model, "English (US)", query, None);
        assert!(opened.published.is_empty(), "{:?}", opened.published);
        let interface = model.interface_language.as_ref().expect("shown");
        opened
            .rows
            .iter()
            .map(|(text, _)| text.clone())
            .filter(|text| {
                interface
                    .options
                    .iter()
                    .any(|option: &LanguageOption| option.native_name == text)
            })
            .collect()
    };
    // The native name, without its accents and in any case.
    assert_eq!(natives("FRANCAIS"), ["Français"]);
    assert_eq!(natives("cestina"), ["Čeština"]);
    // The name in the current language.
    assert_eq!(natives("german"), ["Deutsch"]);
    // The code.
    assert_eq!(natives("pt-br"), ["Português (Brasil)"]);
    let traditional = model
        .interface_language
        .as_ref()
        .and_then(|interface| {
            interface
                .options
                .iter()
                .find(|option| option.code == "zh-TW")
        })
        .map(|option| option.native_name)
        .expect("zh-TW");
    assert_eq!(natives("zh-tw"), [traditional]);
    // Nothing: the original's "No results found".
    let opened = open_and_pick(&model, "English (US)", "klingon", None);
    let texts: Vec<&str> = opened.rows.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(texts, [flaxative_ui::widgets::form::NO_RESULTS]);
    // The regional formats: by name and by tag.
    let opened = open_and_pick(&model, "11/24/2026, 2:30 PM · 1,234.56", "fr-ca", None);
    let texts: Vec<&str> = opened.rows.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(texts.first(), Some(&"Canadian French"), "{texts:?}");
    let opened = open_and_pick(&model, "11/24/2026, 2:30 PM · 1,234.56", "turkiye", None);
    let texts: Vec<&str> = opened.rows.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(texts.first(), Some(&"Turkish (Türkiye)"), "{texts:?}");
}

#[test]
fn choosing_emits_the_language_action() {
    let mut app = app(true);
    let model = pickers(&app);
    let opened = open_and_pick(&model, "English (US)", "fran", Some("Français"));
    assert_eq!(opened.published, [language::Message::Language("fr")]);
    let action = settings::update(Message::Language(language::Message::Language("fr")), &app);
    let Outcome::Action(action) = action else {
        panic!("expected an action, got {action:?}");
    };
    assert!(
        matches!(action, UserAction::Language(LanguageAction::Choose("fr"))),
        "{action:?}"
    );
    let effects = app.apply(CoreEvent::User(action));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ApplyLanguage("fr"))),
        "{effects:?}"
    );
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].locale.as_deref(), Some("fr"));
    // The language already shown sends nothing.
    assert!(matches!(
        settings::update(
            Message::Language(language::Message::Language("en-US")),
            &app
        ),
        Outcome::None
    ));
}

/// Since i18n Task 28 (plan step 6) "Interface language" is drawn for everyone, developer
/// mode or not, before "Regional format"; the settings search finds both rows.
#[test]
fn the_interface_language_row_is_drawn_for_everyone() {
    let app_off = app(false);
    let app_on = app(true);
    for app in [&app_off, &app_on] {
        assert!(pickers(app).interface_language.is_some());
        let texts = screen_texts(app);
        for wanted in [
            language::INTERFACE_LANGUAGE,
            "English (US)",
            language::REGIONAL_FORMAT,
            language::REGIONAL_FORMAT_HELP,
        ] {
            assert!(has(&texts, wanted), "{wanted}: {texts:?}");
        }
        // Interface language comes before Regional format.
        let at = |wanted: &str| texts.iter().position(|text| text == wanted).expect(wanted);
        assert!(at(language::INTERFACE_LANGUAGE) < at(language::REGIONAL_FORMAT));
    }
    let labels = |app: &App| -> Vec<String> {
        settings::search::index(app)
            .into_iter()
            .filter(|item| item.tab == SettingsTab::Language)
            .map(|item| item.label)
            .collect()
    };
    let off = labels(&app_off);
    for wanted in [language::REGIONAL_FORMAT, language::INTERFACE_LANGUAGE] {
        assert!(off.iter().any(|label| label == wanted), "{wanted}: {off:?}");
    }
    let on = labels(&app_on);
    assert!(
        on.iter().any(|label| label == language::INTERFACE_LANGUAGE),
        "{on:?}"
    );
    for query in ["regional", "number format", "deutsch"] {
        let found: Vec<String> =
            flaxative_core::settings_search::search(settings::search::index(&app_on), query)
                .into_iter()
                .flat_map(|tab| tab.found.into_iter().map(|found| found.item.label))
                .collect();
        assert!(
            found
                .iter()
                .any(|label| label == language::REGIONAL_FORMAT
                    || label == language::INTERFACE_LANGUAGE),
            "{query:?} finds {found:?}"
        );
    }
}

/// The help line names the product and links to Weblate, which opens in the browser;
/// "Don't see your language?" follows it when there is a help article.
#[test]
fn the_weblate_line_links_to_weblate() {
    use flaxative_i18n::{Arg, Part};
    let app = app(true);
    let mut model = pickers(&app);
    let parts = flaxative_i18n::t_rich(
        language::HELP_TRANSLATE,
        &[
            ("PRODUCT_NAME", Arg::Text("Fluxer")),
            ("I18N_WEBLATE_DOMAIN", Arg::Text(language::WEBLATE_DOMAIN)),
        ],
    );
    assert_eq!(
        parts,
        [
            Part::Text("Help translate Fluxer into your language on ".to_owned()),
            Part::Tag(0, vec![Part::Text("weblate.fluxer.tools".to_owned())]),
            Part::Text(".".to_owned()),
        ]
    );
    let weblate = Url::parse(language::WEBLATE_URL).expect("Weblate");
    let outcome = settings::update(
        Message::Language(language::Message::OpenLink(weblate.clone())),
        &app,
    );
    assert!(
        matches!(&outcome, Outcome::Action(UserAction::OpenUrl(url)) if *url == weblate),
        "{outcome:?}"
    );
    // The help article's line makes the notice taller: "Regional format" moves down.
    let regional_at = |model: &PickersModel| {
        let mut harness = Harness::sized(iced::Size::new(WIDTH, 2000.0));
        let mut frame = harness.frame(view(model));
        harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == language::REGIONAL_FORMAT)
            .map(|(_, bounds)| bounds.y)
            .expect("Regional format")
    };
    let without = regional_at(&model);
    if let Some(interface) = model.interface_language.as_mut() {
        interface.missing_language_url =
            Some(Url::parse("https://fluxer.example/help/translate-fluxer").expect("help"));
    }
    assert!(regional_at(&model) > without);
}

#[test]
fn regional_format_writes_null_system_or_the_tag() {
    let mut app = app(false);
    let model = pickers(&app);
    assert_eq!(model.regional_format, RegionalFormat::SameAsLanguage);
    // Picked in the list.
    let opened = open_and_pick(
        &model,
        "11/24/2026, 2:30 PM · 1,234.56",
        "canadian french",
        Some("Canadian French"),
    );
    assert_eq!(
        opened.published,
        [language::Message::RegionalFormat(RegionalFormat::Tag(
            "fr-CA".to_owned()
        ))]
    );
    for (value, wire) in [
        (
            RegionalFormat::Tag("fr-CA".to_owned()),
            serde_json::json!("fr-CA"),
        ),
        (RegionalFormat::System, serde_json::json!("system")),
        (RegionalFormat::SameAsLanguage, Value::Null),
    ] {
        let effects = act(&mut app, language::Message::RegionalFormat(value.clone()));
        let sent = writes(&effects);
        assert_eq!(sent.len(), 1, "{value:?}: {effects:?}");
        assert_eq!(sent[0].regional_format, Some(value.clone()));
        let body = serde_json::to_value(sent[0]).expect("the patch");
        assert_eq!(body, serde_json::json!({ "regional_format": wire }));
        // Shown at once.
        assert_eq!(pickers(&app).regional_format, value);
        saved(&mut app, &effects);
    }
    // The format already chosen sends nothing.
    assert!(matches!(
        settings::update(
            Message::Language(language::Message::RegionalFormat(
                RegionalFormat::SameAsLanguage
            )),
            &app
        ),
        Outcome::None
    ));
}

#[test]
fn samples_follow_the_option() {
    let mut app = app(false);
    let model = pickers(&app);
    let sample = |model: &PickersModel, value: &RegionalFormat| -> String {
        model
            .regional_options
            .iter()
            .find(|option| option.value == *value)
            .map(|option| option.sample.clone())
            .expect("listed")
    };
    let tag = |tag: &str| RegionalFormat::Tag(tag.to_owned());
    assert_eq!(model.regional_options.len(), 74);
    assert_eq!(
        model.regional_options[0].name,
        language_page::SAME_AS_LANGUAGE
    );
    assert_eq!(model.regional_options[1].name, language_page::SYSTEM_FORMAT);
    assert_eq!(
        sample(&model, &RegionalFormat::SameAsLanguage),
        "11/24/2026, 2:30 PM · 1,234.56"
    );
    assert_eq!(
        sample(&model, &tag("en-US")),
        "11/24/2026, 2:30 PM · 1,234.56"
    );
    let french = sample(&model, &tag("fr-FR"));
    assert!(french.starts_with("24/11/2026"), "{french}");
    let german = sample(&model, &tag("de-DE"));
    assert!(german.contains("1.234,56"), "{german}");
    assert_ne!(french, german);
    // The field shows the chosen option's sample.
    let effects = act(&mut app, language::Message::RegionalFormat(tag("de-DE")));
    assert_eq!(writes(&effects).len(), 1);
    let model = pickers(&app);
    let mut harness = Harness::sized(iced::Size::new(WIDTH, 2000.0));
    let mut frame = harness.frame(view(&model));
    let texts = harness.texts(&mut frame);
    assert!(has(&texts, &german), "{german}: {texts:?}");
}

#[test]
fn the_font_notice_shows_for_ja_without_a_font() {
    let app = app(true);
    let options = pickers(&app)
        .interface_language
        .expect("developer mode")
        .options;
    let none = |_: &str| false;
    let all = |_: &str| true;
    for code in ["ja", "ko", "zh-CN", "zh-TW"] {
        assert!(language::font_notice(&options, code, none), "{code}");
        assert!(!language::font_notice(&options, code, all), "{code}");
    }
    // The bundled scripts never need one.
    for code in ["ar", "he", "th", "hi", "bn", "fr", "en-US"] {
        assert!(!language::font_notice(&options, code, none), "{code}");
    }
    // Drawn under the picker.
    let model = PickersModel {
        interface_language: Some(InterfaceLanguage {
            current: "ja",
            options: options.clone(),
            font_notice: true,
            missing_language_url: None,
        }),
        ..pickers(&app)
    };
    let mut harness = Harness::sized(iced::Size::new(WIDTH, 2000.0));
    let mut frame = harness.frame(view(&model));
    let texts = harness.texts(&mut frame);
    assert!(has(&texts, language::INSTALL_A_FONT), "{texts:?}");
    assert!(has(&texts, "Japanese"), "{texts:?}");
    let model = PickersModel {
        interface_language: Some(InterfaceLanguage {
            current: "ja",
            options,
            font_notice: false,
            missing_language_url: None,
        }),
        ..pickers(&app)
    };
    let mut frame = harness.frame(view(&model));
    assert!(!has(&harness.texts(&mut frame), language::INSTALL_A_FONT));
}

#[test]
fn existing_time_and_date_sections_are_unchanged() {
    for developer in [false, true] {
        let app = app(developer);
        let panels = settings::model(&app).panels;
        assert_eq!(
            panels,
            [
                Panel::LanguagePickers(Box::new(language::pickers(&app))),
                Panel::Language(Box::new(language::model(&app))),
                // Spellcheck: i18n plan Task 34.
                Panel::Spellcheck(Box::new(
                    flaxative_ui::screens::settings::spellcheck::model(&app)
                )),
            ]
        );
        let texts = screen_texts(&app);
        let from = texts
            .iter()
            .position(|text| text == language::TIME_FORMAT)
            .expect("Time format");
        assert_eq!(
            texts[from..from + 9],
            [
                "Time format",
                "Regional format: 2:30 PM",
                "2:30 PM",
                "14:30",
                "Date format",
                "Regional format: 11/24/2026, 2:30 PM",
                "2026-11-24 14:30",
                "24/11/2026 2:30 PM",
                "11/24/2026 2:30 PM",
            ]
        );
    }
}
