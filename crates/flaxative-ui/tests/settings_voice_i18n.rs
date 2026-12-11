//! Settings, voice and media, in another language (i18n plan Task 14): Voice & video (the
//! devices, volume, voice processing, mic test, entrance sound, soundboard and voice channels
//! sections; the camera and screen sharing groups; the overlay), Advanced → Media and the
//! Game activity section draw their texts in the interface language, with a French test
//! catalogue (the original's `fr` translations where it has the message, made-up French for
//! the client's own), while what comes from the system or the fixtures (a device, a game) is
//! shown as it is; the sentences built with `format!` are messages whose English is today's.

use std::sync::LazyLock;

use flaxative_core::voice::{
    Denoise, DenoiseStatus, DeviceId, NoiseSuppressionBackend, VideoCodec,
};
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::screens::settings::voice_video::devices::{DefaultPlatform, default_label};
use flaxative_ui::screens::settings::voice_video::{camera, entrance, processing, screenshare};
use flaxative_ui::screens::settings::{self, State, advanced_media, game_activity};

mod common;
mod headless;

use common::{app_with_history, user};
use headless::Harness;

/// French: the original's `fr` catalogue for its messages; for the client's own, made up.
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    let entry = |context: Option<&str>, source: &str, translation: &str| Entry {
        context: context.map(str::to_owned),
        source: source.to_owned(),
        translation: translation.to_owned(),
    };
    Catalogue::from_entries([
        // Voice & video, the audio part.
        entry(None, "Input and output", "Entrée et sortie"),
        entry(None, "Input device", "Périphérique d'entrée"),
        entry(None, "Input volume", "Volume d'entrée"),
        entry(None, "Voice processing", "Traitement de la voix"),
        entry(None, "Focused voice", "Optimisé pour la voix"),
        entry(
            Some("voice-processing-profile"),
            "Custom",
            "Personnalisé (profil)",
        ),
        entry(None, "Mic test", "Test micro"),
        entry(None, "Entrance sound", "Son d’entrée"),
        entry(None, "Voice channels", "Salons vocaux"),
        entry(
            None,
            "Show connection IDs",
            "Afficher les identifiants de connexion",
        ),
        entry(None, "Linux default", "Linux (par défaut)"),
        entry(None, "Windows default", "Windows (par défaut)"),
        entry(
            None,
            "{defaultDeviceLabel} ({endpointLabel})",
            "{defaultDeviceLabel} — {endpointLabel}",
        ),
        entry(Some("noise-suppression-option"), "None", "Aucune"),
        entry(
            None,
            "{requestedLabel} could not start. Using {effectiveLabel} instead.",
            "{requestedLabel} n'a pas pu démarrer. Utilisation de {effectiveLabel} à la place.",
        ),
        entry(
            None,
            "Using {effectiveLabel} until {requestedLabel} is ready.",
            "Utilisation de {effectiveLabel} jusqu'à ce que {requestedLabel} soit prêt.",
        ),
        entry(
            None,
            "Library full ({max} sounds max). Delete one before adding another.",
            "Bibliothèque pleine ({max} sons max.). Supprimez-en un avant d'en ajouter un autre.",
        ),
        // The video section.
        entry(None, "Video", "Vidéo"),
        entry(None, "Screen share quality", "Qualité du partage d'écran"),
        entry(None, "Frame rate", "Fréquence d'images"),
        entry(None, "Camera quality", "Qualité de la caméra"),
        entry(None, "Mirror camera", "Afficher la caméra en miroir"),
        entry(Some("device-option"), "Default", "Par défaut"),
        entry(None, "Camera", "Caméra"),
        entry(None, "Advanced video settings", "Paramètres vidéo avancés"),
        entry(None, "{frameRate} FPS", "{frameRate} IPS"),
        entry(None, "{bitrate} Mbps", "{bitrate} Mbit/s"),
        // The overlay (the client's own).
        entry(None, "Overlay", "Superposition"),
        entry(None, "Opacity", "Opacité"),
        entry(None, "Size", "Taille"),
        entry(None, "Show a preview", "Afficher un aperçu"),
        entry(None, "Top left", "En haut à gauche"),
        // Advanced → Media.
        entry(None, "Media", "Médias"),
        entry(None, "Screen share codec", "Codec de partage d'écran"),
        entry(None, "Configure", "Configurer"),
        entry(None, "Automatic", "Automatique"),
        entry(None, "Automatic ({codec})", "Automatique ({codec})"),
        // Game activity (the client's own).
        entry(None, "Game activity", "Activité de jeu"),
        entry(
            None,
            "Detect the games I run",
            "Détecter les jeux que je lance",
        ),
        entry(None, "Show as activity", "Afficher comme activité"),
        entry(None, "Add a game", "Ajouter un jeu"),
        entry(None, "Games", "Jeux"),
    ])
});

fn french<T>(f: impl FnOnce() -> T) -> T {
    flaxative_i18n::with_catalogue("fr", &FRENCH, f)
}

/// Logged in, the settings open on `tab`.
fn app_on(tab: SettingsTab) -> App {
    let mut app = app_with_history(Vec::new());
    user(&mut app, UserAction::OpenSettings(Some(tab)));
    app
}

/// The texts of the settings screen, in the current language.
fn texts(app: &App) -> Vec<String> {
    let mut harness = Harness::sized(iced::Size::new(1280.0, 6000.0));
    let mut frame = harness.frame(settings::view_with(app, &State::default()));
    harness.texts(&mut frame)
}

/// The texts of `element`, in the current language.
fn texts_of<M: 'static>(
    element: impl FnOnce() -> flaxative_ui::Element<'static, M>,
) -> Vec<String> {
    let mut harness = Harness::sized(iced::Size::new(1280.0, 3200.0));
    let mut frame = harness.frame(element());
    harness.texts(&mut frame)
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

#[test]
fn voice_and_video_is_translated() {
    let app = app_on(SettingsTab::VoiceVideo);
    let english = texts(&app);
    assert!(has(&english, "Input and output"), "{english:?}");
    let shown = french(|| texts(&app));
    for label in [
        "Entrée et sortie",
        "Périphérique d'entrée",
        "Volume d'entrée",
        // The profiles' names are radio labels, which the harness does not read.
        "Traitement de la voix",
        "Test micro",
        "Son d’entrée",
        "Salons vocaux",
        "Afficher les identifiants de connexion",
        // The video section and the overlay, on the same tab.
        "Vidéo",
        "Qualité du partage d'écran",
        "Fréquence d'images",
        "Qualité de la caméra",
        "Paramètres vidéo avancés",
        "Superposition",
        "Opacité",
        "Taille",
        "Afficher un aperçu",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Input and output"), "{shown:?}");
}

#[test]
fn video_choices_are_translated() {
    let app = app_on(SettingsTab::VoiceVideo);
    let model = french(|| screenshare::model(&app));
    let rates: Vec<&str> = model
        .frame_rates
        .iter()
        .map(|choice| choice.label.as_str())
        .collect();
    assert!(rates.contains(&"30 IPS"), "{rates:?}");

    // The camera dropdown: "Default" (in the device-option context) and "Camera" for a
    // camera without a name are translated, a camera's name is not.
    let cameras = [
        flaxative_core::voice::camera::CameraDeviceInfo {
            id: DeviceId("cam-1".to_owned()),
            name: "Example Webcam".to_owned(),
        },
        flaxative_core::voice::camera::CameraDeviceInfo {
            id: DeviceId("cam-2".to_owned()),
            name: String::new(),
        },
    ];
    let picker = french(|| camera::device_picker(&cameras, &DeviceId::system_default()));
    let labels: Vec<&str> = picker
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(labels, ["Par défaut", "Caméra", "Example Webcam"]);
    let picker = camera::device_picker(&cameras, &DeviceId::system_default());
    assert_eq!(picker.options[0].label, "Default");
}

#[test]
fn advanced_media_is_translated() {
    let app = app_on(SettingsTab::AdvancedSettings);
    let shown = french(|| texts(&app));
    for label in ["Médias", "Codec de partage d'écran", "Configurer"] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    let model = french(|| advanced_media::model(&app));
    // Before the voice engine has said what it encodes, "Automatic" names no codec.
    assert_eq!(model.codecs[0].label, "Automatique", "{:?}", model.codecs);
    // A codec's name is not translated.
    assert!(
        model
            .codecs
            .iter()
            .any(|choice| choice.label == advanced_media::codec_label(VideoCodec::H264)),
        "{:?}",
        model.codecs
    );
}

#[test]
fn game_activity_is_translated() {
    let app = app_on(SettingsTab::PrivacySafety);
    let model = game_activity::model(&app);
    let shown = french(|| texts_of(|| game_activity::view(&model)));
    for label in [
        "Activité de jeu",
        "Détecter les jeux que je lance",
        "Ajouter un jeu",
        "Jeux",
    ] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
    assert!(!has(&shown, "Detect the games I run"), "{shown:?}");
}

#[test]
fn voice_and_media_sentences() {
    // English as before.
    assert_eq!(
        default_label(DefaultPlatform::Linux, Some("Speakers")),
        "Linux default (Speakers)"
    );
    assert_eq!(
        default_label(DefaultPlatform::Windows, None),
        "Windows default"
    );
    assert_eq!(screenshare::frame_rate_label(60), "60 FPS");
    assert_eq!(screenshare::bitrate_label(2_000_000), "2 Mbps");
    assert_eq!(screenshare::bitrate_label(12_500_000), "12.5 Mbps");
    assert_eq!(
        entrance::library_full(),
        "Library full (8 sounds max). Delete one before adding another."
    );
    let starting = DenoiseStatus::Starting {
        requested: Denoise::DeepFilter,
        standing_in: Denoise::Rnnoise,
    };
    assert_eq!(
        processing::fallback(NoiseSuppressionBackend::DeepFilter, Some(&starting)).as_deref(),
        Some("Using RNNoise until DeepFilterNet is ready.")
    );
    assert_eq!(
        processing::backend_text(NoiseSuppressionBackend::None),
        "None"
    );

    // French: the device and the models' names are the system's and the models'.
    french(|| {
        assert_eq!(
            default_label(DefaultPlatform::Linux, Some("Speakers")),
            "Linux (par défaut) — Speakers"
        );
        assert_eq!(screenshare::frame_rate_label(60), "60 IPS");
        assert_eq!(screenshare::bitrate_label(12_500_000), "12.5 Mbit/s");
        assert_eq!(
            entrance::library_full(),
            "Bibliothèque pleine (8 sons max.). Supprimez-en un avant d'en ajouter un autre."
        );
        assert_eq!(
            processing::fallback(NoiseSuppressionBackend::DeepFilter, Some(&starting)).as_deref(),
            Some("Utilisation de RNNoise jusqu'à ce que DeepFilterNet soit prêt.")
        );
        assert_eq!(
            processing::backend_text(NoiseSuppressionBackend::None),
            "Aucune"
        );
        assert_eq!(
            processing::backend_text(NoiseSuppressionBackend::Speex),
            "Speex"
        );
    });
}
