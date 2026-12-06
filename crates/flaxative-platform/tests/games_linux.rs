//! Game activity Task 8 (spec §6.2, §6.5, §7, §8, §12): the Linux back end, `LinuxGames`, over
//! the fixture trees of `fixtures/games/linux/` and copies of them in temporary folders. No
//! test passes `/proc`, and none reads a Steam folder of this machine: every root is a
//! fixture's. Made-up games only.
#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flaxative_platform::games::linux::{self, Files, LinuxGames, ScanStats, SystemFiles};
use flaxative_platform::games::{
    AddedExe, GameDetector, GameKey, MAX_PROCESSES, SeenGame, Source, Unavailable,
};
use serde_json::Value;

const UID: u32 = 1000;

fn case(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/games/linux")
        .join(name)
}

/// The detector over a fixture case (or a copy of one), as the user `uid`.
fn games_in(case: &Path, uid: u32) -> LinuxGames {
    LinuxGames::new(
        case.join("proc"),
        linux::steam_roots(&case.join("home")),
        uid,
    )
}

fn games_with(case: &Path, uid: u32, files: impl Files + 'static) -> LinuxGames {
    LinuxGames::with_files(
        case.join("proc"),
        linux::steam_roots(&case.join("home")),
        uid,
        Box::new(files),
    )
}

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

/// `(key, name, source, pids, started)` of every game a scan saw.
type Seen = (GameKey, String, Source, Vec<u32>, Option<SystemTime>);

fn seen(games: Vec<SeenGame>) -> Vec<Seen> {
    games
        .into_iter()
        .map(|game| (game.key, game.name, game.source, game.pids, game.started))
        .collect()
}

/// What the case's `expected.json` says a scan sees.
fn expected(case: &Path) -> Vec<Seen> {
    let text = fs::read_to_string(case.join("expected.json")).expect("expected.json");
    let value: Value = serde_json::from_str(&text).expect("json");
    value["games"]
        .as_array()
        .expect("games")
        .iter()
        .map(|game| {
            (
                GameKey::Steam(u32::try_from(game["app_id"].as_u64().unwrap()).unwrap()),
                game["name"].as_str().unwrap().to_owned(),
                Source::Steam,
                game["pids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|pid| u32::try_from(pid.as_u64().unwrap()).unwrap())
                    .collect(),
                game["started"].as_u64().map(at),
            )
        })
        .collect()
}

fn scan_case(name: &str) -> Vec<Seen> {
    let case = case(name);
    let mut games = games_in(&case, UID);
    seen(games.scan().expect("scan"))
}

fn candidate_names(games: &mut LinuxGames) -> Vec<String> {
    games
        .candidates()
        .expect("candidates")
        .into_iter()
        .map(|candidate| candidate.exe)
        .collect()
}

/// Copies the tree `from` to `to`.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("mkdir");
    for entry in fs::read_dir(from).expect("read_dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy");
        }
    }
}

fn copy_case(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    copy_tree(&case(name), dir.path());
    dir
}

/// Writes a process `pid` of `uid` into the tree `proc_root`, started `ticks` after boot. A
/// folder already there is replaced by a new one (a new inode, as the kernel's is).
fn write_process(
    proc_root: &Path,
    pid: u32,
    uid: u32,
    comm: &str,
    cmdline: &[&str],
    environ: Option<&[&str]>,
    ticks: u64,
) {
    let staging = proc_root.join(format!(".new-{pid}"));
    fs::create_dir_all(&staging).expect("mkdir");
    fs::write(
        staging.join("status"),
        format!("Name:\t{comm}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
    )
    .unwrap();
    fs::write(staging.join("comm"), format!("{comm}\n")).unwrap();
    fs::write(
        staging.join("stat"),
        format!(
            "{pid} ({comm}) S 1 {pid} {pid} 0 -1 4194560 100 0 0 0 10 5 0 0 20 0 1 0 {ticks} 100000 50 0 0 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0\n"
        ),
    )
    .unwrap();
    let nul = |parts: &[&str]| -> Vec<u8> {
        parts
            .iter()
            .flat_map(|part| part.bytes().chain([0]))
            .collect()
    };
    fs::write(staging.join("cmdline"), nul(cmdline)).unwrap();
    if let Some(environ) = environ {
        fs::write(staging.join("environ"), nul(environ)).unwrap();
    }
    let dir = proc_root.join(pid.to_string());
    if dir.exists() {
        fs::remove_dir_all(&dir).unwrap();
    }
    fs::rename(&staging, &dir).unwrap();
}

/// What a detector read through its [`Files`], shared with the test.
#[derive(Clone, Default)]
struct Record {
    lists: Arc<Mutex<Vec<PathBuf>>>,
    reads: Arc<Mutex<Vec<PathBuf>>>,
}

impl Record {
    fn take(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        (
            std::mem::take(&mut *self.lists.lock().unwrap()),
            std::mem::take(&mut *self.reads.lock().unwrap()),
        )
    }
}

/// The system's files, every list and read recorded, and `extra` made-up process folders
/// (which do not exist) added to the listing of `proc_root`.
struct Counting {
    record: Record,
    proc_root: PathBuf,
    extra: u32,
}

impl Files for Counting {
    fn list(&self, dir: &Path) -> io::Result<Vec<(OsString, u64)>> {
        self.record.lists.lock().unwrap().push(dir.to_path_buf());
        let mut entries = SystemFiles.list(dir)?;
        if dir == self.proc_root {
            entries.extend(
                (0..self.extra).map(|n| (OsString::from((100_000 + n).to_string()), u64::from(n))),
            );
        }
        Ok(entries)
    }

    fn read(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
        self.record.reads.lock().unwrap().push(path.to_path_buf());
        SystemFiles.read(path, limit)
    }

    fn modified(&self, path: &Path) -> Option<SystemTime> {
        SystemFiles.modified(path)
    }
}

fn counting(case: &Path, extra: u32) -> (Counting, Record) {
    let record = Record::default();
    (
        Counting {
            record: record.clone(),
            proc_root: case.join("proc"),
            extra,
        },
        record,
    )
}

fn named(paths: &[PathBuf], file: &str) -> usize {
    paths
        .iter()
        .filter(|path| path.file_name() == Some(OsStr::new(file)))
        .count()
}

// ---------------------------------------------------------------------------------------------
// The fixture cases
// ---------------------------------------------------------------------------------------------

#[test]
fn native_game_detected_and_named() {
    let games = scan_case("native");
    assert_eq!(games, expected(&case("native")));
    assert_eq!(
        games,
        vec![(
            GameKey::Steam(4_242_420),
            "Example Quest".to_owned(),
            Source::Steam,
            vec![2101],
            Some(at(1_795_006_001)),
        )]
    );
}

#[test]
fn proton_game_detected_and_named() {
    let games = scan_case("proton");
    assert_eq!(games, expected(&case("proton")));
    // The game sits in the second library; Wine's helpers are left out, Proton's script is not.
    assert_eq!(games[0].1, "Example Racer \"Deluxe\"");
    assert_eq!(games[0].3, vec![2201, 2203]);
}

#[test]
fn flatpak_library_found() {
    let games = scan_case("flatpak");
    assert_eq!(games, expected(&case("flatpak")));
    assert_eq!(games.len(), 1);
}

#[test]
fn shortcut_without_manifest_is_not_shown_but_is_a_candidate() {
    let case = case("shortcut");
    let mut games = games_in(&case, UID);
    assert_eq!(seen(games.scan().expect("scan")), expected(&case));
    assert!(games.scan().expect("scan").is_empty());
    let candidates = candidate_names(&mut games);
    assert!(
        candidates.contains(&"examplegame".to_owned()),
        "{candidates:?}"
    );
    assert!(
        !candidates.contains(&"steam".to_owned()),
        "Steam is ignored"
    );
}

#[test]
fn unreadable_environ_falls_back_to_reaper() {
    let games = scan_case("no_environ");
    assert_eq!(games, expected(&case("no_environ")));
    assert_eq!(games[0].3, vec![2100], "the launch wrapper itself");
}

#[test]
fn steam_alone_is_not_a_game() {
    assert!(scan_case("steam_only").is_empty());
    assert_eq!(expected(&case("steam_only")), Vec::new());
    let case = case("steam_only");
    let mut games = games_in(&case, UID);
    let candidates = candidate_names(&mut games);
    assert!(
        candidates.iter().all(|exe| !exe.starts_with("steam")),
        "Steam's processes are not candidates: {candidates:?}"
    );
}

#[test]
fn every_case_matches_its_expected_file() {
    let root = case("");
    let mut cases = 0;
    for entry in fs::read_dir(&root).expect("linux fixtures") {
        let dir = entry.expect("entry").path();
        if !dir.is_dir() {
            continue;
        }
        let mut games = games_in(&dir, UID);
        assert_eq!(
            seen(games.scan().expect("scan")),
            expected(&dir),
            "{}",
            dir.display()
        );
        cases += 1;
    }
    assert!(cases >= 6, "only {cases} cases");
}

// ---------------------------------------------------------------------------------------------
// Added games and candidates
// ---------------------------------------------------------------------------------------------

#[test]
fn added_game_matches_by_exe_and_by_windows_path() {
    let tree = copy_case("native");
    let proc_root = tree.path().join("proc");
    // A game under Wine whose command line holds a Windows path.
    write_process(
        &proc_root,
        4000,
        UID,
        "ExampleRacer.ex",
        &["C:\\Games\\Example Racer\\ExampleRacer.exe", "-windowed"],
        Some(&["HOME=~"]),
        800_000,
    );
    // A program whose command line is empty: matched by `comm`.
    write_process(&proc_root, 4001, UID, "examplepuzzle", &[], None, 810_000);
    let mut games = games_in(tree.path(), UID);
    games.set_added(&[
        AddedExe {
            exe: "exampleracer.exe".into(),
            name: "My Racer".into(),
        },
        AddedExe {
            exe: "ExampleShell".into(),
            name: "My Shell".into(),
        },
        AddedExe {
            exe: "examplepuzzle".into(),
            name: "My Puzzle".into(),
        },
        AddedExe {
            exe: "notrunning".into(),
            name: "Not Running".into(),
        },
        // An ignored executable never counts, even added.
        AddedExe {
            exe: "steam".into(),
            name: "Steam".into(),
        },
    ]);
    let found = seen(games.scan().expect("scan"));
    let added: Vec<_> = found
        .iter()
        .filter(|game| game.2 == Source::Added)
        .cloned()
        .collect();
    assert_eq!(
        added,
        vec![
            (
                GameKey::Exe("exampleracer.exe".into()),
                "My Racer".into(),
                Source::Added,
                vec![4000],
                Some(at(1_795_008_000)),
            ),
            (
                GameKey::Exe("exampleshell".into()),
                "My Shell".into(),
                Source::Added,
                vec![3001],
                Some(at(1_795_000_400)),
            ),
            (
                GameKey::Exe("examplepuzzle".into()),
                "My Puzzle".into(),
                Source::Added,
                vec![4001],
                Some(at(1_795_008_100)),
            ),
        ]
    );
    // The Steam game is still there.
    assert!(found.iter().any(|game| game.0 == GameKey::Steam(4_242_420)));

    // Removing the list removes them.
    games.set_added(&[]);
    let found = seen(games.scan().expect("scan"));
    assert!(found.iter().all(|game| game.2 == Source::Steam));
}

#[test]
fn candidates_are_newest_first_without_games_or_ignored_programs() {
    let case = case("native");
    let mut games = games_in(&case, UID);
    // Newest first: examplebrowser (700000 ticks), exampleshell (40000); the game (2101), its
    // ignored helpers and another user's process are not offered.
    assert_eq!(
        candidate_names(&mut games),
        vec!["examplebrowser".to_owned(), "exampleshell".to_owned()]
    );
    let candidates = games.candidates().expect("candidates");
    assert_eq!(candidates[0].started, Some(at(1_795_007_000)));

    // An added game that runs is detected, so no longer a candidate.
    games.set_added(&[AddedExe {
        exe: "examplebrowser".into(),
        name: "Browser Quest".into(),
    }]);
    assert_eq!(candidate_names(&mut games), vec!["exampleshell".to_owned()]);
}

#[test]
fn candidates_list_one_entry_per_executable() {
    let tree = copy_case("steam_only");
    let proc_root = tree.path().join("proc");
    write_process(
        &proc_root,
        5000,
        UID,
        "exampletool",
        &["/opt/exampletool"],
        None,
        1000,
    );
    write_process(
        &proc_root,
        5001,
        UID,
        "exampletool",
        &["/opt/exampletool"],
        None,
        2000,
    );
    let mut games = games_in(tree.path(), UID);
    let candidates = games.candidates().expect("candidates");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].exe, "exampletool");
    assert_eq!(candidates[0].started, Some(at(1_795_000_020)), "the newest");
}

// ---------------------------------------------------------------------------------------------
// The table: read once, keyed by the process, bounded
// ---------------------------------------------------------------------------------------------

#[test]
fn second_scan_reads_no_environ_again() {
    let tree = copy_case("native");
    let (files, record) = counting(tree.path(), 0);
    let mut games = games_with(tree.path(), UID, files);

    let first = seen(games.scan().expect("scan"));
    assert_eq!(first, expected(&case("native")));
    let (lists, reads) = record.take();
    assert_eq!(lists.len(), 1, "one listing of the process folder");
    assert!(named(&reads, "environ") >= 1);
    assert!(
        named(&reads, "environ") <= 5,
        "environ of the own, unignored processes only: {reads:?}"
    );
    assert!(
        !reads.iter().any(|path| path.ends_with("900/environ")),
        "another user's environment is never read"
    );

    // Nothing started: a scan is one listing, and no file is read.
    let second = seen(games.scan().expect("scan"));
    assert_eq!(second, first);
    let (lists, reads) = record.take();
    assert_eq!(lists.len(), 1);
    assert_eq!(reads, Vec::<PathBuf>::new());
    assert_eq!(games.stats().new, 0);

    // A process that starts is read once, and only it.
    write_process(
        &tree.path().join("proc"),
        6000,
        UID,
        "exampletool",
        &["exampletool"],
        Some(&["HOME=~"]),
        900_000,
    );
    games.scan().expect("scan");
    let (_, reads) = record.take();
    assert!(!reads.is_empty());
    assert!(
        reads
            .iter()
            .all(|path| path.starts_with(tree.path().join("proc/6000"))),
        "{reads:?}"
    );
    assert_eq!(games.stats().new, 1);
    games.scan().expect("scan");
    assert_eq!(record.take().1, Vec::<PathBuf>::new());
}

#[test]
fn a_known_process_is_not_read_again_even_when_its_files_change() {
    let tree = copy_case("steam_only");
    let mut games = games_in(tree.path(), UID);
    assert!(games.scan().expect("scan").is_empty());
    // The environment of a process is that at `execve`; a known process keeps its entry.
    fs::write(
        tree.path().join("proc/1011/environ"),
        b"SteamAppId=4242420\0" as &[u8],
    )
    .unwrap();
    assert!(games.scan().expect("scan").is_empty());
}

#[test]
fn pid_reuse_is_a_new_process() {
    let tree = copy_case("steam_only");
    let proc_root = tree.path().join("proc");
    let mut games = games_in(tree.path(), UID);
    assert!(games.scan().expect("scan").is_empty());

    // Process 1011 ends and a game starts under the same id: a new folder.
    write_process(
        &proc_root,
        1011,
        UID,
        "examplequest.x8",
        &["examplequest.x86_64"],
        Some(&["SteamAppId=4242420"]),
        650_000,
    );
    let found = seen(games.scan().expect("scan"));
    assert_eq!(
        found,
        vec![(
            GameKey::Steam(4_242_420),
            "Example Quest".to_owned(),
            Source::Steam,
            vec![1011],
            Some(at(1_795_006_500)),
        )]
    );
    assert_eq!(games.stats().new, 1);

    // And when it ends, it is gone.
    fs::remove_dir_all(proc_root.join("1011")).unwrap();
    assert!(games.scan().expect("scan").is_empty());
}

#[test]
fn foreign_uid_is_skipped() {
    let case = case("native");
    // Process 900 belongs to root and carries the app id: never part of the user's game.
    let mut games = games_in(&case, UID);
    let found = seen(games.scan().expect("scan"));
    assert!(found.iter().all(|game| !game.3.contains(&900)));
    assert_eq!(games.stats().other_user, 1);
    assert!(!candidate_names(&mut games).contains(&"examplesysd".to_owned()));

    // As root, it is root's game, and the user's processes are skipped instead.
    let mut games = games_in(&case, 0);
    let found = seen(games.scan().expect("scan"));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].3, vec![900]);
}

#[test]
fn scan_is_bounded() {
    let case = case("native");
    let extra = 5000;
    let (files, record) = counting(&case, extra);
    let mut games = games_with(&case, UID, files);
    let found = seen(games.scan().expect("scan"));
    // The fixture's processes have the lowest ids and are looked at; the game is found.
    assert_eq!(found, expected(&case));
    let stats: ScanStats = games.stats();
    let real = fs::read_dir(case.join("proc"))
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_str()
                .unwrap()
                .parse::<u32>()
                .is_ok()
        })
        .count();
    assert_eq!(stats.listed, real + extra as usize);
    assert_eq!(stats.looked_at, MAX_PROCESSES);
    assert_eq!(stats.beyond, real + extra as usize - MAX_PROCESSES);
    let (_, reads) = record.take();
    let folders: BTreeSet<_> = reads
        .iter()
        .filter_map(|path| {
            path.strip_prefix(case.join("proc"))
                .ok()?
                .components()
                .next()
                .map(|part| part.as_os_str().to_owned())
        })
        .filter(|part| {
            part.to_str()
                .is_some_and(|text| text.parse::<u32>().is_ok())
        })
        .collect();
    assert!(folders.len() <= MAX_PROCESSES, "{}", folders.len());
    // The folders that vanished are remembered too: the next scan reads nothing.
    games.scan().expect("scan");
    assert_eq!(record.take().1, Vec::<PathBuf>::new());
}

#[test]
fn manifest_name_is_cached_until_the_manifest_changes() {
    let tree = copy_case("native");
    let (files, record) = counting(tree.path(), 0);
    let mut games = games_with(tree.path(), UID, files);
    assert_eq!(games.scan().expect("scan")[0].name, "Example Quest");
    record.take();
    assert_eq!(games.scan().expect("scan")[0].name, "Example Quest");
    assert_eq!(record.take().1, Vec::<PathBuf>::new(), "no manifest read");

    // Steam rewrites the manifest (a later modification time): read again.
    let manifest = tree
        .path()
        .join("home/.local/share/Steam/steamapps/appmanifest_4242420.acf");
    let text = fs::read_to_string(&manifest)
        .unwrap()
        .replace("Example Quest", "Example Quest II");
    fs::write(&manifest, text).unwrap();
    let file = fs::File::options().write(true).open(&manifest).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(60))
        .unwrap();
    assert_eq!(games.scan().expect("scan")[0].name, "Example Quest II");
}

// ---------------------------------------------------------------------------------------------
// Opening the back end
// ---------------------------------------------------------------------------------------------

fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
    move |name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| OsString::from(value))
    }
}

#[test]
fn sandboxed_client_is_unavailable() {
    let tree = copy_case("native");
    // The own user, as `/proc/self/status` would say.
    fs::create_dir_all(tree.path().join("proc/self")).unwrap();
    fs::write(
        tree.path().join("proc/self/status"),
        "Uid:\t1000\t1000\t1000\t1000\n",
    )
    .unwrap();
    let proc_root = tree.path().join("proc");
    let home = tree.path().join("home");

    for env in [
        env_of(&[("FLATPAK_ID", "io.example.Flaxative")]),
        env_of(&[("SNAP", "/snap/flaxative/1")]),
    ] {
        assert_eq!(
            linux::open_at(&env, &proc_root, Some(&home)).err(),
            Some(Unavailable::Sandboxed)
        );
    }
    // Empty values are no sandbox.
    let open = linux::open_at(
        &env_of(&[("FLATPAK_ID", ""), ("SNAP", "")]),
        &proc_root,
        Some(&home),
    );
    let mut games = open.expect("a detector");
    assert_eq!(games.capabilities().backend, "linux");
    assert!(games.capabilities().needs_polling);
    assert_eq!(seen(games.scan().expect("scan")), expected(&case("native")));

    // A process folder that gives nothing.
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        linux::open_at(&env_of(&[]), empty.path(), Some(&home)).err(),
        Some(Unavailable::NoProc)
    );
    assert_eq!(
        linux::open_at(&env_of(&[]), &empty.path().join("absent"), Some(&home)).err(),
        Some(Unavailable::NoProc)
    );
}

#[test]
fn steam_roots_are_the_known_places_under_home() {
    let roots = linux::steam_roots(Path::new("/home/example"));
    assert_eq!(roots.len(), 5);
    assert!(roots.contains(&PathBuf::from("/home/example/.local/share/Steam")));
    assert!(roots.contains(&PathBuf::from(
        "/home/example/.var/app/com.valvesoftware.Steam/.local/share/Steam"
    )));
}

#[test]
fn detector_is_send_and_its_debug_names_nothing() {
    fn assert_send<T: Send>() {}
    assert_send::<LinuxGames>();
    let case = case("native");
    let mut games = games_in(&case, UID);
    games.set_added(&[AddedExe {
        exe: "exampleshell".into(),
        name: "My Shell".into(),
    }]);
    games.scan().expect("scan");
    let text = format!("{games:?} {:?}", games.stats());
    for word in ["Example", "example", "4242420", "2101", "fixtures", "Steam"] {
        assert!(!text.contains(word), "{word} in {text}");
    }
}

// ---------------------------------------------------------------------------------------------
// Logs
// ---------------------------------------------------------------------------------------------

/// Everything logged in this test binary, from every thread.
fn captured_logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(writer)
            .with_ansi(false)
            .without_time()
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn nothing_logged_names_a_game() {
    let logs = captured_logs();
    for name in ["native", "proton", "no_environ", "shortcut", "flatpak"] {
        let case = case(name);
        let mut games = games_in(&case, UID);
        games.set_added(&[AddedExe {
            exe: "examplegame".into(),
            name: "Example Shortcut".into(),
        }]);
        games.scan().expect("scan");
        games.scan().expect("scan");
        games.candidates().expect("candidates");
    }
    let text = String::from_utf8_lossy(&logs.lock().unwrap()).into_owned();
    assert!(text.contains("games"), "the scans log their counts: {text}");
    for word in [
        "Example", "example", "4242420", "4242421", "2101", "2203", "fixtures", "Steam", ".acf",
        "environ",
    ] {
        assert!(!text.contains(word), "{word} in the log: {text}");
    }
}
