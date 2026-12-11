//! Voice and streams in another language (i18n plan Task 20): the voice connection panel,
//! the participant and stream menus, the camera menu, the share button and its menus, the
//! call view, the soundboard and its dialogs draw their texts in the interface language, with
//! a French test catalogue (translations from the original's `fr` catalogue, the client's own
//! strings translated here), while what comes from the store (a channel's name, a user's, a
//! sound's) is shown as it is; the hand-written plurals are plural messages, which write
//! today's English.

use std::sync::LazyLock;
use std::time::Duration;

use flaxative_core::voice::{SoundboardBlock, UploadError, VoiceEvent};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::Local;
use flaxative_ui::screens::main::call::{self, camera_menu, focus, spectators, stream_tile};
use flaxative_ui::screens::main::calls::{dm_header, incoming};
use flaxative_ui::screens::main::screenshare::{self, MenuOrigin};
use flaxative_ui::screens::main::soundboard::{self, confirm, edit, trimmer, upload};
use flaxative_ui::screens::main::{
    self, participant_menu, stream_menu, voice_panel, voice_participants,
};
use fluxer_proto::{GatewayEvent, Snowflake};
use serde_json::Value;

mod common;
mod headless;

use common::{ADA, CHARLIE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};
use headless::Harness;

/// The own connection (`fixtures/gateway/voice_server_update.json`) and Ada's.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "brisk-marten";

/// French, as the original's `fr` catalogue has these messages (the client's own strings
/// translated for the test).
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    let plain = [
        // The voice connection panel.
        ("In voice chat", "En chat vocal"),
        ("Measuring latency...", "Mesure de la latence..."),
        ("Ping: {currentLatency}ms", "Ping : {currentLatency} ms"),
        ("Disconnect", "Déconnecter"),
        ("Share your screen", "Partager votre écran"),
        ("Voice connection", "Connexion vocale"),
        // The participant menu.
        ("Mention", "Mentionner"),
        ("User volume", "Volume de l'utilisateur"),
        ("Deafen", "Désactiver le son"),
        ("Copy user ID", "Copier l'identifiant de l'utilisateur"),
        ("View profile", "Voir le profil"),
        // The stream menu and tiles.
        ("Watch stream", "Regarder la diffusion"),
        ("Stream volume", "Volume de la diffusion"),
        ("Stop watching", "Arrêter de regarder"),
        ("Spectators - {count}", "Spectateurs - {count}"),
        (
            "{streamerDisplayName}'s screen",
            "Écran de {streamerDisplayName}",
        ),
        // The camera menu.
        ("Camera", "Caméra"),
        ("Mirror camera", "Afficher la caméra en miroir"),
        ("Preview camera", "Aperçu de la caméra"),
        ("Video settings", "Paramètres vidéo"),
        // The share menus.
        ("Streaming mode", "Mode de diffusion"),
        ("Audio sources: {summaryLabel}", "Sources audio : {summaryLabel}"),
        // Calls.
        ("Incoming call", "Appel entrant"),
        ("Voice call", "Appel vocal"),
        ("Reject", "Refuser"),
        ("Join voice", "Rejoindre le vocal"),
        // The soundboard.
        ("Unmute to play sounds.", "Réactivez votre micro pour jouer des sons."),
        ("Name is required", "Le nom est obligatoire"),
        (
            "Name must be at least {min} characters",
            "Le nom doit contenir au moins {min} caractères",
        ),
        ("Delete sound", "Supprimer le son"),
        (
            "Delete {name}? Members will no longer be able to play it.",
            "Supprimer {name} ? Les membres ne pourront plus le jouer.",
        ),
        // Plurals.
        (
            "{length, plural, one {# watching} other {# watching}}",
            "{length, plural, one {# spectateur} many {# spectateurs} other {# spectateurs}}",
        ),
        (
            "{count, plural, one {Keep watching # stream and add this one} other {Keep watching # streams and add this one}}",
            "{count, plural, one {Continuer à regarder # diffusion et ajouter celle-ci} other {Continuer à regarder # diffusions et ajouter celle-ci}}",
        ),
        (
            "{count, plural, one {Join video call (# participant)} other {Join video call (# participants)}}",
            "{count, plural, one {Rejoindre l\u{2019}appel vidéo (# participant)} other {Rejoindre l\u{2019}appel vidéo (# participants)}}",
        ),
        (
            "Slow down! You can play another sound in {seconds, plural, one {# second} other {# seconds}}.",
            "Doucement ! Vous pourrez jouer un autre son dans {seconds, plural, one {# seconde} many {# secondes} other {# secondes}}.",
        ),
        (
            "{count, plural, one {Hide # device} other {Hide # devices}}",
            "{count, plural, one {Masquer # appareil} other {Masquer # appareils}}",
        ),
        (
            "{count, plural, one {Show # device} other {Show # devices}}",
            "{count, plural, one {Afficher # appareil} other {Afficher # appareils}}",
        ),
        (
            "Selection must be at least {seconds, plural, one {# second} other {# seconds}}.",
            "La sélection doit durer au moins {seconds, plural, one {# seconde} many {# secondes} other {# secondes}}.",
        ),
        // The client's own.
        (
            "{count, plural, =0 {No one is in voice} one {# person is in voice} other {# people are in voice}}",
            "{count, plural, =0 {Personne n'est en vocal} one {# personne est en vocal} other {# personnes sont en vocal}}",
        ),
        (
            "This community already has {count, plural, one {# sound} other {# sounds}}.",
            "Cette communauté a déjà {count, plural, one {# son} other {# sons}}.",
        ),
    ]
    .map(|(source, translation)| Entry {
        context: None,
        source: source.to_owned(),
        translation: translation.to_owned(),
    });
    // The messages the original tells apart by a context.
    let with_context = [
        ("playback-control-action", "Mute", "Couper le son"),
        ("voice-control-action", "Mute", "Couper le micro"),
        ("device-option", "Default", "Par défaut"),
        ("incoming-call-action", "Accept", "Répondre"),
        ("voice-connection-status", "Connecting...", "Connexion..."),
    ]
    .map(|(context, source, translation)| Entry {
        context: Some(context.to_owned()),
        source: source.to_owned(),
        translation: translation.to_owned(),
    });
    Catalogue::from_entries(plain.into_iter().chain(with_context))
});

fn french<T>(f: impl FnOnce() -> T) -> T {
    flaxative_i18n::with_catalogue("fr", &FRENCH, f)
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

/// Logged in as charlie, "Forked" selected; in #Hangout with Ada, the room up.
fn in_call() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
        .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    voice_update(&mut app, voice_state(ADA, ADAS));
    app
}

/// The texts of the main screen of `app`, in the current language.
fn main_texts(app: &App) -> Vec<String> {
    let local = Local::default();
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), &local, app));
    harness.texts(&mut frame)
}

#[test]
fn voice_panel_is_translated() {
    let app = in_call();
    let english = main_texts(&app);
    assert!(has(&english, "In voice chat"), "{english:?}");
    let shown = french(|| main_texts(&app));
    assert!(has(&shown, "En chat vocal"), "{shown:?}");
    assert!(!has(&shown, "In voice chat"), "{shown:?}");
    // The channel's name is as it is.
    assert!(
        shown.iter().any(|text| text.contains("Hangout")),
        "{shown:?}"
    );

    let panel = french(|| voice_panel::model(&app)).expect("the panel shows");
    assert_eq!(
        panel.status.text(),
        "In voice chat",
        "the model keeps no language"
    );
    assert_eq!(
        french(|| panel.status.text()),
        "En chat vocal",
        "the status line is translated where it is drawn"
    );
    assert_eq!(
        panel.signal.map(|signal| signal.tooltip).as_deref(),
        Some("Mesure de la latence...")
    );
    assert_eq!(
        french(|| voice_panel::PanelStatus::Connecting.text()),
        "Connexion..."
    );
    assert_eq!(
        french(|| screenshare::share_button(&app, MenuOrigin::Panel).tooltip),
        "Partager votre écran"
    );
}

#[test]
fn participant_menu_is_translated() {
    let app = in_call();
    let english = participant_menu::model(&app, Snowflake(ADA), Some(ADAS)).labels();
    assert!(english.contains(&"Mention"), "{english:?}");
    let ada = french(|| participant_menu::model(&app, Snowflake(ADA), Some(ADAS)).labels());
    for label in [
        "Mentionner",
        "Volume de l'utilisateur",
        "Couper le son",
        "Voir le profil",
    ] {
        assert!(ada.contains(&label), "{label}: {ada:?}");
    }
    assert!(!ada.contains(&"Mention"), "{ada:?}");
    // Oneself: the microphone's "Mute", with its own context.
    let own = french(|| participant_menu::model(&app, Snowflake(CHARLIE), Some(MINE)).labels());
    for label in ["Couper le micro", "Désactiver le son"] {
        assert!(own.contains(&label), "{label}: {own:?}");
    }
}

#[test]
fn stream_menu_and_tiles_are_translated() {
    french(|| {
        assert_eq!(
            stream_menu::Entry::WatchStream.label(),
            "Regarder la diffusion"
        );
        assert_eq!(stream_menu::Entry::Mute(false).label(), "Couper le son");
        assert_eq!(
            stream_menu::Entry::Volume(100).label(),
            "Volume de la diffusion"
        );
        assert_eq!(
            stream_menu::Entry::StopWatching.label(),
            "Arrêter de regarder"
        );
        assert_eq!(spectators::title(3), "Spectateurs - 3");
        // The streamer's name is the argument, as it is.
        assert_eq!(focus::screen_title("Ada"), "Écran de Ada");
    });
    assert_eq!(focus::screen_title("Ada"), "Ada's screen");
}

#[test]
fn camera_menu_is_translated() {
    let app = in_call();
    let menu = |app: &App| camera_menu::MenuModel {
        devices: camera_menu::devices(app),
        mirror: false,
    };
    assert_eq!(
        menu(&app).labels(),
        [
            "Camera",
            "Default",
            "Mirror camera",
            "Preview camera",
            "Video settings"
        ]
    );
    assert_eq!(
        french(|| menu(&app).labels()),
        [
            "Caméra",
            "Par défaut",
            "Afficher la caméra en miroir",
            "Aperçu de la caméra",
            "Paramètres vidéo"
        ]
    );
}

#[test]
fn calls_are_translated() {
    french(|| {
        assert_eq!(incoming::header_text(None), "Appel entrant");
    });
    let join = call::JoinModel {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
        channel_name: "Hangout".to_owned(),
        participants: 2,
    };
    let texts = |join: &call::JoinModel| {
        let mut harness = Harness::new();
        let mut frame = harness.frame(call::join_view(join, None));
        harness.texts(&mut frame)
    };
    let english = texts(&join);
    assert!(has(&english, "Join voice"), "{english:?}");
    let shown = french(|| texts(&join));
    for label in ["Rejoindre le vocal", "2 personnes sont en vocal", "Hangout"] {
        assert!(has(&shown, label), "{label}: {shown:?}");
    }
}

#[test]
fn soundboard_is_translated() {
    french(|| {
        assert_eq!(
            soundboard::block_notice(SoundboardBlock::Muted, None),
            "Réactivez votre micro pour jouer des sons."
        );
        assert_eq!(
            edit::name_error("").as_deref(),
            Some("Le nom est obligatoire")
        );
        assert_eq!(
            edit::name_error("a").as_deref(),
            Some("Le nom doit contenir au moins 2 caractères")
        );
        let dialog = confirm::delete_sound("Air horn");
        assert_eq!(dialog.title, "Supprimer le son");
        // The sound's name is the argument, as it is.
        assert_eq!(
            dialog.body,
            "Supprimer Air horn ? Les membres ne pourront plus le jouer."
        );
    });
    assert_eq!(
        edit::name_error("a").as_deref(),
        Some("Name must be at least 2 characters")
    );
}

#[test]
fn call_plurals() {
    assert_eq!(spectators::watching(1), "1 watching");
    assert_eq!(spectators::watching(3), "3 watching");
    assert_eq!(
        stream_tile::add_stream_tooltip(1),
        "Keep watching 1 stream and add this one"
    );
    assert_eq!(
        stream_tile::add_stream_tooltip(2),
        "Keep watching 2 streams and add this one"
    );
    assert_eq!(
        dm_header::join_video_call_with(1),
        "Join video call (1 participant)"
    );
    assert_eq!(
        dm_header::join_video_call_with(4),
        "Join video call (4 participants)"
    );
    french(|| {
        assert_eq!(spectators::watching(1), "1 spectateur");
        assert_eq!(spectators::watching(3), "3 spectateurs");
        assert_eq!(
            stream_tile::add_stream_tooltip(1),
            "Continuer à regarder 1 diffusion et ajouter celle-ci"
        );
        assert_eq!(
            stream_tile::add_stream_tooltip(2),
            "Continuer à regarder 2 diffusions et ajouter celle-ci"
        );
        assert_eq!(
            dm_header::join_video_call_with(1),
            "Rejoindre l\u{2019}appel vidéo (1 participant)"
        );
        assert_eq!(
            dm_header::join_video_call_with(4),
            "Rejoindre l\u{2019}appel vidéo (4 participants)"
        );
    });

    let texts = |participants: usize| {
        let join = call::JoinModel {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
            channel_name: "Hangout".to_owned(),
            participants,
        };
        let mut harness = Harness::new();
        let mut frame = harness.frame(call::join_view(&join, None));
        harness.texts(&mut frame)
    };
    for (count, english, translated) in [
        (0, "No one is in voice", "Personne n'est en vocal"),
        (1, "1 person is in voice", "1 personne est en vocal"),
        (5, "5 people are in voice", "5 personnes sont en vocal"),
    ] {
        let shown = texts(count);
        assert!(has(&shown, english), "{english}: {shown:?}");
        let shown = french(|| texts(count));
        assert!(has(&shown, translated), "{translated}: {shown:?}");
    }
}

#[test]
fn voice_participants_plurals() {
    assert_eq!(voice_participants::devices_hint(false, 2), "Show 2 devices");
    assert_eq!(voice_participants::devices_hint(true, 3), "Hide 3 devices");
    french(|| {
        assert_eq!(
            voice_participants::devices_hint(false, 2),
            "Afficher 2 appareils"
        );
        assert_eq!(
            voice_participants::devices_hint(true, 1),
            "Masquer 1 appareil"
        );
    });
}

#[test]
fn soundboard_plurals() {
    let cooldown = |seconds: u64| {
        soundboard::block_notice(
            SoundboardBlock::Cooldown,
            Some(Duration::from_secs(seconds)),
        )
    };
    assert_eq!(
        cooldown(1),
        "Slow down! You can play another sound in 1 second."
    );
    assert_eq!(
        cooldown(3),
        "Slow down! You can play another sound in 3 seconds."
    );
    assert_eq!(
        trimmer::too_short(),
        "Selection must be at least 0.1 seconds."
    );
    assert_eq!(
        upload::upload_error(&UploadError::TooManySounds),
        "This community already has 200 sounds."
    );
    french(|| {
        assert_eq!(
            cooldown(1),
            "Doucement ! Vous pourrez jouer un autre son dans 1 seconde."
        );
        assert_eq!(
            cooldown(3),
            "Doucement ! Vous pourrez jouer un autre son dans 3 secondes."
        );
        assert_eq!(
            upload::upload_error(&UploadError::TooManySounds),
            "Cette communauté a déjà 200 sons."
        );
    });
}
