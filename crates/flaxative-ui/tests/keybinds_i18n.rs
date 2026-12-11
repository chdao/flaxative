//! Settings → Keybinds in another language (i18n plan Task 15): "Custom shortcuts", the
//! actions' labels, "Default shortcuts" with its sections and the fixed table's labels, the key
//! caps (the original's key names, with their `keyboard-key-name` and `mouse-button-name`
//! contexts), "Conflicts with {conflictLabel}" and "System-wide shortcuts" draw their texts
//! in the interface language, with a French test catalogue (translations from the original's
//! `fr` catalogue, the client's own strings translated here); the models keep the source
//! text, and English is as before.

use std::sync::LazyLock;

use flaxative_core::shell::{
    Desktop, Env, KeyCombo, PortalSupport, PortalUpdate, SessionType, ShellEvent,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, LocalSettings, PersistResult, SettingsTab, UserAction,
};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::keybinds::{Chord, Key};
use flaxative_ui::screens::settings::keybinds::{
    self, chord_caps, combo_caps, conflict_text, defaults_model,
};
use flaxative_ui::screens::settings::{self, State};
use fluxer_proto::GatewayEvent;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

mod headless;

use headless::Harness;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The context of the original's key names.
const KEY_NAME: &str = "keyboard-key-name";
/// The context of the original's mouse button names.
const MOUSE_BUTTON_NAME: &str = "mouse-button-name";

/// French, as the original's `fr` catalogue has these messages (the client's own strings
/// translated for the test).
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    let plain = [
        // The fixed table's sections and labels.
        ("Navigation", "Navigation"),
        ("Chat", "Discussion"),
        ("Switch between channels", "Changer de salon"),
        ("Mark channel as read", "Marquer le salon comme lu"),
        // The actions of the custom list (the core's labels).
        ("Toggle voice activity", "Activer/désactiver l'activité vocale"),
        ("Disconnect from voice", "Se déconnecter de l'appel vocal"),
        ("Conflicts with {conflictLabel}", "Conflit avec {conflictLabel}"),
        // The modifiers and the keys without a context.
        ("Shift", "Maj"),
        ("Enter", "Entrée"),
        ("Esc", "Échap"),
        // The same English as the key's name, without its context: never used for a key.
        ("Home", "Accueil"),
        // The client's own.
        ("Custom shortcuts", "Raccourcis personnalisés"),
        ("Default shortcuts", "Raccourcis par défaut"),
        ("Add shortcut", "Ajouter un raccourci"),
        ("No shortcut set", "Aucun raccourci défini"),
        ("System-wide shortcuts", "Raccourcis à l'échelle du système"),
        ("Set up", "Configurer"),
        (
            "Shortcuts don't reach a window running as administrator unless Flaxative runs as administrator too.",
            "Les raccourcis n'atteignent pas une fenêtre lancée en administrateur, sauf si Flaxative l'est aussi.",
        ),
    ]
    .map(|(source, translation)| Entry {
        context: None,
        source: source.to_owned(),
        translation: translation.to_owned(),
    });
    let keys = [
        (KEY_NAME, "Left {keyName}", "{keyName} (gauche)"),
        (KEY_NAME, "Right {keyName}", "{keyName} (droite)"),
        (KEY_NAME, "Numpad {keyName}", "Pavé numérique {keyName}"),
        (
            KEY_NAME,
            "Launch app {appNumber}",
            "Ouvrir l’application {appNumber}",
        ),
        (KEY_NAME, "Page up", "Page préc."),
        (KEY_NAME, "Home", "Début"),
        (
            MOUSE_BUTTON_NAME,
            "Right mouse button",
            "Bouton droit de la souris",
        ),
        (
            MOUSE_BUTTON_NAME,
            "Mouse button {button}",
            "Bouton {button} de la souris",
        ),
    ]
    .map(|(context, source, translation)| Entry {
        context: Some(context.to_owned()),
        source: source.to_owned(),
        translation: translation.to_owned(),
    });
    Catalogue::from_entries(plain.into_iter().chain(keys))
});

fn french<T>(f: impl FnOnce() -> T) -> T {
    flaxative_i18n::with_catalogue("fr", &FRENCH, f)
}

/// Logged in as charlie with the local settings loaded, Settings → Keybinds open.
fn keybinds_tab() -> App {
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
        password: SecretString::from("demo"),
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
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Keybinds,
    ))));
    app
}

fn shell(app: &mut App, event: ShellEvent) {
    app.apply(CoreEvent::Shell(event));
}

/// The texts of the settings screen, in the current language.
fn texts(app: &App) -> Vec<String> {
    let mut harness = Harness::sized(iced::Size::new(1280.0, 6000.0));
    let mut frame = harness.frame(settings::view_with(app, &State::default()));
    harness.texts(&mut frame)
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

fn strings(caps: &[&str]) -> Vec<String> {
    caps.iter().map(|cap| (*cap).to_owned()).collect()
}

#[test]
fn keybinds_page_is_translated() {
    let app = keybinds_tab();
    let english = texts(&app);
    for label in [
        "Custom shortcuts",
        "Add shortcut",
        "Disconnect from voice",
        "Default shortcuts",
        "Chat",
        "Switch between channels",
        "Mark channel as read",
        "Shift",
        "Esc",
    ] {
        assert!(has(&english, label), "{label}: {english:?}");
    }

    let shown = french(|| texts(&app));
    for label in [
        "Raccourcis personnalisés",
        "Ajouter un raccourci",
        "Se déconnecter de l'appel vocal",
        "Raccourcis par défaut",
        "Navigation",
        "Discussion",
        "Changer de salon",
        "Marquer le salon comme lu",
        // The key caps of the fixed table: Alt+Shift+↑ and Escape.
        "Maj",
        "Échap",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    for english in [
        "Custom shortcuts",
        "Chat",
        "Switch between channels",
        "Shift",
        "Esc",
    ] {
        assert!(!has(&shown, english), "{english}: {shown:?}");
    }

    // The models keep the source: their labels are compared, never shown as they are.
    let defaults = french(defaults_model);
    assert!(
        defaults
            .sections
            .iter()
            .any(|section| section.title == "Chat")
    );
    assert!(
        defaults
            .sections
            .iter()
            .flat_map(|section| &section.rows)
            .any(|row| row.label == "Switch between channels")
    );
    let custom = french(|| keybinds::model(&app));
    assert!(
        custom
            .rows
            .iter()
            .any(|row| row.label == "Disconnect from voice")
    );
}

#[test]
fn key_caps_are_translated() {
    let both_shifts = KeyCombo {
        code: Some("ShiftLeft".to_owned()),
        key: "Shift".to_owned(),
        shift: true,
        modifier_only: true,
        both_sides: true,
        ..KeyCombo::default()
    };
    let numpad_enter = KeyCombo {
        code: Some("NumpadEnter".to_owned()),
        key: "Enter".to_owned(),
        ..KeyCombo::default()
    };
    let shift_page_up = KeyCombo {
        code: Some("PageUp".to_owned()),
        key: "PageUp".to_owned(),
        shift: true,
        ..KeyCombo::default()
    };
    let home = KeyCombo {
        code: Some("Home".to_owned()),
        key: "Home".to_owned(),
        ..KeyCombo::default()
    };
    let launch_app = KeyCombo {
        code: Some("LaunchApp1".to_owned()),
        key: "LaunchApp1".to_owned(),
        ..KeyCombo::default()
    };
    let right_button = KeyCombo {
        mouse_button: Some(2),
        ..KeyCombo::default()
    };
    let other_button = KeyCombo {
        mouse_button: Some(7),
        ..KeyCombo::default()
    };
    let escape = Chord::new(Key::Escape).shift();
    let all = || {
        (
            [
                &both_shifts,
                &numpad_enter,
                &shift_page_up,
                &home,
                &launch_app,
                &right_button,
                &other_button,
            ]
            .map(combo_caps),
            chord_caps(escape),
        )
    };

    // English as before.
    let (combos, chord) = all();
    assert_eq!(
        combos,
        [
            strings(&["Left Shift", "Right Shift"]),
            strings(&["Numpad Enter"]),
            strings(&["Shift", "Page up"]),
            strings(&["Home"]),
            strings(&["Launch app 1"]),
            strings(&["Right mouse button"]),
            strings(&["Mouse button 7"]),
        ]
    );
    assert_eq!(chord, strings(&["Shift", "Esc"]));

    // French: the key names with the original's contexts ("Home" the key is "Début", not
    // the "Accueil" of a home page).
    let (combos, chord) = french(all);
    assert_eq!(
        combos,
        [
            strings(&["Maj (gauche)", "Maj (droite)"]),
            strings(&["Pavé numérique Entrée"]),
            strings(&["Maj", "Page préc."]),
            strings(&["Début"]),
            strings(&["Ouvrir l’application 1"]),
            strings(&["Bouton droit de la souris"]),
            strings(&["Bouton 7 de la souris"]),
        ]
    );
    assert_eq!(chord, strings(&["Maj", "Échap"]));
}

#[test]
fn conflict_is_translated() {
    assert_eq!(
        conflict_text("Toggle voice activity"),
        "Conflicts with Toggle voice activity"
    );
    french(|| {
        assert_eq!(
            conflict_text("Toggle voice activity"),
            "Conflit avec Activer/désactiver l'activité vocale"
        );
    });
}

#[test]
fn system_wide_shortcuts_are_translated() {
    // Windows: the title, the hook's state and the elevated-window note.
    let mut app = keybinds_tab();
    shell(&mut app, ShellEvent::Environment(Env::windows()));
    let english = texts(&app);
    assert!(has(&english, "System-wide shortcuts"), "{english:?}");
    let shown = french(|| texts(&app));
    for label in [
        "Raccourcis à l'échelle du système",
        "Les raccourcis n'atteignent pas une fenêtre lancée en administrateur, sauf si Flaxative l'est aussi.",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "System-wide shortcuts"), "{shown:?}");

    // KDE, the portal not set up: the alert's title and its "Set up".
    let mut app = keybinds_tab();
    shell(
        &mut app,
        ShellEvent::Environment(Env {
            portal: PortalSupport::V2,
            ..Env::linux(SessionType::Wayland, Desktop::Kde { major: 6 })
        }),
    );
    shell(
        &mut app,
        ShellEvent::Portal(PortalUpdate::Opened {
            version: 2,
            registered: true,
            listed: Vec::new(),
        }),
    );
    let english = texts(&app);
    assert!(has(&english, "Set up"), "{english:?}");
    let shown = french(|| texts(&app));
    assert!(
        has(&shown, "Raccourcis à l'échelle du système") && has(&shown, "Configurer"),
        "{shown:?}"
    );
}
