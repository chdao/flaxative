//! The core's voice, shell, overlay and games texts follow the interface language (i18n plan,
//! Task 26): the connection confirm, the camera's tooltips and notices, the backgrounds, the
//! stream audio summaries, the overlay's lines, the availability sentences, the shortcuts'
//! names, the Notifications and Desktop pages, the "try again" waits and the channel type
//! labels, with their plurals. English is pinned by the existing tests; these run under a
//! test catalogue, each on its own thread's language (`with_catalogue`).

use std::sync::LazyLock;
use std::time::Duration;

use flaxative_core::games::Reason;
use flaxative_core::overlay::{AvatarRef, NoteKind, OverlayNote, Unavailable};
use flaxative_core::shell::ShortcutAction;
use flaxative_core::shell::autostart::{DesktopOs, desktop_model_for};
use flaxative_core::shell::companion::port_warning;
use flaxative_core::shell::notif_prefs::{self, NotificationSound};
use flaxative_core::time::{too_often_text, try_again_in};
use flaxative_core::voice::VoiceFailure;
use flaxative_core::voice::camera::CameraDisabled;
use flaxative_core::voice::camera::backgrounds::{self, ImportFailure};
use flaxative_core::voice::confirm;
use flaxative_core::voice::gpu::{EncoderGpu, GpuKind};
use flaxative_core::voice::stream::AudioSummary;
use flaxative_core::voice::stream::device::DeviceAudioSummary;
use flaxative_core::{App, CoreConfig};
use flaxative_i18n::{Catalogue, with_catalogue};
use url::Url;

/// French for the texts under test; the device summary's translation moves the name, to
/// show that an argument may move in the sentence and is never translated.
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_po(concat!(
        "msgid \"\"\nmsgstr \"\"\n\n",
        "msgid \"{count, plural, one {You're already connected to this voice channel from # other device. What would you like to do?} other {You're already connected to this voice channel from # other devices. What would you like to do?}}\"\n",
        "msgstr \"{count, plural, one {Vous êtes déjà connecté à ce salon vocal depuis # autre appareil. Que voulez-vous faire ?} other {Vous êtes déjà connecté à ce salon vocal depuis # autres appareils. Que voulez-vous faire ?}}\"\n\n",
        "msgid \"Waiting for connection...\"\nmsgstr \"En attente de connexion...\"\n\n",
        "msgid \"Cameras are off above {voiceChannelCameraUserLimit} participants\"\n",
        "msgstr \"Les caméras sont coupées au-delà de {voiceChannelCameraUserLimit} participants\"\n\n",
        "msgid \"Unsupported file format.\"\nmsgstr \"Format de fichier non pris en charge.\"\n\n",
        "msgid \"You've reached the maximum of {max} backgrounds. Remove one to add a new background.\"\n",
        "msgstr \"Vous avez atteint le maximum de {max} arrière-plans. Retirez-en un pour en ajouter un nouveau.\"\n\n",
        "msgid \"{length, plural, one {# app} other {# apps}}\"\n",
        "msgstr \"{length, plural, one {# application} other {# applications}}\"\n\n",
        "msgid \"Entire system\"\nmsgstr \"Tout le système\"\n\n",
        "msgid \"Microphone ({deviceLabel})\"\nmsgstr \"Micro : {deviceLabel}\"\n\n",
        "msgid \"{name} joined\"\nmsgstr \"{name} est arrivé\"\n\n",
        "msgid \"+{count} more\"\nmsgstr \"+{count} de plus\"\n\n",
        "msgid \"Reconnecting…\"\nmsgstr \"Reconnexion…\"\n\n",
        "msgid \"The overlay is not available on GNOME.\"\n",
        "msgstr \"La superposition n'est pas disponible sous GNOME.\"\n\n",
        "msgid \"Game detection is not available on this system.\"\n",
        "msgstr \"La détection des jeux n'est pas disponible sur ce système.\"\n\n",
        "msgid \"Toggle mute\"\nmsgstr \"Activer/désactiver le micro\"\n\n",
        "msgid \"Incoming call\"\nmsgstr \"Appel entrant\"\n\n",
        "msgid \"Sounds\"\nmsgstr \"Sons\"\n\n",
        "msgid \"{minutes, plural, one {# minute} other {# minutes}}\"\n",
        "msgstr \"{minutes, plural, one {# minute} other {# minutes}}\"\n\n",
        "msgid \"Desktop window\"\nmsgstr \"Fenêtre de bureau\"\n\n",
        "msgid \"Minimize to tray\"\nmsgstr \"Réduire dans la zone de notification\"\n\n",
        "msgid \"The status API can't start because another program is using port {port}.\"\n",
        "msgstr \"L'API d'état ne peut pas démarrer : le port {port} est utilisé par un autre programme.\"\n\n",
        "msgid \"{minutes, plural, one {in # minute} other {in # minutes}}\"\n",
        "msgstr \"{minutes, plural, one {dans # minute} other {dans # minutes}}\"\n\n",
        "msgid \"You're doing that too often. Try again {when}.\"\n",
        "msgstr \"Vous faites cela trop souvent. Réessayez {when}.\"\n\n",
        "msgid \"discrete\"\nmsgstr \"dédiée\"\n\n",
        "msgid \"{name} ({kind}, display)\"\nmsgstr \"{name} ({kind}, écran)\"\n\n",
        "msgid \"This channel requires end-to-end encryption, which is experimental in this client. Enable it in Advanced settings.\"\n",
        "msgstr \"Ce salon exige le chiffrement de bout en bout, expérimental dans ce client. Activez-le dans les paramètres avancés.\"\n\n",
    ))
    .expect("the test catalogue parses")
});

fn french<R>(f: impl FnOnce() -> R) -> R {
    with_catalogue("fr", &FRENCH, f)
}

fn app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn note(kind: NoteKind) -> OverlayNote {
    OverlayNote {
        user_id: "1".to_owned(),
        name: "Ada".to_owned(),
        avatar: AvatarRef::Default(0),
        kind,
    }
}

#[test]
fn voice_texts_translate() {
    french(|| {
        assert_eq!(
            CameraDisabled::NotConnected.tooltip(),
            "En attente de connexion..."
        );
        assert_eq!(
            CameraDisabled::TooManyParticipants.tooltip(),
            "Les caméras sont coupées au-delà de 25 participants"
        );
        assert_eq!(
            ImportFailure::Unsupported.message(),
            "Format de fichier non pris en charge."
        );
        assert_eq!(
            backgrounds::maximum_reached(5),
            "Vous avez atteint le maximum de 5 arrière-plans. Retirez-en un pour en ajouter un nouveau."
        );
        assert_eq!(AudioSummary::EntireSystem.label(), "Tout le système");
        // The device's name stays as it is, wherever the translation puts it.
        assert_eq!(
            DeviceAudioSummary::Microphone("USB Audio".to_owned()).text(),
            "Micro : USB Audio"
        );
        assert_eq!(
            VoiceFailure::E2eeRequired.message(),
            Some(
                "Ce salon exige le chiffrement de bout en bout, expérimental dans ce client. Activez-le dans les paramètres avancés."
            )
        );
        let gpu = EncoderGpu {
            id: "10de:2b85@0000:01:00.0".to_owned(),
            name: "NVIDIA GeForce RTX 5090".to_owned(),
            kind: GpuKind::Discrete,
            display: true,
            encoder: Some("nvenc".to_owned()),
        };
        assert_eq!(gpu.label(), "NVIDIA GeForce RTX 5090 (dédiée, écran)");
        // A text the catalogue lacks stays English.
        assert_eq!(AudioSummary::NoAudio.label(), "No audio");
    });
    // English, from the same messages.
    assert_eq!(
        DeviceAudioSummary::Microphone("USB Audio".to_owned()).text(),
        "Microphone (USB Audio)"
    );
    assert_eq!(
        CameraDisabled::TooManyParticipants.tooltip(),
        "Cameras are off above 25 participants"
    );
}

#[test]
fn overlay_and_games_texts_translate() {
    french(|| {
        assert_eq!(note(NoteKind::Joined).text(), "Ada est arrivé");
        assert_eq!(
            Unavailable::Gnome.sentence(),
            "La superposition n'est pas disponible sous GNOME."
        );
        assert_eq!(
            Reason::Unsupported.sentence(),
            "La détection des jeux n'est pas disponible sur ce système."
        );
        // Not in the catalogue: English.
        assert_eq!(note(NoteKind::Left).text(), "Ada left");
    });
    assert_eq!(note(NoteKind::Joined).text(), "Ada joined");
}

#[test]
fn shell_texts_translate() {
    french(|| {
        assert_eq!(
            ShortcutAction::ToggleMute.label(),
            "Activer/désactiver le micro"
        );
        assert_eq!(NotificationSound::IncomingCall.label(), "Appel entrant");
        let page = notif_prefs::notifications_page(&app());
        assert_eq!(page.sounds.title, "Sons");
        let desktop = desktop_model_for(&app(), DesktopOs::Linux);
        assert_eq!(desktop.sections[0].title, "Fenêtre de bureau");
        assert!(
            desktop.sections[0]
                .rows
                .iter()
                .any(|row| row.label == "Réduire dans la zone de notification"),
            "{desktop:?}"
        );
        assert_eq!(
            port_warning(8080),
            "L'API d'état ne peut pas démarrer : le port 8080 est utilisé par un autre programme."
        );
        assert_eq!(
            too_often_text(Duration::from_secs(300)),
            "Vous faites cela trop souvent. Réessayez dans 5 minutes."
        );
    });
    assert_eq!(
        too_often_text(Duration::from_secs(300)),
        "You're doing that too often. Try again in 5 minutes."
    );
}

#[test]
fn voice_plurals() {
    french(|| {
        assert_eq!(
            confirm::body(1, 3),
            "Vous êtes déjà connecté à ce salon vocal depuis 1 autre appareil. Que voulez-vous faire ?"
        );
        assert_eq!(
            confirm::body(2, 3),
            "Vous êtes déjà connecté à ce salon vocal depuis 2 autres appareils. Que voulez-vous faire ?"
        );
        assert_eq!(AudioSummary::Apps(1).label(), "1 application");
        assert_eq!(AudioSummary::Apps(3).label(), "3 applications");
        assert_eq!(try_again_in(Duration::from_secs(120)), "dans 2 minutes");
    });
    // English keeps its singular and plural.
    assert_eq!(AudioSummary::Apps(1).label(), "1 app");
    assert_eq!(AudioSummary::Apps(3).label(), "3 apps");
    assert_eq!(
        confirm::body(1, 3),
        "You're already connected to this voice channel from 1 other device. What would you like to do?"
    );
    assert_eq!(
        confirm::body(2, 1),
        "You're already using the one allowed connection for this voice channel. Switch to this device or cancel."
    );
    assert_eq!(
        confirm::body(2, 2),
        "You're already using all 2 allowed connections for this voice channel. Switch to this device or cancel."
    );
    assert_eq!(try_again_in(Duration::from_secs(1)), "in a few seconds");
    assert_eq!(try_again_in(Duration::from_secs(40)), "in 40 seconds");
}

#[test]
fn overlay_more_line_and_banner_translate() {
    use flaxative_core::overlay::{Banner, OverlayCorner, OverlayFrame, OverlaySize};
    let frame = OverlayFrame {
        rows: Vec::new(),
        more: 3,
        notes: Vec::new(),
        banner: Some(Banner::Reconnecting),
        corner: OverlayCorner::default(),
        size: OverlaySize::default(),
        opacity: 100,
        opaque: false,
    };
    french(|| {
        assert_eq!(Banner::Reconnecting.text(), "Reconnexion…");
        assert_eq!(frame.more_text().as_deref(), Some("+3 de plus"));
    });
    assert_eq!(frame.more_text().as_deref(), Some("+3 more"));
}
