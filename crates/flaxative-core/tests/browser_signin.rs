//! "Sign in with your browser" (#1534), driven only through `App::apply` and `Client::apply`:
//! the hand-off started (after discovery when needed), the browser sent to the instance's own
//! web app, the poll, the session taken as after a login, and every way it ends otherwise:
//! declined, expired (the server's word and the client's own clock), withdrawn, refused, an
//! instance without it, answers that cannot be used, late, replayed or for another code, a
//! link from outside, and another account or instance.

use std::time::Duration;

use flaxative_core::browser_signin::{
    BrowserAction, BrowserFailure, LIFETIME, MAX_POLL_FAILURES, POLL_EVERY,
};
use flaxative_core::shell::{InstanceMessage, ShellEvent};
use flaxative_core::{
    AccountKey, AccountsStored, ApiRequest, ApiResult, App, Auth, AuthError, Client, ClientAction,
    ClientEvent, ClientLoad, CoreConfig, CoreError, CoreEvent, Effect, EffectId, LocalSettings,
    MachineSettings, PersistOp, TimerId, UserAction,
};
use fluxer_proto::{HandoffInitiateResponse, HandoffStatusResponse, LoginResponse, WellKnown};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_PASSKEY: &str = include_str!("../../../fixtures/rest/login_mfa_passkey.json");
const RECOVER_MFA: &str = include_str!("../../../fixtures/rest/recover_mfa.json");
const INITIATE: &str = include_str!("../../../fixtures/rest/handoff_initiate.json");
const COMPLETED: &str = include_str!("../../../fixtures/rest/handoff_status_completed.json");
const SECRET: &str = "FIXTUREpollSECRETfixturePOLLsecretFIXTUREpo";
const SESSION: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const CODE: &str = "ABCDEFGHJKMN";

type Out = Vec<(Option<AccountKey>, Effect)>;

/// An `https` instance whose web app is `https://chat.example/app` and API
/// `https://chat.example/api` (one origin, as the devserver's and most self-hosted ones):
/// nothing here names a real instance.
fn instance() -> Url {
    Url::parse("https://chat.example/").expect("instance URL")
}

fn well_known_with(webapp: &str, api: &str, username: bool) -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "wss://chat.example")
        .replace("https://fluxer.forked.io", "https://chat.example");
    let mut value: Value = serde_json::from_str(&text).expect("well_known");
    value["endpoints"]["webapp"] = webapp.into();
    value["endpoints"]["api"] = api.into();
    if username {
        value["features"]["account_identity"] = "username".into();
    }
    serde_json::from_value(value).expect("a discovery document")
}

fn well_known() -> WellKnown {
    well_known_with(
        "https://chat.example/app/",
        "https://chat.example/api",
        false,
    )
}

fn new_app() -> App {
    App::new(CoreConfig::new(instance()))
}

fn browser(action: BrowserAction) -> CoreEvent {
    CoreEvent::User(UserAction::BrowserSignIn(action))
}

fn start(login: Option<&str>) -> CoreEvent {
    browser(BrowserAction::Start {
        login: login.map(str::to_owned),
    })
}

fn initiate() -> HandoffInitiateResponse {
    serde_json::from_str(INITIATE).expect("initiate fixture")
}

/// The answer of a store's first start (serial 1).
fn started(answer: HandoffInitiateResponse) -> CoreEvent {
    started_as(1, answer)
}

fn started_as(serial: u64, answer: HandoffInitiateResponse) -> CoreEvent {
    CoreEvent::Api(ApiResult::BrowserSignInStarted { serial, answer })
}

/// The serial of the start in `effects`.
fn start_serial(effects: &[Effect]) -> u64 {
    apis(effects)
        .iter()
        .find_map(|(_, req)| match req {
            ApiRequest::StartBrowserSignIn { serial } => Some(*serial),
            _ => None,
        })
        .expect("a start")
}

fn status(code: &str, answer: Value) -> CoreEvent {
    CoreEvent::Api(ApiResult::BrowserSignInStatus {
        code: code.to_owned(),
        answer: Box::new(serde_json::from_value::<HandoffStatusResponse>(answer).expect("status")),
    })
}

fn completed() -> Value {
    serde_json::from_str(COMPLETED).expect("completed fixture")
}

fn apis(effects: &[Effect]) -> Vec<(EffectId, &ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req)),
            _ => None,
        })
        .collect()
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn opened(effects: &[Effect]) -> Vec<Url> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::OpenUrl(url) => Some(url.clone()),
            _ => None,
        })
        .collect()
}

fn saves_token(effects: &[Effect]) -> bool {
    effects.iter().any(|effect| {
        matches!(effect, Effect::Persist(PersistOp::SaveToken(token)) if token.expose_secret() == SESSION)
    })
}

fn error_of(app: &App) -> Option<&AuthError> {
    match &app.session.auth {
        Auth::LoggedOut { error } => error.as_ref(),
        _ => None,
    }
}

/// A store that knows its instance, waiting for the initiate answer.
struct Started {
    app: App,
    start_id: EffectId,
}

fn starting(login: Option<&str>, doc: WellKnown) -> Started {
    let mut app = new_app();
    let effects = app.apply(start(login));
    assert!(matches!(apis(&effects)[..], [(_, ApiRequest::Discover)]));
    assert!(matches!(app.session.auth, Auth::Discovering));
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(doc)));
    let [(start_id, ApiRequest::StartBrowserSignIn { serial: 1 })] = apis(&effects)[..] else {
        panic!("expected the hand-off's start, got {effects:?}");
    };
    assert!(matches!(app.session.auth, Auth::Browser));
    assert!(!app.session.browser.is_waiting());
    Started { app, start_id }
}

/// A store waiting for the browser: the answer taken, the browser sent, the first poll's
/// timer and the deadline set.
struct Waiting {
    app: App,
    poll_timer: TimerId,
    deadline: TimerId,
    url: Url,
}

fn waiting_with(login: Option<&str>, doc: WellKnown) -> Waiting {
    let Started { mut app, .. } = starting(login, doc);
    let effects = app.apply(started(initiate()));
    let urls = opened(&effects);
    assert_eq!(urls.len(), 1, "{effects:?}");
    let timers = timers(&effects);
    let deadline = timers
        .iter()
        .find(|(_, after)| *after == LIFETIME)
        .expect("the deadline")
        .0;
    let poll_timer = timers
        .iter()
        .find(|(_, after)| *after == POLL_EVERY)
        .expect("the first poll")
        .0;
    assert!(
        apis(&effects).is_empty(),
        "nothing is sent before the first poll"
    );
    assert!(app.session.browser.is_waiting());
    Waiting {
        app,
        poll_timer,
        deadline,
        url: urls[0].clone(),
    }
}

fn waiting() -> Waiting {
    waiting_with(None, well_known())
}

/// The poll timer fires: one poll, with the code and the secret.
fn poll(app: &mut App, timer: TimerId) -> EffectId {
    let effects = app.apply(CoreEvent::Timer(timer));
    match apis(&effects)[..] {
        [(id, ApiRequest::PollBrowserSignIn { code, poll_secret })] => {
            assert_eq!(code, CODE);
            assert_eq!(poll_secret.expose_secret(), SECRET);
            id
        }
        _ => panic!("expected one poll, got {effects:?}"),
    }
}

fn next_poll_timer(effects: &[Effect]) -> TimerId {
    timers(effects)
        .into_iter()
        .find(|(_, after)| *after >= POLL_EVERY && *after < LIFETIME)
        .expect("the next poll's timer")
        .0
}

fn cancels(effects: &[Effect]) -> bool {
    apis(effects).iter().any(|(_, req)| {
        matches!(req, ApiRequest::CancelBrowserSignIn { code, poll_secret }
            if code == CODE && poll_secret.expose_secret() == SECRET)
    })
}

// --- The flow ---------------------------------------------------------------------------------

#[test]
fn the_browser_is_sent_to_the_instances_own_web_app_with_the_code_and_the_api() {
    let Waiting { app, url, .. } = waiting_with(Some(" ada@example.org "), well_known());
    assert_eq!(url.origin().ascii_serialization(), "https://chat.example");
    assert_eq!(url.path(), "/app/login");
    let query: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    assert_eq!(
        query,
        vec![
            ("handoff".to_owned(), "1".to_owned()),
            ("code".to_owned(), "ABCDEF-GHJKMN".to_owned()),
            // The origin the hand-off's requests go to: the instance's.
            ("api".to_owned(), "https://chat.example".to_owned()),
            ("email".to_owned(), "ada@example.org".to_owned()),
        ]
    );
    // The secret never goes to the browser.
    assert!(!url.as_str().contains(SECRET));
    assert_eq!(app.session.browser.code.as_deref(), Some("ABCDEF-GHJKMN"));
    assert_eq!(
        app.session.browser.web_address.as_deref(),
        Some("chat.example/app/login?handoff=1")
    );
}

#[test]
fn a_username_instance_prefills_the_login_field() {
    let doc = well_known_with("https://chat.example", "https://chat.example/api", true);
    let Waiting { url, .. } = waiting_with(Some("ada"), doc);
    assert!(
        url.query_pairs()
            .any(|(key, value)| key == "login" && value == "ada")
    );
    assert!(!url.query_pairs().any(|(key, _)| key == "email"));
}

#[test]
fn a_known_instance_starts_at_once() {
    // Discovery learnt once (a hand-off started and cancelled), the next start sends at once.
    let Started { mut app, .. } = starting(None, well_known());
    app.apply(browser(BrowserAction::Cancel));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    let effects = app.apply(start(None));
    assert!(matches!(
        apis(&effects)[..],
        [(_, ApiRequest::StartBrowserSignIn { .. })]
    ));
}

#[test]
fn a_completed_answer_signs_in_as_a_login_does() {
    let Waiting {
        mut app,
        poll_timer,
        ..
    } = waiting();
    let effects = app.apply(CoreEvent::Timer(poll_timer));
    assert_eq!(apis(&effects).len(), 1);
    let effects = app.apply(status(CODE, json!({"status": "pending"})));
    let next = next_poll_timer(&effects);
    poll(&mut app, next);
    let effects = app.apply(status("ABCDEF-GHJKMN", completed()));
    assert!(saves_token(&effects), "{effects:?}");
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ConnectGateway { .. }))
    );
    let Auth::LoggedIn { token, user, .. } = &app.session.auth else {
        panic!("not signed in: {:?}", app.session.auth);
    };
    assert_eq!(token.expose_secret(), SESSION);
    assert_eq!(user.username, "charles");
    assert!(!app.session.browser.is_waiting());
}

#[test]
fn a_replayed_or_late_answer_changes_nothing() {
    let Waiting {
        mut app,
        poll_timer,
        deadline,
        ..
    } = waiting();
    poll(&mut app, poll_timer);
    app.apply(status(CODE, completed()));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    // The same answer again, a later "expired", and the old timers.
    for event in [
        status(CODE, completed()),
        status(CODE, json!({"status": "expired"})),
        CoreEvent::Timer(poll_timer),
        CoreEvent::Timer(deadline),
    ] {
        let effects = app.apply(event);
        assert!(!saves_token(&effects));
        assert!(apis(&effects).is_empty(), "{effects:?}");
        assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    }
}

#[test]
fn an_answer_nobody_asked_for_is_dropped() {
    // Unsolicited: no hand-off at all.
    let mut app = new_app();
    let effects = app.apply(status(CODE, completed()));
    assert!(!saves_token(&effects));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    let effects = app.apply(started(initiate()));
    assert!(opened(&effects).is_empty());
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));

    // Waiting, but no poll on its way: an answer cannot be for us.
    let Waiting {
        mut app,
        poll_timer,
        ..
    } = waiting();
    let effects = app.apply(status(CODE, completed()));
    assert!(!saves_token(&effects));
    assert!(matches!(app.session.auth, Auth::Browser));

    // A poll on its way, but the answer names another code.
    poll(&mut app, poll_timer);
    for other in ["ZZZZZZ-ZZZZZZ", "not a code", ""] {
        let effects = app.apply(status(other, completed()));
        assert!(!saves_token(&effects));
        assert!(matches!(app.session.auth, Auth::Browser));
    }
    // A second start answer while waiting does not move the browser elsewhere.
    let mut other = initiate();
    other.code = "ZZZZZZ-ZZZZZZ".to_owned();
    let effects = app.apply(started(other));
    assert!(opened(&effects).is_empty());
    assert_eq!(app.session.browser.code.as_deref(), Some("ABCDEF-GHJKMN"));
}

#[test]
fn an_unsound_completed_answer_signs_nobody_in() {
    for broken in [
        json!({"status": "completed"}),
        json!({"status": "completed", "token": ""}),
        json!({"status": "completed", "token": "has space"}),
        json!({"status": "completed", "token": "x".repeat(5000), "user": completed()["user"]}),
        json!({"status": "completed", "token": SESSION}),
        json!({"status": "completed", "token": SESSION, "user_id": "1",
               "user": completed()["user"]}),
    ] {
        let Waiting {
            mut app,
            poll_timer,
            ..
        } = waiting();
        poll(&mut app, poll_timer);
        let effects = app.apply(status(CODE, broken.clone()));
        assert!(!saves_token(&effects), "{broken}");
        assert_eq!(
            error_of(&app),
            Some(&AuthError::Browser(BrowserFailure::BadAnswer)),
            "{broken}"
        );
    }
}

// --- How it ends otherwise -------------------------------------------------------------------

#[test]
fn declined_and_expired_end_with_their_reason() {
    for (answer, failure) in [
        ("denied", BrowserFailure::Denied),
        ("expired", BrowserFailure::Expired),
    ] {
        let Waiting {
            mut app,
            poll_timer,
            ..
        } = waiting();
        poll(&mut app, poll_timer);
        app.apply(status(CODE, json!({"status": answer})));
        assert_eq!(error_of(&app), Some(&AuthError::Browser(failure)));
        assert!(!app.session.browser.is_waiting());
    }
}

#[test]
fn an_unknown_status_keeps_waiting() {
    let Waiting {
        mut app,
        poll_timer,
        ..
    } = waiting();
    poll(&mut app, poll_timer);
    let effects = app.apply(status(CODE, json!({"status": "something_new"})));
    next_poll_timer(&effects);
    assert!(matches!(app.session.auth, Auth::Browser));
}

#[test]
fn the_clients_own_deadline_ends_it_and_withdraws_the_code() {
    let Waiting {
        mut app, deadline, ..
    } = waiting();
    let effects = app.apply(CoreEvent::Timer(deadline));
    assert!(cancels(&effects), "{effects:?}");
    assert_eq!(
        error_of(&app),
        Some(&AuthError::Browser(BrowserFailure::Expired))
    );
}

#[test]
fn cancel_and_logout_withdraw_the_code() {
    for action in [
        browser(BrowserAction::Cancel),
        CoreEvent::User(UserAction::Logout),
    ] {
        let Waiting {
            mut app,
            poll_timer,
            ..
        } = waiting();
        let effects = app.apply(action);
        assert!(cancels(&effects), "{effects:?}");
        assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
        // The timer of the cancelled hand-off polls nothing.
        let effects = app.apply(CoreEvent::Timer(poll_timer));
        assert!(apis(&effects).is_empty());
    }
    // Cancelled while the start is on its way: nothing to withdraw yet; its late answer
    // opens no browser, and its code is withdrawn on this same instance.
    let Started { mut app, .. } = starting(None, well_known());
    let effects = app.apply(browser(BrowserAction::Cancel));
    assert!(apis(&effects).is_empty());
    let effects = app.apply(started(initiate()));
    assert!(opened(&effects).is_empty());
    assert!(cancels(&effects), "{effects:?}");
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
}

#[test]
fn a_late_start_answer_of_an_earlier_attempt_on_this_instance_is_withdrawn() {
    // Cancel, start again on the same instance: the first answer arrives late.
    let Started { mut app, .. } = starting(None, well_known());
    app.apply(browser(BrowserAction::Cancel));
    let effects = app.apply(start(None));
    let second = start_serial(&effects);
    assert_ne!(second, 1);
    let effects = app.apply(started_as(1, initiate()));
    assert!(opened(&effects).is_empty(), "the old code opens no browser");
    assert!(cancels(&effects), "the old code is withdrawn: {effects:?}");
    assert!(matches!(app.session.auth, Auth::Browser));
    assert!(!app.session.browser.is_waiting());
    // The second attempt's own answer is taken.
    let mut other = initiate();
    other.code = "ZZZZZZ-ZZZZZZ".to_owned();
    let effects = app.apply(started_as(second, other));
    assert_eq!(opened(&effects).len(), 1);
    assert_eq!(app.session.browser.code.as_deref(), Some("ZZZZZZ-ZZZZZZ"));
}

#[test]
fn a_late_start_answer_of_another_instance_is_dropped_untouched() {
    // Cancel on A, pick B, start there: A's late answer is neither opened nor withdrawn on B
    // (its secret would go to B).
    let Started { mut app, .. } = starting(None, well_known());
    app.apply(browser(BrowserAction::Cancel));
    let b = Url::parse("https://other.example/").expect("a URL");
    app.apply(CoreEvent::User(UserAction::SetInstance(b)));
    app.apply(start(None));
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known_with(
        "https://other.example",
        "https://other.example/api",
        false,
    ))));
    let second = start_serial(&effects);
    let effects = app.apply(started_as(1, initiate()));
    assert!(opened(&effects).is_empty());
    assert!(apis(&effects).is_empty(), "{effects:?}");
    assert!(matches!(app.session.auth, Auth::Browser));
    let effects = app.apply(started_as(second, initiate()));
    let url = opened(&effects)
        .pop()
        .expect("B's own answer opens the browser");
    assert_eq!(url.host_str(), Some("other.example"));
}

#[test]
fn open_again_reopens_the_same_address() {
    let Waiting { mut app, url, .. } = waiting();
    let effects = app.apply(browser(BrowserAction::OpenAgain));
    assert_eq!(opened(&effects), vec![url]);
    assert!(apis(&effects).is_empty());
}

#[test]
fn polls_failing_in_a_row_stop_until_try_again() {
    let Waiting {
        mut app,
        mut poll_timer,
        ..
    } = waiting();
    for attempt in 1..=MAX_POLL_FAILURES {
        let id = poll(&mut app, poll_timer);
        let effects = app.apply(CoreEvent::EffectFailed {
            id,
            error: CoreError::Network("connection refused".to_owned()),
        });
        if attempt < MAX_POLL_FAILURES {
            poll_timer = next_poll_timer(&effects);
            assert!(app.session.browser.stalled.is_none());
        } else {
            assert!(timers(&effects).is_empty());
        }
    }
    let stalled = app.session.browser.stalled.clone().expect("stalled");
    assert!(stalled.contains("connection refused"), "{stalled}");
    assert!(matches!(app.session.auth, Auth::Browser));
    // "Try again" polls the same code at once.
    let effects = app.apply(browser(BrowserAction::Retry));
    assert!(matches!(
        apis(&effects)[..],
        [(_, ApiRequest::PollBrowserSignIn { .. })]
    ));
    assert!(app.session.browser.stalled.is_none());
}

#[test]
fn a_rate_limited_poll_waits_as_asked() {
    let Waiting {
        mut app,
        poll_timer,
        ..
    } = waiting();
    let id = poll(&mut app, poll_timer);
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::RateLimited {
            retry_after: Duration::from_secs(7),
        },
    });
    assert!(
        timers(&effects)
            .iter()
            .any(|(_, after)| *after == Duration::from_secs(7))
    );
    assert!(matches!(app.session.auth, Auth::Browser));
}

fn http(status: u16, code: Option<&str>, message: &str) -> CoreError {
    CoreError::Http {
        status,
        code: code.map(str::to_owned),
        message: message.to_owned(),
    }
}

#[test]
fn a_refused_poll_ends_with_its_reason() {
    for (error, failure) in [
        (
            http(404, Some("NOT_FOUND"), "Not found"),
            BrowserFailure::Unavailable,
        ),
        (
            http(405, None, "Method Not Allowed"),
            BrowserFailure::Unavailable,
        ),
        (
            http(400, Some("INVALID_HANDOFF_CODE"), "Invalid code"),
            BrowserFailure::Expired,
        ),
        (
            http(400, Some("HANDOFF_CODE_EXPIRED"), "Expired"),
            BrowserFailure::Expired,
        ),
        (
            http(429, Some("HANDOFF_ATTEMPTS_EXCEEDED"), "Too many"),
            BrowserFailure::TooManyAttempts { retry_after: None },
        ),
        (
            http(403, Some("FORBIDDEN"), "No."),
            BrowserFailure::Refused("No.".to_owned()),
        ),
    ] {
        let Waiting {
            mut app,
            poll_timer,
            ..
        } = waiting();
        let id = poll(&mut app, poll_timer);
        app.apply(CoreEvent::EffectFailed { id, error });
        assert_eq!(error_of(&app), Some(&AuthError::Browser(failure)));
    }
}

#[test]
fn a_failed_start_says_why() {
    for (error, failure) in [
        (
            http(404, Some("NOT_FOUND"), "Not found"),
            BrowserFailure::Unavailable,
        ),
        (
            CoreError::Network("dns error".to_owned()),
            BrowserFailure::Network("dns error".to_owned()),
        ),
        (
            CoreError::RateLimited {
                retry_after: Duration::from_secs(30),
            },
            BrowserFailure::TooManyAttempts {
                retry_after: Some(Duration::from_secs(30)),
            },
        ),
        (
            http(500, None, "Internal Server Error"),
            BrowserFailure::Refused("Internal Server Error".to_owned()),
        ),
        (
            CoreError::Decode("expected value".to_owned()),
            BrowserFailure::BadAnswer,
        ),
    ] {
        let Started {
            mut app, start_id, ..
        } = starting(None, well_known());
        let effects = app.apply(CoreEvent::EffectFailed {
            id: start_id,
            error,
        });
        assert!(opened(&effects).is_empty());
        assert_eq!(error_of(&app), Some(&AuthError::Browser(failure)));
    }
}

#[test]
fn an_unusable_start_answer_opens_nothing() {
    let mut no_secret = initiate();
    no_secret.poll_secret = None;
    let mut odd_secret = initiate();
    odd_secret.poll_secret = Some("not/base64url".to_owned());
    let mut odd_code = initiate();
    odd_code.code = "../../users/@me".to_owned();
    let mut deep_link = initiate();
    deep_link.return_method = Some("deep_link".to_owned());
    // Only a code with a usable secret can be withdrawn.
    for (answer, failure, withdrawn) in [
        (no_secret, BrowserFailure::Outdated, false),
        (odd_secret, BrowserFailure::BadAnswer, false),
        (odd_code, BrowserFailure::BadAnswer, false),
        (deep_link, BrowserFailure::BadAnswer, true),
    ] {
        let Started { mut app, .. } = starting(None, well_known());
        let effects = app.apply(started(answer));
        assert!(opened(&effects).is_empty());
        assert_eq!(cancels(&effects), withdrawn, "{effects:?}");
        assert_eq!(apis(&effects).len(), usize::from(withdrawn));
        assert_eq!(error_of(&app), Some(&AuthError::Browser(failure)));
    }
}

#[test]
fn only_a_web_app_this_client_may_open_is_used() {
    // An `https` instance whose web app is plain `http`, not a web URL, or carries
    // credentials: refused before anything is sent.
    for webapp in [
        "http://web.example",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "fluxer://handoff",
        "https://user:pass@web.example",
        "",
    ] {
        let mut app = new_app();
        app.apply(start(None));
        let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known_with(
            webapp,
            "https://chat.example/api",
            false,
        ))));
        assert!(apis(&effects).is_empty(), "{webapp}: {effects:?}");
        assert_eq!(
            error_of(&app),
            Some(&AuthError::Browser(BrowserFailure::NoWebApp)),
            "{webapp}"
        );
    }
    // A plain `http` instance (the devserver) may use a plain `http` web app.
    let mut app = App::new(CoreConfig::new(
        Url::parse("http://127.0.0.1:4567/").expect("a URL"),
    ));
    app.apply(start(None));
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known_with(
        "http://127.0.0.1:4567",
        "http://127.0.0.1:4567/api",
        false,
    ))));
    assert!(matches!(
        apis(&effects)[..],
        [(_, ApiRequest::StartBrowserSignIn { .. })]
    ));
}

/// Discovery of `instance` naming `webapp` and `api`, after "Sign in with your browser".
fn discovered(instance: &str, webapp: &str, api: &str) -> (App, Vec<Effect>) {
    let mut app = App::new(CoreConfig::new(Url::parse(instance).expect("a URL")));
    app.apply(start(None));
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known_with(
        webapp, api, false,
    ))));
    (app, effects)
}

#[test]
fn an_api_on_another_origin_than_the_requests_is_refused() {
    // A hostile instance naming another instance's API and web app: it could hand the
    // browser a code it started on that other instance. Refused before anything is sent.
    for api in [
        "https://victim.example/api",
        "https://api.chat.example/api",
        "http://chat.example/api",
        "https://chat.example:8443/api",
        "not a url",
    ] {
        let (app, effects) = discovered("https://chat.example/", "https://victim.example", api);
        assert!(apis(&effects).is_empty(), "{api}: {effects:?}");
        assert!(opened(&effects).is_empty());
        assert!(
            matches!(
                error_of(&app),
                Some(AuthError::Browser(BrowserFailure::ForeignApi { .. }))
            ),
            "{api}: {:?}",
            app.session.auth
        );
    }
}

#[test]
fn the_browser_is_told_the_origin_the_requests_go_to() {
    // Even with an answer whose code another instance issued, the browser is told this
    // instance: the web app then refuses an account of another instance.
    let (mut app, effects) = discovered(
        "https://chat.example/",
        "https://chat.example",
        "https://chat.example/api/",
    );
    assert!(matches!(
        apis(&effects)[..],
        [(_, ApiRequest::StartBrowserSignIn { .. })]
    ));
    let effects = app.apply(started(initiate()));
    let url = opened(&effects).pop().expect("the browser");
    assert!(
        url.query_pairs()
            .any(|(key, value)| key == "api" && value == "https://chat.example")
    );
}

#[test]
fn a_web_app_on_another_origin_must_name_this_instance() {
    // A split web app (self-hosted `web.chat.example`): its own discovery must name this
    // instance's API before the browser is sent there, as for a reset link (#1468, M2).
    let (mut app, effects) = discovered(
        "https://chat.example/",
        "https://web.chat.example",
        "https://chat.example/api",
    );
    let [(_, ApiRequest::ConfirmWebApp { origin })] = apis(&effects)[..] else {
        panic!("expected the web app's confirmation, got {effects:?}");
    };
    assert_eq!(origin.as_str(), "https://web.chat.example/");
    let effects = app.apply(CoreEvent::Api(ApiResult::WebAppConfirmed {
        origin: origin.clone(),
        api: "https://chat.example/api".to_owned(),
    }));
    assert!(matches!(
        apis(&effects)[..],
        [(_, ApiRequest::StartBrowserSignIn { .. })]
    ));

    // Naming another instance's API: refused, nothing started.
    let (mut app, effects) = discovered(
        "https://chat.example/",
        "https://web.chat.example",
        "https://chat.example/api",
    );
    let [(_, ApiRequest::ConfirmWebApp { origin })] = apis(&effects)[..] else {
        panic!("expected the web app's confirmation");
    };
    let effects = app.apply(CoreEvent::Api(ApiResult::WebAppConfirmed {
        origin: origin.clone(),
        api: "https://victim.example/api".to_owned(),
    }));
    assert!(apis(&effects).is_empty());
    assert!(matches!(
        error_of(&app),
        Some(AuthError::Browser(BrowserFailure::UnconfirmedWebApp { .. }))
    ));

    // Unreachable: refused.
    let (mut app, effects) = discovered(
        "https://chat.example/",
        "https://web.chat.example",
        "https://chat.example/api",
    );
    let [(id, ApiRequest::ConfirmWebApp { .. })] = apis(&effects)[..] else {
        panic!("expected the web app's confirmation");
    };
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("refused".to_owned()),
    });
    assert!(matches!(
        error_of(&app),
        Some(AuthError::Browser(BrowserFailure::UnconfirmedWebApp { .. }))
    ));
}

#[test]
fn the_official_instances_aliases_are_one_instance() {
    // `OFFICIAL_CLIENT_API_HOST_CHANNELS` (`OfficialInstance.ts`): `fluxer.com` and
    // `web.fluxer.app` are the stable instance's; the canary's likewise.
    for (instance, webapp, api) in [
        (
            "https://fluxer.com/",
            "https://web.fluxer.app",
            "https://web.fluxer.app/api",
        ),
        (
            "https://fluxer.com/",
            "https://fluxer.com",
            "https://fluxer.com/api",
        ),
        (
            "https://web.fluxer.app/",
            "https://fluxer.com",
            "https://fluxer.com/api",
        ),
        (
            "https://canary.fluxer.com/",
            "https://web.canary.fluxer.app",
            "https://web.canary.fluxer.app/api",
        ),
    ] {
        let (mut app, effects) = discovered(instance, webapp, api);
        assert!(
            matches!(
                apis(&effects)[..],
                [(_, ApiRequest::StartBrowserSignIn { .. })]
            ),
            "{instance} {api}: {effects:?}"
        );
        let effects = app.apply(started(initiate()));
        let url = opened(&effects).pop().expect("the browser");
        let expected = Url::parse(instance)
            .expect("a URL")
            .origin()
            .ascii_serialization();
        assert!(
            url.query_pairs()
                .any(|(key, value)| key == "api" && value == expected)
        );
    }
    // Not across channels, and not a look-alike.
    for (instance, api) in [
        ("https://fluxer.com/", "https://web.canary.fluxer.app/api"),
        (
            "https://fluxer.com/",
            "https://web.fluxer.app.evil.example/api",
        ),
        ("https://fluxer.com/", "http://web.fluxer.app/api"),
    ] {
        let (app, effects) = discovered(instance, "https://fluxer.com", api);
        assert!(apis(&effects).is_empty(), "{api}");
        assert!(matches!(
            error_of(&app),
            Some(AuthError::Browser(BrowserFailure::ForeignApi { .. }))
        ));
    }
}

#[test]
fn nothing_starts_outside_the_sign_in_form() {
    let Waiting { mut app, .. } = waiting();
    let effects = app.apply(start(None));
    assert!(apis(&effects).is_empty());
    // A password login while waiting is ignored, and so is another instance.
    let effects = app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "ada".to_owned(),
        password: SecretString::from("pw"),
    }));
    assert!(apis(&effects).is_empty());
    app.apply(CoreEvent::User(UserAction::SetInstance(
        Url::parse("https://other.example/").expect("a URL"),
    )));
    assert_eq!(app.session.instance, instance());
}

// --- The clearer error (both sites) ----------------------------------------------------------

#[test]
fn a_passkey_only_account_is_offered_the_browser() {
    let mut app = new_app();
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "ada".to_owned(),
        password: SecretString::from("pw"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str::<LoginResponse>(LOGIN_PASSKEY).expect("passkey fixture"),
    )));
    assert_eq!(
        error_of(&app),
        Some(&AuthError::SecondFactorUnsupported {
            methods: vec!["webauthn".to_owned()]
        })
    );
    // The browser is offered from there, on the same instance.
    let effects = app.apply(start(Some("ada")));
    assert!(matches!(
        apis(&effects)[..],
        [(_, ApiRequest::StartBrowserSignIn { .. })]
    ));
}

#[test]
fn a_recovery_with_a_passkey_says_to_finish_in_the_web_app() {
    let mut app = new_app();
    app.apply(CoreEvent::User(UserAction::Recovery(
        flaxative_core::recovery::RecoveryAction::Open,
    )));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known_with(
        "https://web.example",
        "https://api.example",
        true,
    ))));
    app.apply(CoreEvent::User(UserAction::Recovery(
        flaxative_core::recovery::RecoveryAction::SubmitKit(Box::new(
            flaxative_core::recovery::KitForm {
                login: "ada".to_owned(),
                recovery_key: SecretString::from("RKQA-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0001"),
                password: SecretString::from("correct horse battery staple"),
            },
        )),
    )));
    let mut answer: Value = serde_json::from_str(RECOVER_MFA).expect("recover_mfa");
    answer["allowed_methods"] = json!(["webauthn"]);
    answer["totp"] = false.into();
    answer["webauthn"] = true.into();
    app.apply(CoreEvent::Api(ApiResult::AccountRecovered(Box::new(
        serde_json::from_value(answer).expect("answer"),
    ))));
    let error = app
        .session
        .recovery
        .error
        .clone()
        .expect("the page's error");
    let text = format!("{error:?}");
    assert!(text.contains("web app"), "{text}");
    assert!(!text.contains("not supported yet"), "{text}");
}

// --- Secrets ---------------------------------------------------------------------------------

#[test]
fn no_secret_reaches_debug() {
    let Waiting {
        mut app,
        poll_timer,
        ..
    } = waiting();
    let mut printed = format!("{:?}", app.session);
    let effects = app.apply(CoreEvent::Timer(poll_timer));
    printed.push_str(&format!("{effects:?}"));
    let event = status(CODE, completed());
    printed.push_str(&format!("{event:?}"));
    printed.push_str(&format!("{:?}", started(initiate())));
    let effects = app.apply(event);
    printed.push_str(&format!("{effects:?}{:?}", app.session));
    assert!(!printed.contains(SECRET), "the poll secret leaked");
    assert!(!printed.contains(SESSION), "the token leaked");
}

// --- Several accounts and instances ----------------------------------------------------------

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

fn empty_client() -> Client {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = instance();
    let machine: MachineSettings = settings.split().0;
    let load = ClientLoad {
        machine,
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    Client::from_load(CoreConfig::new(instance()), load).0
}

fn signed_in_client() -> Client {
    let mut client = empty_client();
    let first = client.shown().key;
    for event in [
        CoreEvent::User(UserAction::SubmitLogin {
            login: "charles".to_owned(),
            password: SecretString::from("pw"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known())),
        CoreEvent::Api(ApiResult::Login(
            serde_json::from_str(LOGIN_OK).expect("login_ok"),
        )),
    ] {
        client.apply(ClientEvent::Account(first, event));
    }
    assert_eq!(first, key(1));
    client
}

fn account_app(client: &Client, key: AccountKey) -> &App {
    &client
        .account(key)
        .or_else(|| client.adding().filter(|adding| adding.key == key))
        .expect("the account")
        .app
}

/// An account being added on `on`, its browser sign-in waiting; returns its key and the
/// poll timer.
fn adding_waiting(client: &mut Client, on: &Url, doc: WellKnown) -> (AccountKey, TimerId) {
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(on.clone()),
    }));
    let adding = client.adding().expect("adding").key;
    let mut out: Out = Vec::new();
    for event in [
        start(None),
        CoreEvent::Api(ApiResult::Discover(doc)),
        started(initiate()),
    ] {
        out.extend(client.apply(ClientEvent::Account(adding, event)));
    }
    // Everything the hand-off sends and opens is the adding account's.
    assert!(out.iter().any(|(owner, effect)| *owner == Some(adding)
        && matches!(
            effect,
            Effect::Api {
                req: ApiRequest::StartBrowserSignIn { .. },
                ..
            }
        )));
    let timer = out
        .iter()
        .find_map(|(owner, effect)| match effect {
            Effect::Schedule { id, after } if *after == POLL_EVERY && *owner == Some(adding) => {
                Some(*id)
            }
            _ => None,
        })
        .expect("the poll timer");
    (adding, timer)
}

/// a1 (charles) signed out, waiting for the browser with the code `ZZZZZZ-ZZZZZZ`, its poll on
/// its way; returns the client.
fn a1_waiting_on_its_own_code() -> Client {
    let mut client = signed_in_client();
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::Logout),
    ));
    client.apply(ClientEvent::Account(key(1), start(None)));
    let mut own = initiate();
    own.code = "ZZZZZZ-ZZZZZZ".to_owned();
    let out = client.apply(ClientEvent::Account(key(1), started(own)));
    let timer = out
        .iter()
        .find_map(|(_, effect)| match effect {
            Effect::Schedule { id, after } if *after == POLL_EVERY => Some(*id),
            _ => None,
        })
        .expect("a1's poll timer");
    let out = client.apply(ClientEvent::Account(key(1), CoreEvent::Timer(timer)));
    assert!(out.iter().any(|(owner, effect)| *owner == Some(key(1))
        && matches!(effect, Effect::Api { req: ApiRequest::PollBrowserSignIn { code, .. }, .. } if code == "ZZZZZZZZZZZZ")));
    client
}

#[test]
fn the_hand_off_belongs_to_the_account_that_started_it() {
    let mut client = a1_waiting_on_its_own_code();
    // A completed answer for another code (another account's hand-off) reaching a1, which
    // waits with a poll on its way: dropped. Only the code binds an answer here.
    let out = client.apply(ClientEvent::Account(key(1), status(CODE, completed())));
    assert!(
        !out.iter()
            .any(|(_, effect)| matches!(effect, Effect::Persist(PersistOp::SaveToken(_)))),
        "{out:?}"
    );
    let app = account_app(&client, key(1));
    assert!(matches!(app.session.auth, Auth::Browser));
    assert_eq!(app.session.browser.code.as_deref(), Some("ZZZZZZ-ZZZZZZ"));
    // An account being added on another instance, which started nothing, takes nothing.
    let other = Url::parse("https://other.example/").expect("a URL");
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(other.clone()),
    }));
    let adding = client.adding().expect("adding").key;
    let out = client.apply(ClientEvent::Account(
        adding,
        status("ZZZZZZ-ZZZZZZ", completed()),
    ));
    assert!(
        !out.iter()
            .any(|(_, effect)| matches!(effect, Effect::Persist(PersistOp::SaveToken(_)))),
        "{out:?}"
    );
    // a1's own answer signs a1 in.
    let out = client.apply(ClientEvent::Account(
        key(1),
        status("ZZZZZZ-ZZZZZZ", completed()),
    ));
    assert!(out.iter().any(|(owner, effect)| *owner == Some(key(1))
        && matches!(effect, Effect::Persist(PersistOp::SaveToken(_)))));
}

#[test]
fn an_answer_moves_to_a_new_account_on_its_own_instance() {
    // The adding account's answer signs it in, on its instance, as a new account (another
    // user than a1's).
    let mut client = signed_in_client();
    let other = Url::parse("https://other.example/").expect("a URL");
    let doc = well_known_with("https://other.example", "https://other.example/api", false);
    let (adding, timer) = adding_waiting(&mut client, &other, doc);
    client.apply(ClientEvent::Account(adding, CoreEvent::Timer(timer)));
    let mut user = completed();
    user["user"]["id"] = "1533492756721176999".into();
    user["user_id"] = "1533492756721176999".into();
    user["user"]["username"] = "dora".into();
    let out = client.apply(ClientEvent::Account(adding, status(CODE, user)));
    assert!(out.iter().any(|(owner, effect)| *owner == Some(adding)
        && matches!(effect, Effect::Persist(PersistOp::SaveToken(_)))));
    let app = account_app(&client, adding);
    assert_eq!(app.session.instance, other);
    assert_eq!(
        app.session.user().map(|user| user.username.as_str()),
        Some("dora")
    );
}

#[test]
fn one_account_waits_for_the_browser_at_a_time() {
    // The server allows 60 status polls a minute per address (`auth:handoff:status`): two
    // accounts polling every 2 s each would come close, with the browser's own calls on top.
    // Starting a second hand-off withdraws the first, so the client polls at most 30 times a
    // minute.
    let mut client = a1_waiting_on_its_own_code();
    let (adding, timer) = adding_waiting(&mut client, &instance(), well_known());
    // a1's code was withdrawn, and a1 is back on its form saying why.
    let a1 = account_app(&client, key(1));
    assert_eq!(
        error_of(a1),
        Some(&AuthError::Browser(BrowserFailure::Superseded)),
        "{:?}",
        a1.session.auth
    );
    let waiting = client
        .accounts()
        .iter()
        .chain(client.adding())
        .filter(|account| matches!(account.app.session.auth, Auth::Browser))
        .count();
    assert_eq!(waiting, 1);
    // A minute of polling: 30 polls, all the adding account's.
    let mut timer = timer;
    let mut polls = 0;
    for _ in 0..30 {
        let out = client.apply(ClientEvent::Account(adding, CoreEvent::Timer(timer)));
        polls += out
            .iter()
            .filter(|(_, effect)| {
                matches!(
                    effect,
                    Effect::Api {
                        req: ApiRequest::PollBrowserSignIn { .. },
                        ..
                    }
                )
            })
            .count();
        let out = client.apply(ClientEvent::Account(
            adding,
            status(CODE, json!({"status": "pending"})),
        ));
        timer = out
            .iter()
            .find_map(|(_, effect)| match effect {
                Effect::Schedule { id, after } if *after == POLL_EVERY => Some(*id),
                _ => None,
            })
            .expect("the next poll");
    }
    assert_eq!(polls, 30);
}

#[test]
fn the_same_user_signed_in_already_comes_to_the_front() {
    let mut client = signed_in_client();
    let (adding, timer) = adding_waiting(&mut client, &instance(), well_known());
    client.apply(ClientEvent::Account(adding, CoreEvent::Timer(timer)));
    // `charles` on the same instance is a1: no second account, a1 comes to the front.
    client.apply(ClientEvent::Account(adding, status(CODE, completed())));
    assert!(client.adding().is_none());
    assert_eq!(client.accounts().len(), 1);
    assert_eq!(client.front(), Some(key(1)));
}

#[test]
fn a_hand_off_link_from_outside_is_ignored() {
    let mut client = signed_in_client();
    let (adding, _) = adding_waiting(&mut client, &instance(), well_known());
    for link in [
        format!("fluxer://handoff?code=ABCDEF-GHJKMN&grant={SECRET}"),
        format!("flaxative://handoff?code=ABCDEF-GHJKMN&grant={SECRET}"),
        "fluxer:///handoff?code=ABCDEF-GHJKMN&token=flx_evil".to_owned(),
        "https://chat.example/handoff?code=ABCDEF-GHJKMN&token=flx_evil".to_owned(),
    ] {
        let out = client.apply(ClientEvent::Machine(CoreEvent::Shell(
            ShellEvent::Instance(InstanceMessage::OpenUrl(link.clone())),
        )));
        assert!(
            !out.iter().any(|(_, effect)| matches!(
                effect,
                Effect::Persist(PersistOp::SaveToken(_))
                    | Effect::Api {
                        req: ApiRequest::PollBrowserSignIn { .. }
                            | ApiRequest::CancelBrowserSignIn { .. },
                        ..
                    }
            )),
            "{link}: {out:?}"
        );
        let app = account_app(&client, adding);
        assert!(matches!(app.session.auth, Auth::Browser), "{link}");
        assert_eq!(app.session.browser.code.as_deref(), Some("ABCDEF-GHJKMN"));
    }
}

fn withdrawn_by(out: &Out, key: AccountKey) -> bool {
    out.iter().any(|(owner, effect)| {
        *owner == Some(key)
            && matches!(effect, Effect::Api { req: ApiRequest::CancelBrowserSignIn { code, .. }, .. } if code == CODE)
    })
}

#[test]
fn giving_up_an_account_being_added_withdraws_its_code() {
    // "Back".
    let mut client = signed_in_client();
    let (adding, _) = adding_waiting(&mut client, &instance(), well_known());
    let out = client.apply(ClientEvent::Client(ClientAction::CancelAdding));
    assert!(withdrawn_by(&out, adding), "{out:?}");
    assert!(client.adding().is_none());
    // Adding another account in its place.
    let mut client = signed_in_client();
    let (adding, _) = adding_waiting(&mut client, &instance(), well_known());
    let out = client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance()),
    }));
    assert!(withdrawn_by(&out, adding), "{out:?}");
    assert_ne!(client.adding().map(|adding| adding.key), Some(adding));
    // "Remove this account" on it.
    let mut client = signed_in_client();
    let (adding, _) = adding_waiting(&mut client, &instance(), well_known());
    let out = client.apply(ClientEvent::Client(ClientAction::Remove(adding)));
    assert!(withdrawn_by(&out, adding), "{out:?}");
}

#[test]
fn removing_a_listed_account_waiting_for_the_browser_withdraws_its_code() {
    let mut client = signed_in_client();
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::Logout),
    ));
    let mut out: Out = Vec::new();
    out.extend(client.apply(ClientEvent::Account(key(1), start(None))));
    out.extend(client.apply(ClientEvent::Account(key(1), started(initiate()))));
    assert!(
        matches!(account_app(&client, key(1)).session.auth, Auth::Browser),
        "{out:?}"
    );
    let out = client.apply(ClientEvent::Client(ClientAction::Remove(key(1))));
    assert!(withdrawn_by(&out, key(1)), "{out:?}");
}

#[test]
fn a_moved_answer_does_not_withdraw_the_code_it_used() {
    // a1 (charles) signed out, signs in with the browser as dora: the answer becomes a new
    // account, and a1 goes back to its sign-in form. The code was used: no DELETE for it.
    let mut client = signed_in_client();
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::Logout),
    ));
    client.apply(ClientEvent::Account(key(1), start(None)));
    let out = client.apply(ClientEvent::Account(key(1), started(initiate())));
    let timer = out
        .iter()
        .find_map(|(_, effect)| match effect {
            Effect::Schedule { id, after } if *after == POLL_EVERY => Some(*id),
            _ => None,
        })
        .expect("the poll timer");
    client.apply(ClientEvent::Account(key(1), CoreEvent::Timer(timer)));
    let mut dora = completed();
    dora["user"]["id"] = "1533492756721176999".into();
    dora["user_id"] = "1533492756721176999".into();
    dora["user"]["username"] = "dora".into();
    let out = client.apply(ClientEvent::Account(key(1), status(CODE, dora)));
    assert!(
        out.iter()
            .any(|(_, effect)| matches!(effect, Effect::Persist(PersistOp::SaveToken(_)))),
        "{out:?}"
    );
    assert!(
        !out.iter().any(|(_, effect)| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::CancelBrowserSignIn { .. },
                ..
            }
        )),
        "{out:?}"
    );
    assert!(matches!(
        account_app(&client, key(1)).session.auth,
        Auth::LoggedOut { .. }
    ));
}

#[test]
fn aliases_are_compared_after_normalisation() {
    // Accepted: upper case and an explicit default port are the same origin once parsed.
    for (instance, webapp, api) in [
        (
            "https://FLUXER.COM/",
            "https://FLUXER.com",
            "https://Web.Fluxer.App/api",
        ),
        (
            "https://fluxer.com:443/",
            "https://fluxer.com:443",
            "https://web.fluxer.app:443/api",
        ),
        (
            "https://Chat.Example/",
            "https://CHAT.example:443",
            "https://chat.example:443/api",
        ),
    ] {
        let (_, effects) = discovered(instance, webapp, api);
        assert!(
            matches!(
                apis(&effects)[..],
                [(_, ApiRequest::StartBrowserSignIn { .. })]
            ),
            "{instance} {webapp} {api}: {effects:?}"
        );
    }
    // Refused: a trailing dot is another host, and so is a look-alike in another script
    // (`fluxеr.com` with a Cyrillic `е`, IDNA `xn--…`).
    for api in [
        "https://fluxer.com./api",
        "https://web.fluxer.app./api",
        "https://flux\u{0435}r.com/api",
        "https://web.flux\u{0435}r.app/api",
    ] {
        let (app, effects) = discovered("https://fluxer.com/", "https://fluxer.com", api);
        assert!(apis(&effects).is_empty(), "{api}: {effects:?}");
        assert!(
            matches!(
                error_of(&app),
                Some(AuthError::Browser(BrowserFailure::ForeignApi { .. }))
            ),
            "{api}"
        );
    }
}

/// The account being added on `instance()`, its start sent (not answered).
fn adding_starting(client: &mut Client) -> (AccountKey, Out) {
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance()),
    }));
    let adding = client.adding().expect("adding").key;
    let mut out: Out = Vec::new();
    out.extend(client.apply(ClientEvent::Account(adding, start(None))));
    out.extend(client.apply(ClientEvent::Account(
        adding,
        CoreEvent::Api(ApiResult::Discover(well_known())),
    )));
    (adding, out)
}

fn a1_withdrawn(out: &Out) -> bool {
    out.iter().any(|(owner, effect)| {
        *owner == Some(key(1))
            && matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::CancelBrowserSignIn { .. },
                    ..
                }
            )
    })
}

#[test]
fn another_accounts_sign_in_is_withdrawn_only_once_this_one_is_accepted() {
    let mut client = a1_waiting_on_its_own_code();
    let (adding, out) = adding_starting(&mut client);
    // Only asked so far: a1 keeps waiting.
    assert!(!a1_withdrawn(&out), "{out:?}");
    assert!(matches!(
        account_app(&client, key(1)).session.auth,
        Auth::Browser
    ));
    // The instance refuses the start: a1 still keeps waiting.
    let id = out
        .iter()
        .find_map(|(_, effect)| match effect {
            Effect::Api {
                id,
                req: ApiRequest::StartBrowserSignIn { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the start");
    let out = client.apply(ClientEvent::Account(
        adding,
        CoreEvent::EffectFailed {
            id,
            error: CoreError::Http {
                status: 404,
                code: Some("NOT_FOUND".to_owned()),
                message: "Not found".to_owned(),
            },
        },
    ));
    assert!(!a1_withdrawn(&out), "{out:?}");
    assert!(matches!(
        account_app(&client, key(1)).session.auth,
        Auth::Browser
    ));
    // An ignored start (the account is not on its form) changes nothing either.
    let out = client.apply(ClientEvent::Account(
        adding,
        CoreEvent::User(UserAction::SubmitLogin {
            login: "x".to_owned(),
            password: SecretString::from("y"),
        }),
    ));
    let out2 = client.apply(ClientEvent::Account(adding, start(None)));
    assert!(!a1_withdrawn(&out) && !a1_withdrawn(&out2));
    assert!(matches!(
        account_app(&client, key(1)).session.auth,
        Auth::Browser
    ));
}

#[test]
fn an_account_still_discovering_or_confirming_for_the_browser_is_cancelled_with_a_reason() {
    // a1 starts its own browser sign-in on an unknown instance: discovery on its way.
    let mut client = signed_in_client();
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::Logout),
    ));
    let other = Url::parse("https://other.example/").expect("a URL");
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::SetInstance(other)),
    ));
    client.apply(ClientEvent::Account(key(1), start(None)));
    assert!(matches!(
        account_app(&client, key(1)).session.auth,
        Auth::Discovering
    ));
    let (adding, _) = adding_starting(&mut client);
    client.apply(ClientEvent::Account(adding, started(initiate())));
    assert_eq!(
        error_of(account_app(&client, key(1))),
        Some(&AuthError::Browser(BrowserFailure::Superseded))
    );

    // a1 waits for its web app's confirmation.
    let mut client = signed_in_client();
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::Logout),
    ));
    let other = Url::parse("https://other.example/").expect("a URL");
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::SetInstance(other)),
    ));
    client.apply(ClientEvent::Account(key(1), start(None)));
    let out = client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::Api(ApiResult::Discover(well_known_with(
            "https://web.other.example",
            "https://other.example/api",
            false,
        ))),
    ));
    assert!(
        out.iter().any(|(_, effect)| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::ConfirmWebApp { .. },
                ..
            }
        )),
        "{out:?}"
    );
    let (adding, _) = adding_starting(&mut client);
    client.apply(ClientEvent::Account(adding, started(initiate())));
    assert_eq!(
        error_of(account_app(&client, key(1))),
        Some(&AuthError::Browser(BrowserFailure::Superseded))
    );
}
