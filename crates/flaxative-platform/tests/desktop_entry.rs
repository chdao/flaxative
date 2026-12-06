//! The Linux desktop entry and the URL schemes (Desktop shell 18, spec §10.1, §10.3, §10.4),
//! in temporary XDG directories, with a fake `xdg-mime` and the in-memory registry. Nothing
//! here touches the user's own desktop files or `mimeapps.list`.
//!
//! The one check against the real desktop, `real_xdg_mime_answers_a_query` (read only: it
//! asks `xdg-mime` who handles `flaxative://`, it sets nothing), runs only with
//! `FLUXER_DESKTOP_TESTS=1`:
//!
//! ```text
//! FLUXER_DESKTOP_TESTS=1 cargo test -p flaxative-platform --test desktop_entry real_ -- --nocapture
//! ```

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use flaxative_platform::desktop_entry::registry::{MemoryRegistry, Registry};
use flaxative_platform::desktop_entry::{
    self, LEGACY_SCHEME, Launch, OUR_SCHEME, SchemeOwner, url_scheme,
};
use flaxative_platform::update::{EnvSource, TargetOs, VelopackProbe};

#[derive(Default)]
struct FakeEnv(HashMap<&'static str, OsString>);

impl FakeEnv {
    fn with(mut self, key: &'static str, value: impl Into<OsString>) -> Self {
        self.0.insert(key, value.into());
        self
    }
}

impl EnvSource for FakeEnv {
    fn var_os(&self, key: &str) -> Option<OsString> {
        self.0.get(key).cloned()
    }
}

struct FakeProbe(bool);

impl VelopackProbe for FakeProbe {
    fn is_installed(&self) -> bool {
        self.0
    }
}

fn make_executable(path: &Path) {
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, b"#!/bin/sh\n").expect("write");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
}

#[test]
fn may_claim_rule() {
    assert!(desktop_entry::may_claim(OUR_SCHEME, SchemeOwner::Other));
    assert!(desktop_entry::may_claim(OUR_SCHEME, SchemeOwner::None));
    assert!(desktop_entry::may_claim(LEGACY_SCHEME, SchemeOwner::None));
    assert!(desktop_entry::may_claim(LEGACY_SCHEME, SchemeOwner::Ours));
    assert!(!desktop_entry::may_claim(LEGACY_SCHEME, SchemeOwner::Other));
}

#[test]
fn launch_detected_per_install() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();

    // An AppImage: the image file is what the desktop launches.
    let image = root.join("Flaxative.AppImage");
    make_executable(&image);
    let appdir = root.join("mount");
    let exe = appdir.join("usr/bin/flaxative");
    let env = FakeEnv::default()
        .with("APPIMAGE", image.as_os_str())
        .with("APPDIR", appdir.as_os_str());
    let launch = Launch::detect_as(TargetOs::Linux, &env, &exe, &FakeProbe(false));
    assert_eq!(
        launch,
        Launch {
            executable: image.clone(),
            appimage: Some(image),
            installed: true,
        }
    );

    // `cargo run`: a development build.
    let dev = root.join("target/debug/flaxative");
    let launch = Launch::detect_as(
        TargetOs::Linux,
        &FakeEnv::default(),
        &dev,
        &FakeProbe(false),
    );
    assert_eq!(
        launch,
        Launch {
            executable: dev.clone(),
            appimage: None,
            installed: false,
        }
    );

    // A Velopack install runs from `current`; the stub beside it survives updates.
    let current = root.join("Flaxative/current/flaxative.exe");
    make_executable(&current);
    let stub = root.join("Flaxative/flaxative.exe");
    let launch = Launch::detect_as(
        TargetOs::Windows,
        &FakeEnv::default(),
        &current,
        &FakeProbe(true),
    );
    assert_eq!(launch.executable, current, "no stub yet");
    assert!(launch.installed);
    make_executable(&stub);
    let launch = Launch::detect_as(
        TargetOs::Windows,
        &FakeEnv::default(),
        &current,
        &FakeProbe(true),
    );
    assert_eq!(
        launch,
        Launch {
            executable: stub,
            appimage: None,
            installed: true,
        }
    );
    // A portable exe is not installed.
    let launch = Launch::detect_as(
        TargetOs::Windows,
        &FakeEnv::default(),
        &current,
        &FakeProbe(false),
    );
    assert!(!launch.installed);
    assert_eq!(launch.executable, current);
}

const EXE: &str = r"C:\Users\someone\AppData\Local\Flaxative\flaxative.exe";

fn windows_launch() -> Launch {
    Launch {
        executable: PathBuf::from(EXE),
        appimage: None,
        installed: true,
    }
}

#[test]
fn windows_scheme_values() {
    let registry = MemoryRegistry::default();
    let launch = windows_launch();
    assert_eq!(
        url_scheme::owner(&registry, OUR_SCHEME, &launch).expect("owner"),
        SchemeOwner::None
    );
    for _ in 0..2 {
        assert!(url_scheme::register(&registry, OUR_SCHEME, &launch).expect("register"));
    }
    let get = |key: &str, name: &str| registry.get_string(key, name).expect("get");
    assert_eq!(
        get(r"Software\Classes\flaxative", "").as_deref(),
        Some("URL:flaxative")
    );
    assert_eq!(
        get(r"Software\Classes\flaxative", "URL Protocol").as_deref(),
        Some("")
    );
    assert_eq!(
        get(r"Software\Classes\flaxative\DefaultIcon", "").as_deref(),
        Some(format!("\"{EXE}\",0").as_str())
    );
    assert_eq!(
        get(r"Software\Classes\flaxative\shell\open\command", "").as_deref(),
        Some(format!("\"{EXE}\" --url \"%1\"").as_str())
    );
    assert_eq!(
        url_scheme::command(&launch).as_deref(),
        Some(format!("\"{EXE}\" --url \"%1\"").as_str())
    );
    assert_eq!(
        url_scheme::owner(&registry, OUR_SCHEME, &launch).expect("owner"),
        SchemeOwner::Ours
    );
    // The registry is not case sensitive.
    assert_eq!(
        get(r"SOFTWARE\classes\FLAXATIVE\shell\open\command", "").as_deref(),
        Some(format!("\"{EXE}\" --url \"%1\"").as_str())
    );
}

#[test]
fn windows_scheme_not_stolen() {
    let registry = MemoryRegistry::default();
    let launch = windows_launch();
    let electron = r#""C:\Users\someone\AppData\Local\fluxer\Fluxer.exe" "%1""#;
    registry
        .set_string(r"Software\Classes\fluxer\shell\open\command", "", electron)
        .expect("set");
    assert_eq!(
        url_scheme::owner(&registry, LEGACY_SCHEME, &launch).expect("owner"),
        SchemeOwner::Other
    );
    assert!(!url_scheme::register(&registry, LEGACY_SCHEME, &launch).expect("register"));
    assert_eq!(
        registry
            .get_string(r"Software\Classes\fluxer\shell\open\command", "")
            .expect("get")
            .as_deref(),
        Some(electron)
    );
    assert_eq!(
        registry
            .get_string(r"Software\Classes\fluxer", "URL Protocol")
            .expect("get"),
        None
    );

    // `flaxative://` is ours whoever held it.
    registry
        .set_string(
            r"Software\Classes\flaxative\shell\open\command",
            "",
            electron,
        )
        .expect("set");
    assert!(url_scheme::register(&registry, OUR_SCHEME, &launch).expect("register"));
    assert_eq!(
        url_scheme::owner(&registry, OUR_SCHEME, &launch).expect("owner"),
        SchemeOwner::Ours
    );

    // A free `fluxer://` is taken; a path in another case is still ours.
    let registry = MemoryRegistry::default();
    assert!(url_scheme::register(&registry, LEGACY_SCHEME, &launch).expect("register"));
    let upper = Launch {
        executable: PathBuf::from(EXE.to_uppercase()),
        ..windows_launch()
    };
    assert_eq!(
        url_scheme::owner(&registry, LEGACY_SCHEME, &upper).expect("owner"),
        SchemeOwner::Ours
    );

    // Odd schemes and paths are refused before anything is written.
    assert!(url_scheme::register(&registry, "a b", &launch).is_err());
    let odd = Launch {
        executable: PathBuf::from(r#"C:\a"b\flaxative.exe"#),
        ..windows_launch()
    };
    assert!(url_scheme::register(&registry, OUR_SCHEME, &odd).is_err());
}

#[test]
fn memory_registry_values() {
    let registry = MemoryRegistry::default();
    let key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    assert_eq!(
        registry.get_binary(key, "Forked.Flaxative").expect("get"),
        None
    );
    registry
        .set_binary(key, "Forked.Flaxative", &[3, 0, 0, 0])
        .expect("set");
    assert_eq!(
        registry.get_binary(key, "forked.flaxative").expect("get"),
        Some(vec![3, 0, 0, 0])
    );
    // A value of the other type is an error, as `RegGetValueW` with a type filter.
    assert!(registry.get_string(key, "Forked.Flaxative").is_err());
    registry
        .delete_value(key, "Forked.Flaxative")
        .expect("delete");
    registry
        .delete_value(key, "Forked.Flaxative")
        .expect("absent is fine");
    assert_eq!(
        registry.get_binary(key, "Forked.Flaxative").expect("get"),
        None
    );
}

/// The Linux desktop entry and `xdg-mime`: Unix paths and executable bits.
#[cfg(unix)]
mod linux {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    use flaxative_platform::desktop_entry::{
        self, DESKTOP_FILE, DISABLE_ENV, InstallOptions, LEGACY_SCHEME, Launch, MimeTool,
        OUR_SCHEME, Outcome, SchemeOwner, SkipReason, XdgDirs, url_scheme,
    };

    use super::{FakeEnv, make_executable};

    /// The desktop file the AppImage carries (`packaging/linux/flaxative.desktop`).
    const PACKAGED: &str = include_str!("../../../packaging/linux/flaxative.desktop");

    /// `xdg-mime` with its defaults in a map; records what it was asked to set.
    #[derive(Default)]
    struct FakeMime {
        defaults: RefCell<HashMap<String, String>>,
        set_calls: RefCell<Vec<(String, String)>>,
    }

    impl FakeMime {
        fn with(self, mime: &str, desktop: &str) -> Self {
            self.defaults
                .borrow_mut()
                .insert(mime.to_owned(), desktop.to_owned());
            self
        }
    }

    impl MimeTool for FakeMime {
        fn query_default(&self, mime: &str) -> io::Result<Option<String>> {
            Ok(self.defaults.borrow().get(mime).cloned())
        }

        fn set_default(&self, desktop_file: &str, mime: &str) -> io::Result<()> {
            self.set_calls
                .borrow_mut()
                .push((desktop_file.to_owned(), mime.to_owned()));
            self.defaults
                .borrow_mut()
                .insert(mime.to_owned(), desktop_file.to_owned());
            Ok(())
        }
    }

    /// Temporary XDG directories and an installed AppImage inside them.
    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        dirs: XdgDirs,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let root = dir.path().to_path_buf();
            let dirs = XdgDirs {
                data_home: root.join("data"),
                data_dirs: vec![root.join("system")],
                config_home: root.join("config"),
            };
            Self {
                _dir: dir,
                root,
                dirs,
            }
        }

        /// An installed launch whose executable is a real, executable file at `relative`.
        fn launch(&self, relative: &str) -> Launch {
            let path = self.root.join(relative);
            make_executable(&path);
            Launch {
                executable: path.clone(),
                appimage: Some(path),
                installed: true,
            }
        }

        fn entry_path(&self) -> PathBuf {
            self.dirs.data_home.join("applications").join(DESKTOP_FILE)
        }

        fn entry(&self) -> String {
            fs::read_to_string(self.entry_path()).expect("the desktop entry")
        }
    }

    fn options() -> InstallOptions {
        InstallOptions {
            disabled: false,
            fluxer_scheme: true,
        }
    }

    /// The value of `key` in the `[Desktop Entry]` group (not in an action group).
    fn main_value<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
        let prefix = format!("{key}=");
        contents
            .lines()
            .take_while(|line| !line.starts_with("[Desktop Action "))
            .find_map(|line| line.strip_prefix(prefix.as_str()))
    }

    fn quoted(path: &Path) -> String {
        format!("\"{}\"", path.display())
    }

    #[test]
    fn writes_entry_with_expected_keys() {
        let fixture = Fixture::new();
        let launch = fixture.launch("apps/Flaxative.AppImage");
        let exe = &launch.executable;

        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );
        let entry = fixture.entry();

        // Every key of the packaged file's main group, with its value, except the launch
        // command and the schemes (the packaged file lists `flaxative` only; checked below).
        for line in PACKAGED
            .lines()
            .take_while(|line| !line.starts_with("[Desktop Action "))
            .filter(|line| line.contains('='))
        {
            let (key, value) = line.split_once('=').expect("key=value");
            if key == "Exec" || key == "MimeType" {
                continue;
            }
            assert_eq!(main_value(&entry, key), Some(value), "{key}");
        }
        let exe_text = exe.to_str().expect("utf-8");
        assert_eq!(
            main_value(&entry, "Exec"),
            Some(format!("{} %U", quoted(exe)).as_str())
        );
        assert_eq!(main_value(&entry, "TryExec"), Some(exe_text));
        assert_eq!(
            main_value(&entry, "MimeType"),
            Some("x-scheme-handler/flaxative;x-scheme-handler/fluxer;")
        );
        assert_eq!(main_value(&entry, "Actions"), Some("open-settings;new-dm;"));
        assert_eq!(main_value(&entry, "NoDisplay"), None);
        assert!(entry.starts_with("[Desktop Entry]\n# X-Generated-By=flaxative\n"));
        let digest = entry
            .lines()
            .find_map(|line| line.strip_prefix("# X-Generated-Digest="))
            .expect("digest line");
        assert_eq!(digest.len(), 64);
        assert!(digest.chars().all(|c| c.is_ascii_hexdigit()));

        // The "Open settings" action (`D/MainI18n.ts:99`).
        let action = entry
            .split("[Desktop Action open-settings]\n")
            .nth(1)
            .expect("action group");
        assert!(action.contains("Name=Open settings\n"), "{action}");
        assert!(
            action.contains(&format!("Exec={} --task open-settings\n", quoted(exe))),
            "{action}"
        );

        // The "New direct message" action (`D/MainI18n.ts:101`, #942).
        let action = entry
            .split("[Desktop Action new-dm]\n")
            .nth(1)
            .expect("action group");
        assert!(action.contains("Name=New direct message\n"), "{action}");
        assert!(
            action.contains(&format!("Exec={} --task new-dm\n", quoted(exe))),
            "{action}"
        );

        // The icon the entry names.
        let icon = fixture
            .dirs
            .data_home
            .join("icons/hicolor/scalable/apps/flaxative.svg");
        let svg = fs::read_to_string(icon).expect("icon");
        assert!(svg.contains("<svg"), "{svg}");
    }

    #[test]
    fn idempotent() {
        let fixture = Fixture::new();
        let launch = fixture.launch("apps/Flaxative.AppImage");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );
        let first = fixture.entry();
        for _ in 0..2 {
            assert_eq!(
                desktop_entry::install_with(&launch, &fixture.dirs, &options()),
                Outcome::UpToDate
            );
        }
        assert_eq!(fixture.entry(), first);
        // No temporary file left behind.
        let names: Vec<_> = fs::read_dir(fixture.dirs.data_home.join("applications"))
            .expect("dir")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(names, vec![OsString::from(DESKTOP_FILE)]);
    }

    #[test]
    fn repairs_stale_exec() {
        let fixture = Fixture::new();
        let old = fixture.launch("old/Flaxative.AppImage");
        assert_eq!(
            desktop_entry::install_with(&old, &fixture.dirs, &options()),
            Outcome::Written
        );

        // The AppImage was moved: the generated entry is rewritten with the new path.
        fs::remove_file(&old.executable).expect("rm");
        let new = fixture.launch("new/Flaxative.AppImage");
        assert_eq!(
            desktop_entry::install_with(&new, &fixture.dirs, &options()),
            Outcome::Written
        );
        let entry = fixture.entry();
        assert_eq!(
            main_value(&entry, "TryExec"),
            new.executable.to_str(),
            "{entry}"
        );
        assert!(!entry.contains("old/Flaxative.AppImage"), "{entry}");

        // An entry without our marker whose program is gone is stale, and replaced too.
        let gone = fixture.root.join("gone/Flaxative.AppImage");
        fs::write(
            fixture.entry_path(),
            format!(
                "[Desktop Entry]\nType=Application\nName=Flaxative\nExec={} %U\nTryExec={}\n",
                quoted(&gone),
                gone.display()
            ),
        )
        .expect("write");
        assert_eq!(
            desktop_entry::install_with(&new, &fixture.dirs, &options()),
            Outcome::Written
        );
        assert_eq!(
            main_value(&fixture.entry(), "TryExec"),
            new.executable.to_str()
        );
    }

    #[test]
    fn hand_edited_file_left_alone() {
        let fixture = Fixture::new();
        let launch = fixture.launch("apps/Flaxative.AppImage");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );

        // An edited generated file: the digest no longer matches.
        let edited = fixture.entry().replace("Terminal=false", "Terminal=true");
        fs::write(fixture.entry_path(), &edited).expect("write");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Skipped(SkipReason::HandEdited)
        );
        assert_eq!(fixture.entry(), edited);

        // A file the user wrote, whose program exists.
        let own = format!(
            "[Desktop Entry]\nType=Application\nName=My Flaxative\nExec={} --flag\nTryExec={}\n",
            quoted(&launch.executable),
            launch.executable.display()
        );
        fs::write(fixture.entry_path(), &own).expect("write");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Skipped(SkipReason::HandEdited)
        );
        assert_eq!(fixture.entry(), own);
    }

    #[test]
    fn system_entry_skips() {
        let fixture = Fixture::new();
        let launch = fixture.launch("apps/Flaxative.AppImage");

        // Our own entry, written before the system one was installed.
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );
        assert!(fixture.entry_path().exists());

        let system = fixture.dirs.data_dirs[0].join("applications");
        fs::create_dir_all(&system).expect("mkdir");
        fs::write(system.join(DESKTOP_FILE), PACKAGED).expect("write");

        // The generated entry would shadow the system one: it is removed.
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Skipped(SkipReason::SystemEntry)
        );
        assert!(!fixture.entry_path().exists());

        // A hand-written one is kept.
        fs::write(fixture.entry_path(), "[Desktop Entry]\nName=Mine\n").expect("write");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Skipped(SkipReason::SystemEntry)
        );
        assert_eq!(fixture.entry(), "[Desktop Entry]\nName=Mine\n");
    }

    #[test]
    fn odd_paths_refused() {
        let fixture = Fixture::new();
        for odd in [
            "apps/Fla\"xative.AppImage",
            "apps/Fla\nxative.AppImage",
            "apps/Fla%xative.AppImage",
            "apps/Fla\txative.AppImage",
        ] {
            let launch = Launch {
                executable: fixture.root.join(odd),
                appimage: None,
                installed: true,
            };
            assert_eq!(
                desktop_entry::install_with(&launch, &fixture.dirs, &options()),
                Outcome::Skipped(SkipReason::UnsafePath),
                "{odd:?}"
            );
            assert!(!fixture.entry_path().exists(), "{odd:?}");
            assert_eq!(url_scheme::command(&launch), None, "{odd:?}");
        }

        let relative = Launch {
            executable: PathBuf::from("Flaxative.AppImage"),
            appimage: None,
            installed: true,
        };
        assert_eq!(
            desktop_entry::install_with(&relative, &fixture.dirs, &options()),
            Outcome::Skipped(SkipReason::UnsafePath)
        );

        // Spaces, `$`, a backtick and a backslash are fine, quoted and escaped as the
        // specification asks (inside the quotes `\$`, then `\\` as a string value).
        let launch = fixture.launch("my apps/$HOME`x`\\Flaxative.AppImage");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );
        let dir = fixture.root.display().to_string().replace('\\', "\\\\");
        assert_eq!(
            main_value(&fixture.entry(), "Exec"),
            Some(
                format!("\"{dir}/my apps/\\\\$HOME\\\\`x\\\\`\\\\\\\\Flaxative.AppImage\" %U")
                    .as_str()
            )
        );
    }

    #[test]
    fn development_build_and_switch_skip() {
        let fixture = Fixture::new();
        let mut launch = fixture.launch("target/debug/flaxative");
        launch.appimage = None;
        launch.installed = false;
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Skipped(SkipReason::DevelopmentBuild)
        );

        let launch = fixture.launch("apps/Flaxative.AppImage");
        let env = FakeEnv::default().with(DISABLE_ENV, "1");
        let disabled = InstallOptions::detect(&env, &FakeMime::default());
        assert!(disabled.disabled);
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &disabled),
            Outcome::Skipped(SkipReason::Disabled)
        );
        assert!(!fixture.entry_path().exists());
        let env = FakeEnv::default().with(DISABLE_ENV, "0");
        assert!(!InstallOptions::detect(&env, &FakeMime::default()).disabled);
    }

    #[test]
    fn another_entry_for_the_same_program_hides_ours() {
        let fixture = Fixture::new();
        let launch = fixture.launch("Applications/Flaxative.AppImage");
        let applications = fixture.dirs.data_home.join("applications");
        fs::create_dir_all(&applications).expect("mkdir");
        // As AppImageLauncher integrates an AppImage.
        fs::write(
            applications.join("appimagekit_0123-Flaxative.desktop"),
            format!(
                "[Desktop Entry]\nName=Flaxative\nExec={} %U\n",
                launch.executable.display()
            ),
        )
        .expect("write");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );
        assert_eq!(main_value(&fixture.entry(), "NoDisplay"), Some("true"));
    }

    #[test]
    fn fluxer_scheme_only_when_free() {
        let fluxer = format!("x-scheme-handler/{LEGACY_SCHEME}");
        let env = FakeEnv::default();
        for (owner, expected) in [
            (None, true),
            (Some(DESKTOP_FILE), true),
            (Some("org.fluxer.Fluxer.desktop"), false),
        ] {
            let mime = match owner {
                Some(desktop) => FakeMime::default().with(&fluxer, desktop),
                None => FakeMime::default(),
            };
            let options = InstallOptions::detect(&env, &mime);
            assert_eq!(options.fluxer_scheme, expected, "{owner:?}");

            let fixture = Fixture::new();
            let launch = fixture.launch("apps/Flaxative.AppImage");
            assert_eq!(
                desktop_entry::install_with(&launch, &fixture.dirs, &options),
                Outcome::Written
            );
            let mime_type = if expected {
                "x-scheme-handler/flaxative;x-scheme-handler/fluxer;"
            } else {
                "x-scheme-handler/flaxative;"
            };
            assert_eq!(main_value(&fixture.entry(), "MimeType"), Some(mime_type));
        }
    }

    #[test]
    fn scheme_owner_and_claim() {
        let flaxative = format!("x-scheme-handler/{OUR_SCHEME}");
        let fluxer = format!("x-scheme-handler/{LEGACY_SCHEME}");

        let mime = FakeMime::default();
        assert_eq!(
            desktop_entry::scheme_owner_with(&mime, OUR_SCHEME),
            SchemeOwner::None
        );
        // Free: claimed.
        assert!(desktop_entry::claim_with(&mime, LEGACY_SCHEME).expect("claim"));
        assert_eq!(
            desktop_entry::scheme_owner_with(&mime, LEGACY_SCHEME),
            SchemeOwner::Ours
        );
        // Already ours: nothing more is set.
        assert!(!desktop_entry::claim_with(&mime, LEGACY_SCHEME).expect("claim"));
        assert_eq!(mime.set_calls.borrow().len(), 1);

        // `fluxer://` held by another program (the Electron client) is not taken.
        let mime = FakeMime::default()
            .with(&fluxer, "fluxer.desktop")
            .with(&flaxative, "something-else.desktop");
        assert_eq!(
            desktop_entry::scheme_owner_with(&mime, LEGACY_SCHEME),
            SchemeOwner::Other
        );
        assert!(!desktop_entry::claim_with(&mime, LEGACY_SCHEME).expect("claim"));
        // `flaxative://` is always ours.
        assert!(desktop_entry::claim_with(&mime, OUR_SCHEME).expect("claim"));
        assert_eq!(
            *mime.set_calls.borrow(),
            vec![(DESKTOP_FILE.to_owned(), flaxative.clone())]
        );

        // A scheme that is not a scheme is never passed to the tool.
        let mime = FakeMime::default();
        for bad in ["", "Flax ative", "-flag", "a;b", "fluxer\n"] {
            assert!(desktop_entry::claim_with(&mime, bad).is_err(), "{bad:?}");
        }
        assert!(mime.set_calls.borrow().is_empty());
    }

    #[test]
    fn xdg_dirs_from_env() {
        let env = FakeEnv::default().with("HOME", "/home/someone");
        let dirs = XdgDirs::from_env(&env).expect("dirs");
        assert_eq!(dirs.data_home, PathBuf::from("/home/someone/.local/share"));
        assert_eq!(dirs.config_home, PathBuf::from("/home/someone/.config"));
        assert_eq!(
            dirs.data_dirs,
            vec![
                PathBuf::from("/usr/local/share"),
                PathBuf::from("/usr/share")
            ]
        );

        let env = env
            .with("XDG_DATA_HOME", "/data")
            .with("XDG_CONFIG_HOME", "/config")
            .with("XDG_DATA_DIRS", "/a::relative:/b");
        let dirs = XdgDirs::from_env(&env).expect("dirs");
        assert_eq!(dirs.data_home, PathBuf::from("/data"));
        assert_eq!(dirs.config_home, PathBuf::from("/config"));
        assert_eq!(
            dirs.data_dirs,
            vec![PathBuf::from("/a"), PathBuf::from("/b")]
        );

        // A relative override is ignored, as the base directory specification asks.
        let env = FakeEnv::default()
            .with("HOME", "/home/someone")
            .with("XDG_DATA_HOME", "relative");
        assert_eq!(
            XdgDirs::from_env(&env).expect("dirs").data_home,
            PathBuf::from("/home/someone/.local/share")
        );
        assert!(XdgDirs::from_env(&FakeEnv::default()).is_none());
    }

    /// The PNG sizes installed besides the SVG (#1501), as `packaging/linux/icons` holds them.
    const PNG_SIZES: [u32; 8] = [16, 24, 32, 48, 64, 128, 256, 512];

    /// Every icon file the client installs, under `$XDG_DATA_HOME`, named after the app id:
    /// the PNGs in [`PNG_SIZES`] order, then the SVG.
    fn icon_paths(fixture: &Fixture) -> Vec<PathBuf> {
        let hicolor = fixture.dirs.data_home.join("icons/hicolor");
        let app_id = flaxative_platform::APP_ID;
        let mut paths: Vec<PathBuf> = PNG_SIZES
            .iter()
            .map(|n| hicolor.join(format!("{n}x{n}/apps/{app_id}.png")))
            .collect();
        paths.push(hicolor.join(format!("scalable/apps/{app_id}.svg")));
        paths
    }

    /// Width and height from a PNG's `IHDR`, after checking the signature.
    fn png_size(bytes: &[u8]) -> (u32, u32) {
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
        assert_eq!(&bytes[12..16], b"IHDR");
        let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
        (word(16), word(20))
    }

    fn mtime(path: &Path) -> std::time::SystemTime {
        fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    fn set_mtime(path: &Path, time: std::time::SystemTime) {
        fs::File::open(path)
            .and_then(|file| file.set_modified(time))
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }

    fn a_day_ago() -> std::time::SystemTime {
        std::time::SystemTime::now() - std::time::Duration::from_secs(86_400)
    }

    #[test]
    fn installs_every_png_size_and_the_svg() {
        let fixture = Fixture::new();
        let launch = fixture.launch("apps/Flaxative.AppImage");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );
        let packaged = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/linux");
        for (path, n) in icon_paths(&fixture).iter().zip(PNG_SIZES) {
            let bytes =
                fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            assert_eq!(png_size(&bytes), (n, n), "{}", path.display());
            let source = packaged.join(format!("icons/hicolor/{n}x{n}/apps/flaxative.png"));
            assert_eq!(bytes, fs::read(source).expect("packaged PNG"), "{n} px");
        }
        let svg = icon_paths(&fixture).pop().expect("svg");
        assert_eq!(
            fs::read(svg).expect("svg"),
            fs::read(packaged.join("flaxative.svg")).expect("packaged SVG")
        );
    }

    /// A stale `icon-theme.cache` in the user's `hicolor` hides an icon added after it was
    /// built until the theme directory itself is newer than the cache (GTK and GNOME Shell
    /// compare the two); and a running shell rescans only when that directory's mtime
    /// changes. So the icons go first, then the theme directory is touched, then the entry.
    #[test]
    fn icons_first_then_the_theme_dir_is_bumped_then_the_entry() {
        let fixture = Fixture::new();
        let launch = fixture.launch("apps/Flaxative.AppImage");
        let icons = fixture.dirs.data_home.join("icons");
        let hicolor = icons.join("hicolor");
        // Another program's icons and the cache it built a day ago.
        fs::create_dir_all(hicolor.join("scalable/apps")).expect("mkdir");
        fs::write(hicolor.join("scalable/apps/other.svg"), "<svg/>").expect("write");
        fs::write(hicolor.join("icon-theme.cache"), "stale").expect("write");
        let old = a_day_ago();
        for path in [
            hicolor.join("icon-theme.cache"),
            hicolor.join("scalable/apps"),
            hicolor.join("scalable"),
            hicolor.clone(),
            icons.clone(),
        ] {
            set_mtime(&path, old);
        }

        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );
        assert!(mtime(&hicolor) > old, "the theme directory was not touched");
        assert!(mtime(&icons) > old, "the icons directory was not touched");
        assert!(mtime(&hicolor.join("icon-theme.cache")) < mtime(&hicolor));
        for icon in icon_paths(&fixture) {
            assert!(mtime(&icon) <= mtime(&hicolor), "{}", icon.display());
        }
        assert!(mtime(&hicolor) <= mtime(&fixture.entry_path()));
        // Nothing left behind by the touch.
        for dir in [&icons, &hicolor] {
            let names: Vec<_> = fs::read_dir(dir)
                .expect("dir")
                .map(|entry| entry.expect("entry").file_name())
                .collect();
            assert!(
                names
                    .iter()
                    .all(|name| !name.to_string_lossy().starts_with('.')),
                "{names:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn icons_are_installed_even_when_the_entry_cannot_be_written() {
        use std::os::unix::fs::PermissionsExt;

        let fixture = Fixture::new();
        let launch = fixture.launch("apps/Flaxative.AppImage");
        let applications = fixture.dirs.data_home.join("applications");
        fs::create_dir_all(&applications).expect("mkdir");
        fs::set_permissions(&applications, fs::Permissions::from_mode(0o555)).expect("chmod");
        if fs::write(applications.join("probe"), "").is_ok() {
            eprintln!("skipped: running with permission to write a read-only folder (root)");
            return;
        }
        let outcome = desktop_entry::install_with(&launch, &fixture.dirs, &options());
        fs::set_permissions(&applications, fs::Permissions::from_mode(0o755)).expect("chmod");
        assert!(
            matches!(outcome, Outcome::Skipped(SkipReason::Failed(_))),
            "{outcome:?}"
        );
        for icon in icon_paths(&fixture) {
            assert!(icon.is_file(), "{}", icon.display());
        }
    }

    #[test]
    fn a_second_run_writes_nothing_and_touches_nothing() {
        let fixture = Fixture::new();
        let launch = fixture.launch("apps/Flaxative.AppImage");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );
        let icons = fixture.dirs.data_home.join("icons");
        let old = a_day_ago();
        let mut watched = icon_paths(&fixture);
        watched.extend([icons.join("hicolor"), icons.clone(), fixture.entry_path()]);
        for path in &watched {
            assert!(path.exists(), "{}", path.display());
            set_mtime(path, old);
        }
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::UpToDate
        );
        for path in &watched {
            assert_eq!(mtime(path), old, "{} was touched", path.display());
        }
    }

    #[test]
    fn a_changed_icon_is_rewritten_and_the_theme_dir_bumped() {
        let fixture = Fixture::new();
        let launch = fixture.launch("apps/Flaxative.AppImage");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );
        let paths = icon_paths(&fixture);
        let packaged = fs::read(&paths[3]).expect("48 px");
        fs::write(&paths[3], b"not the icon").expect("write");
        fs::remove_file(&paths[7]).expect("rm 512 px");
        let hicolor = fixture.dirs.data_home.join("icons/hicolor");
        let old = a_day_ago();
        set_mtime(&hicolor, old);

        // The entry is up to date; the icons are repaired all the same.
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::UpToDate
        );
        assert_eq!(fs::read(&paths[3]).expect("48 px"), packaged);
        assert!(paths[7].is_file());
        assert!(mtime(&hicolor) > old);
    }

    #[test]
    fn system_entry_removes_our_icons_too() {
        let fixture = Fixture::new();
        let launch = fixture.launch("apps/Flaxative.AppImage");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Written
        );
        // One icon the user replaced with their own: not ours, kept.
        let paths = icon_paths(&fixture);
        for path in &paths {
            assert!(path.is_file(), "{}", path.display());
        }
        fs::write(&paths[0], b"my own icon").expect("write");
        let hicolor = fixture.dirs.data_home.join("icons/hicolor");
        let old = a_day_ago();
        set_mtime(&hicolor, old);

        let system = fixture.dirs.data_dirs[0].join("applications");
        fs::create_dir_all(&system).expect("mkdir");
        fs::write(system.join(DESKTOP_FILE), PACKAGED).expect("write");
        assert_eq!(
            desktop_entry::install_with(&launch, &fixture.dirs, &options()),
            Outcome::Skipped(SkipReason::SystemEntry)
        );
        assert!(!fixture.entry_path().exists());
        assert_eq!(fs::read(&paths[0]).expect("kept"), b"my own icon");
        for icon in &paths[1..] {
            assert!(!icon.exists(), "{} was left", icon.display());
        }
        assert!(mtime(&hicolor) > old);
    }

    #[test]
    fn real_xdg_mime_answers_a_query() {
        if std::env::var_os("FLUXER_DESKTOP_TESTS").is_none_or(|value| value != "1") {
            eprintln!("skipped: set FLUXER_DESKTOP_TESTS=1 to ask the desktop's xdg-mime");
            return;
        }
        let owner = desktop_entry::scheme_owner(OUR_SCHEME);
        eprintln!("flaxative:// is handled by: {owner:?}");
    }
}
