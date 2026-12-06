//! "Sign in with your browser" on the login screen (#1534), drawn and clicked through iced's
//! widget protocol with the software renderer (no window, no GPU): the button under the form
//! starts it, the waiting card shows the code and where to type it, "Open browser again",
//! "Try again" once the client stopped checking, and "Cancel".

use flaxative_core::browser_signin::{BrowserAction, MAX_POLL_FAILURES, POLL_EVERY};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, UserAction,
};
use flaxative_ui::screens::login::{self, Form, Message};
use fluxer_proto::WellKnown;
use iced::{Point, Rectangle, mouse};
use url::Url;

mod headless;
use headless::Harness;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const INITIATE: &str = include_str!("../../../fixtures/rest/handoff_initiate.json");
const LOGIN_PASSKEY: &str = include_str!("../../../fixtures/rest/login_mfa_passkey.json");

fn today() -> time::Date {
    time::Date::from_calendar_date(2026, time::Month::December, 2).expect("a date")
}

fn app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("a URL"),
    ))
}

fn well_known() -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "wss://fluxer.example")
        .replace("https://fluxer.forked.io", "https://fluxer.example");
    serde_json::from_str(&text).expect("well_known")
}

fn apply_all(app: &mut App, actions: Vec<UserAction>) -> Vec<Effect> {
    let mut effects = Vec::new();
    for action in actions {
        effects.extend(app.apply(CoreEvent::User(action)));
    }
    effects
}

/// The store waiting for the browser, the browser sent.
fn waiting() -> App {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::BrowserSignIn(
        BrowserAction::Start { login: None },
    )));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    app.apply(CoreEvent::Api(ApiResult::BrowserSignInStarted {
        serial: 1,
        answer: serde_json::from_str(INITIATE).expect("initiate"),
    }));
    assert!(matches!(app.session.auth, Auth::Browser));
    app
}

/// The bounds of the text `label` in the frame of `app`'s login screen.
fn find(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, Message>,
    label: &str,
) -> Option<Rectangle> {
    harness
        .placed(frame)
        .into_iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| bounds)
}

/// The login screen at the screenshots' size, 1280x720.
fn harness() -> Harness {
    Harness::sized(iced::Size::new(1280.0, 720.0))
}

fn click_label(app: &App, form: &Form, label: &str) -> Vec<Message> {
    let mut harness = harness();
    let model = login::model(app);
    let registration = login::register::model(app, today());
    let mut frame = harness.frame(login::view(&model, &registration, form));
    let bounds = find(&mut harness, &mut frame, label)
        .unwrap_or_else(|| panic!("no {label:?} in {:?}", harness.texts(&mut frame)));
    // Inside the window: a person can reach it.
    assert!(
        bounds.y >= 0.0 && bounds.y + bounds.height <= 720.0,
        "{label:?} outside the window: {bounds:?}"
    );
    let center = Point::new(
        bounds.x + bounds.width / 2.0,
        bounds.y + bounds.height / 2.0,
    );
    harness.click(&mut frame, center, mouse::Button::Left)
}

fn texts(app: &App) -> Vec<String> {
    let mut harness = harness();
    let model = login::model(app);
    let registration = login::register::model(app, today());
    let form = Form::default();
    let mut frame = harness.frame(login::view(&model, &registration, &form));
    harness.texts(&mut frame)
}

#[test]
fn the_button_under_the_form_starts_the_browser_sign_in() {
    let app = app();
    let form = Form::default();
    let messages = click_label(&app, &form, login::SIGN_IN_WITH_BROWSER);
    assert_eq!(messages, vec![Message::SignInWithBrowser]);
}

#[test]
fn the_form_scrolls_in_the_lowest_window_rather_than_losing_the_button() {
    // The 480 px minimum window, with the longest error under the form.
    let mut app = app();
    app.session.auth = Auth::LoggedOut {
        error: Some(flaxative_core::AuthError::SecondFactorUnsupported {
            methods: vec!["webauthn".to_owned()],
        }),
    };
    let mut harness = Harness::sized(iced::Size::new(480.0, 480.0));
    let model = login::model(&app);
    let registration = login::register::model(&app, today());
    let form = Form::default();
    let mut frame = harness.frame(login::view(&model, &registration, &form));
    let title = find(&mut harness, &mut frame, "Welcome back").expect("the title");
    // Laid out from the top of the scrolled area, not pushed above the window.
    assert!(title.y >= 0.0, "{title:?}");
    // The button is laid out below the window, where the scrollable reaches it (it was
    // cut off when the card was centred in a container).
    let button = find(&mut harness, &mut frame, login::SIGN_IN_WITH_BROWSER).expect("the button");
    assert!(button.y > title.y, "{button:?}");
    let scrolls = harness.event(
        &mut frame,
        Point::new(240.0, 240.0),
        &iced::Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -200.0 },
        }),
    );
    assert!(
        scrolls.is_empty(),
        "scrolling publishes nothing: {scrolls:?}"
    );
}

#[test]
fn the_button_does_nothing_while_a_login_is_on_its_way() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: secrecy::SecretString::from("demo"),
    }));
    assert!(login::model(&app).busy);
    let messages = click_label(&app, &Form::default(), login::SIGN_IN_WITH_BROWSER);
    assert!(messages.is_empty(), "{messages:?}");
}

#[test]
fn a_passkey_account_is_told_to_use_the_button() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "ada".to_owned(),
        password: secrecy::SecretString::from("pw"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_PASSKEY).expect("passkey"),
    )));
    let shown = texts(&app);
    assert!(
        shown
            .iter()
            .any(|text| text == login::SECOND_FACTOR_PASSKEY),
        "{shown:?}"
    );
    assert!(shown.iter().any(|text| text == login::SIGN_IN_WITH_BROWSER));
    assert!(!shown.iter().any(|text| text.contains("not supported yet")));
    // The button still answers.
    let messages = click_label(&app, &Form::default(), login::SIGN_IN_WITH_BROWSER);
    assert_eq!(messages, vec![Message::SignInWithBrowser]);
}

#[test]
fn the_waiting_card_shows_the_code_and_where_to_type_it() {
    let app = waiting();
    let shown = texts(&app);
    assert!(
        shown.iter().any(|text| text == login::CONTINUE_IN_BROWSER),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "ABCDEF-GHJKMN"),
        "{shown:?}"
    );
    assert!(
        shown
            .iter()
            .any(|text| text == "fluxer.example/login?handoff=1"),
        "{shown:?}"
    );
    assert!(shown.iter().any(|text| text == login::NO_BROWSER_OPENED));
    assert!(shown.iter().any(|text| text == "Waiting for your browser…"));
    // The card names the web app the browser opens.
    assert!(
        shown
            .iter()
            .any(|text| text.starts_with("Sign in at fluxer.example in your browser")),
        "{shown:?}"
    );
    assert!(shown.iter().any(|text| text == login::OPEN_BROWSER_AGAIN));
    // No password field while waiting.
    assert!(!shown.iter().any(|text| text == "Password"));
}

#[test]
fn the_waiting_cards_buttons_say_what_they_do() {
    let mut app = waiting();
    let form = Form::default();
    assert_eq!(
        click_label(&app, &form, login::OPEN_BROWSER_AGAIN),
        vec![Message::OpenBrowserAgain]
    );
    assert_eq!(
        click_label(&app, &form, login::CANCEL),
        vec![Message::CancelBrowser]
    );
    // Each message becomes its action, and the store does what it says.
    let mut form = Form::default();
    let actions = login::update(&mut form, Message::OpenBrowserAgain, &app, today());
    let effects = apply_all(&mut app, actions);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(_)))
    );
    let actions = login::update(&mut form, Message::CancelBrowser, &app, today());
    let effects = apply_all(&mut app, actions);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api {
            req: ApiRequest::CancelBrowserSignIn { .. },
            ..
        }
    )));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(
        texts(&app)
            .iter()
            .any(|text| text == login::SIGN_IN_WITH_BROWSER)
    );
}

#[test]
fn try_again_shows_once_the_client_stopped_checking() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::BrowserSignIn(
        BrowserAction::Start { login: None },
    )));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let mut effects = app.apply(CoreEvent::Api(ApiResult::BrowserSignInStarted {
        serial: 1,
        answer: serde_json::from_str(INITIATE).expect("initiate"),
    }));
    for _ in 0..MAX_POLL_FAILURES {
        let timer = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Schedule { id, after } if *after == POLL_EVERY => Some(*id),
                _ => None,
            })
            .expect("the next poll's timer");
        let polled = app.apply(CoreEvent::Timer(timer));
        let id = polled
            .iter()
            .find_map(|effect| match effect {
                Effect::Api {
                    id,
                    req: ApiRequest::PollBrowserSignIn { .. },
                } => Some(*id),
                _ => None,
            })
            .expect("a poll");
        effects = app.apply(CoreEvent::EffectFailed {
            id,
            error: CoreError::Network("offline".to_owned()),
        });
    }
    let shown = texts(&app);
    assert!(
        shown.iter().any(|text| text == login::TRY_AGAIN),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|text| text.contains("offline")),
        "{shown:?}"
    );
    assert!(!shown.iter().any(|text| text == "Waiting for your browser…"));
    assert_eq!(
        click_label(&app, &Form::default(), login::TRY_AGAIN),
        vec![Message::RetryBrowser]
    );
}

/// Every text of the screen of `app` with its bounds, at 1280x720.
fn placed(app: &App) -> Vec<(String, Rectangle)> {
    let mut harness = harness();
    let model = login::model(app);
    let registration = login::register::model(app, today());
    let form = Form::default();
    let mut frame = harness.frame(login::view(&model, &registration, &form));
    harness.placed(&mut frame)
}

/// The card is 420 px wide, centred in 1280: [430, 850].
fn inside_the_card(texts: &[(String, Rectangle)]) {
    for (text, bounds) in texts {
        assert!(
            bounds.x >= 430.0 - 0.5 && bounds.x + bounds.width <= 850.0 + 0.5,
            "{:?}… overflows the card: {bounds:?}",
            text.chars().take(40).collect::<String>()
        );
        assert!(
            text.chars().count() <= 400,
            "unbounded text: {} chars",
            text.chars().count()
        );
    }
}

#[test]
fn server_texts_are_bounded_and_wrapped_on_the_card() {
    let word = "x".repeat(3000);
    // A web app with a very long host and path, and a stalled reason with one long word.
    let long_host = format!("{}.example", "w".repeat(60));
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "wss://fluxer.example")
        .replace("https://fluxer.forked.io", "https://fluxer.example");
    let mut doc: serde_json::Value = serde_json::from_str(&text).expect("well_known");
    doc["endpoints"]["webapp"] = format!("https://{long_host}/{word}").into();
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::BrowserSignIn(
        BrowserAction::Start { login: None },
    )));
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(doc).expect("a discovery document"),
    )));
    // The web app is on another origin: its own discovery names this instance.
    let origin = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::ConfirmWebApp { origin },
                ..
            } => Some(origin.clone()),
            _ => None,
        })
        .expect("the web app's confirmation");
    app.apply(CoreEvent::Api(ApiResult::WebAppConfirmed {
        origin,
        api: "https://fluxer.example/api".to_owned(),
    }));
    let mut effects = app.apply(CoreEvent::Api(ApiResult::BrowserSignInStarted {
        serial: 1,
        answer: serde_json::from_str(INITIATE).expect("initiate"),
    }));
    inside_the_card(&placed(&app));
    for _ in 0..MAX_POLL_FAILURES {
        let timer = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Schedule { id, after } if *after == POLL_EVERY => Some(*id),
                _ => None,
            })
            .expect("the next poll's timer");
        let polled = app.apply(CoreEvent::Timer(timer));
        let id = polled
            .iter()
            .find_map(|effect| match effect {
                Effect::Api {
                    id,
                    req: ApiRequest::PollBrowserSignIn { .. },
                } => Some(*id),
                _ => None,
            })
            .expect("a poll");
        effects = app.apply(CoreEvent::EffectFailed {
            id,
            error: CoreError::Network(word.clone()),
        });
    }
    assert!(app.session.browser.stalled.is_some());
    inside_the_card(&placed(&app));

    // A refusal's message under the credentials.
    let mut app = self::app();
    app.session.auth = Auth::LoggedOut {
        error: Some(flaxative_core::AuthError::Browser(
            flaxative_core::browser_signin::BrowserFailure::Refused(word.clone()),
        )),
    };
    inside_the_card(&placed(&app));
}

#[test]
fn the_card_warns_to_approve_only_on_the_web_apps_host() {
    let app = waiting();
    let shown = texts(&app);
    let warning = "Approve only on fluxer.example. If the page is on another address, cancel.";
    assert!(shown.iter().any(|text| text == warning), "{shown:?}");
    // At the 480 px minimum the whole card still fits, the warning on at most two lines.
    let mut harness = Harness::sized(iced::Size::new(480.0, 480.0));
    let model = login::model(&app);
    let registration = login::register::model(&app, today());
    let form = Form::default();
    let mut frame = harness.frame(login::view(&model, &registration, &form));
    let placed = harness.placed(&mut frame);
    for (text, bounds) in &placed {
        assert!(
            bounds.y >= 0.0 && bounds.y + bounds.height <= 480.0,
            "{text:?} outside the window: {bounds:?}"
        );
    }
    let (_, bounds) = placed
        .iter()
        .find(|(text, _)| text == warning)
        .expect("the warning");
    assert!(bounds.height <= 40.0 + 0.5, "{bounds:?}");
}
