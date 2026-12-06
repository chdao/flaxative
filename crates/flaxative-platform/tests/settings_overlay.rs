//! The `[overlay]` table of `settings.toml` (Overlay plan Task 3; spec §5.1), in a temporary
//! directory: written by name, read value by value.

use std::fs;

use flaxative_core::overlay::{
    OFFSET_MAX, OPACITY_MIN, OverlayCorner, OverlayList, OverlaySettings, OverlaySize, ShowWhen,
};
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
    assert_eq!(*settings::load(&paths).overlay, OverlaySettings::default());

    // A fresh profile writes the table with the defaults.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    assert_eq!(*settings::load(&paths).overlay, OverlaySettings::default());
    let text = read(&paths);
    assert!(text.contains("[overlay]"), "{text}");
    assert!(text.contains("enabled = false"), "{text}");
    assert!(text.contains("corner = \"top_left\""), "{text}");
}

#[test]
fn round_trip() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let mut local = settings::load(&paths);
    let changed = OverlaySettings {
        enabled: true,
        corner: OverlayCorner::BottomRight,
        size: OverlaySize::Small,
        opacity: 55,
        list: OverlayList::SpeakingOnly,
        show_when: ShowWhen::Always,
        show_self: false,
        media_marks: false,
        join_leave_notes: false,
        in_captures: true,
        output: Some("DP-2".to_owned()),
        offset_x: 240,
        offset_y: 35,
    };
    *local.overlay = changed.clone();
    settings::save(&paths, &local).expect("save");
    let text = read(&paths);
    assert!(text.contains("opacity = 55"), "{text}");
    assert!(text.contains("output = \"DP-2\""), "{text}");
    assert!(text.contains("offset_x = 240"), "{text}");
    assert_eq!(*settings::load(&paths).overlay, changed);
}

#[test]
fn values_are_read_one_by_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!(
            "{}[overlay]\nenabled = true\ncorner = \"middle\"\nopacity = 3\nsize = 7\n\
             list = \"speaking_only\"\nfrom_the_future = true\noutput = \"\"\n\
             offset_x = 5000\noffset_y = -3\n",
            header()
        ),
    );
    let loaded = settings::load(&paths);
    assert_eq!(
        *loaded.overlay,
        OverlaySettings {
            enabled: true,
            opacity: OPACITY_MIN,
            list: OverlayList::SpeakingOnly,
            // Offsets beyond the slider's ends are brought onto it (#1059).
            offset_x: OFFSET_MAX,
            offset_y: 0,
            ..OverlaySettings::default()
        }
    );

    // A table that is not a table is the defaults.
    write(&paths, &format!("overlay = 3\n{}", header()));
    assert_eq!(*settings::load(&paths).overlay, OverlaySettings::default());
}
