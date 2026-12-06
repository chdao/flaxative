//! The `[games]` table of `settings.toml` (Game activity plan Task 5; spec §9.2), in a
//! temporary directory: the switches written by name and read value by value, the hidden
//! games as `GameKey` texts, the added games as `{ exe, name }` tables. Made-up games only.

use std::fs;

use flaxative_core::games::{AddedGame, GameKey, GamesSettings, QuickShareProfile};
use flaxative_platform::{Paths, settings};

const INSTALLATION: &str = "0b0e6f0e-6a53-4c0e-9d0a-3f1f8f1d2c3b";
const TOKEN: &str = "abcdefghijklmnopqrstuvwxyz012345";

fn write(paths: &Paths, text: &str) {
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(settings::file(paths), text).expect("write");
}

fn read(paths: &Paths) -> String {
    fs::read_to_string(settings::file(paths)).expect("read")
}

/// A file with the generated values, so loading it writes nothing back by itself.
fn header() -> String {
    format!("installation_id = \"{INSTALLATION}\"\n\n[status_api]\ntoken = \"{TOKEN}\"\n\n")
}

#[test]
fn file_without_the_table_loads_defaults() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(&paths, &format!("sidebar_width = 300\n{}", header()));
    assert_eq!(*settings::load(&paths).games, GamesSettings::default());

    // A fresh profile writes the table with the defaults: detection off.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    assert_eq!(*settings::load(&paths).games, GamesSettings::default());
    let text = read(&paths);
    assert!(text.contains("[games]"), "{text}");
    assert!(text.contains("detect = false"), "{text}");
}

#[test]
fn round_trip() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let mut local = settings::load(&paths);
    let changed = GamesSettings {
        detect: true,
        share: false,
        show_elapsed: false,
        hidden: vec![
            GameKey::Steam(4_242_420),
            GameKey::Exe("quest.exe".to_owned()),
        ],
        added: vec![
            AddedGame::new("quest.exe", "Example Quest").expect("valid"),
            AddedGame::new("other.x86_64", "Example Saga").expect("valid"),
        ],
        quick_share: false,
        quick_share_profile: QuickShareProfile::Current,
        notice_seen: true,
    };
    *local.games = changed.clone();
    settings::save(&paths, &local).expect("save");
    let text = read(&paths);
    assert!(text.contains("\"steam:4242420\""), "{text}");
    assert!(text.contains("quick_share_profile = \"current\""), "{text}");
    assert_eq!(*settings::load(&paths).games, changed);
}

#[test]
fn values_are_read_one_by_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!(
            "{}[games]\ndetect = true\nshare = \"no\"\nquick_share_profile = \"ultra\"\n\
             from_the_future = 1\nhidden = [\"steam:4242420\", 7, \"steam:0\", \"exe:Quest.EXE\"]\n\
             added = [{{ exe = \"quest.exe\", name = \"Example Quest\" }}, 3, {{ exe = \"x\" }}, \
             {{ exe = \"\", name = \"Nameless\" }}]\n",
            header()
        ),
    );
    let loaded = settings::load(&paths);
    assert_eq!(
        *loaded.games,
        GamesSettings {
            detect: true,
            hidden: vec![
                GameKey::Steam(4_242_420),
                GameKey::Exe("quest.exe".to_owned())
            ],
            added: vec![AddedGame::new("quest.exe", "Example Quest").expect("valid")],
            ..GamesSettings::default()
        }
    );

    // A table that is not a table, or lists that are not lists, are the defaults.
    write(&paths, &format!("games = 3\n{}", header()));
    assert_eq!(*settings::load(&paths).games, GamesSettings::default());
    write(
        &paths,
        &format!(
            "{}[games]\nshare = false\nhidden = \"steam:1\"\nadded = 4\n",
            header()
        ),
    );
    assert_eq!(
        *settings::load(&paths).games,
        GamesSettings {
            share: false,
            ..GamesSettings::default()
        }
    );
}
