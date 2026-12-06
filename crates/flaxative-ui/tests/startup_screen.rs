//! The start-up screen (#1320): with a saved login the window never shows the login form
//! while the login is checked and the client connects; it shows the original's splash
//! (`SplashScreen.tsx`) until the live `READY`. The login form comes only without a saved
//! login or when the saved one is refused, with its message.

use std::time::Duration;

use flaxative_core::{
    ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, GatewayState,
    LocalSettings, PersistResult, UserAction,
};
use flaxative_ui::screens::startup;
use flaxative_ui::{Local, UiMessage, view};
use fluxer_proto::{GatewayEvent, ReadyPayload, UserPrivate};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;

mod common;
mod headless;
use common::{READY, WELL_KNOWN};
use headless::Harness;

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("READY payload")
}

fn me() -> UserPrivate {
    ready().user
}

/// The store after the startup load, with a saved login or without; the effects it asked for.
fn started(token: bool) -> (App, Vec<Effect>) {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    let effects = app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: token.then(|| SecretString::from(TOKEN)),
        settings: LocalSettings::new(uuid::Uuid::nil(), "status-token".to_owned()),
        cached_ready: None,
    }));
    (app, effects)
}

fn api_id(effects: &[Effect]) -> EffectId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("a request")
}

/// The texts the window shows for `app`.
fn texts(app: &App) -> Vec<String> {
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(view(app, &local));
    harness.texts(&mut frame)
}

fn shows_login_form(texts: &[String]) -> bool {
    texts.iter().any(|text| text == "Welcome back")
}

fn shows_startup(texts: &[String]) -> bool {
    texts.iter().any(|text| text == startup::QUOTES[0].text)
}

#[test]
fn a_saved_login_shows_the_startup_screen_until_ready() {
    let (mut app, effects) = started(true);
    let check = |app: &App, step: &str| {
        let texts = texts(app);
        assert!(startup::shown(app), "{step}");
        assert!(shows_startup(&texts), "{step}: {texts:?}");
        assert!(!shows_login_form(&texts), "{step}: {texts:?}");
        assert!(
            !texts.iter().any(|text| text == startup::CONNECTION_ISSUES),
            "{step}: {texts:?}"
        );
    };
    assert_eq!(effects.len(), 1, "the check of the token: {effects:?}");
    check(&app, "discovering");
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    check(&app, "asking who the token belongs to");
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me()))));
    check(&app, "logged in, connecting");
    app.apply(CoreEvent::GatewayState(GatewayState::Identifying));
    check(&app, "identifying");

    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    assert!(!startup::shown(&app));
    let texts = texts(&app);
    assert!(!shows_startup(&texts), "{texts:?}");
    assert!(!shows_login_form(&texts), "{texts:?}");
}

#[test]
fn without_a_saved_login_the_login_form_shows() {
    let (app, effects) = started(false);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(!startup::shown(&app));
    let texts = texts(&app);
    assert!(shows_login_form(&texts), "{texts:?}");
    assert!(!shows_startup(&texts), "{texts:?}");
}

#[test]
fn a_refused_saved_login_shows_the_login_form_with_its_message() {
    let (mut app, _) = started(true);
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::EffectFailed {
        id: api_id(&effects),
        error: CoreError::Unauthorized,
    });
    assert!(!startup::shown(&app));
    let texts = texts(&app);
    assert!(shows_login_form(&texts), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|text| text == "Your session has expired. Log in again."),
        "{texts:?}"
    );
}

#[test]
fn a_token_refused_by_the_gateway_shows_the_login_form() {
    let (mut app, _) = started(true);
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me()))));
    assert!(startup::shown(&app));
    app.apply(CoreEvent::GatewayState(GatewayState::AuthFailed));
    assert!(!startup::shown(&app));
    let texts = texts(&app);
    assert!(shows_login_form(&texts), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|text| text == "Your session has expired. Log in again."),
        "{texts:?}"
    );
}

#[test]
fn an_unreachable_instance_keeps_the_startup_screen_with_a_way_out() {
    let (mut app, effects) = started(true);
    app.apply(CoreEvent::EffectFailed {
        id: api_id(&effects),
        error: CoreError::Network("connection refused".to_owned()),
    });
    assert!(startup::shown(&app));
    let model = startup::model(&app, 0, Duration::ZERO);
    assert!(model.connection_issues);
    let shown = texts(&app);
    assert!(shows_startup(&shown), "{shown:?}");
    assert!(!shows_login_form(&shown), "{shown:?}");
    for label in [startup::CONNECTION_ISSUES, startup::LOG_OUT] {
        assert!(shown.iter().any(|text| text == label), "{label}: {shown:?}");
    }

    // "Log out" is a click away and tells the store to log out.
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(view(&app, &local));
    let at = harness
        .placed_texts(&mut frame)
        .into_iter()
        .find(|(text, _)| text == startup::LOG_OUT)
        .expect("the Log out link")
        .1
        .center();
    let clicked = harness.click(&mut frame, at, iced::mouse::Button::Left);
    assert!(
        matches!(clicked[..], [UiMessage::Startup(startup::Message::LogOut)]),
        "{clicked:?}"
    );
    drop(frame);
    assert!(matches!(
        startup::update(startup::Message::LogOut)[..],
        [UserAction::Logout]
    ));
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(!startup::shown(&app));
    assert!(shows_login_form(&texts(&app)));
}

#[test]
fn a_gateway_that_reconnects_before_ready_shows_connection_issues() {
    let (mut app, _) = started(true);
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me()))));
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    assert!(startup::shown(&app));
    assert!(startup::model(&app, 0, Duration::ZERO).connection_issues);
    // Trying again before the original's 10 s: the row goes until the timer is up.
    app.apply(CoreEvent::GatewayState(GatewayState::Connecting));
    assert!(!startup::model(&app, 0, Duration::ZERO).connection_issues);
    assert!(startup::model(&app, 0, startup::PROBLEMS_DELAY).connection_issues);
}

/// The original shows its connection-issues links once the splash has been up for 10 s
/// (`SplashScreen.tsx` `PROBLEMS_DELAY`), whatever the connection is doing: a stall in any
/// state (a `READY` the client cannot read leaves the gateway identifying, a host that does
/// not answer leaves it connecting) still has a way out.
#[test]
fn after_ten_seconds_any_stall_shows_connection_issues() {
    let (mut app, _) = started(true);
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me()))));
    for state in [GatewayState::Connecting, GatewayState::Identifying] {
        app.apply(CoreEvent::GatewayState(state.clone()));
        assert!(startup::shown(&app), "{state:?}");
        let before = startup::PROBLEMS_DELAY - Duration::from_millis(1);
        assert!(
            !startup::model(&app, 0, before).connection_issues,
            "{state:?}"
        );
        assert!(
            startup::model(&app, 0, startup::PROBLEMS_DELAY).connection_issues,
            "{state:?}"
        );
        let local = Local {
            startup_waited: startup::PROBLEMS_DELAY,
            ..Local::default()
        };
        let mut harness = Harness::new();
        let mut frame = harness.frame(view(&app, &local));
        let shown = harness.texts(&mut frame);
        for label in [startup::CONNECTION_ISSUES, startup::LOG_OUT] {
            assert!(shown.iter().any(|text| text == label), "{label}: {shown:?}");
        }
    }
    // The token check counts too: discovering for 10 s shows the way out.
    let (app, _) = started(true);
    assert!(startup::model(&app, 0, startup::PROBLEMS_DELAY).connection_issues);
}

#[test]
fn the_pulse_grows_and_fades_like_the_original() {
    let (scale, opacity) = startup::pulse(Duration::ZERO, false);
    assert!((scale - 1.0).abs() < 1e-4 && (opacity - 0.75).abs() < 1e-4);
    // From 75 % of the 1.5 s period on, the disc has grown to twice the icon and is gone.
    let (scale, opacity) = startup::pulse(Duration::from_millis(1200), false);
    assert!((scale - 2.0).abs() < 1e-3 && opacity.abs() < 1e-3);
    // Ease-out: well past half way at half the time.
    let (scale, _) = startup::pulse(Duration::from_millis(562), false);
    assert!(scale > 1.6, "{scale}");
    // Less motion: still.
    assert_eq!(
        startup::pulse(Duration::from_millis(562), true),
        (1.0, 0.75)
    );
    // Every quote of the original, the last counting them.
    assert_eq!(startup::QUOTES.len(), 40);
    assert!(startup::QUOTES[39].text.contains("1 in 40"));
    assert_eq!(startup::pick(41), startup::QUOTES[1]);
}
