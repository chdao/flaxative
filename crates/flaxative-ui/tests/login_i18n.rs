//! The login and start-up screens in another language (i18n plan Task 11): each screen's
//! texts go through the interface language, with a French test catalogue (translations from
//! the original's `fr` catalogue where it has the message), while what comes from the
//! instance or the fixture (a host, a name) is shown as it is; the hand-written plurals are
//! ICU messages that write today's English.

use std::sync::LazyLock;
use std::time::Duration;

use flaxative_core::UserAction;
use flaxative_core::browser_signin::{BrowserAction, BrowserFailure};
use flaxative_core::recovery::RecoveryAction;
use flaxative_core::{ApiResult, App, Auth, AuthError, CoreConfig, CoreEvent, RegistrationError};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::screens::login::{self, Form};
use flaxative_ui::screens::startup::{self, StartupModel};
use fluxer_proto::WellKnown;
use url::Url;

mod headless;
use headless::Harness;

const INSTANCE: &str = "https://fluxer.example/";
const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");

/// French, as the original's `fr` catalogue has these messages; the client's own messages
/// in it are this test's.
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_entries(
        [
            ("Welcome back", "Bon retour"),
            ("Password", "Mot de passe"),
            ("Need an account?", "Besoin d'un compte ?"),
            ("Register", "S'inscrire"),
            ("Sign in with your browser", "Se connecter avec votre navigateur"),
            ("Two-factor authentication", "Authentification à deux facteurs"),
            ("Verify", "Vérifier"),
            ("Continue in your browser", "Continuer dans votre navigateur"),
            ("Cancel", "Annuler"),
            (
                "Asking {host} for a sign-in code…",
                "Demande d'un code de connexion à {host}…",
            ),
            ("Create an account", "Créer un compte"),
            ("Create account", "Créer un compte"),
            ("Recover your account", "Récupérez votre compte"),
            ("Username", "Nom d'utilisateur"),
            ("Recovery key", "Clé de récupération"),
            ("Instance: {host}", "Instance : {host}"),
            ("Connection issues?", "Problèmes de connexion ?"),
            (
                "Connection issues with {host}?",
                "Problèmes de connexion avec {host} ?",
            ),
            ("Log out", "Se déconnecter"),
            (
                "After careful consideration, we have decided we did, in fact, need loading lines.",
                "Après mûre réflexion, nous avons décidé qu'il nous fallait bien des phrases de chargement.",
            ),
            (
                "You're being rate limited. Wait {duration} before trying again.",
                "Vous êtes soumis à une limitation de débit. Veuillez patienter {duration} avant de réessayer.",
            ),
            (
                "{seconds, plural, one {# second} other {# seconds}}",
                "{seconds, plural, one {# seconde} many {# secondes} other {# secondes}}",
            ),
            (
                "{minutes, plural, one {# minute} other {# minutes}}",
                "{minutes, plural, one {# minute} many {# minutes} other {# minutes}}",
            ),
            (
                "{minutes, plural, one {# minute} other {# minutes}} and {seconds, plural, one {# second} other {# seconds}}",
                "{minutes, plural, one {# minute} many {# minutes} other {# minutes}} et {seconds, plural, one {# seconde} many {# secondes} other {# secondes}}",
            ),
            (
                "{seconds, plural, other {Too many sign-in attempts. Try again in # seconds.}}",
                "{seconds, plural, one {Trop de tentatives de connexion. Réessayez dans # seconde.} other {Trop de tentatives de connexion. Réessayez dans # secondes.}}",
            ),
        ]
        .map(|(source, translation)| Entry {
            context: None,
            source: source.to_owned(),
            translation: translation.to_owned(),
        }),
    )
});

fn french<T>(f: impl FnOnce() -> T) -> T {
    flaxative_i18n::with_catalogue("fr", &FRENCH, f)
}

fn today() -> time::Date {
    time::Date::from_calendar_date(2026, time::Month::December, 7).expect("a date")
}

fn app() -> App {
    App::new(CoreConfig::new(Url::parse(INSTANCE).expect("a URL")))
}

/// The discovery document of the test instance; `username`: people sign in with a username.
fn well_known(username: bool) -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "wss://fluxer.example")
        .replace("https://fluxer.forked.io", "https://fluxer.example");
    let mut value: serde_json::Value = serde_json::from_str(&text).expect("well_known");
    value["registration"] = serde_json::json!({ "mode": "open" });
    if username {
        value["features"]["account_identity"] = "username".into();
    }
    serde_json::from_value(value).expect("a discovery document")
}

fn apply_all(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

/// The texts of the login screen of `app` with `form`, built and laid out in the current
/// language.
fn login_texts(app: &App, form: &Form) -> Vec<String> {
    let mut harness = Harness::sized(iced::Size::new(1280.0, 720.0));
    let model = login::model(app);
    let registration = login::register::model(app, today());
    let mut frame = harness.frame(login::view(&model, &registration, form));
    harness.texts(&mut frame)
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

#[test]
fn login_is_translated() {
    let app = app();
    let form = Form::default();
    let english = login_texts(&app, &form);
    let texts = french(|| login_texts(&app, &form));
    for (source, translated) in [
        ("Welcome back", "Bon retour"),
        ("Password", "Mot de passe"),
        ("Need an account?", "Besoin d'un compte ?"),
        ("Register", "S'inscrire"),
        (
            "Sign in with your browser",
            "Se connecter avec votre navigateur",
        ),
    ] {
        assert!(has(&english, source), "{source:?} in {english:?}");
        assert!(has(&texts, translated), "{translated:?} in {texts:?}");
        assert!(!has(&texts, source), "{source:?} still in {texts:?}");
    }
    // A message without a French entry stays in English.
    assert!(has(&texts, "Log in"), "{texts:?}");
    // The same screen in English afterwards: the language did not leak.
    assert_eq!(login_texts(&app, &form), english);
}

#[test]
fn login_errors_are_translated_and_keep_the_instance_detail() {
    let mut app = app();
    app.session.auth = Auth::LoggedOut {
        error: Some(AuthError::Network("connection refused".to_owned())),
    };
    let english = login::model(&app).error_text.expect("an error");
    assert_eq!(english, "Could not reach the instance: connection refused");
    // No French entry: the English message, with the detail.
    assert_eq!(french(|| login::model(&app).error_text), Some(english));
}

#[test]
fn totp_step_is_translated() {
    let mut app = app();
    app.session.auth = Auth::AwaitingTotp {
        ticket: "ticket".to_owned(),
    };
    let texts = french(|| login_texts(&app, &Form::default()));
    assert!(has(&texts, "Authentification à deux facteurs"), "{texts:?}");
    assert!(has(&texts, "Vérifier"), "{texts:?}");
}

#[test]
fn browser_card_is_translated_and_keeps_the_host() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::BrowserSignIn(
        BrowserAction::Start { login: None },
    )));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(false))));
    assert!(matches!(app.session.auth, Auth::Browser));
    assert!(app.session.browser.code.is_none());
    let texts = french(|| login_texts(&app, &Form::default()));
    assert!(has(&texts, "Continuer dans votre navigateur"), "{texts:?}");
    assert!(
        has(&texts, "Demande d'un code de connexion à fluxer.example…"),
        "{texts:?}"
    );
    assert!(has(&texts, "Annuler"), "{texts:?}");
}

/// The registration form, open on the test instance.
fn registration() -> App {
    let mut app = app();
    let mut form = Form::default();
    let actions = login::update(&mut form, login::Message::OpenRegistration, &app, today());
    apply_all(&mut app, actions);
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(false))));
    assert!(login::model(&app).show_registration);
    app
}

#[test]
fn registration_is_translated() {
    let app = registration();
    let texts = french(|| login_texts(&app, &Form::default()));
    // The title and the button: one French message for two English ones.
    assert_eq!(
        texts
            .iter()
            .filter(|text| *text == "Créer un compte")
            .count(),
        2,
        "{texts:?}"
    );
    assert!(has(&texts, "Mot de passe"), "{texts:?}");
    assert!(!has(&texts, "Create an account"), "{texts:?}");
}

/// The registration form's rate limit, for a wait of `seconds`.
fn rate_limited(seconds: u64) -> String {
    let mut app = registration();
    app.session.registration.error =
        Some(RegistrationError::RateLimited(Duration::from_secs(seconds)));
    login::register::model(&app, today())
        .form_error
        .expect("the rate limit")
}

#[test]
fn registration_plurals() {
    let wait =
        |duration: &str| format!("You're being rate limited. Wait {duration} before trying again.");
    // Today's English, word for word.
    assert_eq!(rate_limited(1), wait("1 second"));
    assert_eq!(rate_limited(45), wait("45 seconds"));
    assert_eq!(rate_limited(60), wait("1 minute"));
    assert_eq!(rate_limited(180), wait("3 minutes"));
    assert_eq!(rate_limited(61), wait("1 minute and 1 second"));
    assert_eq!(rate_limited(125), wait("2 minutes and 5 seconds"));
    // French: its own forms, and its own "and".
    let attendre = |duration: &str| {
        format!(
            "Vous êtes soumis à une limitation de débit. Veuillez patienter {duration} avant de \
             réessayer."
        )
    };
    assert_eq!(french(|| rate_limited(1)), attendre("1 seconde"));
    assert_eq!(french(|| rate_limited(45)), attendre("45 secondes"));
    assert_eq!(french(|| rate_limited(60)), attendre("1 minute"));
    assert_eq!(
        french(|| rate_limited(125)),
        attendre("2 minutes et 5 secondes")
    );
}

#[test]
fn browser_sign_in_plurals() {
    let mut app = app();
    let attempts = |app: &mut App, seconds: u64| {
        app.session.auth = Auth::LoggedOut {
            error: Some(AuthError::Browser(BrowserFailure::TooManyAttempts {
                retry_after: Some(Duration::from_secs(seconds)),
            })),
        };
        login::model(app).error_text.expect("an error")
    };
    // Today's English, "1 seconds" included (a `parity` issue, not this task's to change).
    assert_eq!(
        attempts(&mut app, 1),
        "Too many sign-in attempts. Try again in 1 seconds."
    );
    assert_eq!(
        attempts(&mut app, 30),
        "Too many sign-in attempts. Try again in 30 seconds."
    );
    assert_eq!(
        french(|| attempts(&mut app, 1)),
        "Trop de tentatives de connexion. Réessayez dans 1 seconde."
    );
    assert_eq!(
        french(|| attempts(&mut app, 30)),
        "Trop de tentatives de connexion. Réessayez dans 30 secondes."
    );
}

#[test]
fn recovery_is_translated_and_keeps_the_host() {
    let mut app = app();
    let mut form = Form::default();
    let actions = login::update(&mut form, login::Message::OpenForgot, &app, today());
    assert!(matches!(
        actions.as_slice(),
        [UserAction::Recovery(RecoveryAction::Open)]
    ));
    apply_all(&mut app, actions);
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(true))));
    form.sync(&app);
    let texts = french(|| login_texts(&app, &form));
    assert!(has(&texts, "Récupérez votre compte"), "{texts:?}");
    assert!(has(&texts, "Nom d'utilisateur"), "{texts:?}");
    assert!(has(&texts, "Clé de récupération"), "{texts:?}");
    assert!(has(&texts, "Instance : fluxer.example"), "{texts:?}");
}

fn startup_texts(model: &StartupModel) -> Vec<String> {
    let mut harness = Harness::sized(iced::Size::new(1280.0, 720.0));
    let mut frame = harness.frame(startup::view(model, Duration::ZERO, true));
    harness.texts(&mut frame)
}

#[test]
fn startup_is_translated_and_keeps_the_author() {
    let model = StartupModel {
        quote: startup::pick(1),
        connection_issues: true,
        host: None,
    };
    let texts = french(|| startup_texts(&model));
    assert!(
        has(
            &texts,
            "Après mûre réflexion, nous avons décidé qu'il nous fallait bien des phrases de \
             chargement."
        ),
        "{texts:?}"
    );
    // The author's name is not text.
    assert!(has(&texts, "VKY"), "{texts:?}");
    assert!(has(&texts, "Problèmes de connexion ?"), "{texts:?}");
    assert!(has(&texts, "Se déconnecter"), "{texts:?}");

    let elsewhere = model.with_host(Some("elsewhere.example".to_owned()));
    assert_eq!(
        french(|| elsewhere.issues_text()),
        "Problèmes de connexion avec elsewhere.example ?"
    );
    assert_eq!(
        elsewhere.issues_text(),
        "Connection issues with elsewhere.example?"
    );
}

/// The registration form's legal notice is drawn from `t_rich`'s parts, a link per tag
/// (`register::legal_notice`; rich text reports no texts to the harness). In English the
/// parts are exactly the spans it drew before, in each of its three cases.
#[test]
fn the_legal_notice_parts_are_the_former_spans() {
    use flaxative_i18n::{Part, t_rich};
    let text = |content: &str| Part::Text(content.to_owned());
    let tag = |index: u8, content: &str| Part::Tag(index, vec![text(content)]);
    assert_eq!(
        t_rich(
            "By creating an account, you agree to the <0>terms of service</0>. The <1>privacy \
             policy</1> explains how we handle your data.",
            &[]
        ),
        vec![
            text("By creating an account, you agree to the "),
            tag(0, "terms of service"),
            text(". The "),
            tag(1, "privacy policy"),
            text(" explains how we handle your data."),
        ]
    );
    assert_eq!(
        t_rich(
            "By creating an account, you agree to the <0>terms of service</0>.",
            &[]
        ),
        vec![
            text("By creating an account, you agree to the "),
            tag(0, "terms of service"),
            text("."),
        ]
    );
    assert_eq!(
        t_rich(
            "The <0>privacy policy</0> explains how we handle your data.",
            &[]
        ),
        vec![
            text("The "),
            tag(0, "privacy policy"),
            text(" explains how we handle your data."),
        ]
    );
}
