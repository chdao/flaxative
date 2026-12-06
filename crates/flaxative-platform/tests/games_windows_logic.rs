//! Game activity Task 9 (spec §6.1, §12): the Windows back end's logic, run on every OS over
//! the JSON fixtures of `fixtures/games/windows/` (a registry, a process table, image paths and
//! Steam's files; never the real registry, snapshot or Steam folder). Made-up games only.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use flaxative_core::games::{GameKey, Source};
use flaxative_platform::desktop_entry::registry::{MemoryRegistry, Registry};
use flaxative_platform::games::windows::{
    IMAGE_PATH_ACCESS, STEAM_KEY, SteamRegistry, WindowsFacts, ancestry_pids, candidates, detect,
    needs_polling, steam_registry,
};
use flaxative_platform::games::{AddedExe, SeenGame};
use proptest::prelude::*;
use serde_json::Value;

fn fixture(case: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/games/windows")
        .join(format!("{case}.json"));
    serde_json::from_str(&fs::read_to_string(&path).expect("fixture")).expect("json")
}

/// A Windows path as the fixtures key their files: `/` separators, no case, no trailing one.
fn norm(path: &str) -> String {
    path.replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// What a fixture gives, apart from the reader of its files.
struct Case {
    registry: SteamRegistry,
    processes: Vec<(u32, u32, String)>,
    image_paths: BTreeMap<u32, String>,
    files: BTreeMap<String, String>,
    expected: Value,
}

fn case(name: &str) -> Case {
    let value = fixture(name);
    let as_u32 = |value: &Value| value.as_u64().and_then(|v| u32::try_from(v).ok());
    let registry = &value["registry"];
    let mut apps_running = BTreeMap::new();
    for (id, app) in registry["apps"].as_object().into_iter().flatten() {
        if let Some(running) = as_u32(&app["running"]) {
            apps_running.insert(id.parse().expect("app id"), running);
        }
    }
    let processes = value["processes"]
        .as_array()
        .expect("processes")
        .iter()
        .map(|p| {
            (
                as_u32(&p["pid"]).expect("pid"),
                as_u32(&p["ppid"]).expect("ppid"),
                p["exe"].as_str().expect("exe").to_owned(),
            )
        })
        .collect();
    let image_paths = value["image_paths"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(pid, path)| (pid.parse().expect("pid"), path.as_str().unwrap().to_owned()))
        .collect();
    let files = value["files"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(path, text)| (norm(path), text.as_str().unwrap().to_owned()))
        .collect();
    Case {
        registry: SteamRegistry {
            steam_path: registry["steam_path"].as_str().map(str::to_owned),
            running_app_id: as_u32(&registry["running_app_id"]),
            apps_running,
        },
        processes,
        image_paths,
        files,
        expected: value["expected"]["games"].clone(),
    }
}

impl Case {
    fn detect(&self, added: &[AddedExe]) -> Vec<SeenGame> {
        let read = |path: &Path| self.files.get(&norm(&path.to_string_lossy())).cloned();
        detect(&WindowsFacts {
            registry: self.registry.clone(),
            processes: self.processes.clone(),
            added: added.to_vec(),
            image_paths: self.image_paths.clone(),
            read_file: &read,
        })
    }
}

fn steam_game(app_id: u32, name: &str, pids: &[u32]) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(app_id),
        name: name.to_owned(),
        source: Source::Steam,
        pids: pids.to_vec(),
        started: None,
    }
}

fn added(exe: &str, name: &str) -> AddedExe {
    AddedExe {
        exe: exe.to_owned(),
        name: name.to_owned(),
    }
}

/// The fixture's `expected.games`, as the detector reports them.
fn expected(case: &Case) -> Vec<SeenGame> {
    case.expected
        .as_array()
        .expect("expected.games")
        .iter()
        .map(|game| {
            let pids: Vec<u32> = game["pids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pid| u32::try_from(pid.as_u64().unwrap()).unwrap())
                .collect();
            steam_game(
                u32::try_from(game["app_id"].as_u64().unwrap()).unwrap(),
                game["name"].as_str().unwrap(),
                &pids,
            )
        })
        .collect()
}

#[test]
fn every_fixture_case_gives_its_expected_games() {
    for name in ["registry", "ancestry", "steam_only"] {
        let case = case(name);
        assert_eq!(case.detect(&[]), expected(&case), "case {name}");
    }
}

#[test]
fn registry_running_app_named_from_manifest() {
    let case = case("registry");
    assert!(case.registry.answers());
    assert_eq!(case.registry.running_app(), Some(4_242_420));
    assert_eq!(
        case.detect(&[]),
        vec![steam_game(4_242_420, "Example Quest", &[1400])]
    );
}

#[test]
fn registry_running_flag_alone_names_the_app() {
    let mut case = case("registry");
    case.registry.running_app_id = Some(0);
    assert_eq!(
        case.detect(&[]),
        vec![steam_game(4_242_420, "Example Quest", &[1400])]
    );
    case.registry.running_app_id = None;
    assert_eq!(
        case.detect(&[]),
        vec![steam_game(4_242_420, "Example Quest", &[1400])]
    );
}

#[test]
fn registry_app_without_manifest_is_not_shown() {
    let mut case = case("registry");
    case.registry.running_app_id = Some(4_242_421);
    case.registry.apps_running.clear();
    assert_eq!(case.detect(&[]), Vec::new());
}

#[test]
fn registry_values_read_from_the_users_hive() {
    let case = case("registry");
    let read = |path: &Path| case.files.get(&norm(&path.to_string_lossy())).cloned();
    let hive = MemoryRegistry::default();
    // Nothing there: the values do not answer.
    assert_eq!(steam_registry(&hive, &read), SteamRegistry::default());
    hive.set_string(STEAM_KEY, "SteamPath", "C:/Steam").unwrap();
    hive.set_dword(STEAM_KEY, "RunningAppID", 4_242_420);
    hive.set_dword(&format!(r"{STEAM_KEY}\Apps\4242420"), "Running", 1);
    // An app the library list does not name is not asked for.
    hive.set_dword(&format!(r"{STEAM_KEY}\Apps\4242999"), "Running", 1);
    let registry = steam_registry(&hive, &read);
    assert_eq!(registry, case.registry);
    // A value of another type counts as absent.
    hive.set_string(STEAM_KEY, "RunningAppID", "4242420")
        .unwrap();
    assert_eq!(steam_registry(&hive, &read).running_app_id, None);
}

#[test]
fn registry_absent_falls_back_to_ancestry() {
    let case = case("ancestry");
    assert!(!case.registry.answers());
    assert_eq!(case.registry.running_app(), None);
    assert_eq!(ancestry_pids(&case.processes), vec![1400]);
    assert_eq!(
        case.detect(&[]),
        vec![steam_game(4_242_420, "Example Quest", &[1400])]
    );
}

#[test]
fn ancestry_without_image_path_names_nothing() {
    let mut case = case("ancestry");
    case.image_paths.clear();
    assert_eq!(case.detect(&[]), Vec::new());
}

#[test]
fn ancestry_image_path_outside_every_library_names_nothing() {
    let mut case = case("ancestry");
    case.image_paths
        .insert(1400, "D:/Games/Example Quest/ExampleQuest.exe".to_owned());
    assert_eq!(case.detect(&[]), Vec::new());
}

#[test]
fn ancestry_compares_paths_without_case_or_separator() {
    let mut case = case("ancestry");
    case.image_paths.insert(
        1400,
        r"c:\STEAM\steamapps\common\example quest\Bin\ExampleQuest.exe".to_owned(),
    );
    assert_eq!(
        case.detect(&[]),
        vec![steam_game(4_242_420, "Example Quest", &[1400])]
    );
}

#[test]
fn registry_saying_nothing_runs_does_not_fall_back() {
    let mut case = case("ancestry");
    case.registry.running_app_id = Some(0);
    assert!(case.registry.answers());
    assert_eq!(case.detect(&[]), Vec::new());
}

#[test]
fn steam_alone_is_not_a_game() {
    let case = case("steam_only");
    assert!(case.registry.answers());
    assert_eq!(case.detect(&[]), Vec::new());
    assert_eq!(ancestry_pids(&case.processes), Vec::<u32>::new());
}

#[test]
fn added_game_by_file_name() {
    let case = case("steam_only");
    let games = case.detect(&[added("examplebrowser.exe", "Example Browser")]);
    assert_eq!(
        games,
        vec![SeenGame {
            key: GameKey::Exe("examplebrowser.exe".to_owned()),
            name: "Example Browser".to_owned(),
            source: Source::Added,
            pids: vec![1500],
            started: None,
        }]
    );
    // The snapshot's name is compared without case, and the stored name too.
    let mut case = case;
    case.processes
        .push((1600, 1000, "ExampleBrowser.EXE".to_owned()));
    let games = case.detect(&[added("ExampleBrowser.exe", "Example Browser")]);
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].pids, vec![1500, 1600]);
    assert_eq!(games[0].key, GameKey::Exe("examplebrowser.exe".to_owned()));
}

#[test]
fn added_game_not_running_is_not_seen() {
    let case = case("steam_only");
    assert_eq!(
        case.detect(&[added("examplerunner.exe", "Example Runner")]),
        Vec::new()
    );
}

#[test]
fn added_game_beside_a_steam_game() {
    let case = case("registry");
    let games = case.detect(&[added("examplebrowser.exe", "Example Browser")]);
    assert_eq!(games.len(), 2);
    assert_eq!(games[0], steam_game(4_242_420, "Example Quest", &[1400]));
    assert_eq!(games[1].source, Source::Added);
    assert_eq!(games[1].pids, vec![1500]);
}

#[test]
fn a_steam_games_process_is_not_also_an_added_game() {
    let case = case("registry");
    let games = case.detect(&[added("examplequest.exe", "My Quest")]);
    assert_eq!(games, vec![steam_game(4_242_420, "Example Quest", &[1400])]);
}

#[test]
fn ignored_helpers_dropped() {
    // The crash handler and the web helpers under steam.exe are not the game's processes.
    let case = case("registry");
    let games = case.detect(&[]);
    assert_eq!(games[0].pids, vec![1400]);
    // An added game that is on the ignore list never matches.
    let games = case.detect(&[
        added("steamwebhelper.exe", "Helper"),
        added("unitycrashhandler64.exe", "Crash"),
        added("explorer.exe", "Explorer"),
    ]);
    assert_eq!(games, vec![steam_game(4_242_420, "Example Quest", &[1400])]);
    // An ignored process carrying the game's image path is not counted either.
    let mut case = self::case("ancestry");
    case.image_paths.insert(
        1401,
        "C:/Steam/steamapps/common/Example Quest/UnityCrashHandler64.exe".to_owned(),
    );
    assert_eq!(case.detect(&[])[0].pids, vec![1400]);
}

#[test]
fn ancestry_is_bounded_on_cycles_and_self_parents() {
    let processes = vec![
        (1, 2, "a.exe".to_owned()),
        (2, 1, "b.exe".to_owned()),
        (3, 3, "c.exe".to_owned()),
        (4, 99, "d.exe".to_owned()),
    ];
    assert_eq!(ancestry_pids(&processes), Vec::<u32>::new());
}

#[test]
fn access_right_is_limited_query_only() {
    // The limited-query right, and no other bit (Microsoft Learn, "Process Security and Access
    // Rights"): not the memory-read right (0x10), the full query right (0x400) or all access.
    assert_eq!(IMAGE_PATH_ACCESS, 0x1000);
    assert_eq!(IMAGE_PATH_ACCESS.count_ones(), 1);
    assert_eq!(IMAGE_PATH_ACCESS & 0x0010, 0);
    assert_eq!(IMAGE_PATH_ACCESS & 0x0400, 0);
}

#[test]
fn needs_polling_per_case() {
    let none: &[AddedExe] = &[];
    let some = [added("examplebrowser.exe", "Example Browser")];
    // The registry answers and is watched: no poll, unless games are added.
    let registry = case("registry").registry;
    assert!(!needs_polling(&registry, true, none));
    assert!(needs_polling(&registry, true, &some));
    // Not watched (the key could not be opened): poll.
    assert!(needs_polling(&registry, false, none));
    // Steam alone, `RunningAppID` 0: the registry answers.
    assert!(!needs_polling(&case("steam_only").registry, true, none));
    // The values absent: the ancestry fallback needs the snapshot on every scan.
    assert!(needs_polling(&case("ancestry").registry, true, none));
    assert!(needs_polling(&SteamRegistry::default(), true, none));
}

#[test]
fn candidates_own_a_window_are_not_ignored_or_detected_newest_first() {
    let case = case("registry");
    let games = case.detect(&[]);
    let windows: HashSet<u32> = [1000, 1200, 1300, 1400, 1500, 1501].into_iter().collect();
    let mut processes = case.processes.clone();
    processes.push((1501, 1000, "ExampleBrowser.exe".to_owned()));
    processes.push((1502, 1000, "examplenowindow.exe".to_owned()));
    let found = candidates(&processes, &windows, &games);
    let exes: Vec<&str> = found.iter().map(|c| c.exe.as_str()).collect();
    // explorer.exe, steam.exe and the web helper are ignored; the game is detected; the
    // windowless process is not offered; one entry per file name, the newest process first.
    assert_eq!(exes, vec!["examplebrowser.exe"]);
    assert!(found.iter().all(|c| c.started.is_none()));
}

#[test]
fn facts_debug_names_nothing() {
    let case = case("registry");
    let read = |_: &Path| None;
    let facts = WindowsFacts {
        registry: case.registry.clone(),
        processes: case.processes.clone(),
        added: vec![added("examplebrowser.exe", "Example Browser")],
        image_paths: case.image_paths.clone(),
        read_file: &read,
    };
    let text = format!("{facts:?} {:?}", case.registry);
    for secret in [
        "4242420",
        "Example",
        "example",
        "C:/Steam",
        "steam.exe",
        "1400",
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

proptest! {
    #[test]
    fn detect_never_panics(
        table in proptest::collection::vec((0u32..64, 0u32..64, "[a-zA-Z.]{0,12}"), 0..80),
        running in proptest::option::of(0u32..8),
        paths in proptest::collection::btree_map(0u32..64, "[A-Za-z:/\\\\ .]{0,40}", 0..8),
        manifest in ".{0,200}",
    ) {
        let read = |path: &Path| {
            let path = PathBuf::from(norm(&path.to_string_lossy()));
            path.to_string_lossy().ends_with(".acf").then(|| manifest.clone())
        };
        let facts = WindowsFacts {
            registry: SteamRegistry {
                steam_path: Some("C:/Steam".to_owned()),
                running_app_id: running,
                apps_running: BTreeMap::new(),
            },
            processes: table,
            added: vec![added("a.exe", "A")],
            image_paths: paths,
            read_file: &read,
        };
        let _ = detect(&facts);
        let _ = ancestry_pids(&facts.processes);
    }
}
