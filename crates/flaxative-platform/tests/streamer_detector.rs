//! Streaming privacy's capture-program detector (Settings plan Task 21, spec §11, §13.2):
//! the original's names and no other, over the games reader's fake and, on Linux, over the
//! fixture trees of `fixtures/streamer/linux/`; the forbid switch before any read. No test
//! passes `/proc` or opens the system's back end.

use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

use flaxative_platform::games::fake::FakeGamesControl;
use flaxative_platform::games::{GameDetector, GameKey, SeenGame, Source, Unavailable};
use flaxative_platform::streamer::fake::FakeCaptureAppsControl;
use flaxative_platform::streamer::{
    CAPTURE_PROGRAMS, CaptureAppDetector, ProcessList, SCAN_EVERY, is_capture_program,
    system_detector_with,
};

/// `MATCHED_PROCESS_NAMES` of `fluxer_desktop/src/main/StreamerModeProcessDetection.ts:22-33`,
/// copied.
const ORIGINAL: [&str; 10] = [
    "obs",
    "obs.exe",
    "obs32.exe",
    "obs64.exe",
    "obs-studio",
    "obs-studio.exe",
    "xsplit",
    "xsplit.exe",
    "xsplit.core.exe",
    "xsplit.broadcaster.exe",
];

fn added_game(exe: &str) -> SeenGame {
    SeenGame {
        key: GameKey::Exe(exe.to_owned()),
        name: "capture program".to_owned(),
        source: Source::Added,
        pids: vec![4242],
        started: None,
    }
}

fn over_fake() -> (ProcessList, FakeGamesControl) {
    let control = FakeGamesControl::new();
    let detector = ProcessList::new(Box::new(control.detector()) as Box<dyn GameDetector>);
    (detector, control)
}

#[test]
fn detector_matches_the_originals_names_only() {
    assert_eq!(CAPTURE_PROGRAMS, ORIGINAL);
    for name in ORIGINAL {
        assert!(is_capture_program(name), "{name}");
        assert!(is_capture_program(&name.to_uppercase()), "{name}, any case");
    }
    for name in [
        "",
        "obsidian",
        "obs-plugin",
        "obs64",
        "xsplit-helper",
        "xsplit.broadcaster",
        "streamlabs.exe",
        "example-editor",
    ] {
        assert!(!is_capture_program(name), "{name}");
    }

    // The games reader is told to look for those names, and nothing else.
    let (mut detector, control) = over_fake();
    let mut told: Vec<String> = control.added().into_iter().map(|added| added.exe).collect();
    told.sort();
    let mut expected: Vec<String> = ORIGINAL.iter().map(|name| (*name).to_owned()).collect();
    expected.sort();
    assert_eq!(told, expected);
    assert_eq!(control.scans(), 0, "making it reads nothing");

    // Detected only when the reader saw one of them.
    assert!(!detector.detect().expect("a look"));
    control.set_games(vec![added_game("obs64.exe")]);
    assert!(detector.detect().expect("a look"));
    control.set_games(vec![added_game("example-editor")]);
    assert!(!detector.detect().expect("a look"), "another added name");
    control.set_games(vec![SeenGame {
        key: GameKey::Steam(4_242_420),
        name: "Example Quest".to_owned(),
        source: Source::Steam,
        pids: vec![4243],
        started: None,
    }]);
    assert!(
        !detector.detect().expect("a look"),
        "a Steam game is not one"
    );
    assert_eq!(control.scans(), 4, "one scan per look");
    assert_eq!(detector.backend(), "fake");
}

#[test]
fn forbid_switch_is_honoured_before_any_read() {
    let opened = Arc::new(Mutex::new(0_u32));
    let open = {
        let opened = Arc::clone(&opened);
        move || {
            *opened.lock().unwrap_or_else(PoisonError::into_inner) += 1;
            Ok(Box::new(FakeGamesControl::new().detector()) as Box<dyn GameDetector>)
        }
    };
    let refused = system_detector_with(true, open.clone());
    assert!(matches!(refused, Err(Unavailable::Forbidden)));
    assert_eq!(
        *opened.lock().unwrap_or_else(PoisonError::into_inner),
        0,
        "the reader is not even opened"
    );
    assert!(system_detector_with(false, open).is_ok());
    assert_eq!(*opened.lock().unwrap_or_else(PoisonError::into_inner), 1);

    // The switch is the games one: anything but unset, empty or `0` forbids.
    assert!(flaxative_platform::games::forbidden_by(Some(
        std::ffi::OsStr::new("1")
    )));
    assert!(!flaxative_platform::games::forbidden_by(Some(
        std::ffi::OsStr::new("0")
    )));
    assert!(!flaxative_platform::games::forbidden_by(None));
}

#[test]
fn scans_no_more_often_than_the_original() {
    assert_eq!(SCAN_EVERY.as_secs(), 15);
}

#[test]
fn fake_counts_its_looks() {
    let control = FakeCaptureAppsControl::new();
    let mut detector = control.detector();
    control.queue(true);
    assert!(detector.detect().expect("a look"));
    assert!(!detector.detect().expect("a look"));
    control.set_running(true);
    assert!(detector.detect().expect("a look"));
    assert_eq!(control.detections(), 3);
    assert_eq!(control.made(), 1);
}

/// Everything logged on this thread while `f` runs, at every level: the records' targets,
/// messages and fields, without timestamps (a timestamp's digits can contain a pid, #1396).
fn logged(f: impl FnOnce()) -> String {
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);
    impl Write for Capture {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let capture = Capture::default();
    let writer = {
        let capture = capture.clone();
        move || capture.clone()
    };
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(writer)
        .with_ansi(false)
        .without_time()
        .finish();
    tracing::subscriber::with_default(subscriber, f);
    let bytes = capture
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn no_process_name_in_any_log() {
    let log = logged(|| {
        let (mut detector, control) = over_fake();
        control.set_games(vec![added_game("obs64.exe")]);
        assert!(detector.detect().expect("a look"));
        let _ = format!("{detector:?}");
    });
    for secret in ["obs", "4242", "capture program"] {
        assert!(!log.contains(secret), "{secret} in {log}");
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;

    use flaxative_platform::games::linux::{Files, LinuxGames, SystemFiles};
    use flaxative_platform::streamer::{NamesOnly, PROCESS_FILES};

    use super::*;

    const UID: u32 = 1000;

    fn case(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/streamer/linux")
            .join(name)
            .join("proc")
    }

    /// The system's files over a fixture tree, noting every path read.
    #[derive(Clone, Default)]
    struct Noting(Arc<Mutex<Vec<PathBuf>>>);

    impl Noting {
        fn names(&self) -> Vec<String> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
                .collect()
        }
    }

    impl Files for Noting {
        fn list(&self, dir: &Path) -> io::Result<Vec<(OsString, u64)>> {
            SystemFiles.list(dir)
        }
        fn read(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(path.to_path_buf());
            SystemFiles.read(path, limit)
        }
        fn modified(&self, path: &Path) -> Option<SystemTime> {
            SystemFiles.modified(path)
        }
    }

    /// The detector as `system_detector` makes it, over a fixture tree.
    fn detector(name: &str, files: Noting) -> ProcessList {
        let games = LinuxGames::with_files(case(name), Vec::new(), UID, Box::new(NamesOnly(files)));
        ProcessList::new(Box::new(games))
    }

    #[test]
    fn detector_matches_by_name_over_the_fixtures() {
        let noting = Noting::default();
        assert!(
            detector("with_capture", noting.clone())
                .detect()
                .expect("a look")
        );
        for name in ["without_capture", "other_user"] {
            assert!(
                !detector(name, noting.clone()).detect().expect("a look"),
                "{name}"
            );
        }
    }

    #[test]
    fn detector_reads_names_only() {
        let noting = Noting::default();
        let mut found = detector("without_capture", noting.clone());
        assert!(!found.detect().expect("a look"));
        let mut read = noting.names();
        read.sort();
        read.dedup();
        assert!(!read.is_empty());
        for name in &read {
            assert!(PROCESS_FILES.contains(&name.as_str()), "{name} was read");
        }

        // The same tree read with command lines would match: the restriction is what keeps
        // `obs64.exe` and `obs` in `cmdline` from counting.
        let mut games = LinuxGames::with_files(
            case("without_capture"),
            Vec::new(),
            UID,
            Box::new(SystemFiles),
        );
        games.set_added(&flaxative_platform::streamer::watched());
        assert!(!games.scan().expect("a scan").is_empty());
    }

    #[test]
    fn no_process_name_in_the_log_of_a_fixture_scan() {
        let log = logged(|| {
            let mut found = detector("with_capture", Noting::default());
            assert!(found.detect().expect("a look"));
        });
        for secret in ["obs", "4102", "example-editor", "fixtures"] {
            assert!(!log.contains(secret), "{secret} in {log}");
        }
    }
}
