//! Account registration (#1349), driven only through `App::apply`: opening the form fetches
//! the instance's registration settings, "Create account" sends the form (after discovery
//! when needed), and each answer of `POST /auth/register` lands where the form shows it. A
//! session is saved and connected exactly as after a login.

use std::time::Duration;

use flaxative_core::registration::{
    FieldError, MAX_USERNAME_LENGTH, UsernameError, collect_field_errors, date_of_birth,
    username_error,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    PersistOp, RegistrationError, RegistrationForm, UserAction,
};
use fluxer_proto::errors::{ApiErrorBody, ApiFieldError};
use fluxer_proto::{RegisterResponse, RegistrationMode, WellKnown};
use secrecy::{ExposeSecret, SecretString};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const REGISTER_OK: &str = include_str!("../../../fixtures/rest/register_ok.json");
const REGISTER_PENDING: &str = include_str!("../../../fixtures/rest/register_pending.json");
const REGISTER_INVALID: &str = include_str!("../../../fixtures/errors/register_invalid.json");
const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureREGISTER";

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn well_known_with(registration: serde_json::Value, collect_dob: bool) -> WellKnown {
    let mut value: serde_json::Value = serde_json::from_str(WELL_KNOWN).expect("well_known");
    value["registration"] = registration;
    value["app_public"]["registration"]["collect_date_of_birth"] = collect_dob.into();
    serde_json::from_value(value).expect("a discovery document")
}

fn well_known() -> WellKnown {
    serde_json::from_str(WELL_KNOWN).expect("well_known")
}

fn form() -> RegistrationForm {
    RegistrationForm {
        email: Some("ada@example.com".to_owned()),
        username: None,
        global_name: Some("Ada".to_owned()),
        password: SecretString::from("correct horse battery staple"),
        date_of_birth: None,
        registration_url_code: None,
    }
}

fn single_api(effects: &[Effect]) -> (EffectId, &ApiRequest) {
    match effects {
        [Effect::Api { id, req }] => (*id, req),
        other => panic!("expected exactly one Api effect, got {other:?}"),
    }
}

/// An app whose discovery document is known, with the registration form open.
fn open_app() -> App {
    let mut app = new_app();
    let effects = app.apply(CoreEvent::User(UserAction::OpenRegistration));
    assert!(matches!(single_api(&effects).1, ApiRequest::Discover));
    assert!(
        app.apply(CoreEvent::Api(ApiResult::Discover(well_known())))
            .is_empty()
    );
    app
}

/// [`open_app`] with the form sent; returns the `Register` request's id.
fn registering_app() -> (App, EffectId) {
    let mut app = open_app();
    let effects = app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
        form(),
    ))));
    let (id, req) = single_api(&effects);
    assert!(matches!(req, ApiRequest::Register(_)));
    assert!(matches!(app.session.auth, Auth::Registering));
    (app, id)
}

#[test]
fn opening_the_form_fetches_the_registration_settings_once() {
    let mut app = new_app();
    assert!(!app.session.registration.open);
    let effects = app.apply(CoreEvent::User(UserAction::OpenRegistration));
    assert!(app.session.registration.open);
    assert!(matches!(single_api(&effects).1, ApiRequest::Discover));
    assert!(matches!(app.session.auth, Auth::Discovering));
    assert!(app.session.request_in_flight());

    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(!app.session.request_in_flight());
    let policy = app
        .session
        .registration
        .policy
        .clone()
        .expect("the settings");
    assert_eq!(policy.mode, RegistrationMode::Open);
    assert!(!app.session.registration.closed());

    // Back and forth: the settings are known, nothing more is asked.
    app.apply(CoreEvent::User(UserAction::CloseRegistration));
    assert!(!app.session.registration.open);
    assert!(
        app.apply(CoreEvent::User(UserAction::OpenRegistration))
            .is_empty()
    );
    assert!(app.session.registration.open);
}

#[test]
fn a_registration_signs_in_and_saves_the_token_as_a_login_does() {
    let (mut app, _) = registering_app();
    let response: RegisterResponse = serde_json::from_str(REGISTER_OK).expect("register_ok");
    let effects = app.apply(CoreEvent::Api(ApiResult::Registered(response)));
    match effects.as_slice() {
        [
            Effect::Persist(PersistOp::SaveToken(saved)),
            Effect::ConnectGateway { url, token, .. },
        ] => {
            assert_eq!(saved.expose_secret(), TOKEN);
            assert_eq!(token.expose_secret(), TOKEN);
            assert_eq!(url.as_str(), "wss://fluxer.forked.io/gateway");
        }
        other => panic!("expected SaveToken then ConnectGateway, got {other:?}"),
    }
    let Auth::LoggedIn { user, .. } = &app.session.auth else {
        panic!("expected LoggedIn, got {:?}", app.session.auth);
    };
    assert_eq!(user.username, "charles");
    // After a later logout the sign-in form shows, not the registration form.
    assert!(!app.session.registration.open);
}

#[test]
fn the_form_waits_for_discovery_when_the_instance_is_not_known() {
    let mut app = new_app();
    app.apply(CoreEvent::User(UserAction::OpenRegistration));
    // While the settings are being fetched the form is busy; a submit then is ignored.
    assert!(
        app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
            form()
        ))))
        .is_empty()
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    // Another instance typed in the instance field: its settings come first, then the form.
    app.apply(CoreEvent::User(UserAction::SetInstance(
        Url::parse("https://other.example").expect("a URL"),
    )));
    let effects = app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
        form(),
    ))));
    assert!(matches!(single_api(&effects).1, ApiRequest::Discover));
    assert!(matches!(app.session.auth, Auth::Discovering));
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    match single_api(&effects).1 {
        ApiRequest::Register(sent) => {
            let request = sent.request();
            assert_eq!(request.email.as_deref(), Some("ada@example.com"));
            assert_eq!(request.global_name.as_deref(), Some("Ada"));
            assert_eq!(
                request.password.as_deref(),
                Some("correct horse battery staple")
            );
            assert!(request.consent);
        }
        other => panic!("expected Register, got {other:?}"),
    }
    assert!(matches!(app.session.auth, Auth::Registering));
}

#[test]
fn a_form_sent_to_a_new_instance_learns_its_settings_first() {
    let mut app = open_app();
    app.apply(CoreEvent::User(UserAction::SetInstance(
        Url::parse("https://other.example").expect("a URL"),
    )));
    assert!(app.session.registration.policy.is_none());
    let effects = app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
        form(),
    ))));
    assert!(matches!(single_api(&effects).1, ApiRequest::Discover));

    // That instance is closed: nothing is sent, the form shows the notice instead.
    let closed = well_known_with(
        serde_json::json!({"mode": "closed", "admin_registration_urls_enabled": true}),
        false,
    );
    assert!(
        app.apply(CoreEvent::Api(ApiResult::Discover(closed)))
            .is_empty()
    );
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(app.session.registration.closed());
    assert!(app.session.registration.open);
}

#[test]
fn a_form_without_the_date_of_birth_the_instance_wants_is_not_sent() {
    let mut app = open_app();
    app.apply(CoreEvent::User(UserAction::SetInstance(
        Url::parse("https://other.example").expect("a URL"),
    )));
    app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
        form(),
    ))));
    let collects = well_known_with(serde_json::json!({"mode": "open"}), true);
    assert!(
        app.apply(CoreEvent::Api(ApiResult::Discover(collects)))
            .is_empty()
    );
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));
    assert!(
        app.session
            .registration
            .policy
            .as_ref()
            .expect("settings")
            .collect_date_of_birth
    );

    let with_dob = RegistrationForm {
        date_of_birth: Some("1990-12-10".to_owned()),
        ..form()
    };
    let effects = app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
        with_dob,
    ))));
    let (_, ApiRequest::Register(sent)) = single_api(&effects) else {
        panic!("expected Register");
    };
    assert_eq!(sent.request().date_of_birth.as_deref(), Some("1990-12-10"));
}

#[test]
fn a_closed_instance_is_never_sent_a_form() {
    let mut app = new_app();
    app.apply(CoreEvent::User(UserAction::OpenRegistration));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known_with(
        serde_json::json!({"mode": "closed"}),
        false,
    ))));
    assert!(app.session.registration.closed());
    assert!(
        app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
            form()
        ))))
        .is_empty()
    );
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));
}

#[test]
fn a_pending_approval_shows_the_notice_and_stays_signed_out() {
    let (mut app, _) = registering_app();
    let response: RegisterResponse =
        serde_json::from_str(REGISTER_PENDING).expect("register_pending");
    let effects = app.apply(CoreEvent::Api(ApiResult::Registered(response)));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(app.session.registration.pending_approval);
    assert!(app.session.registration.open);
    assert!(!app.session.request_in_flight());
}

#[test]
fn field_errors_land_under_their_fields() {
    let (mut app, _) = registering_app();
    let body: ApiErrorBody = serde_json::from_str(REGISTER_INVALID).expect("register_invalid");
    app.apply(CoreEvent::Api(ApiResult::RegistrationRefused(body.errors)));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    let registration = &app.session.registration;
    assert_eq!(
        registration.field_error("email"),
        Some("Email is already in use.")
    );
    assert_eq!(
        registration.field_error("password"),
        Some("Your password is too common. Please choose a less predictable password.")
    );
    assert_eq!(registration.field_error("username"), None);
    assert_eq!(registration.error, None);

    // The next attempt starts clean.
    app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
        form(),
    ))));
    assert!(app.session.registration.field_errors.is_empty());
}

#[test]
fn failures_are_the_forms_and_not_the_sign_in_forms() {
    for (error, expected) in [
        (
            CoreError::Http {
                status: 403,
                code: Some("REGISTRATION_CLOSED".to_owned()),
                message: "Registration is closed on this instance.".to_owned(),
            },
            RegistrationError::Refused("Registration is closed on this instance.".to_owned()),
        ),
        (
            CoreError::RateLimited {
                retry_after: Duration::from_secs(75),
            },
            RegistrationError::RateLimited(Duration::from_secs(75)),
        ),
        (
            CoreError::CaptchaRequired { site_key: None },
            RegistrationError::CaptchaRequired,
        ),
        (
            CoreError::Network("connection refused".to_owned()),
            RegistrationError::Network("connection refused".to_owned()),
        ),
    ] {
        let (mut app, id) = registering_app();
        app.apply(CoreEvent::EffectFailed { id, error });
        assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
        assert_eq!(app.session.registration.error, Some(expected));
        assert!(!app.session.request_in_flight());
    }

    // Discovery failing while the form opens is the form's error too.
    let mut app = new_app();
    let effects = app.apply(CoreEvent::User(UserAction::OpenRegistration));
    let (id, _) = single_api(&effects);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("no route to host".to_owned()),
    });
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert_eq!(
        app.session.registration.error,
        Some(RegistrationError::Network("no route to host".to_owned()))
    );
}

#[test]
fn going_back_cancels_and_drops_a_late_answer() {
    let (mut app, _) = registering_app();
    app.apply(CoreEvent::User(UserAction::CloseRegistration));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(!app.session.registration.open);

    let response: RegisterResponse = serde_json::from_str(REGISTER_OK).expect("register_ok");
    assert!(
        app.apply(CoreEvent::Api(ApiResult::Registered(response)))
            .is_empty()
    );
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));
    // `Logout` cancels it as it cancels a login.
    let (mut app, _) = registering_app();
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
}

#[test]
fn registration_actions_are_ignored_while_signed_in_or_busy() {
    let (mut app, _) = registering_app();
    // A second "Create account" while the first is on its way.
    assert!(
        app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
            form()
        ))))
        .is_empty()
    );
    let response: RegisterResponse = serde_json::from_str(REGISTER_OK).expect("register_ok");
    app.apply(CoreEvent::Api(ApiResult::Registered(response)));
    assert!(
        app.apply(CoreEvent::User(UserAction::OpenRegistration))
            .is_empty()
    );
    assert!(!app.session.registration.open);
    assert!(
        app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
            form()
        ))))
        .is_empty()
    );
    // A stray refusal or answer while signed in changes nothing.
    app.apply(CoreEvent::Api(ApiResult::RegistrationRefused(vec![])));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
}

#[test]
fn the_sign_in_form_keeps_its_own_errors() {
    let mut app = open_app();
    app.apply(CoreEvent::User(UserAction::CloseRegistration));
    app.session.auth = Auth::LoggedOut {
        error: Some(flaxative_core::AuthError::InvalidCredentials),
    };
    // Opening the registration form forgets the sign-in error.
    app.apply(CoreEvent::User(UserAction::OpenRegistration));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
}

#[test]
fn nothing_secret_is_in_debug_output() {
    let form = RegistrationForm {
        date_of_birth: Some("1990-12-10".to_owned()),
        ..form()
    };
    let (mut app, _) = registering_app();
    app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
        form.clone(),
    ))));
    for text in [
        format!("{form:?}"),
        format!(
            "{:?}",
            UserAction::SubmitRegistration(Box::new(form.clone()))
        ),
        format!("{:?}", ApiRequest::Register(form.clone())),
        format!("{:?}", app.session),
    ] {
        assert!(!text.contains("correct horse"), "{text}");
        assert!(!text.contains("ada@example.com"), "{text}");
        assert!(!text.contains("1990"), "{text}");
    }
}

#[test]
fn field_errors_are_grouped_by_field() {
    let field = |path: &str, message: &str| ApiFieldError {
        path: path.to_owned(),
        code: None,
        message: message.to_owned(),
    };
    assert_eq!(
        collect_field_errors(&[
            field("password", "Too short."),
            field("email", "Invalid email."),
            field("password", "Too common."),
            field("username", "  "),
        ]),
        [
            FieldError {
                path: "password".to_owned(),
                message: "Too short. Too common.".to_owned(),
            },
            FieldError {
                path: "email".to_owned(),
                message: "Invalid email.".to_owned(),
            },
        ]
    );
}

#[test]
fn usernames_are_checked_like_the_original() {
    assert_eq!(username_error(""), None);
    assert_eq!(username_error("   "), None);
    assert_eq!(username_error(" ada_l99 "), None);
    assert_eq!(username_error("ada l"), Some(UsernameError::Characters));
    assert_eq!(username_error("adä"), Some(UsernameError::Characters));
    assert_eq!(username_error(&"a".repeat(MAX_USERNAME_LENGTH)), None);
    assert_eq!(
        username_error(&"a".repeat(MAX_USERNAME_LENGTH + 1)),
        Some(UsernameError::TooLong)
    );
}

#[test]
fn dates_of_birth_are_checked_like_the_original() {
    let today = time::Date::from_calendar_date(2026, time::Month::November, 25).expect("a date");
    assert_eq!(
        date_of_birth("1990", "12", "1", today).as_deref(),
        Some("1990-12-01")
    );
    assert_eq!(
        date_of_birth(" 1990 ", "02", "09", today).as_deref(),
        Some("1990-02-09")
    );
    // Not a date, today, the future, more than 120 years back, or malformed.
    for (year, month, day) in [
        ("1990", "2", "30"),
        ("1990", "13", "1"),
        ("1990", "0", "1"),
        ("2026", "11", "25"),
        ("2030", "1", "1"),
        ("1906", "11", "24"),
        ("19900", "1", "1"),
        ("1990", "001", "1"),
        ("", "1", "1"),
        ("1990", "-1", "1"),
        ("abcd", "1", "1"),
    ] {
        assert_eq!(
            date_of_birth(year, month, day, today),
            None,
            "{year}-{month}-{day}"
        );
    }
    // Exactly 120 years back is still plausible.
    assert!(date_of_birth("1906", "11", "25", today).is_some());
    // 29 February 120 years after a leap day.
    let leap = time::Date::from_calendar_date(2024, time::Month::February, 29).expect("a date");
    assert!(date_of_birth("1904", "2", "29", leap).is_some());
    assert!(date_of_birth("1904", "2", "28", leap).is_none());
}

// ---------------------------------------------------------------------------------------
// The age block and the recovery kit offered after a sign-up (#1352)
// ---------------------------------------------------------------------------------------

/// 2026-12-03T00:00:00Z.
const T0: i64 = 1_764_720_000_000;
const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

fn at(app: &mut App, millis: i64) {
    std::sync::Arc::make_mut(&mut app.machine).clock = flaxative_core::notif_settings::Clock::Fixed(
        fluxer_proto::Timestamp::from_unix_millis(millis).expect("an instant"),
    );
}

/// A store with its settings loaded (`settings`) at [`T0`], on an instance whose discovery
/// document is `well_known`, with the registration form open.
fn loaded_app(settings: flaxative_core::LocalSettings, well_known: WellKnown) -> App {
    let mut app = new_app();
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings,
            cached_ready: None,
        },
    ));
    at(&mut app, T0);
    app.apply(CoreEvent::User(UserAction::OpenRegistration));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app
}

fn settings() -> flaxative_core::LocalSettings {
    flaxative_core::LocalSettings::new(uuid::Uuid::nil(), String::new())
}

fn submit(app: &mut App) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::SubmitRegistration(Box::new(
        RegistrationForm {
            date_of_birth: Some("2020-01-01".to_owned()),
            ..form()
        },
    ))))
}

fn under_age() -> Vec<ApiFieldError> {
    serde_json::from_value(serde_json::json!([{
        "path": "date_of_birth",
        "code": "MUST_BE_MINIMUM_AGE",
        "message": "You must be at least 13 years old to create an account."
    }]))
    .expect("field errors")
}

fn saved_block(effects: &[Effect]) -> Option<Option<fluxer_proto::Timestamp>> {
    effects.iter().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.age_block_until),
        _ => None,
    })
}

#[test]
fn an_under_age_refusal_blocks_registration_on_this_machine_for_a_day() {
    let mut app = loaded_app(
        settings(),
        well_known_with(serde_json::json!({"mode": "open"}), true),
    );
    assert!(!app.registration_age_blocked());
    assert!(matches!(
        single_api(&submit(&mut app)).1,
        ApiRequest::Register(_)
    ));
    let effects = app.apply(CoreEvent::Api(ApiResult::RegistrationRefused(under_age())));
    // The server's words under the date of birth, as before; and the block, saved.
    assert_eq!(
        app.session.registration.field_error("date_of_birth"),
        Some("You must be at least 13 years old to create an account.")
    );
    let until = fluxer_proto::Timestamp::from_unix_millis(T0 + DAY_MS);
    assert_eq!(saved_block(&effects), Some(until));
    assert_eq!(
        app.machine
            .settings
            .as_ref()
            .expect("loaded")
            .age_block_until,
        until
    );
    assert!(app.registration_age_blocked());

    // The form is not sent while blocked (`isAgeBlocked()` in `handleRegisterSubmit`).
    assert!(submit(&mut app).is_empty());
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));

    // A day later it is.
    at(&mut app, T0 + DAY_MS - 1);
    assert!(app.registration_age_blocked());
    at(&mut app, T0 + DAY_MS);
    assert!(!app.registration_age_blocked());
    assert!(matches!(
        single_api(&submit(&mut app)).1,
        ApiRequest::Register(_)
    ));
}

#[test]
fn other_refusals_do_not_block() {
    let mut app = loaded_app(settings(), well_known());
    submit(&mut app);
    let body: ApiErrorBody = serde_json::from_str(REGISTER_INVALID).expect("register_invalid");
    let effects = app.apply(CoreEvent::Api(ApiResult::RegistrationRefused(body.errors)));
    assert_eq!(saved_block(&effects), None);
    assert!(!app.registration_age_blocked());
    // The code on another field, or another code on the date of birth, is not the age.
    let other: Vec<ApiFieldError> = serde_json::from_value(serde_json::json!([
        {"path": "email", "code": "MUST_BE_MINIMUM_AGE", "message": "x"},
        {"path": "date_of_birth", "code": "INVALID_DATE_OF_BIRTH", "message": "y"}
    ]))
    .expect("field errors");
    assert!(!flaxative_core::registration::age_refusal(&other));
    assert!(flaxative_core::registration::age_refusal(&under_age()));
}

#[test]
fn the_age_block_is_read_from_the_settings_at_start() {
    let mut blocked = settings();
    blocked.age_block_until = fluxer_proto::Timestamp::from_unix_millis(T0 + 1_000);
    let mut app = loaded_app(blocked.clone(), well_known());
    assert!(app.registration_age_blocked());
    assert!(submit(&mut app).is_empty());

    let mut over = settings();
    over.age_block_until = fluxer_proto::Timestamp::from_unix_millis(T0 - 1);
    let app = loaded_app(over, well_known());
    assert!(!app.registration_age_blocked());
}

fn username_instance() -> WellKnown {
    let mut well_known = well_known();
    well_known.features["account_identity"] = "username".into();
    well_known
}

fn kit_requests(effects: &[Effect]) -> Vec<(EffectId, &ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } if matches!(req, ApiRequest::CreateRecoveryKit { .. }) => {
                Some((*id, req))
            }
            _ => None,
        })
        .collect()
}

fn registered(app: &mut App) -> Vec<Effect> {
    let response: RegisterResponse = serde_json::from_str(REGISTER_OK).expect("register_ok");
    app.apply(CoreEvent::Api(ApiResult::Registered(response)))
}

#[test]
fn a_sign_up_on_a_username_instance_shows_the_new_accounts_recovery_kit() {
    let mut app = loaded_app(settings(), username_instance());
    assert!(app.session.username_sign_in);
    submit(&mut app);
    let effects = registered(&mut app);
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    // Made with the password just typed (`createRecoveryKitWithPasswordAndOpen`), with the
    // new session's token: the token is saved first.
    let kits = kit_requests(&effects);
    let [(_, ApiRequest::CreateRecoveryKit { sudo: Some(answer) })] = kits.as_slice() else {
        panic!("one kit request with the password, got {effects:?}");
    };
    let flaxative_core::admin::sudo::SudoAnswer::Password(password) = answer else {
        panic!("the password");
    };
    assert_eq!(password.expose_secret(), "correct horse battery staple");
    let saved = effects
        .iter()
        .position(|effect| matches!(effect, Effect::Persist(PersistOp::SaveToken(_))));
    let asked = effects.iter().position(|effect| {
        matches!(
            effect,
            Effect::Api {
                req: ApiRequest::CreateRecoveryKit { .. },
                ..
            }
        )
    });
    assert!(saved < asked);
    assert!(app.user_settings.account.kit_creating);

    // The answer opens the kit, a first one (not "replaced").
    let kit: fluxer_proto::models::RecoveryKit = serde_json::from_str(include_str!(
        "../../../fixtures/rest/account/recovery_kit_created.json"
    ))
    .expect("recovery_kit_created");
    app.apply(CoreEvent::Api(ApiResult::RecoveryKitCreated(kit)));
    let modal = app
        .user_settings
        .account
        .kit_modal
        .as_ref()
        .expect("the kit");
    assert!(!modal.replaced);
    assert!(!modal.saved);
    assert!(!app.user_settings.account.kit_creating);
    // Asked once only.
    assert!(kit_requests(&app.apply(CoreEvent::User(UserAction::WindowFocus(true)))).is_empty());
}

#[test]
fn a_kit_that_could_not_be_made_after_sign_up_says_so() {
    let mut app = loaded_app(settings(), username_instance());
    submit(&mut app);
    let effects = registered(&mut app);
    let (id, _) = kit_requests(&effects)[0];
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 500,
            code: None,
            message: "Internal Server Error".to_owned(),
        },
    });
    assert_eq!(
        app.admin.toast.as_deref(),
        Some(flaxative_core::settings::account::SIGNUP_KIT_ERROR)
    );
    assert!(app.user_settings.account.kit_modal.is_none());
    assert!(!app.user_settings.account.kit_creating);
}

#[test]
fn no_kit_is_offered_on_an_email_instance_or_without_an_account() {
    // E-mail instance: the kit is not this instance's (`offerRecoveryKit={usernameSignIn}`).
    let mut app = loaded_app(settings(), well_known());
    submit(&mut app);
    assert!(kit_requests(&registered(&mut app)).is_empty());
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));

    // An account waiting for approval, or a refusal: no account to make it for.
    let mut app = loaded_app(settings(), username_instance());
    submit(&mut app);
    let pending: RegisterResponse =
        serde_json::from_str(REGISTER_PENDING).expect("register_pending");
    assert!(kit_requests(&app.apply(CoreEvent::Api(ApiResult::Registered(pending)))).is_empty());
    let mut app = loaded_app(settings(), username_instance());
    submit(&mut app);
    app.apply(CoreEvent::Api(ApiResult::RegistrationRefused(under_age())));
    assert!(kit_requests(&registered(&mut app)).is_empty());
    assert!(app.user_settings.account.kit_modal.is_none());
}

#[test]
fn the_kit_password_is_not_in_debug_output() {
    let mut app = loaded_app(settings(), username_instance());
    submit(&mut app);
    let printed = format!("{:?}", app.session);
    assert!(
        !printed.contains("correct horse battery staple"),
        "{printed}"
    );
}

/// #1550: a registration link (`fluxer://register?registration_url=<code>`) opens the form on
/// a closed instance; signing in instead forgets the code, and the notice is back.
#[test]
fn a_registration_link_opens_the_form_on_a_closed_instance_until_it_is_left() {
    let mut app = new_app();
    let closed = well_known_with(
        serde_json::json!({"mode": "closed", "admin_registration_urls_enabled": true}),
        false,
    );
    app.apply(CoreEvent::User(UserAction::Shell(
        flaxative_core::shell::ShellAction::Link(
            "fluxer://register?registration_url=code-1".to_owned(),
        ),
    )));
    assert!(app.session.registration.open);
    assert!(matches!(app.session.auth, Auth::Discovering));
    app.apply(CoreEvent::Api(ApiResult::Discover(closed)));
    assert!(!app.session.registration.closed());

    app.apply(CoreEvent::User(UserAction::CloseRegistration));
    assert!(app.session.registration.link.is_none());
    app.apply(CoreEvent::User(UserAction::OpenRegistration));
    assert!(app.session.registration.closed());
}
