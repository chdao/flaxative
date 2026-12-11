//! The texts the platform shows outside the window follow the interface language (i18n plan,
//! Task 27): the notification's "Open" button, the task bar badge's description, the keep-awake
//! reason and the desktop entry's names. English is pinned by the existing tests; these run
//! under a test catalogue on their own thread's language (`with_catalogue`). Nothing here
//! touches the user's desktop: the desktop entry is written into temporary XDG directories.

use std::sync::LazyLock;

use flaxative_i18n::{Catalogue, t, with_catalogue};
use flaxative_platform::badge::BadgeState;
use flaxative_platform::badge::image::description;
use flaxative_platform::keep_awake::REASON;

static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_po(concat!(
        "msgid \"Open\"\nmsgstr \"Ouvrir\"\n\n",
        "msgid \"Unread messages\"\nmsgstr \"Messages non lus\"\n\n",
        "msgid \"Unread messages: {count}\"\nmsgstr \"Messages non lus : {count}\"\n\n",
        "msgid \"Showing or sharing video\"\nmsgstr \"Affiche ou partage une vidéo\"\n\n",
        "msgid \"Open settings\"\nmsgstr \"Ouvrir les réglages\"\n\n",
        "msgid \"New direct message\"\nmsgstr \"Nouveau message privé\"\n\n",
        "msgid \"Instant Messenger\"\nmsgstr \"Messagerie instantanée\"\n\n",
        "msgid \"Instant messaging and VoIP\"\nmsgstr \"Messagerie instantanée et VoIP\"\n\n",
    ))
    .expect("the test catalogue parses")
});

fn french<R>(f: impl FnOnce() -> R) -> R {
    with_catalogue("fr", &FRENCH, f)
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn notification_actions_are_translated() {
    use flaxative_platform::notify::{Notification, freedesktop_notification};
    use fluxer_proto::Snowflake;

    let notification = Notification {
        title: "ada in #general".to_owned(),
        body: "ping".to_owned(),
        channel_id: Snowflake(1_554_245_923_565_993_984),
        message_id: Snowflake(1_554_260_000_000_000_000),
        icon: None,
    };
    let english = freedesktop_notification(&notification, None);
    assert_eq!(english.actions, ["default", "Open"]);
    let translated = french(|| freedesktop_notification(&notification, None));
    // The action's key stays the protocol's; its label is translated. The title and the body
    // are the store's, already in the language.
    assert_eq!(translated.actions, ["default", "Ouvrir"]);
    assert_eq!(translated.summary, notification.title);
}

#[test]
fn badge_description_is_translated() {
    french(|| {
        assert_eq!(description(BadgeState::Dot), "Messages non lus");
        assert_eq!(
            description(BadgeState::Count(12_345)),
            "Messages non lus : 12,345"
        );
        // No translation in the catalogue: the English source.
        assert_eq!(description(BadgeState::None), "No Notifications");
    });
}

#[test]
fn keep_awake_reason_is_translated() {
    assert_eq!(t(REASON), REASON);
    assert_eq!(french(|| t(REASON)), "Affiche ou partage une vidéo");
}

#[cfg(target_os = "linux")]
#[test]
fn desktop_entry_names_follow_the_language() {
    use std::fs;

    use flaxative_platform::desktop_entry::{
        self, DESKTOP_FILE, InstallOptions, Launch, Outcome, XdgDirs,
    };

    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let executable = root.join("apps/Flaxative.AppImage");
    fs::create_dir_all(executable.parent().expect("parent")).expect("mkdir");
    fs::write(&executable, b"#!/bin/sh\n").expect("write");
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let launch = Launch {
        executable: executable.clone(),
        appimage: Some(executable),
        installed: true,
    };
    let dirs = XdgDirs {
        data_home: root.join("data"),
        data_dirs: vec![root.join("system")],
        config_home: root.join("config"),
    };
    let options = InstallOptions {
        disabled: false,
        fluxer_scheme: false,
    };
    let entry = || {
        fs::read_to_string(dirs.data_home.join("applications").join(DESKTOP_FILE))
            .expect("the desktop entry")
    };

    assert_eq!(
        desktop_entry::install_with(&launch, &dirs, &options),
        Outcome::Written
    );
    let english = entry();
    assert!(!english.contains("GenericName["), "{english}");

    // In French: the English lines stay, each followed by its translation for the locale;
    // the actions are named in French; the entry is written again.
    assert_eq!(
        french(|| desktop_entry::install_with(&launch, &dirs, &options)),
        Outcome::Written
    );
    let translated = entry();
    let lines: Vec<&str> = translated.lines().collect();
    let at = |line: &str| {
        lines
            .iter()
            .position(|l| *l == line)
            .unwrap_or_else(|| panic!("no line {line:?} in\n{translated}"))
    };
    assert_eq!(
        at("GenericName[fr]=Messagerie instantanée"),
        at("GenericName=Instant Messenger") + 1
    );
    assert_eq!(
        at("Comment[fr]=Messagerie instantanée et VoIP"),
        at("Comment=Instant messaging and VoIP") + 1
    );
    at("Name=Ouvrir les réglages");
    at("Name=Nouveau message privé");
    assert!(!translated.contains("Name=Open settings"), "{translated}");

    // Back in English, the entry is the English one again.
    assert_eq!(
        desktop_entry::install_with(&launch, &dirs, &options),
        Outcome::Written
    );
    assert_eq!(entry(), english);
}
