//! Settings, the account side, in another language (i18n plan Task 12): Account, Accounts,
//! Security, Devices, Authorized apps, Privacy and their modals draw their texts in the
//! interface language, with a French test catalogue (translations from the original's `fr`
//! catalogue), while what comes from the account or the fixtures (an address, a passkey's
//! name, a host, a place) is shown as it is; the hand-written plurals are ICU messages that
//! write today's English.

use std::sync::LazyLock;

use flaxative_core::machine::AccountHealth;
use flaxative_core::media_urls::Avatar;
use flaxative_core::selectors::accounts::AccountRow;
use flaxative_core::settings::privacy::Remaining;
use flaxative_core::settings::{AccountAction, SettingsAction};
use flaxative_core::{AccountKey, ApiResult, App, CoreEvent, SettingsTab, UserAction};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::screens::settings::account::AccountMessage;
use flaxative_ui::screens::settings::accounts::{self, AccountsModel, RowModel};
use flaxative_ui::screens::settings::backup_codes_modal::{self, CodeRow, CodesView};
use flaxative_ui::screens::settings::totp_modal::{self, TotpView};
use flaxative_ui::screens::settings::{
    self, Message, Outcome, State, authorized_apps, devices, privacy,
};
use fluxer_proto::models::{AuthSession, OAuth2Authorization, Passkey};
use secrecy::SecretString;

mod common;
mod headless;
#[path = "common/account.rs"]
mod scenes;

use common::user;
use headless::Harness;
use scenes::{MASKED_EMAIL, PASSWORD_CHANGED_TEXT, account_app, kit_modal_app, kit_status};

const SESSIONS: &str = include_str!("../../../fixtures/rest/account/sessions.json");
const PASSKEYS: &str = include_str!("../../../fixtures/rest/account/passkeys.json");
const AUTHORIZATIONS: &str = include_str!("../../../fixtures/rest/account/authorizations.json");

/// French, as the original's `fr` catalogue has these messages.
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_entries(
        [
            ("Sign-in details", "Informations de connexion"),
            ("Danger zone", "Zone de danger"),
            ("Password", "Mot de passe"),
            ("Change password", "Changer le mot de passe"),
            ("Recovery kit", "Kit de récupération"),
            ("Log out", "Se déconnecter"),
            ("Disable account", "Désactiver le compte"),
            ("Delete account", "Supprimer le compte"),
            ("Last changed: {0}", "Dernière modification : {0}"),
            ("Email address", "Adresse e-mail"),
            ("Reveal", "Afficher"),
            ("Security", "Sécurité"),
            ("Passkeys", "Clés d'accès"),
            ("Current device", "Appareil actuel"),
            ("Other devices", "Autres appareils"),
            ("Revoke all apps", "Révoquer l’accès de toutes les applications"),
            ("Profile privacy", "Confidentialité du profil"),
            ("Who can see your full profile", "Qui peut voir votre profil complet"),
            ("Data export", "Exportation des données"),
            ("Export my data", "Exporter mes données"),
            ("What to include", "Éléments à inclure"),
            ("Add an account", "Ajouter un compte"),
            ("Active account", "Compte actif"),
            ("Expired", "Expiré"),
            ("Move down", "Déplacer vers le bas"),
            ("Update your password", "Mettre à jour votre mot de passe"),
            ("New password", "Nouveau mot de passe"),
            ("Cancel", "Annuler"),
            (
                "Disabling your account will sign you out of all sessions. You can re-enable your account at any time by signing in again.",
                "La désactivation de votre compte vous déconnectera de toutes les sessions. Vous pourrez le réactiver à tout moment en vous reconnectant.",
            ),
            ("Your recovery kit", "Votre kit de récupération"),
            ("Done", "Terminé"),
            ("Set up authenticator app", "Configurer l'application d'authentification"),
            ("Backup codes", "Codes de secours"),
            ("Copy", "Copier"),
            (
                "{count, plural, one {Revoke # app} other {Revoke # apps}}",
                "{count, plural, one {Révoquer l’accès de # application} other {Révoquer l’accès de # applications}}",
            ),
            (
                "{count, plural, one {Sign out # device} other {Sign out # devices}}",
                "{count, plural, one {Déconnecter # appareil} other {Déconnecter # appareils}}",
            ),
            (
                "This will sign out the selected {sessionCount, plural, one {device} other {devices}} from your account. You will need to sign in again on each device.",
                "Cela déconnectera de votre compte {sessionCount, plural, =1 {l’appareil sélectionné} other {les appareils sélectionnés}}. Vous devrez vous reconnecter sur chaque appareil.",
            ),
            ("Available again in {time}", "De nouveau disponible dans {time}"),
            (
                "{hours, plural, one {# hour} other {# hours}} and {minutes, plural, one {# minute} other {# minutes}}",
                "{hours, plural, one {# heure} other {# heures}} et {minutes, plural, one {# minute} other {# minutes}}",
            ),
            (
                "{seconds, plural, one {# second} other {# seconds}}",
                "{seconds, plural, one {# seconde} many {# secondes} other {# secondes}}",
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

/// The texts of the settings screen with `state`, in the current language.
fn texts(app: &App, state: &State) -> Vec<String> {
    let mut harness = Harness::sized(iced::Size::new(1280.0, 3200.0));
    let mut frame = harness.frame(settings::view_with(app, state));
    harness.texts(&mut frame)
}

/// The texts of `element`, in the current language.
fn texts_of<M: 'static>(
    element: impl FnOnce() -> flaxative_ui::Element<'static, M>,
) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(element());
    harness.texts(&mut frame)
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

/// The page's message through the screen's update, its action applied to the store.
fn send(app: &mut App, state: &mut State, message: Message) {
    settings::apply_local(state, &message);
    let actions = match settings::update_with(state, message, app) {
        Outcome::Action(action) => vec![action],
        Outcome::Actions(actions) => actions,
        _ => Vec::new(),
    };
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let _ = settings::sync(state, app);
}

/// The settings test app of `settings_security.rs`: logged in, a username instance, the
/// clock stopped.
fn security_app() -> App {
    let mut app = common::app_with_history(Vec::new());
    app.session.username_sign_in = true;
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            fluxer_proto::Timestamp::from_unix_millis(1_795_860_000_000).expect("a time"),
        ));
    app
}

#[test]
fn account_is_translated() {
    let mut app = account_app(true);
    kit_status(&mut app, true);
    let state = State::default();
    let english = texts(&app, &state);
    assert!(has(&english, PASSWORD_CHANGED_TEXT), "{english:?}");
    let shown = french(|| texts(&app, &state));
    for label in [
        "Informations de connexion",
        "Changer le mot de passe",
        "Kit de récupération",
        "Se déconnecter",
        "Zone de danger",
        "Désactiver le compte",
        "Supprimer le compte",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Sign-in details"), "{shown:?}");
    // The date is the message's argument (written in the language's formats).
    assert!(
        has(&shown, "Dernière modification : 02/10/2026 16:20"),
        "{shown:?}"
    );

    // An email instance: the masked address is the account's, as it is.
    let app = account_app(false);
    let shown = french(|| texts(&app, &state));
    assert!(has(&shown, "Adresse e-mail"), "{shown:?}");
    assert!(
        has(&shown, MASKED_EMAIL) && has(&shown, "Afficher"),
        "{shown:?}"
    );
}

#[test]
fn account_modals_are_translated() {
    // The password modal.
    let mut app = account_app(true);
    kit_status(&mut app, true);
    let mut state = State::default();
    send(
        &mut app,
        &mut state,
        Message::Account(AccountMessage::OpenPassword),
    );
    let shown = french(|| texts(&app, &state));
    for label in [
        "Mettre à jour votre mot de passe",
        "Nouveau mot de passe",
        "Annuler",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }

    // "Disable account".
    let mut app = account_app(true);
    let mut state = State::default();
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Account(AccountAction::OpenDisable),
    )));
    let _ = settings::sync(&mut state, &app);
    let shown = french(|| texts(&app, &state));
    assert!(
        has(
            &shown,
            "La désactivation de votre compte vous déconnectera de toutes les sessions. Vous pourrez le réactiver à tout moment en vous reconnectant."
        ),
        "{shown:?}"
    );

    // The new recovery kit: its key is the account's, as it is.
    let app = kit_modal_app();
    let shown = french(|| texts(&app, &State::default()));
    assert!(has(&shown, "Votre kit de récupération"), "{shown:?}");
    assert!(has(&shown, "Copier") && has(&shown, "Terminé"), "{shown:?}");
    assert!(has(&shown, "EXAM") && has(&shown, "RECO"), "{shown:?}");

    // The authenticator app's set-up and the backup codes.
    let totp = TotpView {
        setup: Some(None),
        code: SecretString::from(String::new()),
        error: None,
        submitting: false,
    };
    let shown = french(|| texts_of(|| totp_modal::view(&totp)));
    assert!(
        has(&shown, "Configurer l'application d'authentification"),
        "{shown:?}"
    );
    let codes = CodesView {
        codes: vec![CodeRow {
            code: "abcd-1234".to_owned(),
            consumed: false,
        }],
        regenerate_confirm: false,
        pending: false,
    };
    let shown = french(|| texts_of(|| backup_codes_modal::view(&codes)));
    assert!(has(&shown, "Codes de secours"), "{shown:?}");
}

#[test]
fn accounts_is_translated() {
    let row = |n: u32, username: &str, health: AccountHealth, front: bool| RowModel {
        row: AccountRow {
            key: AccountKey::from_stored(n).expect("a key"),
            username: username.to_owned(),
            avatar: None,
            host: "fluxer.example".to_owned(),
            health,
            front,
            can_move_up: n > 1,
            can_move_down: n < 2,
        },
        avatar: Avatar::Default(0),
    };
    let model = AccountsModel {
        rows: vec![
            row(1, "charlie", AccountHealth::Online, true),
            row(2, "otto", AccountHealth::Rejected, false),
        ],
    };
    let shown = french(|| texts_of(|| accounts::view(&model, None)));
    for label in [
        "Ajouter un compte",
        "Compte actif",
        "Expiré",
        "Déplacer vers le bas",
        "Se déconnecter",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(has(&shown, "charlie") && has(&shown, "otto"), "{shown:?}");
    assert!(has(&shown, "fluxer.example"), "{shown:?}");
}

#[test]
fn security_is_translated() {
    let mut app = security_app();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AccountSecurity)),
    );
    let passkeys: Vec<Passkey> = serde_json::from_str(PASSKEYS).expect("passkeys fixture");
    let name = passkeys.first().expect("a passkey").name.clone();
    app.apply(CoreEvent::Api(ApiResult::Passkeys(passkeys)));
    let shown = french(|| texts(&app, &State::default()));
    assert!(
        has(&shown, "Sécurité") && has(&shown, "Clés d'accès"),
        "{shown:?}"
    );
    assert!(has(&shown, &name), "{shown:?}");
}

#[test]
fn devices_and_apps_are_translated() {
    let mut app = security_app();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Devices)),
    );
    let sessions: Vec<AuthSession> = serde_json::from_str(SESSIONS).expect("sessions fixture");
    app.apply(CoreEvent::Api(ApiResult::Sessions(sessions)));
    let shown = french(|| texts(&app, &State::default()));
    assert!(
        has(&shown, "Appareil actuel") && has(&shown, "Autres appareils"),
        "{shown:?}"
    );
    assert!(
        has(&shown, "Exampleville, Example Region, Exampleland"),
        "{shown:?}"
    );

    let mut app = security_app();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AuthorizedApps)),
    );
    let apps: Vec<OAuth2Authorization> =
        serde_json::from_str(AUTHORIZATIONS).expect("authorizations fixture");
    let name = apps.first().expect("an app").application.name.clone();
    app.apply(CoreEvent::Api(ApiResult::Authorizations(apps)));
    let shown = french(|| texts(&app, &State::default()));
    assert!(
        has(&shown, "Révoquer l’accès de toutes les applications"),
        "{shown:?}"
    );
    assert!(has(&shown, &name), "{shown:?}");
}

#[test]
fn privacy_is_translated() {
    let mut app = common::app_with_history_in_zone(0, Vec::new());
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::PrivacySafety)),
    );
    let mut state = State::default();
    let shown = french(|| texts(&app, &state));
    for label in [
        "Confidentialité du profil",
        "Qui peut voir votre profil complet",
        "Exportation des données",
        "Exporter mes données",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    // The export's wizard.
    send(
        &mut app,
        &mut state,
        Message::Privacy(privacy::Message::ExportMyData),
    );
    let shown = french(|| texts(&app, &state));
    assert!(has(&shown, "Éléments à inclure"), "{shown:?}");
}

#[test]
fn account_side_plurals() {
    // English as before.
    assert_eq!(authorized_apps::revoke_n(1), "Revoke 1 app");
    assert_eq!(authorized_apps::revoke_n(3), "Revoke 3 apps");
    assert_eq!(
        authorized_apps::revoke_description(1),
        "This will revoke access for the selected application. They will no longer be able to access your account."
    );
    assert_eq!(
        authorized_apps::revoke_description(2),
        "This will revoke access for the selected applications. They will no longer be able to access your account."
    );
    assert_eq!(devices::sign_out_n(1), "Sign out 1 device");
    assert_eq!(devices::sign_out_n(0), "Sign out 0 devices");
    assert_eq!(
        devices::sign_out_description(1),
        "This will sign out the selected device from your account. You will need to sign in again on each device."
    );
    assert_eq!(
        devices::sign_out_description(4),
        "This will sign out the selected devices from your account. You will need to sign in again on each device."
    );
    let left = |hours, minutes, seconds| Remaining {
        hours,
        minutes,
        seconds,
    };
    assert_eq!(
        privacy::available_again(left(1, 1, 0)),
        "Available again in 1 hour and 1 minute"
    );
    assert_eq!(
        privacy::available_again(left(2, 0, 0)),
        "Available again in 2 hours"
    );
    assert_eq!(
        privacy::available_again(left(0, 0, 1)),
        "Available again in 1 second"
    );

    // French, with its own plural rules.
    french(|| {
        assert_eq!(
            authorized_apps::revoke_n(2),
            "Révoquer l’accès de 2 applications"
        );
        assert_eq!(devices::sign_out_n(1), "Déconnecter 1 appareil");
        assert_eq!(
            devices::sign_out_description(1),
            "Cela déconnectera de votre compte l’appareil sélectionné. Vous devrez vous reconnecter sur chaque appareil."
        );
        assert_eq!(
            privacy::available_again(left(3, 1, 0)),
            "De nouveau disponible dans 3 heures et 1 minute"
        );
        assert_eq!(
            privacy::available_again(left(0, 0, 0)),
            "De nouveau disponible dans 0 seconde"
        );
    });
}
