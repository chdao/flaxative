//! "Forgot your password?" of the login screen (#1350), without a window: what the pages
//! show is `login::forgot::model(&App)`, what they emit is `login::update(..)`.

use std::time::Duration;

use flaxative_core::recovery::{LinkStep, Page, RecoveryAction};
use flaxative_core::settings::account::PASSWORD_LENGTH;
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, UserAction};
use flaxative_ui::screens::login::forgot::{
    self, KIT_PASSWORDS_DO_NOT_MATCH, Message, NOT_A_RESET_LINK, PASSWORDS_DO_NOT_MATCH,
};
use flaxative_ui::screens::login::{self, Form};
use fluxer_proto::errors::ApiErrorBody;
use fluxer_proto::{RecoverAccountResponse, WellKnown};
use secrecy::ExposeSecret;
use url::Url;

const INSTANCE: &str = "https://fluxer.example/";
const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const RECOVER_OK: &str = include_str!("../../../fixtures/rest/recover_ok.json");
const INVALID_KEY: &str = include_str!("../../../fixtures/errors/invalid_recovery_key.json");
const TOKEN: &str = "FixtureResetToken0123456789FixtureResetToken0123456789FixtureRes";
const KEY: &str = "RKQA-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0001";

fn today() -> time::Date {
    time::Date::from_calendar_date(2026, time::Month::November, 26).expect("a date")
}

fn send(form: &mut Form, message: Message, app: &mut App) -> Vec<UserAction> {
    let actions = login::update(form, login::Message::Forgot(message), app, today());
    for action in actions.clone() {
        app.apply(CoreEvent::User(action));
    }
    form.sync(app);
    actions
}

fn well_known(username: bool, email: bool) -> WellKnown {
    let text = WELL_KNOWN.replace("https://fluxer.forked.io", INSTANCE.trim_end_matches('/'));
    let mut value: serde_json::Value = serde_json::from_str(&text).expect("well_known");
    if username {
        value["features"]["account_identity"] = "username".into();
    }
    value["features"]["emails_enabled"] = email.into();
    serde_json::from_value(value).expect("a discovery document")
}

/// "Forgot your password?" pressed on the sign-in form, the instance discovered.
fn open(username: bool, email: bool) -> (App, Form) {
    let mut app = App::new(CoreConfig::new(Url::parse(INSTANCE).expect("a URL")));
    let mut form = Form::default();
    let actions = login::update(&mut form, login::Message::OpenForgot, &app, today());
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::Recovery(RecoveryAction::Open)]
        ),
        "{actions:?}"
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    assert!(login::model(&app).show_recovery);
    assert_eq!(
        forgot::model(&app).status_text,
        Some("Contacting the instance…")
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(
        username, email,
    ))));
    form.sync(&app);
    (app, form)
}

fn fill_kit(form: &mut Form, app: &mut App, confirm: &str) {
    send(form, Message::LoginChanged("charles ".to_owned()), app);
    send(
        form,
        Message::KeyPasted("rkqa test bbbb cccc dddd eeee ffff 0001".to_owned()),
        app,
    );
    send(
        form,
        Message::PasswordChanged("correct horse battery staple".to_owned()),
        app,
    );
    send(form, Message::ConfirmChanged(confirm.to_owned()), app);
}

#[test]
fn the_link_opens_the_typed_instances_recovery() {
    let app = App::new(CoreConfig::new(Url::parse(INSTANCE).expect("a URL")));
    let mut form = Form::default();
    login::update(
        &mut form,
        login::Message::InstanceChanged("other.example".to_owned()),
        &app,
        today(),
    );
    let actions = login::update(&mut form, login::Message::OpenForgot, &app, today());
    match actions.as_slice() {
        [
            UserAction::SetInstance(instance),
            UserAction::Recovery(RecoveryAction::Open),
        ] => assert_eq!(instance.as_str(), "https://other.example/"),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn a_username_instance_shows_the_kit_page() {
    let (app, _) = open(true, false);
    let model = forgot::model(&app);
    assert_eq!(model.page, Some(Page::Kit));
    assert!(!model.busy);
    let (app, _) = open(false, false);
    assert_eq!(forgot::model(&app).page, Some(Page::Link));
}

#[test]
fn the_kit_form_checks_the_passwords_first() {
    let (mut app, mut form) = open(true, false);
    // Nothing is sent while a field is empty.
    assert!(send(&mut form, Message::Submit, &mut app).is_empty());
    fill_kit(&mut form, &mut app, "correct horse battery stapl");
    assert!(send(&mut form, Message::Submit, &mut app).is_empty());
    // The kit page's own wording of the mismatch.
    assert_eq!(KIT_PASSWORDS_DO_NOT_MATCH, "Passwords do not match");
    send(
        &mut form,
        Message::ConfirmChanged("short".to_owned()),
        &mut app,
    );
    send(
        &mut form,
        Message::PasswordChanged("short".to_owned()),
        &mut app,
    );
    assert!(send(&mut form, Message::Submit, &mut app).is_empty());
    assert!(PASSWORD_LENGTH.contains("8 and 256"));
}

#[test]
fn the_kit_form_sends_the_formatted_key() {
    let (mut app, mut form) = open(true, false);
    fill_kit(&mut form, &mut app, "correct horse battery staple");
    let actions = send(&mut form, Message::Submit, &mut app);
    let [UserAction::Recovery(RecoveryAction::SubmitKit(kit))] = actions.as_slice() else {
        panic!("expected SubmitKit, got {actions:?}");
    };
    assert_eq!(kit.login, "charles");
    assert_eq!(kit.recovery_key.expose_secret(), KEY);
    assert_eq!(kit.password.expose_secret(), "correct horse battery staple");
    assert!(matches!(app.session.auth, Auth::Recovering));
    let model = forgot::model(&app);
    assert!(model.busy);
    assert_eq!(model.status_text, Some(forgot::RESETTING));
    // Nothing secret in the form's or the messages' Debug.
    let debug = format!("{form:?} {:?}", Message::KeyChanged(KEY.to_owned()));
    assert!(!debug.contains("RKQA"), "{debug}");
    assert!(!debug.contains("correct horse"), "{debug}");
}

#[test]
fn the_servers_errors_land_under_their_fields() {
    let (mut app, mut form) = open(true, false);
    fill_kit(&mut form, &mut app, "correct horse battery staple");
    send(&mut form, Message::Submit, &mut app);
    let body: ApiErrorBody = serde_json::from_str(INVALID_KEY).expect("fixture");
    app.apply(CoreEvent::Api(ApiResult::RecoveryRefused(body.errors)));
    let model = forgot::model(&app);
    assert_eq!(
        model.field_errors,
        vec![(
            "recovery_key".to_owned(),
            "Invalid username or recovery key.".to_owned()
        )]
    );
    assert_eq!(model.form_error, None);
    // What was typed stays for another try.
    assert_eq!(form.forgot().login(), "charles ");
}

#[test]
fn a_rate_limit_is_above_the_form() {
    let (mut app, mut form) = open(true, false);
    let in_flight = last_api_id(&mut app, &mut form);
    app.apply(CoreEvent::EffectFailed {
        id: in_flight,
        error: CoreError::RateLimited {
            retry_after: Duration::from_secs(90),
        },
    });
    assert_eq!(
        forgot::model(&app).form_error.as_deref(),
        Some("You're being rate limited. Wait 1 minute and 30 seconds before trying again.")
    );
}

/// Fills and sends the kit form; returns its request's id.
fn last_api_id(app: &mut App, form: &mut Form) -> flaxative_core::EffectId {
    fill_kit(form, app, "correct horse battery staple");
    let actions = login::update(form, login::Message::Forgot(Message::Submit), app, today());
    let mut id = None;
    for action in actions {
        for effect in app.apply(CoreEvent::User(action)) {
            if let flaxative_core::Effect::Api { id: sent, .. } = effect {
                id = Some(sent);
            }
        }
    }
    id.expect("a request")
}

#[test]
fn the_new_key_shows_then_done_signs_in() {
    let (mut app, mut form) = open(true, false);
    fill_kit(&mut form, &mut app, "correct horse battery staple");
    send(&mut form, Message::Submit, &mut app);
    let answer: RecoverAccountResponse = serde_json::from_str(RECOVER_OK).expect("fixture");
    app.apply(CoreEvent::Api(ApiResult::AccountRecovered(Box::new(
        answer,
    ))));
    form.sync(&app);
    // The form's secrets are gone once the key shows.
    assert!(form.forgot().holds_no_secret());
    let model = forgot::model(&app);
    assert_eq!(model.page, None);
    assert!(model.new_kit.as_ref().is_some_and(|kit| !kit.saved));
    assert!(!format!("{model:?}").contains("RKQB"));
    // "Copy" reads the key on the press only.
    assert_eq!(
        forgot::copy_text(&Message::CopyKey, &app)
            .as_ref()
            .map(ExposeSecret::expose_secret),
        Some("RKQB-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0002")
    );
    assert!(forgot::copy_text(&Message::Done, &app).is_none());
    assert!(
        send(&mut form, Message::Done, &mut app).len() == 1
            && matches!(app.session.auth, Auth::LoggedOut { .. }),
        "Done needs the tick"
    );
    send(&mut form, Message::SetSaved(true), &mut app);
    send(&mut form, Message::Done, &mut app);
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    assert!(forgot::copy_text(&Message::CopyKey, &app).is_none());
}

#[test]
fn back_to_sign_in_forgets_everything_typed() {
    let (mut app, mut form) = open(true, false);
    fill_kit(&mut form, &mut app, "correct horse battery staple");
    assert!(!form.forgot().holds_no_secret());
    let actions = send(&mut form, Message::Back, &mut app);
    assert!(matches!(
        actions.as_slice(),
        [UserAction::Recovery(RecoveryAction::Close)]
    ));
    assert!(form.forgot().holds_no_secret());
    assert!(!login::model(&app).show_recovery);
}

#[test]
fn leaving_the_page_some_other_way_forgets_it_too() {
    let (mut app, mut form) = open(true, false);
    fill_kit(&mut form, &mut app, "correct horse battery staple");
    app.apply(CoreEvent::User(UserAction::Recovery(RecoveryAction::Close)));
    form.sync(&app);
    assert!(form.forgot().holds_no_secret());
}

#[test]
fn the_link_page_checks_the_pasted_link() {
    let (mut app, mut form) = open(true, false);
    send(&mut form, Message::UseLink, &mut app);
    assert_eq!(forgot::model(&app).page, Some(Page::Link));
    send(
        &mut form,
        Message::LinkChanged("hello".to_owned()),
        &mut app,
    );
    send(&mut form, Message::Submit, &mut app);
    assert_eq!(
        forgot::model(&app).link_error.as_deref(),
        Some(NOT_A_RESET_LINK)
    );
    send(
        &mut form,
        Message::LinkChanged(format!("https://elsewhere.example/reset#token={TOKEN}")),
        &mut app,
    );
    send(&mut form, Message::Submit, &mut app);
    assert_eq!(
        forgot::model(&app).link_error.as_deref(),
        Some(
            "This reset link is for another instance (elsewhere.example). Open it on that \
             instance's sign-in screen."
        )
    );
    send(
        &mut form,
        Message::LinkChanged(format!("{INSTANCE}reset#token={TOKEN}")),
        &mut app,
    );
    let actions = send(&mut form, Message::Submit, &mut app);
    assert!(matches!(
        actions.as_slice(),
        [UserAction::Recovery(RecoveryAction::CheckLink { .. })]
    ));
    // The field no longer holds the link.
    assert!(form.forgot().holds_no_secret());
    assert_eq!(forgot::model(&app).link_step, LinkStep::Checking);
    app.apply(CoreEvent::Api(ApiResult::ResetTokenChecked { valid: true }));
    send(
        &mut form,
        Message::PasswordChanged("correct horse battery staple".to_owned()),
        &mut app,
    );
    send(
        &mut form,
        Message::ConfirmChanged("correct horse battery stapler".to_owned()),
        &mut app,
    );
    assert!(send(&mut form, Message::Submit, &mut app).is_empty());
    assert_eq!(PASSWORDS_DO_NOT_MATCH, "The passwords don't match.");
    send(
        &mut form,
        Message::ConfirmChanged("correct horse battery staple".to_owned()),
        &mut app,
    );
    let actions = send(&mut form, Message::Submit, &mut app);
    assert!(matches!(
        actions.as_slice(),
        [UserAction::Recovery(RecoveryAction::SubmitReset { .. })]
    ));
}

/// An instance that sends email (#1461): the email page, "Send reset link" with the address
/// typed, any failure as the original's one line under the field, then "Check your email";
/// "I have a reset link" is the link's page, whose "Request a new reset link" comes back.
#[test]
fn an_email_instance_asks_for_the_reset_email() {
    let (mut app, mut form) = open(false, true);
    let model = forgot::model(&app);
    assert_eq!(model.page, Some(Page::Email));
    assert!(model.emails_enabled && !model.username_sign_in && !model.email_sent);
    assert!(
        send(&mut form, Message::Submit, &mut app).is_empty(),
        "no address"
    );
    send(
        &mut form,
        Message::EmailChanged("charles@example.com".to_owned()),
        &mut app,
    );
    let actions = login::update(
        &mut form,
        login::Message::Forgot(Message::Submit),
        &app,
        today(),
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::Recovery(RecoveryAction::RequestEmail(request))]
                if request.email == "charles@example.com"
        ),
        "{actions:?}"
    );
    let effects = app.apply(CoreEvent::User(actions[0].clone()));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            flaxative_core::Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the request");
    assert!(forgot::model(&app).busy);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::RateLimited {
            retry_after: Duration::from_secs(30),
        },
    });
    let model = forgot::model(&app);
    assert_eq!(model.form_error, None);
    assert_eq!(
        model.field_errors,
        [("email".to_owned(), forgot::SEND_FAILED.to_owned())]
    );
    send(&mut form, Message::Submit, &mut app);
    app.apply(CoreEvent::Api(ApiResult::ResetEmailSent));
    let model = forgot::model(&app);
    assert!(model.email_sent && !model.busy);
    assert!(
        send(&mut form, Message::Submit, &mut app).is_empty(),
        "sent once"
    );
    send(&mut form, Message::UseLink, &mut app);
    assert_eq!(forgot::model(&app).page, Some(Page::Link));
    send(&mut form, Message::UseKit, &mut app);
    let model = forgot::model(&app);
    assert_eq!(model.page, Some(Page::Email));
    assert!(!model.email_sent);
    // "Register": the registration form instead.
    let actions = send(&mut form, Message::Register, &mut app);
    assert!(matches!(
        actions.as_slice(),
        [
            UserAction::Recovery(RecoveryAction::Close),
            UserAction::OpenRegistration
        ]
    ));
    assert_eq!(forgot::model(&app).page, None);
}

#[test]
fn every_page_names_the_instance() {
    let (mut app, mut form) = open(true, false);
    assert_eq!(forgot::model(&app).host, "fluxer.example");
    assert_eq!(
        forgot::INSTANCE_LINE.replace("{host}", &forgot::model(&app).host),
        "Instance: fluxer.example"
    );
    send(&mut form, Message::UseLink, &mut app);
    assert_eq!(forgot::model(&app).host, "fluxer.example");
    // A port the URL names is part of it.
    let mut app = App::new(CoreConfig::new(
        Url::parse("http://127.0.0.1:4567/").expect("a URL"),
    ));
    app.apply(CoreEvent::User(UserAction::Recovery(RecoveryAction::Open)));
    assert_eq!(forgot::model(&app).host, "127.0.0.1:4567");
}

#[test]
fn the_ui_sends_no_other_origins() {
    let (mut app, mut form) = open(true, false);
    send(&mut form, Message::UseLink, &mut app);
    send(
        &mut form,
        Message::LinkChanged(format!("{INSTANCE}reset#token={TOKEN}")),
        &mut app,
    );
    let actions = login::update(
        &mut form,
        login::Message::Forgot(Message::Submit),
        &app,
        today(),
    );
    let [UserAction::Recovery(RecoveryAction::CheckLink { others, .. })] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert!(others.is_empty(), "the client fills them");
}
