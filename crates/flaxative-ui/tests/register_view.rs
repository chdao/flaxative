//! The registration form of the login screen (#1349), without a window: what it shows is
//! `login::register::model(&App, today)`, what it emits is `login::update(..)`.

use std::time::Duration;

use flaxative_core::registration::FieldError;
use flaxative_core::{
    ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, RegistrationError, UserAction,
};
use flaxative_ui::screens::login::register::{
    self, CLOSED, CLOSED_WITH_LINKS, ENTER_REAL_DATE_OF_BIRTH, Message, PENDING_APPROVAL,
};
use flaxative_ui::screens::login::{self, CAPTCHA_MESSAGE, Form};
use fluxer_proto::WellKnown;
use secrecy::ExposeSecret;
use url::Url;

const INSTANCE: &str = "https://fluxer.example/";
const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const REGISTER_OK: &str = include_str!("../../../fixtures/rest/register_ok.json");

fn today() -> time::Date {
    time::Date::from_calendar_date(2026, time::Month::November, 25).expect("a date")
}

fn send(form: &mut Form, message: Message, app: &App) -> Vec<UserAction> {
    login::update(form, login::Message::Register(message), app, today())
}

fn model(app: &App) -> register::RegisterModel {
    register::model(app, today())
}

/// The discovery document with these registration settings and account identity.
fn well_known(mode: &str, admin_links: bool, collect_dob: bool, username: bool) -> WellKnown {
    let mut value: serde_json::Value = serde_json::from_str(WELL_KNOWN).expect("well_known");
    value["registration"] = serde_json::json!({
        "mode": mode,
        "admin_registration_urls_enabled": admin_links,
    });
    value["app_public"]["registration"]["collect_date_of_birth"] = collect_dob.into();
    if username {
        value["features"]["account_identity"] = "username".into();
    }
    serde_json::from_value(value).expect("a discovery document")
}

/// An app with the registration form open on an instance with `doc`.
fn open_with(doc: WellKnown) -> App {
    let mut app = App::new(CoreConfig::new(Url::parse(INSTANCE).expect("a URL")));
    let mut form = Form::default();
    let actions = login::update(&mut form, login::Message::OpenRegistration, &app, today());
    assert!(matches!(actions.as_slice(), [UserAction::OpenRegistration]));
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    assert!(login::model(&app).show_registration);
    assert!(model(&app).busy, "the settings are being fetched");
    app.apply(CoreEvent::Api(ApiResult::Discover(doc)));
    app
}

fn open() -> App {
    open_with(well_known("open", true, false, false))
}

/// A form with every field an e-mail instance asks for.
fn filled(app: &App) -> Form {
    let mut form = Form::default();
    for message in [
        Message::EmailChanged(" ada@example.com ".to_owned()),
        Message::GlobalNameChanged("Ada".to_owned()),
        Message::PasswordChanged("correct horse".to_owned()),
        Message::ConfirmPasswordChanged("correct horse".to_owned()),
    ] {
        // Only the names go to the store, for its username helpers (#1351).
        let actions = send(&mut form, message, app);
        assert!(
            actions
                .iter()
                .all(|action| matches!(action, UserAction::RegistrationNames { .. })),
            "{actions:?}"
        );
    }
    form
}

fn sent_form(actions: &[UserAction]) -> &flaxative_core::RegistrationForm {
    match actions {
        [.., UserAction::SubmitRegistration(form)] => form,
        other => panic!("expected SubmitRegistration, got {other:?}"),
    }
}

#[test]
fn the_sign_in_form_links_to_the_registration_form_and_back() {
    let mut app = open();
    let mut form = Form::default();
    let model = model(&app);
    assert_eq!(model.notice, None);
    assert!(!model.busy);
    assert!(!model.username_sign_in);
    assert!(!model.collect_date_of_birth);

    let actions = send(&mut form, Message::SignIn, &app);
    assert!(matches!(
        actions.as_slice(),
        [UserAction::CloseRegistration]
    ));
    app.apply(CoreEvent::User(UserAction::CloseRegistration));
    assert!(!login::model(&app).show_registration);
}

#[test]
fn create_account_sends_what_was_typed() {
    let app = open();
    let mut form = filled(&app);
    assert!(form.register().can_submit(&model(&app), true));
    let actions = send(&mut form, Message::Submit, &app);
    let sent = sent_form(&actions);
    assert_eq!(sent.email.as_deref(), Some("ada@example.com"));
    assert_eq!(sent.global_name.as_deref(), Some("Ada"));
    // Left blank: the server picks one.
    assert_eq!(sent.username, None);
    assert_eq!(sent.password.expose_secret(), "correct horse");
    assert_eq!(sent.date_of_birth, None);
}

#[test]
fn every_required_field_must_be_typed() {
    let app = open();
    let full = filled(&app);
    for missing in [
        Message::EmailChanged("  ".to_owned()),
        Message::PasswordChanged(String::new()),
        Message::ConfirmPasswordChanged(String::new()),
    ] {
        let mut form = full.clone();
        send(&mut form, missing, &app);
        assert!(!form.register().can_submit(&model(&app), true));
        assert!(send(&mut form, Message::Submit, &app).is_empty());
    }
    // The display name is optional.
    let mut form = full.clone();
    send(&mut form, Message::GlobalNameChanged(String::new()), &app);
    assert_eq!(
        sent_form(&send(&mut form, Message::Submit, &app)).global_name,
        None
    );
}

#[test]
fn different_passwords_are_caught_before_sending() {
    let app = open();
    let mut form = filled(&app);
    send(
        &mut form,
        Message::ConfirmPasswordChanged("correct horsf".to_owned()),
        &app,
    );
    assert!(send(&mut form, Message::Submit, &app).is_empty());
    assert!(form.register().passwords_differ());
    assert_eq!(
        register::PASSWORDS_DO_NOT_MATCH,
        "The passwords don't match."
    );
    send(
        &mut form,
        Message::ConfirmPasswordChanged("correct horse".to_owned()),
        &app,
    );
    assert!(!form.register().passwords_differ());
    assert!(!send(&mut form, Message::Submit, &app).is_empty());
}

/// Applies `actions` to `app`, then answers the discovery they started with `doc`.
fn apply_and_discover(app: &mut App, actions: Vec<UserAction>, doc: WellKnown) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    assert!(
        model(app).busy,
        "the new instance's settings are being fetched"
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(doc)));
}

#[test]
fn an_edited_instance_is_read_before_its_form_is_sent() {
    let mut app = open();
    let mut form = filled(&app);
    login::update(
        &mut form,
        login::Message::InstanceChanged("chat.example".to_owned()),
        &app,
        today(),
    );
    // The original shows a form only for an instance it has the settings of
    // (`AuthRuntimeTargetGate`): "Create account" first sets the instance and reads them.
    let actions = send(&mut form, Message::Submit, &app);
    match actions.as_slice() {
        [UserAction::SetInstance(url), UserAction::OpenRegistration] => {
            assert_eq!(url.as_str(), "https://chat.example/");
        }
        other => panic!("expected SetInstance then OpenRegistration, got {other:?}"),
    }
    // That instance collects the date of birth: the form now asks for it.
    apply_and_discover(&mut app, actions, well_known("open", true, true, false));
    assert_eq!(app.session.instance.as_str(), "https://chat.example/");
    assert!(model(&app).collect_date_of_birth);
    assert!(!form.register().can_submit(&model(&app), true));
    for message in [
        Message::MonthChanged("12".to_owned()),
        Message::DayChanged("10".to_owned()),
        Message::YearChanged("1990".to_owned()),
    ] {
        send(&mut form, message, &app);
    }
    // Same instance now: the form goes.
    let actions = send(&mut form, Message::Submit, &app);
    assert!(
        matches!(actions.as_slice(), [UserAction::SubmitRegistration(_)]),
        "got {actions:?}"
    );
    assert_eq!(
        sent_form(&actions).date_of_birth.as_deref(),
        Some("1990-12-10")
    );
    // A field that is not an instance blocks it.
    login::update(
        &mut form,
        login::Message::InstanceChanged("not a url at all".to_owned()),
        &app,
        today(),
    );
    assert!(send(&mut form, Message::Submit, &app).is_empty());
}

#[test]
fn a_username_instance_asks_for_a_username_and_no_email() {
    let app = open_with(well_known("open", true, false, true));
    assert!(model(&app).username_sign_in);
    let mut form = Form::default();
    for message in [
        Message::PasswordChanged("pw".to_owned()),
        Message::ConfirmPasswordChanged("pw".to_owned()),
    ] {
        send(&mut form, message, &app);
    }
    assert!(!form.register().can_submit(&model(&app), true));
    send(
        &mut form,
        Message::UsernameChanged("ada l".to_owned()),
        &app,
    );
    assert_eq!(
        form.register().username_error(),
        Some("Only letters, numbers, and underscores")
    );
    assert!(!form.register().can_submit(&model(&app), true));
    send(
        &mut form,
        Message::UsernameChanged(" ada_l ".to_owned()),
        &app,
    );
    let actions = send(&mut form, Message::Submit, &app);
    let sent = sent_form(&actions);
    assert_eq!(sent.email, None);
    assert_eq!(sent.username.as_deref(), Some("ada_l"));
}

#[test]
fn an_optional_username_is_checked_but_does_not_block() {
    let app = open();
    let mut form = filled(&app);
    send(&mut form, Message::UsernameChanged("a".repeat(33)), &app);
    assert_eq!(
        form.register().username_error(),
        Some("Username must be 32 characters or fewer")
    );
    // As in the original, only a required username blocks the button; the server answers.
    assert!(!send(&mut form, Message::Submit, &app).is_empty());
}

#[test]
fn the_date_of_birth_is_asked_when_the_instance_collects_it() {
    let app = open_with(well_known("open", true, true, false));
    assert!(model(&app).collect_date_of_birth);
    let mut form = filled(&app);
    assert!(!form.register().can_submit(&model(&app), true));

    // Only digits are kept, at most two (four for the year).
    for message in [
        Message::MonthChanged("2a".to_owned()),
        Message::DayChanged("30".to_owned()),
        Message::YearChanged("19901".to_owned()),
    ] {
        send(&mut form, message, &app);
    }
    // 30 February.
    assert_eq!(
        form.register().date_of_birth_error(today()),
        Some(ENTER_REAL_DATE_OF_BIRTH)
    );
    assert!(!form.register().can_submit(&model(&app), true));
    send(&mut form, Message::DayChanged("9".to_owned()), &app);
    assert_eq!(form.register().date_of_birth_error(today()), None);
    let actions = send(&mut form, Message::Submit, &app);
    assert_eq!(
        sent_form(&actions).date_of_birth.as_deref(),
        Some("1990-02-09")
    );
}

#[test]
fn a_closed_instance_shows_the_originals_notice() {
    let app = open_with(well_known("closed", true, false, false));
    assert_eq!(model(&app).notice, Some(CLOSED_WITH_LINKS));
    let mut form = filled(&app);
    assert!(send(&mut form, Message::Submit, &app).is_empty());

    let app = open_with(well_known("closed", false, false, false));
    assert_eq!(model(&app).notice, Some(CLOSED));
    assert_eq!(CLOSED, "Registration is currently closed.");
    assert_eq!(
        CLOSED_WITH_LINKS,
        "Registration is currently closed. Use a registration link from an admin to create an \
         account."
    );
}

#[test]
fn register_on_the_sign_in_form_opens_the_typed_instances_form() {
    // The saved instance is closed; the user typed an open one on the sign-in form.
    let mut app = open_with(well_known("closed", true, false, false));
    let mut form = Form::default();
    for action in send(&mut form, Message::SignIn, &app) {
        app.apply(CoreEvent::User(action));
    }
    assert!(!login::model(&app).show_registration);
    login::update(
        &mut form,
        login::Message::InstanceChanged("open.example".to_owned()),
        &app,
        today(),
    );
    let actions = login::update(&mut form, login::Message::OpenRegistration, &app, today());
    match actions.as_slice() {
        [UserAction::SetInstance(url), UserAction::OpenRegistration] => {
            assert_eq!(url.as_str(), "https://open.example/");
        }
        other => panic!("expected SetInstance then OpenRegistration, got {other:?}"),
    }
    // The closed instance's cached settings are not used: the open one's are read.
    apply_and_discover(&mut app, actions, well_known("open", true, false, true));
    let shown = model(&app);
    assert_eq!(shown.notice, None);
    assert!(shown.username_sign_in);
    assert_eq!(shown.instance, "https://open.example/");
}

#[test]
fn a_closed_instance_is_left_by_editing_the_instance_field() {
    let mut app = open_with(well_known("closed", false, false, false));
    let mut form = Form::default();
    assert_eq!(model(&app).notice, Some(CLOSED));
    // Enter without a change: nothing to do.
    assert!(send(&mut form, Message::Submit, &app).is_empty());
    login::update(
        &mut form,
        login::Message::InstanceChanged("open.example".to_owned()),
        &app,
        today(),
    );
    // Enter in the instance field reads the new instance, even under the closed notice.
    let actions = send(&mut form, Message::Submit, &app);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::SetInstance(_), UserAction::OpenRegistration]
        ),
        "got {actions:?}"
    );
    apply_and_discover(&mut app, actions, well_known("open", true, false, false));
    assert_eq!(model(&app).notice, None);
    assert!(login::model(&app).show_registration);
}

#[test]
fn an_account_waiting_for_approval_shows_the_notice() {
    let mut app = open_with(well_known("approval", true, false, false));
    assert_eq!(model(&app).notice, None);
    let mut form = filled(&app);
    for action in send(&mut form, Message::Submit, &app) {
        app.apply(CoreEvent::User(action));
    }
    let model_busy = model(&app);
    assert!(model_busy.busy);
    assert_eq!(model_busy.status_text, Some("Creating the account…"));
    app.apply(CoreEvent::Api(ApiResult::Registered(
        serde_json::from_str(include_str!("../../../fixtures/rest/register_pending.json"))
            .expect("register_pending"),
    )));
    assert_eq!(model(&app).notice, Some(PENDING_APPROVAL));
    assert_eq!(
        PENDING_APPROVAL,
        "Your account request is pending approval. You can sign in after an admin approves it."
    );
}

#[test]
fn server_errors_land_where_the_original_shows_them() {
    let mut app = open();
    app.session.registration.field_errors = vec![
        FieldError {
            path: "email".to_owned(),
            message: "Email is already in use.".to_owned(),
        },
        FieldError {
            path: "consent".to_owned(),
            message: "You must agree to the terms.".to_owned(),
        },
    ];
    let shown = model(&app);
    assert_eq!(
        shown.field_errors,
        [("email".to_owned(), "Email is already in use.".to_owned())]
    );
    // A field the form does not show: above the form rather than lost.
    assert_eq!(
        shown.form_error.as_deref(),
        Some("You must agree to the terms.")
    );

    app.session.registration.field_errors.clear();
    for (error, form_error, first_field) in [
        (
            RegistrationError::RateLimited(Duration::from_secs(75)),
            Some("You're being rate limited. Wait 1 minute and 15 seconds before trying again."),
            None,
        ),
        (
            RegistrationError::RateLimited(Duration::from_millis(400)),
            Some("You're being rate limited. Wait 1 second before trying again."),
            None,
        ),
        (
            RegistrationError::RateLimited(Duration::from_secs(120)),
            Some("You're being rate limited. Wait 2 minutes before trying again."),
            None,
        ),
        (
            RegistrationError::Refused("Registration is closed on this instance.".to_owned()),
            None,
            Some("Registration is closed on this instance."),
        ),
        (
            RegistrationError::CaptchaRequired,
            None,
            Some(CAPTCHA_MESSAGE),
        ),
        (
            RegistrationError::Network("connection refused".to_owned()),
            None,
            Some("Could not reach the instance: connection refused"),
        ),
    ] {
        app.session.registration.error = Some(error);
        let shown = model(&app);
        assert_eq!(shown.form_error.as_deref(), form_error);
        assert_eq!(shown.first_field_error.as_deref(), first_field);
    }
}

#[test]
fn a_failure_keeps_what_was_typed_and_success_forgets_it() {
    let mut app = open();
    let mut form = filled(&app);
    let actions = send(&mut form, Message::Submit, &app);
    let mut effects = Vec::new();
    for action in actions {
        effects.extend(app.apply(CoreEvent::User(action)));
    }
    assert!(matches!(app.session.auth, Auth::Registering));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the Register request");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("timed out".to_owned()),
    });
    form.sync(&app);
    assert!(form.register().can_submit(&model(&app), true));

    for action in send(&mut form, Message::Submit, &app) {
        app.apply(CoreEvent::User(action));
    }
    app.apply(CoreEvent::Api(ApiResult::Registered(
        serde_json::from_str(REGISTER_OK).expect("register_ok"),
    )));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    form.sync(&app);
    assert!(!form.register().can_submit(&model(&app), true));
    assert!(!format!("{form:?}").contains("correct horse"));
}

#[test]
fn nothing_secret_is_in_debug_output() {
    let app = open();
    let mut form = filled(&app);
    send(&mut form, Message::YearChanged("1990".to_owned()), &app);
    let text = format!("{form:?}");
    assert!(!text.contains("correct horse"), "{text}");
    assert!(!text.contains("ada@example.com"), "{text}");
    assert!(!text.contains("1990"), "{text}");
    for message in [
        Message::EmailChanged("ada@example.com".to_owned()),
        Message::PasswordChanged("correct horse".to_owned()),
        Message::ConfirmPasswordChanged("correct horse".to_owned()),
        Message::YearChanged("1990".to_owned()),
    ] {
        let text = format!("{:?}", login::Message::Register(message));
        assert!(!text.contains("correct horse"), "{text}");
        assert!(!text.contains("ada@example.com"), "{text}");
        assert!(!text.contains("1990"), "{text}");
    }
}

#[test]
fn the_legal_notice_links_open_in_the_browser() {
    let app = open();
    assert_eq!(model(&app).terms_url, None);
    assert_eq!(model(&app).privacy_url, None);

    let mut doc: serde_json::Value = serde_json::from_str(WELL_KNOWN).expect("well_known");
    doc["app_public"]["legal"] = serde_json::json!({
        "terms_url": "https://fluxer.example/terms",
        "privacy_url": "https://fluxer.example/privacy",
    });
    let app = open_with(serde_json::from_value(doc).expect("a discovery document"));
    let shown = model(&app);
    let terms = shown.terms_url.clone().expect("the terms");
    assert_eq!(terms.as_str(), "https://fluxer.example/terms");
    assert!(shown.privacy_url.is_some());
    let mut form = Form::default();
    let actions = send(&mut form, Message::OpenLink(terms.clone()), &app);
    assert!(matches!(actions.as_slice(), [UserAction::OpenUrl(url)] if *url == terms));
}

/// For a day after an under-age date of birth (#1352): "You need to be a little older to
/// have an account." above the form, and "Create account" sends nothing.
#[test]
fn an_age_blocked_machine_shows_the_notice_and_sends_nothing() {
    let mut app = open();
    let form = filled(&app);
    assert!(!model(&app).age_blocked);
    let mut settings = flaxative_core::LocalSettings::new(uuid::Uuid::nil(), String::new());
    // 2100-01-01: still blocked whenever this test runs.
    settings.age_block_until = fluxer_proto::Timestamp::from_unix_millis(4_102_444_800_000);
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings,
            cached_ready: None,
        },
    ));
    let blocked = model(&app);
    assert!(blocked.age_blocked);
    assert_eq!(
        register::AGE_BLOCKED,
        "You need to be a little older to have an account."
    );
    // The form stays (the original keeps its fields), but cannot be sent.
    assert_eq!(blocked.notice, None);
    assert!(!form.register().can_submit(&blocked, true));
    let mut form = form;
    assert!(send(&mut form, Message::Submit, &app).is_empty());
}

/// A sign-up on a username instance opens the new account's recovery kit over the screen
/// (#1352, `offerRecoveryKit`): a modal layer of the main screen, whose controls are the
/// Account page's ("Done" with the tick only).
#[test]
fn a_sign_up_on_a_username_instance_opens_the_recovery_kit_over_the_screen() {
    use flaxative_ui::screens::settings::{self, account::AccountMessage, recovery_kit_modal};

    let mut app = open_with(well_known("open", true, false, true));
    let mut form = Form::default();
    for message in [
        Message::UsernameChanged("ada".to_owned()),
        Message::PasswordChanged("correct horse".to_owned()),
        Message::ConfirmPasswordChanged("correct horse".to_owned()),
    ] {
        send(&mut form, message, &app);
    }
    for action in send(&mut form, Message::Submit, &app) {
        app.apply(CoreEvent::User(action));
    }
    let response: fluxer_proto::RegisterResponse =
        serde_json::from_str(REGISTER_OK).expect("register_ok");
    let effects = app.apply(CoreEvent::Api(ApiResult::Registered(response)));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api {
            req: flaxative_core::ApiRequest::CreateRecoveryKit { sudo: Some(_) },
            ..
        }
    )));
    assert!(!recovery_kit_modal::open_over_screen(&app));
    let kit: fluxer_proto::models::RecoveryKit = serde_json::from_str(include_str!(
        "../../../fixtures/rest/account/recovery_kit_created.json"
    ))
    .expect("recovery_kit_created");
    app.apply(CoreEvent::Api(ApiResult::RecoveryKitCreated(kit)));
    assert!(recovery_kit_modal::open_over_screen(&app));
    let local = flaxative_ui::app::Local::default();
    assert!(
        flaxative_ui::screens::main::open_modals(&local, &app)
            .contains(&flaxative_ui::screens::main::Modal::RecoveryKit)
    );
    // The tick, then "Done": the Account page's own actions.
    let mut state = settings::State::default();
    let mut press = |message: AccountMessage, app: &mut App| match settings::update_with(
        &mut state,
        settings::Message::Account(message),
        app,
    ) {
        settings::Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        other => panic!("an action, got {other:?}"),
    };
    press(AccountMessage::CloseKit, &mut app);
    assert!(
        recovery_kit_modal::open_over_screen(&app),
        "not without the tick"
    );
    press(AccountMessage::SetKitSaved(true), &mut app);
    press(AccountMessage::CloseKit, &mut app);
    assert!(!recovery_kit_modal::open_over_screen(&app));
}

/// The username helpers (#1351): the display name's suggestion while the username is empty
/// ("How about:"), a click filling the field; on an instance with unique usernames the
/// availability, "Create account" disabled while it is taken. Each request goes after its
/// delay, and an answer about a name no longer typed is dropped.
#[test]
fn username_suggestions_and_availability() {
    use flaxative_core::ApiRequest;
    use flaxative_core::registration::{AVAILABILITY_DELAY, Availability, SUGGESTION_DELAY};
    let mut app = open_with(well_known("open", false, false, true));
    assert!(app.session.unique_usernames);
    let mut form = Form::default();
    // Sends the message's actions to the store; the timer it started.
    let apply = |form: &mut Form, message: Message, app: &mut App| {
        let mut timers = Vec::new();
        for action in send(form, message, app) {
            for effect in app.apply(CoreEvent::User(action)) {
                if let Effect::Schedule { id, after } = effect {
                    timers.push((id, after));
                }
            }
        }
        timers
    };
    let fire = |app: &mut App, timer| -> Vec<ApiRequest> {
        app.apply(CoreEvent::Timer(timer))
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Api { req, .. } => Some(req),
                _ => None,
            })
            .collect()
    };
    let timers = apply(
        &mut form,
        Message::GlobalNameChanged("Charlie D.".to_owned()),
        &mut app,
    );
    let [(timer, after)] = timers.as_slice() else {
        panic!("one delay: {timers:?}");
    };
    assert_eq!(*after, SUGGESTION_DELAY);
    let sent = fire(&mut app, *timer);
    assert!(
        matches!(sent.as_slice(), [ApiRequest::UsernameSuggestions { global_name }] if global_name == "Charlie D."),
        "{sent:?}"
    );
    app.apply(CoreEvent::Api(ApiResult::UsernameSuggestions {
        global_name: "Charlie D.".to_owned(),
        suggestions: vec!["charlie_d".to_owned()],
    }));
    assert_eq!(model(&app).suggestion.as_deref(), Some("charlie_d"));
    // The click fills the field; the suggestion goes, the check waits for its delay.
    let timers = apply(
        &mut form,
        Message::UseSuggestion("charlie_d".to_owned()),
        &mut app,
    );
    let names = send(&mut form, Message::PasswordChanged(String::new()), &app);
    assert!(names.is_empty());
    assert!(
        matches!(
            send(&mut form, Message::GlobalNameChanged("Charlie D.".to_owned()), &app).as_slice(),
            [UserAction::RegistrationNames { username, .. }] if username == "charlie_d"
        ),
        "the field holds the suggestion"
    );
    assert_eq!(model(&app).suggestion, None);
    assert_eq!(model(&app).availability, Availability::Checking);
    let [(timer, after)] = timers.as_slice() else {
        panic!("one delay: {timers:?}");
    };
    assert_eq!(*after, AVAILABILITY_DELAY);
    let sent = fire(&mut app, *timer);
    assert!(
        matches!(sent.as_slice(), [ApiRequest::UsernameAvailability { username }] if username == "charlie_d"),
        "{sent:?}"
    );
    app.apply(CoreEvent::Api(ApiResult::UsernameAvailability {
        username: "charlie_d".to_owned(),
        available: false,
    }));
    for message in [
        Message::PasswordChanged("correct horse".to_owned()),
        Message::ConfirmPasswordChanged("correct horse".to_owned()),
    ] {
        send(&mut form, message, &app);
    }
    let shown = model(&app);
    assert_eq!(shown.availability, Availability::Taken);
    assert!(!form.register().can_submit(&shown, true), "taken");
    // Another name: the old answer says nothing about it, a stale one is dropped.
    let timers = apply(
        &mut form,
        Message::UsernameChanged("charlie_e".to_owned()),
        &mut app,
    );
    app.apply(CoreEvent::Api(ApiResult::UsernameAvailability {
        username: "charlie_d".to_owned(),
        available: true,
    }));
    assert_eq!(model(&app).availability, Availability::Checking);
    let sent = fire(&mut app, timers[0].0);
    assert_eq!(sent.len(), 1);
    app.apply(CoreEvent::Api(ApiResult::UsernameAvailability {
        username: "charlie_e".to_owned(),
        available: true,
    }));
    let shown = model(&app);
    assert_eq!(shown.availability, Availability::Available);
    assert!(form.register().can_submit(&shown, true));
    // A malformed username is not checked.
    let timers = apply(
        &mut form,
        Message::UsernameChanged("no way!".to_owned()),
        &mut app,
    );
    assert!(timers.is_empty(), "{timers:?}");
    assert_eq!(model(&app).availability, Availability::Idle);
}

/// On an instance with tags only the suggestions apply: nothing is checked.
#[test]
fn no_availability_check_with_tags() {
    let mut app = open();
    assert!(!app.session.unique_usernames);
    let mut form = Form::default();
    for action in send(
        &mut form,
        Message::UsernameChanged("charlie".to_owned()),
        &app,
    ) {
        let effects = app.apply(CoreEvent::User(action));
        assert!(effects.is_empty(), "{effects:?}");
    }
}
