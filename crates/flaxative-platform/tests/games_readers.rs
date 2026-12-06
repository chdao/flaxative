//! Game activity Task 7 (spec §6, §12, §13, §14): the games detector's pure readers over the
//! fixture trees of `fixtures/games/` (never the real `/proc`, registry or Steam folder), the
//! forbid switch, and the contract of the fake detector. Made-up games only.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flaxative_core::games::{AddedGame, GameKey, Reason, Source};
use flaxative_platform::games::fake::FakeGamesControl;
use flaxative_platform::games::proc::{cmdline, environ, starttime};
use flaxative_platform::games::steam::{libraries, manifest, vdf};
use flaxative_platform::games::{
    AddedExe, Candidate, FORBID_ENV, GameDetector, GamesCapabilities, GamesError, GamesOptions,
    SeenGame, Unavailable, ancestry, forbidden, forbidden_by, ignore, system_games,
    system_games_with,
};
use proptest::prelude::*;
use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/games")
}

fn read_file(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

// ---------------------------------------------------------------------------------------------
// KeyValues
// ---------------------------------------------------------------------------------------------

#[test]
fn vdf_reads_quoted_keys_values_nesting_escapes_and_comments() {
    let text = "// a comment\n\"AppState\"\n{\n\t\"appid\"\t\t\"4242421\"\n\t\"name\"\t\t\"Example Racer \\\"Deluxe\\\"\" // trailing\n\t\"Path\"\t\"C:\\\\Steam\"\n\t\"UserConfig\"\n\t{\n\t\t\"language\"\t\"english\"\n\t}\n\tbare\tvalue [$WIN32]\n}\n";
    let root = vdf::parse(text).expect("parses");
    let state = root.get("appstate").expect("keys without case");
    assert_eq!(
        state.get("appid").and_then(vdf::Node::as_str),
        Some("4242421")
    );
    assert_eq!(
        state.get("NAME").and_then(vdf::Node::as_str),
        Some("Example Racer \"Deluxe\"")
    );
    assert_eq!(
        state.get("path").and_then(vdf::Node::as_str),
        Some("C:\\Steam")
    );
    assert_eq!(
        state
            .get("UserConfig")
            .and_then(|config| config.get("language"))
            .and_then(vdf::Node::as_str),
        Some("english")
    );
    assert_eq!(state.get("bare").and_then(vdf::Node::as_str), Some("value"));
    assert_eq!(state.items().len(), 5);
}

#[test]
fn vdf_refuses_broken_text() {
    for text in [
        "\"a\" {",
        "\"a\" \"b\" }",
        "{ \"a\" \"b\" }",
        "\"a\"",
        "\"a\" \"unterminated",
        "\"a\" / \"b\"",
    ] {
        assert!(vdf::parse(text).is_err(), "{text:?}");
    }
}

#[test]
fn vdf_bounds_depth_and_size() {
    let deep = "\"a\" {".repeat(vdf::MAX_DEPTH + 1) + &"}".repeat(vdf::MAX_DEPTH + 1);
    assert_eq!(vdf::parse(&deep), Err(vdf::VdfError::TooDeep));
    let shallow = "\"a\" {".repeat(vdf::MAX_DEPTH) + &"}".repeat(vdf::MAX_DEPTH);
    assert!(vdf::parse(&shallow).is_ok());
    let large = format!("\"a\" \"{}\"", "x".repeat(vdf::MAX_FILE));
    assert_eq!(vdf::parse(&large), Err(vdf::VdfError::TooLarge));
}

#[test]
fn vdf_debug_prints_no_text() {
    let root = vdf::parse("\"AppState\" { \"name\" \"Example Quest\" }").expect("parses");
    let debug = format!("{root:?}");
    assert!(!debug.contains("Example"), "{debug}");
    assert!(!debug.contains("AppState"), "{debug}");
}

proptest! {
    #[test]
    fn vdf_never_panics(text in any::<String>()) {
        let _ = vdf::parse(&text);
    }

    #[test]
    fn vdf_never_panics_on_vdf_like_text(
        text in proptest::collection::vec(
            prop_oneof![
                Just("\""), Just("{"), Just("}"), Just("\\"), Just("//"), Just("["), Just("]"),
                Just(" "), Just("\n"), Just("a"), Just("é"),
            ],
            0..200,
        )
    ) {
        let _ = vdf::parse(&text.concat());
    }
}

// ---------------------------------------------------------------------------------------------
// Steam libraries and manifests
// ---------------------------------------------------------------------------------------------

#[test]
fn libraries_read_the_block_form_and_resolve_home() {
    let home = fixtures().join("linux/proton/home");
    let root = home.join(".local/share/Steam");
    let folders = libraries::folders_in_home(&root, &home, &read_file);
    let paths: Vec<&Path> = folders.iter().map(|folder| folder.path.as_path()).collect();
    assert_eq!(
        paths,
        [root.as_path(), home.join(".fixture-libraries/1").as_path()]
    );
    assert_eq!(folders[0].apps, [4_242_420]);
    assert_eq!(folders[1].apps, [4_242_421]);
}

#[test]
fn libraries_read_the_old_form() {
    let text = "\"LibraryFolders\"\n{\n\t\"TimeNextStatsReport\"\t\"1700000000\"\n\t\"ContentStatsID\"\t\"-1\"\n\t\"1\"\t\"/games/Library1\"\n}\n";
    let read = |path: &Path| {
        path.ends_with("steamapps/libraryfolders.vdf")
            .then(|| text.to_owned())
    };
    let folders = libraries::folders(Path::new("/steam"), &read);
    let paths: Vec<&Path> = folders.iter().map(|folder| folder.path.as_path()).collect();
    assert_eq!(paths, [Path::new("/steam"), Path::new("/games/Library1")]);
}

#[test]
fn libraries_without_a_list_are_the_root_alone() {
    let folders = libraries::folders(Path::new("/steam"), &|_: &Path| None);
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].path, Path::new("/steam"));
}

#[test]
fn libraries_compare_windows_paths_without_case_or_separator() {
    let text = "\"libraryfolders\" { \"0\" { \"path\" \"C:\\\\STEAM\\\\\" \"apps\" { \"4242420\" \"1\" } } \"1\" { \"path\" \"X:\\\\Library1\" } }";
    let folders = libraries::folders(Path::new("C:/Steam"), &|_: &Path| Some(text.to_owned()));
    assert_eq!(folders.len(), 2, "{folders:?}");
    assert_eq!(folders[0].path, Path::new("C:/Steam"));
    assert_eq!(folders[0].apps, [4_242_420]);
}

#[test]
fn linux_folders_find_each_root_kind() {
    for (case, root) in [
        ("native", ".local/share/Steam"),
        (
            "flatpak",
            ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        ),
        ("steam_only", ".local/share/Steam"),
    ] {
        let home = fixtures().join("linux").join(case).join("home");
        let folders = libraries::linux_folders(&home, &read_file);
        assert_eq!(
            folders.first().map(|folder| folder.path.clone()),
            Some(home.join(root)),
            "{case}"
        );
    }
}

#[test]
fn manifest_names_from_the_library_that_holds_it() {
    let home = fixtures().join("linux/proton/home");
    let folders = libraries::linux_folders(&home, &read_file);
    assert_eq!(
        manifest::name(4_242_421, &folders, &read_file).as_deref(),
        Some("Example Racer \"Deluxe\"")
    );
    let read = manifest::read(4_242_421, &folders, &read_file).expect("manifest");
    assert_eq!(read.install_dir.as_deref(), Some("Example Racer"));
    assert_eq!(read.folder, home.join(".fixture-libraries/1"));
    assert_eq!(
        manifest::name(4_242_420, &folders, &read_file).as_deref(),
        Some("Example Quest")
    );
}

#[test]
fn manifest_without_a_name_or_for_zero_is_none() {
    let home = fixtures().join("linux/shortcut/home");
    let folders = libraries::linux_folders(&home, &read_file);
    assert_eq!(manifest::name(4_242_420, &folders, &read_file), None);
    assert_eq!(manifest::name(0, &folders, &read_file), None);
    let blank = |_: &Path| Some("\"AppState\" { \"appid\" \"5\" \"name\" \"  \" }".to_owned());
    let root = libraries::folders(Path::new("/s"), &|_: &Path| None);
    assert_eq!(manifest::name(5, &root, &blank), None);
    let broken = |_: &Path| Some("\"AppState\" { \"name\" ".to_owned());
    assert_eq!(manifest::name(5, &root, &broken), None);
}

#[test]
fn manifest_debug_prints_no_name() {
    let home = fixtures().join("linux/native/home");
    let folders = libraries::linux_folders(&home, &read_file);
    let read = manifest::read(4_242_420, &folders, &read_file).expect("manifest");
    let debug = format!("{read:?} {folders:?}");
    assert!(!debug.contains("Example"), "{debug}");
    assert!(!debug.contains("fixture"), "{debug}");
}

// ---------------------------------------------------------------------------------------------
// `/proc` readers
// ---------------------------------------------------------------------------------------------

#[test]
fn environ_takes_the_variables_in_order_and_rejects_zero() {
    assert_eq!(
        environ::steam_app_id(b"A=1\0SteamAppId=4242420\0"),
        Some(4_242_420)
    );
    assert_eq!(
        environ::steam_app_id(b"STEAM_COMPAT_APP_ID=7\0SteamAppId=4242420\0"),
        Some(4_242_420)
    );
    assert_eq!(
        environ::steam_app_id(b"SteamAppId=0\0STEAM_COMPAT_APP_ID=7\0"),
        Some(7)
    );
    assert_eq!(environ::steam_app_id(b"SteamGameId=9\0"), Some(9));
    // A shortcut: zero and a 64-bit game id are no app.
    assert_eq!(
        environ::steam_app_id(b"SteamAppId=0\0SteamGameId=12354659012514414592\0"),
        None
    );
    assert_eq!(environ::steam_app_id(b"SteamAppId=x\0"), None);
    assert_eq!(environ::steam_app_id(b"MySteamAppId=5\0"), None);
    assert_eq!(environ::steam_app_id(b""), None);
}

#[test]
fn environ_reads_at_most_its_limit() {
    let mut bytes = vec![b'X'; environ::LIMIT];
    bytes.extend_from_slice(b"\0SteamAppId=5\0");
    assert_eq!(environ::steam_app_id(&bytes), None);
}

#[test]
fn cmdline_reads_the_reaper_line() {
    assert_eq!(
        cmdline::reaper_app_id(b"reaper\0SteamLaunch\0AppId=4242420\0--\0wrapper\0--\0game\0"),
        Some(4_242_420)
    );
    assert_eq!(
        cmdline::reaper_app_id(b"/home/u/.steam/ubuntu12_32/reaper\0SteamLaunch\0AppId=7\0--\0x\0"),
        Some(7)
    );
    // Without SteamLaunch, with a zero id, or with the id after `--`: none.
    assert_eq!(cmdline::reaper_app_id(b"reaper\0AppId=7\0--\0x\0"), None);
    assert_eq!(
        cmdline::reaper_app_id(b"reaper\0SteamLaunch\0AppId=0\0--\0"),
        None
    );
    assert_eq!(
        cmdline::reaper_app_id(b"game\0SteamLaunch\0--\0AppId=7\0"),
        None
    );
    assert_eq!(cmdline::reaper_app_id(b""), None);
}

#[test]
fn cmdline_exe_name_takes_either_separator_lower_cased() {
    assert_eq!(
        cmdline::exe_name(b"/opt/Games/ExampleQuest.x86_64\0-arg\0").as_deref(),
        Some("examplequest.x86_64")
    );
    assert_eq!(
        cmdline::exe_name(b"Z:\\Games\\Example Racer\\ExampleRacer.exe\0").as_deref(),
        Some("exampleracer.exe")
    );
    assert_eq!(
        cmdline::exe_name(b"ExampleRacer.exe").as_deref(),
        Some("exampleracer.exe")
    );
    assert_eq!(cmdline::exe_name(b""), None);
    assert_eq!(cmdline::exe_name(b"/opt/games/\0"), None);
    assert_eq!(cmdline::file_name("C:/a\\B.EXE").as_deref(), Some("b.exe"));
}

#[test]
fn starttime_reads_the_stat_line_and_boot_time() {
    let stat = "2101 (examplequest.x8) S 1 2101 2101 0 -1 4194560 100 0 0 0 10 5 0 0 20 0 1 0 600100 100000 50";
    assert_eq!(starttime::start_ticks(stat), Some(600_100));
    // A command name with spaces and parentheses.
    let odd = "7 (a) b) (c) S 1 7 7 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 4200 0 0";
    assert_eq!(starttime::start_ticks(odd), Some(4200));
    assert_eq!(starttime::start_ticks("7 (a) S 1"), None);
    assert_eq!(starttime::start_ticks(""), None);
    assert_eq!(
        starttime::boot_time("cpu 1 2\nbtime 1795000000\nprocesses 5\n"),
        Some(1_795_000_000)
    );
    assert_eq!(starttime::boot_time("cpu 1 2\n"), None);
    assert_eq!(
        starttime::started(1_795_000_000, 600_150),
        Some(UNIX_EPOCH + Duration::from_millis(1_795_006_001_500))
    );
    assert_eq!(starttime::started(u64::MAX, u64::MAX), None);
}

#[test]
fn ignore_list_matches_names_and_prefixes_without_case() {
    for exe in [
        "steam",
        "Steam.exe",
        "steamwebhelper",
        "reaper",
        "pressure-vessel-wrap",
        "wineserver",
        "UnityCrashHandler64.exe",
        "crashpad_handle",
        "EasyAntiCheat_EOS.exe",
        "gamescope",
    ] {
        assert!(ignore::is_ignored(exe), "{exe}");
    }
    for exe in [
        "examplequest.x86_64",
        "exampleracer.exe",
        "python3",
        "steamy",
        "",
    ] {
        assert!(!ignore::is_ignored(exe), "{exe}");
    }
}

#[test]
fn ancestry_follows_parents() {
    let table = vec![
        (1000, 900, "explorer.exe".to_owned()),
        (1200, 1000, "Steam.exe".to_owned()),
        (1400, 1200, "ExampleQuest.exe".to_owned()),
        (1401, 1400, "UnityCrashHandler64.exe".to_owned()),
        (1500, 1000, "examplebrowser.exe".to_owned()),
    ];
    assert!(ancestry::descends_from(&table, 1400, "steam.exe"));
    assert!(ancestry::descends_from(&table, 1401, "steam.exe"));
    assert!(!ancestry::descends_from(&table, 1500, "steam.exe"));
    // A process is not its own ancestor; a missing pid descends from nothing.
    assert!(!ancestry::descends_from(&table, 1200, "steam.exe"));
    assert!(!ancestry::descends_from(&table, 77, "steam.exe"));
}

#[test]
fn ancestry_terminates_on_self_parents_and_long_chains() {
    let table = vec![(4, 4, "a.exe".to_owned())];
    assert!(!ancestry::descends_from(&table, 4, "steam.exe"));
    // A chain longer than the bound: the walk stops before reaching the root.
    let mut chain = vec![(1, 0, "steam.exe".to_owned())];
    for pid in 2..=(ancestry::MAX_DEPTH as u32 + 5) {
        chain.push((pid, pid - 1, "x.exe".to_owned()));
    }
    assert!(ancestry::descends_from(&chain, 3, "steam.exe"));
    assert!(!ancestry::descends_from(
        &chain,
        ancestry::MAX_DEPTH as u32 + 5,
        "steam.exe"
    ));
}

proptest! {
    #[test]
    fn environ_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = environ::steam_app_id(&bytes);
        let _ = cmdline::reaper_app_id(&bytes);
        let _ = cmdline::exe_name(&bytes);
    }

    #[test]
    fn stat_readers_never_panic(text in any::<String>()) {
        let _ = starttime::start_ticks(&text);
        let _ = starttime::boot_time(&text);
    }

    #[test]
    fn ancestry_terminates_on_cycles(
        edges in proptest::collection::vec((0u32..20, 0u32..20, 0usize..3), 0..40),
        pid in 0u32..20,
    ) {
        let names = ["steam.exe", "a.exe", "b.exe"];
        let table: Vec<(u32, u32, String)> = edges
            .into_iter()
            .map(|(pid, ppid, name)| (pid, ppid, names[name].to_owned()))
            .collect();
        let _ = ancestry::descends_from(&table, pid, "steam.exe");
    }
}

// ---------------------------------------------------------------------------------------------
// Every fixture case through the readers
// ---------------------------------------------------------------------------------------------

/// What the readers make of one Linux fixture case, in the shape of its `expected.json`:
/// `(app id, name, pids, started seconds)` per named game, and the unnamed app ids.
type LinuxResult = (Vec<(u32, String, Vec<u32>, Option<u64>)>, Vec<u32>);

/// A process of a game: its pid and start time in seconds.
type Member = (u32, Option<u64>);

fn uid_of(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn linux_case(case: &Path, uid: u32) -> LinuxResult {
    let proc_root = case.join("proc");
    let home = case.join("home");
    let btime = read_file(&proc_root.join("stat")).and_then(|text| starttime::boot_time(&text));
    // Per app id: processes marked by their environment, and by the reaper line.
    let mut by_app: BTreeMap<u32, (Vec<Member>, Vec<Member>)> = BTreeMap::new();
    let mut pids: Vec<u32> = fs::read_dir(&proc_root)
        .expect("proc root")
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    for pid in pids {
        let dir = proc_root.join(pid.to_string());
        if read_file(&dir.join("status")).as_deref().and_then(uid_of) != Some(uid) {
            continue;
        }
        let comm = read_file(&dir.join("comm")).unwrap_or_default();
        let argv = fs::read(dir.join("cmdline")).unwrap_or_default();
        let ignored = ignore::is_ignored(comm.trim_end())
            || cmdline::exe_name(&argv).is_some_and(|exe| ignore::is_ignored(&exe));
        let started = read_file(&dir.join("stat"))
            .and_then(|stat| starttime::start_ticks(&stat))
            .zip(btime)
            .and_then(|(ticks, btime)| starttime::started(btime, ticks))
            .map(|time| {
                time.duration_since(UNIX_EPOCH)
                    .expect("after the epoch")
                    .as_secs()
            });
        let from_environ = fs::read(dir.join("environ"))
            .ok()
            .and_then(|bytes| environ::steam_app_id(&bytes));
        if let Some(app_id) = from_environ {
            if !ignored {
                by_app.entry(app_id).or_default().0.push((pid, started));
            }
        } else if let Some(app_id) = cmdline::reaper_app_id(&argv) {
            by_app.entry(app_id).or_default().1.push((pid, started));
        }
    }
    let folders = libraries::linux_folders(&home, &read_file);
    let mut games = Vec::new();
    let mut unnamed = Vec::new();
    for (app_id, (environment, reaper)) in by_app {
        let members = if environment.is_empty() {
            reaper
        } else {
            environment
        };
        if members.is_empty() {
            continue;
        }
        match manifest::name(app_id, &folders, &read_file) {
            Some(name) => games.push((
                app_id,
                name,
                members.iter().map(|(pid, _)| *pid).collect(),
                members.iter().filter_map(|(_, started)| *started).min(),
            )),
            None => unnamed.push(app_id),
        }
    }
    (games, unnamed)
}

#[test]
fn every_linux_fixture_case_through_the_readers() {
    let root = fixtures().join("linux");
    let mut cases = 0;
    for entry in fs::read_dir(&root).expect("linux fixtures") {
        let case = entry.expect("entry").path();
        let expected: Value =
            serde_json::from_str(&read_file(&case.join("expected.json")).expect("expected.json"))
                .expect("json");
        let uid = u32::try_from(expected["uid"].as_u64().expect("uid")).expect("uid fits");
        let (games, unnamed) = linux_case(&case, uid);
        let want: Vec<(u32, String, Vec<u32>, Option<u64>)> = expected["games"]
            .as_array()
            .expect("games")
            .iter()
            .map(|game| {
                (
                    u32::try_from(game["app_id"].as_u64().expect("id")).expect("fits"),
                    game["name"].as_str().expect("name").to_owned(),
                    game["pids"]
                        .as_array()
                        .expect("pids")
                        .iter()
                        .map(|pid| u32::try_from(pid.as_u64().expect("pid")).expect("fits"))
                        .collect(),
                    game["started"].as_u64(),
                )
            })
            .collect();
        assert_eq!(games, want, "{}", case.display());
        // Unnamed ids that fit an app id are reported; a shortcut's 64-bit game id is no app.
        let want_unnamed: Vec<u32> = expected["unnamed_app_ids"]
            .as_array()
            .expect("unnamed")
            .iter()
            .filter_map(|id| id.as_u64().and_then(|id| u32::try_from(id).ok()))
            .collect();
        assert_eq!(unnamed, want_unnamed, "{}", case.display());
        cases += 1;
    }
    assert_eq!(cases, 6);
}

fn norm(path: &str) -> String {
    path.replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

#[test]
fn every_windows_fixture_case_through_the_readers() {
    let root = fixtures().join("windows");
    let mut cases = 0;
    for entry in fs::read_dir(&root).expect("windows fixtures") {
        let path = entry.expect("entry").path();
        if path.extension() != Some(OsStr::new("json")) {
            continue;
        }
        let fixture: Value =
            serde_json::from_str(&read_file(&path).expect("fixture")).expect("json");
        let files: BTreeMap<String, String> = fixture["files"]
            .as_object()
            .expect("files")
            .iter()
            .map(|(path, text)| (norm(path), text.as_str().expect("text").to_owned()))
            .collect();
        let read = |path: &Path| files.get(&norm(&path.to_string_lossy())).cloned();
        let table: Vec<(u32, u32, String)> = fixture["processes"]
            .as_array()
            .expect("processes")
            .iter()
            .map(|process| {
                (
                    u32::try_from(process["pid"].as_u64().expect("pid")).expect("fits"),
                    u32::try_from(process["ppid"].as_u64().expect("ppid")).expect("fits"),
                    process["exe"].as_str().expect("exe").to_owned(),
                )
            })
            .collect();
        let under: Vec<&(u32, u32, String)> = table
            .iter()
            .filter(|(pid, _, exe)| {
                ancestry::descends_from(&table, *pid, "steam.exe") && !ignore::is_ignored(exe)
            })
            .collect();
        let registry = &fixture["registry"];
        let folders = registry["steam_path"]
            .as_str()
            .map(|steam| libraries::folders(Path::new(steam), &read))
            .unwrap_or_default();
        let running = registry["running_app_id"].as_u64();
        let mut games: Vec<(u32, String, Vec<u32>)> = Vec::new();
        if let Some(app_id) = running {
            let app_id = u32::try_from(app_id).expect("fits");
            if app_id != 0 {
                let name = manifest::name(app_id, &folders, &read).expect("named");
                games.push((app_id, name, under.iter().map(|(pid, ..)| *pid).collect()));
            }
        } else {
            // The ancestry fallback: the app whose install folder holds the image path.
            for (pid, ..) in &under {
                let Some(image) = fixture["image_paths"][pid.to_string()].as_str() else {
                    continue;
                };
                let image = norm(image);
                let found = folders.iter().find_map(|folder| {
                    folder.apps.iter().find_map(|&app_id| {
                        let read = manifest::read(app_id, &folders, &read)?;
                        let prefix = format!(
                            "{}/steamapps/common/{}/",
                            norm(&read.folder.to_string_lossy()),
                            read.install_dir?.to_ascii_lowercase()
                        );
                        image.starts_with(&prefix).then_some((app_id, read.name))
                    })
                });
                if let Some((app_id, name)) = found {
                    games.push((app_id, name, vec![*pid]));
                }
            }
        }
        let want: Vec<(u32, String, Vec<u32>)> = fixture["expected"]["games"]
            .as_array()
            .expect("games")
            .iter()
            .map(|game| {
                (
                    u32::try_from(game["app_id"].as_u64().expect("id")).expect("fits"),
                    game["name"].as_str().expect("name").to_owned(),
                    game["pids"]
                        .as_array()
                        .expect("pids")
                        .iter()
                        .map(|pid| u32::try_from(pid.as_u64().expect("pid")).expect("fits"))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(games, want, "{}", path.display());
        cases += 1;
    }
    assert_eq!(cases, 3);
}

// ---------------------------------------------------------------------------------------------
// The forbid switch
// ---------------------------------------------------------------------------------------------

#[test]
fn forbid_switch_values() {
    assert_eq!(FORBID_ENV, "FLUXER_GAMES_FORBID");
    assert!(!forbidden_by(None));
    assert!(!forbidden_by(Some(OsStr::new(""))));
    assert!(!forbidden_by(Some(OsStr::new("0"))));
    assert!(forbidden_by(Some(OsStr::new("1"))));
    assert!(forbidden_by(Some(OsStr::new("yes"))));
}

#[test]
fn forbidden_returns_before_any_read() {
    let mut opened = 0;
    let result = system_games_with(&GamesOptions::default(), true, |_| {
        opened += 1;
        Err(Unavailable::Unsupported)
    });
    assert_eq!(result.err(), Some(Unavailable::Forbidden));
    assert_eq!(opened, 0, "a forbidden run opened a back end");

    // `--no-games` comes next, and opens nothing either.
    let options = GamesOptions { disabled: true };
    let result = system_games_with(&options, false, |_| {
        opened += 1;
        Err(Unavailable::Unsupported)
    });
    assert_eq!(result.err(), Some(Unavailable::Off));
    assert_eq!(opened, 0);

    // Allowed: the back end is asked.
    let result = system_games_with(&GamesOptions::default(), false, |_| {
        opened += 1;
        Err(Unavailable::NoProc)
    });
    assert_eq!(result.err(), Some(Unavailable::NoProc));
    assert_eq!(opened, 1);
}

/// Set in the child process that checks `system_games` under the switch.
const CHILD: &str = "FLUXER_GAMES_FORBID_CHILD";

#[test]
fn system_games_under_the_switch_is_forbidden() {
    let output = Command::new(std::env::current_exe().expect("this test binary"))
        .args([
            "forbid_child_side",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env(FORBID_ENV, "1")
        .output()
        .expect("run the child side");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{text}");
    assert!(text.contains("forbid child passed"), "{text}");
}

#[test]
fn forbid_child_side() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    assert!(forbidden());
    assert_eq!(
        system_games(&GamesOptions::default()).err(),
        Some(Unavailable::Forbidden)
    );
    println!("forbid child passed");
}

#[test]
fn unavailable_maps_to_the_core_reasons() {
    let mapped: Vec<Reason> = Unavailable::ALL
        .iter()
        .map(|reason| reason.reason())
        .collect();
    assert_eq!(
        mapped,
        [
            Reason::Forbidden,
            Reason::Off,
            Reason::Sandboxed,
            Reason::NoProc,
            Reason::Unsupported
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// The plain types and the fake
// ---------------------------------------------------------------------------------------------

fn quest(pids: Vec<u32>) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(4_242_420),
        name: "Example Quest".to_owned(),
        source: Source::Steam,
        pids,
        started: Some(UNIX_EPOCH + Duration::from_secs(1_795_006_001)),
    }
}

#[test]
fn debug_of_the_games_types_names_nothing() {
    let added = AddedExe::from(&AddedGame::new("ExampleQuest.exe", "Example Quest").expect("ok"));
    assert_eq!(added.exe, "examplequest.exe");
    let candidate = Candidate {
        exe: "examplequest.exe".to_owned(),
        started: Some(SystemTime::UNIX_EPOCH),
    };
    let error = GamesError::from(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "/proc/4242/environ Example Quest",
    ));
    let debug = format!(
        "{:?} {added:?} {candidate:?} {error:?} {error}",
        quest(vec![4242])
    );
    for secret in ["Example", "example", "4242", "proc"] {
        assert!(!debug.contains(secret), "{secret} in {debug}");
    }
}

#[test]
fn seen_game_converts_for_the_store() {
    let core = quest(vec![2101, 2102]).into_core();
    assert_eq!(core.key, GameKey::Steam(4_242_420));
    assert_eq!(core.name, "Example Quest");
    assert_eq!(core.pids, [2101, 2102]);
    assert_eq!(core.started_ms, Some(1_795_006_001_000));
    let candidate = Candidate {
        exe: "a.exe".to_owned(),
        started: None,
    }
    .into_core();
    assert_eq!(candidate.exe, "a.exe");
    assert_eq!(candidate.started_ms, None);
}

#[test]
fn fake_plays_scripted_scans_then_the_standing_list() {
    let control = FakeGamesControl::new();
    let mut fake: Box<dyn GameDetector> = Box::new(control.detector());
    assert_eq!(fake.scan().expect("scan"), Vec::<SeenGame>::new());
    control.set_games(vec![quest(vec![1])]);
    control.queue_scan(vec![]);
    control.queue_scan(vec![quest(vec![2])]);
    assert_eq!(fake.scan().expect("scan"), Vec::<SeenGame>::new());
    assert_eq!(fake.scan().expect("scan"), vec![quest(vec![2])]);
    assert_eq!(fake.scan().expect("scan"), vec![quest(vec![1])]);
    assert_eq!(fake.scan().expect("scan"), vec![quest(vec![1])]);
    assert_eq!(control.scans(), 5);
}

#[test]
fn fake_fails_once_when_told() {
    let control = FakeGamesControl::new();
    let mut fake = control.detector();
    control.fail_next_scan(GamesError::Backend("scripted"));
    assert_eq!(fake.scan(), Err(GamesError::Backend("scripted")));
    assert_eq!(fake.scan(), Ok(vec![]));
    assert_eq!(control.scans(), 2);
}

#[test]
fn fake_panics_once_when_told() {
    let control = FakeGamesControl::new();
    let mut fake = control.detector();
    control.panic_next_scan();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fake.scan()));
    assert!(caught.is_err());
    // The control still works after the panic.
    assert_eq!(fake.scan(), Ok(vec![]));
    assert_eq!(control.scans(), 2);
}

#[test]
fn fake_candidates_added_and_capabilities() {
    let control = FakeGamesControl::new();
    let mut fake = control.detector();
    assert_eq!(
        fake.capabilities(),
        GamesCapabilities {
            backend: "fake",
            needs_polling: true
        }
    );
    control.set_capabilities(GamesCapabilities {
        backend: "fake",
        needs_polling: false,
    });
    assert!(!fake.capabilities().needs_polling);
    let candidate = Candidate {
        exe: "examplequest.exe".to_owned(),
        started: None,
    };
    control.set_candidates(vec![candidate.clone()]);
    assert_eq!(fake.candidates().expect("candidates"), vec![candidate]);
    assert_eq!(control.candidate_calls(), 1);
    assert_eq!(control.scans(), 0, "candidates are not a scan");
    let added = vec![AddedExe {
        exe: "examplequest.exe".to_owned(),
        name: "Example Quest".to_owned(),
    }];
    fake.set_added(&added);
    assert_eq!(control.added(), added);
}

#[test]
fn fake_detectors_of_one_control_share_it() {
    let control = FakeGamesControl::new();
    let mut first = control.detector();
    let mut second = control.clone().detector();
    control.set_games(vec![quest(vec![1])]);
    assert_eq!(first.scan().expect("scan").len(), 1);
    assert_eq!(second.scan().expect("scan").len(), 1);
    assert_eq!(control.scans(), 2);
}

fn assert_send<T: Send>() {}

#[test]
fn detectors_are_send() {
    assert_send::<Box<dyn GameDetector>>();
    assert_send::<flaxative_platform::games::fake::FakeGames>();
}
