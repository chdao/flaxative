//! Settings, the app side, in another language (i18n plan Task 13): the navigation and the
//! page's title, Profile, Appearance, Themes, Accessibility, Chat, Advanced, Notifications'
//! text-to-speech section, Desktop app, Appearance → Streaming privacy and the gate it puts
//! over the account pages draw their texts in the interface language, with a French test
//! catalogue (translations from the original's `fr` catalogue, the client's own strings
//! translated here), while what comes from the account (a name) is shown as it is; the
//! sentences built with `format!` are ICU messages that write today's English.

use std::sync::LazyLock;

use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey};
use flaxative_core::{App, CoreEvent, SettingsTab, UserAction};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::screens::settings::{self, State, accessibility, profile, themes};

mod common;
mod headless;

use common::user;
use headless::Harness;

/// French, as the original's `fr` catalogue has these messages (the client's own strings
/// translated for the test).
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    let plain = [
        // The navigation, its group headings and the page's title.
        ("App settings", "Paramètres de l’application"),
        ("Appearance", "Apparence"),
        ("Accessibility", "Accessibilité"),
        ("Chat", "Discussion"),
        ("Advanced", "Avancé"),
        ("Desktop app", "Application de bureau"),
        // The client's own.
        ("Other settings", "Autres paramètres"),
        ("Not available in Flaxative yet.", "Pas encore disponible dans Flaxative."),
        // Appearance and Themes.
        ("Channel list", "Liste des salons"),
        ("Chat font size", "Taille de la police du chat"),
        ("Streaming privacy", "Confidentialité de la diffusion"),
        ("Base theme", "Thème de base"),
        (
            "Sync theme across devices",
            "Synchroniser le thème sur tous les appareils",
        ),
        // Accessibility.
        ("Always underline links", "Toujours souligner les liens"),
        ("Reduce motion", "Réduire les animations"),
        // Chat.
        ("Input", "Entrée"),
        ("Link previews", "Aperçus des liens"),
        ("Manage messages", "Gérer les messages"),
        (
            "Always show spoiler content in channels where you have the \"{manageMessagesPermissionLabel}\" permission",
            "Toujours afficher les spoilers dans les salons où vous avez la permission « {manageMessagesPermissionLabel} »",
        ),
        (
            "When uploaded directly to {productName}",
            "Lorsqu'il est importé directement dans {productName}",
        ),
        // Advanced.
        ("Developer mode", "Mode développeur"),
        (
            "Trust all external links",
            "Faire confiance à tous les liens externes",
        ),
        ("Media buttons", "Boutons médias"),
        // Notifications → Text-to-speech.
        (
            "Adjust playback speed in <0>Accessibility</0>.",
            "Ajuster la vitesse de lecture dans <0>Accessibilité</0>.",
        ),
        // Desktop app → Companion apps.
        ("Companion apps", "Applications compagnons"),
        ("Enable local status API", "Activer l'API de statut locale"),
        // Streaming privacy's gate.
        (
            "Streaming privacy on",
            "Confidentialité de la diffusion activée",
        ),
        (
            "Account and security details are hidden",
            "Les détails du compte et de la sécurité sont masqués",
        ),
        (
            "Open streaming privacy settings",
            "Ouvrir les paramètres de confidentialité de la diffusion",
        ),
        // Profile.
        ("Display name", "Nom affiché"),
        (
            "Profile customization for {selectedGuildName}",
            "Personnalisation du profil pour {selectedGuildName}",
        ),
        // The client's own sentences.
        (
            "The window follows {label}.",
            "La fenêtre suit {label}.",
        ),
        (
            "Downloading the voice model… {percent}%",
            "Téléchargement du modèle de voix… {percent} %",
        ),
    ]
    .map(|(source, translation)| Entry {
        context: None,
        source: source.to_owned(),
        translation: translation.to_owned(),
    });
    // Chat's sections, whose titles the original tells apart by a context.
    let sections =
        [("Display", "Affichage"), ("Input", "Saisie")].map(|(source, translation)| Entry {
            context: Some("chat-settings-section".to_owned()),
            source: source.to_owned(),
            translation: translation.to_owned(),
        });
    Catalogue::from_entries(plain.into_iter().chain(sections))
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

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

/// A signed-in store with its local settings loaded, `tab` open.
fn app_on(tab: SettingsTab) -> App {
    let mut app = common::app_with_history_in_zone(0, Vec::new());
    user(&mut app, UserAction::OpenSettings(Some(tab)));
    app
}

#[test]
fn navigation_and_title_are_translated() {
    let app = app_on(SettingsTab::Appearance);
    let english = texts(&app, &State::default());
    assert!(has(&english, "APP SETTINGS"), "{english:?}");
    let shown = french(|| texts(&app, &State::default()));
    // The group's heading, upper-cased as before; the tab in the navigation and as the
    // page's title.
    assert!(has(&shown, "PARAMÈTRES DE L’APPLICATION"), "{shown:?}");
    assert!(
        shown.iter().filter(|text| *text == "Apparence").count() >= 2,
        "{shown:?}"
    );
    assert!(
        has(&shown, "Accessibilité") && has(&shown, "Avancé"),
        "{shown:?}"
    );
    assert!(!has(&shown, "Appearance"), "{shown:?}");
    // The model keeps the source (it is compared, never shown as it is).
    let model = french(|| settings::model(&app));
    assert_eq!(model.title, "Appearance");
}

#[test]
fn placeholder_is_translated() {
    // The first tab whose page ends with "Other settings".
    let tab = flaxative_core::settings_tabs::TABS
        .into_iter()
        .find(|tab| {
            let app = app_on(*tab);
            has(&texts(&app, &State::default()), "Other settings")
        })
        .expect("a tab with settings not built");
    let app = app_on(tab);
    let shown = french(|| texts(&app, &State::default()));
    assert!(
        has(&shown, "Autres paramètres") && has(&shown, "Pas encore disponible dans Flaxative."),
        "{tab:?}: {shown:?}"
    );
}

#[test]
fn appearance_and_themes_are_translated() {
    let app = app_on(SettingsTab::Appearance);
    let shown = french(|| texts(&app, &State::default()));
    for label in [
        "Liste des salons",
        "Taille de la police du chat",
        "Confidentialité de la diffusion",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }

    let app = app_on(SettingsTab::Themes);
    let shown = french(|| texts(&app, &State::default()));
    assert!(
        has(&shown, "Thème de base") && has(&shown, "Synchroniser le thème sur tous les appareils"),
        "{shown:?}"
    );
}

#[test]
fn accessibility_is_translated() {
    let app = app_on(SettingsTab::Accessibility);
    let shown = french(|| texts(&app, &State::default()));
    for label in ["Toujours souligner les liens", "Réduire les animations"] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Always underline links"), "{shown:?}");
}

#[test]
fn chat_is_translated() {
    let app = app_on(SettingsTab::ChatSettings);
    let english = texts(&app, &State::default());
    for label in [
        "Display",
        "When uploaded directly to Fluxer",
        "Always show spoiler content in channels where you have the \"Manage messages\" permission",
    ] {
        assert!(has(&english, label), "{label}: {english:?}");
    }
    let shown = french(|| texts(&app, &State::default()));
    for label in [
        // The sections' titles take the original's context: "Saisie", not "Entrée".
        "Affichage",
        "Saisie",
        "Aperçus des liens",
        "Lorsqu'il est importé directement dans Fluxer",
        "Toujours afficher les spoilers dans les salons où vous avez la permission « Gérer les messages »",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Entrée"), "{shown:?}");
}

#[test]
fn advanced_is_translated() {
    let app = app_on(SettingsTab::AdvancedSettings);
    let shown = french(|| texts(&app, &State::default()));
    for label in [
        "Mode développeur",
        "Faire confiance à tous les liens externes",
        "Boutons médias",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
}

#[test]
fn notifications_text_to_speech_is_translated() {
    let app = app_on(SettingsTab::Notifications);
    let english = texts(&app, &State::default());
    // The callout's pieces, as before: the text, the link, the full stop.
    for piece in ["Adjust playback speed in", "Accessibility", "."] {
        assert!(has(&english, piece), "{piece}: {english:?}");
    }
    let shown = french(|| texts(&app, &State::default()));
    for piece in ["Ajuster la vitesse de lecture dans", "Accessibilité"] {
        assert!(has(&shown, piece), "{piece}: {shown:?}");
    }
}

#[test]
fn desktop_app_is_translated() {
    let app = app_on(SettingsTab::DesktopSettings);
    let shown = french(|| texts(&app, &State::default()));
    for label in [
        "Application de bureau",
        "Applications compagnons",
        "Activer l'API de statut locale",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
}

#[test]
fn streaming_privacy_gate_is_translated() {
    let mut app = app_on(SettingsTab::AccountSecurity);
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Local(LocalChange::Streamer(StreamerKey::Enabled, true)),
    )));
    let english = texts(&app, &State::default());
    assert!(
        has(&english, "Account and security details are hidden"),
        "{english:?}"
    );
    let shown = french(|| texts(&app, &State::default()));
    for label in [
        "Confidentialité de la diffusion activée",
        "Les détails du compte et de la sécurité sont masqués",
        "Ouvrir les paramètres de confidentialité de la diffusion",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
}

#[test]
fn profile_is_translated() {
    let app = app_on(SettingsTab::MyProfile);
    let shown = french(|| texts(&app, &State::default()));
    assert!(has(&shown, "Nom affiché"), "{shown:?}");
    assert!(!has(&shown, "Display name"), "{shown:?}");
}

#[test]
fn app_side_sentences() {
    // English as before.
    assert_eq!(
        profile::customization_title(Some("Ada's Lab")),
        "Profile customization for Ada's Lab"
    );
    assert_eq!(profile::customization_title(None), "Profile customization");
    assert_eq!(
        themes::follows_hint("elsewhere.example"),
        "The window follows elsewhere.example."
    );
    assert_eq!(
        accessibility::downloading(42),
        "Downloading the voice model… 42%"
    );
    assert_eq!(
        accessibility::TtsStatus::Downloading(7).text(),
        "Downloading the voice model… 7%"
    );

    // French; the community's name is the argument, as it is.
    french(|| {
        assert_eq!(
            profile::customization_title(Some("Ada's Lab")),
            "Personnalisation du profil pour Ada's Lab"
        );
        assert_eq!(
            themes::follows_hint("elsewhere.example"),
            "La fenêtre suit elsewhere.example."
        );
        assert_eq!(
            accessibility::downloading(42),
            "Téléchargement du modèle de voix… 42 %"
        );
    });
}
