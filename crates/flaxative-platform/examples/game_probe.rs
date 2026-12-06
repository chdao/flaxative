//! Game activity's manual tool (game activity spec §14.1, plan Task 2): what the feature
//! would detect on this machine, from the same process facts it will use, and a fixture tree
//! of what matched for the readers' tests.
//!
//! ```text
//! cargo run -p flaxative-platform --example game_probe -- [--watch] [--why] [--fixture <dir>]
//! ```
//!
//! - Default: per detected game, the name the feature would show, its source, how many
//!   processes and since when. It prints only what the feature itself would use.
//! - `--why`: per game, which fact matched (the variable, the manifest's file name), and
//!   counts of what was skipped and why. No process that did not match is named.
//! - `--watch`: repeats every 5 s and prints what appeared and what went.
//! - `--fixture <dir>`: writes a fixture tree (`fixtures/games/README.md`) of the matched
//!   processes only into `<dir>`, which must be absent or empty: the environment cut down to
//!   an allow-list, command lines reduced to executable names, the home directory replaced by
//!   `~`. Read it before attaching it anywhere.
//!
//! Replaying a fixture instead of this machine (any OS):
//! `--proc-root <dir> --home <dir> [--uid N]` reads a Linux tree, and
//! `--windows-fixture <file.json>` a Windows one.
//!
//! It is self-contained: it does not use the games back ends of `flaxative-platform`, which are
//! built on the fixtures it writes. Linux: it lists `/proc` and reads `status`, `stat`, `comm`,
//! `cmdline` and `environ` (at most 64 KiB) of the user's own processes, and Steam's
//! `libraryfolders.vdf` and `appmanifest_<id>.acf` files. Windows: it reads
//! `HKCU\Software\Valve\Steam` (`SteamPath`, `RunningAppID`, `Apps\<id>\Running`) and takes a
//! process snapshot (`TH32CS_SNAPPROCESS`, file names only). It opens no process, sends no
//! signal and reads no process memory (spec §12).
//!
//! Exit codes: 1 a failure, 2 a usage error, 4 when `FLUXER_GAMES_FORBID` is set (it refuses
//! before reading anything).
//!
//! **Run by the owner only, on his own machine.** Never by an agent, not even once to see.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// The switch that refuses every read (spec §14, the overlay's `FLUXER_OVERLAY_FORBID` twin).
const FORBID_ENV: &str = "FLUXER_GAMES_FORBID";

/// At most this many bytes of a process's `environ` and `cmdline` are read (spec §12).
const READ_LIMIT: u64 = 64 * 1024;
/// At most this many processes are looked at per scan; the rest are counted (spec §12).
const MAX_PROCESSES: usize = 4096;
/// A Steam file larger than this is not parsed.
const MAX_STEAM_FILE: u64 = 1024 * 1024;
/// How deep a KeyValues file may nest.
const MAX_VDF_DEPTH: usize = 32;
/// `--watch`'s period, the feature's scan period while no game runs (spec §6.0).
const WATCH_PERIOD: Duration = Duration::from_secs(5);
/// Clock ticks per second of `/proc/<pid>/stat`'s start time (`USER_HZ`, 100 on every
/// architecture Linux user space sees).
const USER_HZ: u64 = 100;

/// The environment variables a fixture keeps (spec §14.1); every other one is dropped.
const ALLOWED_VARIABLES: [&str; 8] = [
    "SteamAppId",
    "SteamGameId",
    "STEAM_COMPAT_APP_ID",
    "STEAM_COMPAT_DATA_PATH",
    "LUTRIS_GAME_UUID",
    "HEROIC_APP_NAME",
    "HEROIC_APP_RUNNER",
    "GAMEID",
];

/// The variables that tie a process to a Steam app, in the order they are trusted
/// (spec §6.2).
const STEAM_VARIABLES: [&str; 3] = ["SteamAppId", "STEAM_COMPAT_APP_ID", "SteamGameId"];

/// Launchers, helpers and system processes that are never a game (spec §6.0), lower-case;
/// a trailing `*` matches a prefix. Compared with `comm` and with the executable's name.
const IGNORED: [&str; 40] = [
    "steam",
    "steam.exe",
    "steamwebhelper",
    "steamwebhelper.exe",
    "steamservice.exe",
    "steamerrorreporter*",
    "gameoverlayui*",
    "steam-runtime-*",
    "srt-*",
    "reaper",
    "pressure-vessel-*",
    "pv-*",
    "bwrap",
    "steam-launch-wrapper",
    "wineserver",
    "wine-preloader",
    "wine64-preloader",
    "winedevice.exe",
    "plugplay.exe",
    "services.exe",
    "explorer.exe",
    "rpcss.exe",
    "svchost.exe",
    "tabtip.exe",
    "conhost.exe",
    "start.exe",
    "wineboot.exe",
    "rundll32.exe",
    "gamescope",
    "gamescopereaper",
    "mangohud",
    "crashpad_handler",
    "crashpad_handle",
    "unitycrashhandler*",
    "crashreportclient*",
    "crashreporter*",
    "easyanticheat*",
    "start_protected_game.exe",
    "beservice*",
    "battleye*",
];

// ---------------------------------------------------------------------------------------------
// Command line and the forbid switch
// ---------------------------------------------------------------------------------------------

/// Why the probe stopped.
#[derive(Debug, PartialEq, Eq)]
enum ProbeError {
    /// `FLUXER_GAMES_FORBID` is set.
    Forbidden,
    /// The command line is wrong.
    Usage(String),
    /// Reading or writing failed.
    Failed(String),
}

/// What the command line asks for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    why: bool,
    watch: bool,
    fixture: Option<PathBuf>,
    proc_root: Option<PathBuf>,
    home: Option<PathBuf>,
    uid: Option<u32>,
    windows_fixture: Option<PathBuf>,
}

/// Whether the forbid switch's value refuses: anything but empty or `0`.
fn forbidden_value(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| !value.is_empty() && value != "0")
}

fn parse_args(args: &[String]) -> Result<Args, ProbeError> {
    let mut parsed = Args::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .cloned()
                .ok_or_else(|| ProbeError::Usage(format!("{name} needs a value")))
        };
        match arg.as_str() {
            "--why" => parsed.why = true,
            "--watch" => parsed.watch = true,
            "--fixture" => parsed.fixture = Some(value("--fixture")?.into()),
            "--proc-root" => parsed.proc_root = Some(value("--proc-root")?.into()),
            "--home" => parsed.home = Some(value("--home")?.into()),
            "--uid" => {
                let text = value("--uid")?;
                parsed.uid = Some(
                    text.parse()
                        .map_err(|_| ProbeError::Usage(format!("--uid: not a number: {text}")))?,
                );
            }
            "--windows-fixture" => {
                parsed.windows_fixture = Some(value("--windows-fixture")?.into());
            }
            other => {
                return Err(ProbeError::Usage(format!(
                    "unknown argument {other}; usage: game_probe [--watch] [--why] \
                     [--fixture <dir>] [--proc-root <dir> --home <dir> [--uid N]] \
                     [--windows-fixture <file.json>]"
                )));
            }
        }
    }
    if parsed.proc_root.is_some() && parsed.windows_fixture.is_some() {
        return Err(ProbeError::Usage(
            "--proc-root and --windows-fixture exclude each other".into(),
        ));
    }
    Ok(parsed)
}

// ---------------------------------------------------------------------------------------------
// File access, behind a trait so the forbid test can see that nothing is read
// ---------------------------------------------------------------------------------------------

/// What the probe reads. Writing a fixture uses `std::fs` directly, inside the given
/// directory only.
trait Fs {
    /// At most `limit` bytes of `path`.
    fn read(&self, path: &Path, limit: u64) -> io::Result<Vec<u8>>;
    /// The names in the directory `path`.
    fn list(&self, path: &Path) -> io::Result<Vec<OsString>>;
}

/// The real file system.
struct RealFs;

impl Fs for RealFs {
    fn read(&self, path: &Path, limit: u64) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(limit)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn list(&self, path: &Path) -> io::Result<Vec<OsString>> {
        std::fs::read_dir(path)?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect()
    }
}

fn read_text(fs: &dyn Fs, path: &Path, limit: u64) -> Option<String> {
    fs.read(path, limit)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

// ---------------------------------------------------------------------------------------------
// Valve's KeyValues text format (`libraryfolders.vdf`, `appmanifest_<id>.acf`)
// ---------------------------------------------------------------------------------------------

/// A KeyValues value: a string or a block of keyed values, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Vdf {
    Str(String),
    Node(Vec<(String, Vdf)>),
}

impl Vdf {
    /// The first child named `key`, without ASCII case (as Steam compares keys).
    fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Node(items) => items
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, value)| value),
            Vdf::Str(_) => None,
        }
    }

    fn str(&self) -> Option<&str> {
        match self {
            Vdf::Str(text) => Some(text),
            Vdf::Node(_) => None,
        }
    }

    fn items(&self) -> &[(String, Vdf)] {
        match self {
            Vdf::Node(items) => items,
            Vdf::Str(_) => &[],
        }
    }
}

enum Token {
    Str(String),
    Open,
    Close,
}

struct Lexer<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl Lexer<'_> {
    fn next_token(&mut self) -> Result<Option<Token>, String> {
        loop {
            let Some(&c) = self.chars.peek() else {
                return Ok(None);
            };
            match c {
                c if c.is_whitespace() => {
                    self.chars.next();
                }
                '/' => {
                    self.chars.next();
                    if self.chars.peek() != Some(&'/') {
                        return Err("a stray '/'".into());
                    }
                    for c in self.chars.by_ref() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
                '[' => {
                    // A platform conditional (`[$WIN32]`) after a value: skipped.
                    for c in self.chars.by_ref() {
                        if c == ']' {
                            break;
                        }
                    }
                }
                '{' => {
                    self.chars.next();
                    return Ok(Some(Token::Open));
                }
                '}' => {
                    self.chars.next();
                    return Ok(Some(Token::Close));
                }
                '"' => {
                    self.chars.next();
                    let mut text = String::new();
                    loop {
                        match self.chars.next() {
                            None => return Err("an unterminated string".into()),
                            Some('"') => break,
                            Some('\\') => match self.chars.next() {
                                None => return Err("an unterminated string".into()),
                                Some('n') => text.push('\n'),
                                Some('t') => text.push('\t'),
                                Some(c @ ('\\' | '"')) => text.push(c),
                                Some(c) => {
                                    text.push('\\');
                                    text.push(c);
                                }
                            },
                            Some(c) => text.push(c),
                        }
                    }
                    return Ok(Some(Token::Str(text)));
                }
                _ => {
                    let mut text = String::new();
                    while let Some(&c) = self.chars.peek() {
                        if c.is_whitespace() || matches!(c, '{' | '}' | '"') {
                            break;
                        }
                        text.push(c);
                        self.chars.next();
                    }
                    return Ok(Some(Token::Str(text)));
                }
            }
        }
    }
}

/// Parses a KeyValues text into its top-level block.
fn vdf_parse(text: &str) -> Result<Vdf, String> {
    if text.len() as u64 > MAX_STEAM_FILE {
        return Err("too large".into());
    }
    let mut lexer = Lexer {
        chars: text.chars().peekable(),
    };
    vdf_block(&mut lexer, 0).map(Vdf::Node)
}

fn vdf_block(lexer: &mut Lexer<'_>, depth: usize) -> Result<Vec<(String, Vdf)>, String> {
    let mut items = Vec::new();
    loop {
        match lexer.next_token()? {
            None if depth == 0 => return Ok(items),
            None => return Err("an unclosed block".into()),
            Some(Token::Close) if depth > 0 => return Ok(items),
            Some(Token::Close) => return Err("a stray '}'".into()),
            Some(Token::Open) => return Err("a block without a key".into()),
            Some(Token::Str(key)) => match lexer.next_token()? {
                Some(Token::Str(value)) => items.push((key, Vdf::Str(value))),
                Some(Token::Open) => {
                    if depth + 1 > MAX_VDF_DEPTH {
                        return Err("nested too deep".into());
                    }
                    items.push((key, Vdf::Node(vdf_block(lexer, depth + 1)?)));
                }
                _ => return Err("a key without a value".into()),
            },
        }
    }
}

fn vdf_quote(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for c in text.chars() {
        if matches!(c, '\\' | '"') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

/// Writes `items` as KeyValues text, tab-indented as Steam writes it.
fn vdf_write(items: &[(String, Vdf)], depth: usize, out: &mut String) {
    let indent = "\t".repeat(depth);
    for (key, value) in items {
        match value {
            Vdf::Str(text) => {
                out.push_str(&format!(
                    "{indent}{}\t\t{}\n",
                    vdf_quote(key),
                    vdf_quote(text)
                ));
            }
            Vdf::Node(children) => {
                out.push_str(&format!("{indent}{}\n{indent}{{\n", vdf_quote(key)));
                vdf_write(children, depth + 1, out);
                out.push_str(&format!("{indent}}}\n"));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Steam's libraries and manifests
// ---------------------------------------------------------------------------------------------

/// Where Steam keeps its own folder on Linux, relative to the home directory (spec §6.2;
/// the Flatpak and Snap ones are unverified).
const LINUX_STEAM_ROOTS: [&str; 5] = [
    ".local/share/Steam",
    ".steam/steam",
    ".steam/root",
    ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    "snap/steam/common/.local/share/Steam",
];

/// One Steam library folder and the app ids `libraryfolders.vdf` lists in it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Library {
    /// The folder, `~` resolved.
    path: PathBuf,
    /// The Steam root whose `libraryfolders.vdf` named it.
    root: PathBuf,
    apps: Vec<u64>,
}

/// `text` as a path, `~` resolved against `home`.
fn resolve_home(text: &str, home: &Path) -> PathBuf {
    if text == "~" {
        home.to_path_buf()
    } else if let Some(rest) = text.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(text)
    }
}

/// The library folders of the Steam root `root`: the root itself and every folder its
/// `libraryfolders.vdf` names (the current block form and the old `"1" "<path>"` form).
fn root_libraries(fs: &dyn Fs, root: &Path, home: &Path) -> Vec<Library> {
    let mut libraries = Vec::new();
    let vdf = read_text(
        fs,
        &root.join("steamapps/libraryfolders.vdf"),
        MAX_STEAM_FILE,
    )
    .and_then(|text| vdf_parse(&text).ok());
    let folders = vdf.as_ref().and_then(|vdf| vdf.get("libraryfolders"));
    if let Some(folders) = folders {
        for (key, value) in folders.items() {
            let (path, apps) = match value {
                Vdf::Str(path) if key.chars().all(|c| c.is_ascii_digit()) => {
                    (path.as_str(), Vec::new())
                }
                Vdf::Node(_) => {
                    let Some(path) = value.get("path").and_then(Vdf::str) else {
                        continue;
                    };
                    let apps = value
                        .get("apps")
                        .map(|apps| {
                            apps.items()
                                .iter()
                                .filter_map(|(id, _)| id.parse().ok())
                                .collect()
                        })
                        .unwrap_or_default();
                    (path, apps)
                }
                Vdf::Str(_) => continue,
            };
            libraries.push(Library {
                path: resolve_home(path, home),
                root: root.to_path_buf(),
                apps,
            });
        }
    }
    if !libraries.iter().any(|library| library.path == root) {
        libraries.insert(
            0,
            Library {
                path: root.to_path_buf(),
                root: root.to_path_buf(),
                apps: Vec::new(),
            },
        );
    }
    libraries
}

/// Every library folder of every Steam root under `home` that has a `steamapps` folder.
fn linux_libraries(fs: &dyn Fs, home: &Path) -> Vec<Library> {
    let mut libraries: Vec<Library> = Vec::new();
    for relative in LINUX_STEAM_ROOTS {
        let root = home.join(relative);
        if fs.list(&root.join("steamapps")).is_err() {
            continue;
        }
        let found = root_libraries(fs, &root, home);
        // `~/.steam/steam` and `~/.steam/root` are usually links to another root: a root
        // whose list names a folder already known is that root again.
        if found.iter().any(|library| {
            library.path != root && libraries.iter().any(|known| known.path == library.path)
        }) {
            continue;
        }
        for library in found {
            if !libraries.iter().any(|known| known.path == library.path) {
                libraries.push(library);
            }
        }
    }
    libraries
}

/// A game's name from its manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Named {
    name: String,
    /// The manifest's file name.
    manifest: String,
    /// The library folder that holds it.
    library: PathBuf,
    /// The manifest, parsed, for the fixture writer.
    state: Vdf,
}

fn manifest_file(app_id: u64) -> String {
    format!("appmanifest_{app_id}.acf")
}

/// `name` from `appmanifest_<id>.acf` in the first library that has it (spec §8). Ids that
/// do not fit in 32 bits (shortcuts' game ids) have no manifest.
fn manifest_name(fs: &dyn Fs, libraries: &[Library], app_id: u64) -> Option<Named> {
    if app_id == 0 || u32::try_from(app_id).is_err() {
        return None;
    }
    let file = manifest_file(app_id);
    libraries.iter().find_map(|library| {
        let text = read_text(
            fs,
            &library.path.join("steamapps").join(&file),
            MAX_STEAM_FILE,
        )?;
        let vdf = vdf_parse(&text).ok()?;
        let state = vdf.get("AppState")?.clone();
        let name = state.get("name")?.str()?.trim().to_owned();
        (!name.is_empty()).then(|| Named {
            name,
            manifest: file.clone(),
            library: library.path.clone(),
            state,
        })
    })
}

// ---------------------------------------------------------------------------------------------
// Linux: one look at `/proc`
// ---------------------------------------------------------------------------------------------

/// The facts read about one process of the user.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProcFacts {
    pid: u32,
    /// The `Uid:` line of `status`, as read.
    uid_line: String,
    comm: String,
    /// The `stat` line, as read.
    stat: String,
    start_ticks: Option<u64>,
    argv: Vec<String>,
    /// `None` when `environ` could not be read.
    environ: Option<Vec<(String, String)>>,
}

/// How a process was tied to a Steam app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// A variable of its environment.
    Environment { variable: &'static str, app_id: u64 },
    /// The launch wrapper's command line, `reaper SteamLaunch AppId=<id> -- …`.
    ReaperLine { app_id: u64 },
}

impl Mark {
    fn app_id(self) -> u64 {
        match self {
            Mark::Environment { app_id, .. } | Mark::ReaperLine { app_id } => app_id,
        }
    }
}

/// A process with a mark, ignored or not.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Matched {
    facts: ProcFacts,
    mark: Mark,
    ignored: bool,
}

/// One look at `/proc`: the marked processes and counts of everything else.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Scan {
    btime: Option<u64>,
    /// Process directories listed.
    listed: usize,
    /// Beyond [`MAX_PROCESSES`], not looked at.
    beyond_bound: usize,
    other_user: usize,
    /// Gone or unreadable between the listing and the reads.
    vanished: usize,
    /// On the ignore list (with or without a mark).
    ignored: usize,
    /// Ignored processes that carried a Steam id, by their name on the list.
    ignored_with_id: BTreeMap<String, usize>,
    environ_unreadable: usize,
    without_mark: usize,
    matched: Vec<Matched>,
}

/// What the probe found to be a game, or a Steam id without a name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Game {
    app_id: Option<u64>,
    /// `None`: no manifest, so the feature would not show it.
    named: Option<Named>,
    source: GameSource,
    pids: Vec<u32>,
    /// The executables' names of those processes.
    exes: Vec<String>,
    /// Seconds since the epoch.
    started: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GameSource {
    Environment(&'static str),
    ReaperLine,
    Registry,
    Ancestry,
}

impl GameSource {
    fn key(self) -> &'static str {
        match self {
            GameSource::Environment(_) => "environment",
            GameSource::ReaperLine => "reaper_command_line",
            GameSource::Registry => "registry",
            GameSource::Ancestry => "ancestry",
        }
    }

    fn describe(self) -> String {
        match self {
            GameSource::Environment(variable) => format!("the environment ({variable})"),
            GameSource::ReaperLine => "the launch wrapper's command line (reaper AppId=)".into(),
            GameSource::Registry => "the registry (RunningAppID / Apps\\<id>\\Running)".into(),
            GameSource::Ancestry => "the process tree under steam.exe".into(),
        }
    }
}

/// The last component of `path`, with `/` or `\` as separator.
fn last_component(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The executable's name of a command line: the last component of its first argument,
/// lower-cased (spec §6.2).
fn exe_name(argv: &[String]) -> Option<String> {
    argv.first()
        .map(|first| last_component(first).to_lowercase())
        .filter(|name| !name.is_empty())
}

/// The entry of the ignore list `name` matches, if any.
fn ignore_entry(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    IGNORED
        .iter()
        .copied()
        .find(|entry| match entry.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => name == *entry,
        })
}

fn split_nul(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|&b| b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

fn parse_environ(bytes: &[u8]) -> Vec<(String, String)> {
    split_nul(bytes)
        .into_iter()
        .filter_map(|entry| {
            entry
                .split_once('=')
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
        })
        .collect()
}

/// The Steam app a process's environment names: the first of [`STEAM_VARIABLES`] with a
/// non-zero number.
fn environ_mark(environ: &[(String, String)]) -> Option<Mark> {
    STEAM_VARIABLES.iter().find_map(|&variable| {
        let value = environ
            .iter()
            .find(|(name, _)| name == variable)
            .map(|(_, value)| value)?;
        let app_id: u64 = value.trim().parse().ok()?;
        (app_id != 0).then_some(Mark::Environment { variable, app_id })
    })
}

/// The app id of a `reaper SteamLaunch AppId=<id> -- …` command line.
fn reaper_mark(argv: &[String]) -> Option<Mark> {
    let head = argv.iter().take_while(|arg| arg.as_str() != "--");
    let mut launch = false;
    let mut app_id = None;
    for arg in head {
        if arg == "SteamLaunch" {
            launch = true;
        } else if let Some(id) = arg.strip_prefix("AppId=") {
            app_id = id.parse::<u64>().ok().filter(|&id| id != 0);
        }
    }
    app_id
        .filter(|_| launch)
        .map(|app_id| Mark::ReaperLine { app_id })
}

/// The start time field (22nd) of a `stat` line; the command name may hold anything.
fn stat_start_ticks(stat: &str) -> Option<u64> {
    let after = &stat[stat.rfind(')')? + 1..];
    after.split_whitespace().nth(19)?.parse().ok()
}

fn status_uid(status: &str) -> Option<(u32, String)> {
    let line = status.lines().find(|line| line.starts_with("Uid:"))?;
    let uid = line["Uid:".len()..]
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some((uid, line.to_owned()))
}

/// One look at `proc_root`: the processes of `uid` (all of them when `None`).
fn scan_linux(fs: &dyn Fs, proc_root: &Path, uid: Option<u32>) -> io::Result<Scan> {
    let mut scan = Scan {
        btime: read_text(fs, &proc_root.join("stat"), READ_LIMIT).and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("btime")?.trim().parse().ok())
        }),
        ..Scan::default()
    };
    let mut pids: Vec<u32> = fs
        .list(proc_root)?
        .iter()
        .filter_map(|name| name.to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    scan.listed = pids.len();
    if pids.len() > MAX_PROCESSES {
        scan.beyond_bound = pids.len() - MAX_PROCESSES;
        pids.truncate(MAX_PROCESSES);
    }
    for pid in pids {
        let dir = proc_root.join(pid.to_string());
        let Some((process_uid, uid_line)) = read_text(fs, &dir.join("status"), READ_LIMIT)
            .as_deref()
            .and_then(status_uid)
        else {
            scan.vanished += 1;
            continue;
        };
        if uid.is_some_and(|uid| uid != process_uid) {
            scan.other_user += 1;
            continue;
        }
        let comm = read_text(fs, &dir.join("comm"), 256)
            .map(|comm| comm.trim_end_matches('\n').to_owned())
            .unwrap_or_default();
        let stat = read_text(fs, &dir.join("stat"), 4096)
            .map(|stat| stat.trim_end().to_owned())
            .unwrap_or_default();
        let argv = fs
            .read(&dir.join("cmdline"), READ_LIMIT)
            .map(|bytes| split_nul(&bytes))
            .unwrap_or_default();
        let environ = fs
            .read(&dir.join("environ"), READ_LIMIT)
            .ok()
            .map(|bytes| parse_environ(&bytes));
        if environ.is_none() {
            scan.environ_unreadable += 1;
        }
        let ignored_as =
            ignore_entry(&comm).or_else(|| exe_name(&argv).and_then(|exe| ignore_entry(&exe)));
        let environment = environ.as_deref().and_then(environ_mark);
        let mark = environment.or_else(|| reaper_mark(&argv));
        if let Some(entry) = ignored_as {
            scan.ignored += 1;
            if environment.is_some() {
                *scan
                    .ignored_with_id
                    .entry(entry.trim_end_matches('*').to_owned())
                    .or_default() += 1;
            }
        } else if mark.is_none() {
            scan.without_mark += 1;
        }
        if let Some(mark) = mark {
            scan.matched.push(Matched {
                facts: ProcFacts {
                    pid,
                    uid_line,
                    comm,
                    start_ticks: stat_start_ticks(&stat),
                    stat,
                    argv,
                    environ,
                },
                mark,
                ignored: ignored_as.is_some(),
            });
        }
    }
    Ok(scan)
}

/// The scan's marked processes as games: grouped by app id, the environment before the
/// launch wrapper's line, ignored processes left out, named from the manifests.
fn linux_games(scan: &Scan, fs: &dyn Fs, libraries: &[Library]) -> Vec<Game> {
    let mut by_app: BTreeMap<u64, (Vec<&Matched>, Vec<&Matched>)> = BTreeMap::new();
    for matched in &scan.matched {
        match matched.mark {
            Mark::Environment { .. } if !matched.ignored => {
                by_app
                    .entry(matched.mark.app_id())
                    .or_default()
                    .0
                    .push(matched);
            }
            Mark::ReaperLine { .. } => {
                by_app
                    .entry(matched.mark.app_id())
                    .or_default()
                    .1
                    .push(matched);
            }
            Mark::Environment { .. } => {}
        }
    }
    by_app
        .into_iter()
        .filter_map(|(app_id, (environment, reaper))| {
            let (members, source) = match environment.first().map(|first| first.mark) {
                Some(Mark::Environment { variable, .. }) => {
                    (environment, GameSource::Environment(variable))
                }
                _ if !reaper.is_empty() => (reaper, GameSource::ReaperLine),
                _ => return None,
            };
            let started = members
                .iter()
                .filter_map(|member| Some(scan.btime? + member.facts.start_ticks? / USER_HZ))
                .min();
            Some(Game {
                app_id: Some(app_id),
                named: manifest_name(fs, libraries, app_id),
                source,
                pids: members.iter().map(|member| member.facts.pid).collect(),
                exes: members
                    .iter()
                    .map(|member| {
                        exe_name(&member.facts.argv).unwrap_or_else(|| member.facts.comm.clone())
                    })
                    .collect(),
                started,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Reports
// ---------------------------------------------------------------------------------------------

fn duration_text(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours} h {minutes} min")
    } else if minutes > 0 {
        format!("{minutes} min {seconds} s")
    } else {
        format!("{seconds} s")
    }
}

fn unix_seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// `path` with the home directory written `~`.
fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.to_string_lossy().replace('\\', "/")),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// The default report and, with `why`, the reasons and the counts. Names only what matched.
fn report_games(
    games: &[Game],
    why: bool,
    now: SystemTime,
    home: &Path,
    out: &mut dyn Write,
) -> io::Result<()> {
    let shown: Vec<&Game> = games.iter().filter(|game| game.named.is_some()).collect();
    match shown.len() {
        0 => writeln!(out, "game_probe: no game detected")?,
        1 => writeln!(out, "game_probe: 1 game")?,
        n => writeln!(out, "game_probe: {n} games")?,
    }
    for game in &shown {
        let Some(named) = &game.named else { continue };
        let app = game
            .app_id
            .map_or_else(String::new, |id| format!("Steam app {id}, "));
        let since = game.started.map_or_else(String::new, |started| {
            format!(
                ", running for {}",
                duration_text(unix_seconds(now).saturating_sub(started))
            )
        });
        let processes = match game.pids.len() {
            1 => "1 process".to_owned(),
            n => format!("{n} processes"),
        };
        writeln!(
            out,
            "  {} ({app}from {}, {processes}{since})",
            named.name,
            game.source.describe()
        )?;
        if why {
            writeln!(
                out,
                "    matched: {}",
                game.pids
                    .iter()
                    .zip(&game.exes)
                    .map(|(pid, exe)| format!("{exe} ({pid})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )?;
            writeln!(
                out,
                "    name from {} in {}",
                named.manifest,
                tilde(&named.library, home)
            )?;
        }
    }
    if why {
        let unnamed: Vec<String> = games
            .iter()
            .filter(|game| game.named.is_none())
            .map(|game| match game.app_id {
                Some(id) => format!("{id} ({})", game.exes.join(", ")),
                None => game.exes.join(", "),
            })
            .collect();
        if !unnamed.is_empty() {
            writeln!(
                out,
                "  not shown, no manifest (a non-Steam shortcut, or a game the back end names \
                 from its image path): {}",
                unnamed.join("; ")
            )?;
        }
    }
    Ok(())
}

/// The counts of a Linux scan (`--why`). No process that did not match is named.
fn report_scan(
    scan: &Scan,
    libraries: &[Library],
    home: &Path,
    out: &mut dyn Write,
) -> io::Result<()> {
    let matched = scan
        .matched
        .iter()
        .filter(|matched| !matched.ignored)
        .count();
    let mut line = format!(
        "scanned {} processes: {matched} with a Steam mark, {} ignored by the list, {} of another \
         user, {} with an unreadable environment, {} without a mark",
        scan.listed - scan.beyond_bound,
        scan.ignored,
        scan.other_user,
        scan.environ_unreadable,
        scan.without_mark,
    );
    if scan.vanished > 0 {
        line.push_str(&format!(", {} gone while reading", scan.vanished));
    }
    if scan.beyond_bound > 0 {
        line.push_str(&format!(
            ", {} beyond the bound of {MAX_PROCESSES}",
            scan.beyond_bound
        ));
    }
    writeln!(out, "{line}")?;
    if !scan.ignored_with_id.is_empty() {
        let helpers: Vec<String> = scan
            .ignored_with_id
            .iter()
            .map(|(entry, count)| format!("{entry} ×{count}"))
            .collect();
        writeln!(
            out,
            "ignored helpers carrying a Steam id in their environment: {}",
            helpers.join(", ")
        )?;
    }
    let roots: BTreeSet<String> = libraries
        .iter()
        .map(|library| tilde(&library.root, home))
        .collect();
    writeln!(
        out,
        "steam: {} root(s) found{}{}; {} library folder(s): {}",
        roots.len(),
        if roots.is_empty() { "" } else { ": " },
        roots.into_iter().collect::<Vec<_>>().join(", "),
        libraries.len(),
        libraries
            .iter()
            .map(|library| tilde(&library.path, home))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

// ---------------------------------------------------------------------------------------------
// Linux fixtures
// ---------------------------------------------------------------------------------------------

/// `dir` when it is absent or empty: a fixture never mixes with other files.
fn fixture_dir(dir: &Path) -> io::Result<()> {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(io::Error::other(format!("{} is not empty", dir.display())));
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => std::fs::create_dir_all(dir),
        Err(error) => Err(error),
    }
}

/// Writes `bytes` at `relative` inside `dir`, refusing any path that would leave it.
fn write_inside(dir: &Path, relative: &Path, bytes: &[u8]) -> io::Result<()> {
    if !relative
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(io::Error::other("a fixture path that leaves the fixture"));
    }
    let path = dir.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)
}

/// `text` with every occurrence of the home directory written `~`.
fn replace_home(text: &str, home: &Path) -> String {
    let home = home.to_string_lossy();
    let home = home.trim_end_matches(['/', '\\']);
    if home.len() < 2 {
        return text.to_owned();
    }
    text.replace(home, "~")
}

/// The environment a fixture keeps: the allow-list only, `STEAM_COMPAT_DATA_PATH` reduced to
/// its last component (spec §14.1).
fn fixture_environ(environ: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in environ {
        if !ALLOWED_VARIABLES.contains(&name.as_str()) {
            continue;
        }
        let value = if name == "STEAM_COMPAT_DATA_PATH" {
            last_component(value.trim_end_matches(['/', '\\']))
        } else {
            value
        };
        out.extend_from_slice(format!("{name}={value}").as_bytes());
        out.push(0);
    }
    out
}

/// A manifest cut down to what the readers use.
fn reduced_manifest(state: &Vdf) -> String {
    let items: Vec<(String, Vdf)> = ["appid", "name", "StateFlags", "installdir"]
        .into_iter()
        .filter_map(|key| Some((key.to_owned(), Vdf::Str(state.get(key)?.str()?.to_owned()))))
        .collect();
    let mut text = String::new();
    vdf_write(&[("AppState".to_owned(), Vdf::Node(items))], 0, &mut text);
    text
}

/// A `libraryfolders.vdf` with each folder's written path and only the listed app ids.
fn reduced_library_list(folders: &[(String, &Library)], keep: &BTreeSet<u64>) -> String {
    let items: Vec<(String, Vdf)> = folders
        .iter()
        .enumerate()
        .map(|(index, (path, library))| {
            let mut folder = vec![("path".to_owned(), Vdf::Str(path.clone()))];
            let apps: Vec<(String, Vdf)> = library
                .apps
                .iter()
                .filter(|id| keep.contains(id))
                .map(|id| (id.to_string(), Vdf::Str("0".into())))
                .collect();
            if !apps.is_empty() {
                folder.push(("apps".to_owned(), Vdf::Node(apps)));
            }
            (index.to_string(), Vdf::Node(folder))
        })
        .collect();
    let mut text = String::new();
    vdf_write(
        &[("libraryfolders".to_owned(), Vdf::Node(items))],
        0,
        &mut text,
    );
    text
}

/// A path under the home directory as normal components only.
fn under_home(path: &Path, home: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(home).ok()?;
    rest.components()
        .all(|component| matches!(component, Component::Normal(_)))
        .then(|| rest.to_path_buf())
}

/// A command line reduced to executable names: paths to their last component, Steam's
/// launch words and ids kept, every other argument dropped.
fn fixture_cmdline(argv: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for (index, arg) in argv.iter().enumerate() {
        let kept = if index == 0 || arg.contains(['/', '\\']) {
            Some(last_component(arg))
        } else if arg == "SteamLaunch"
            || arg == "--"
            || arg
                .strip_prefix("AppId=")
                .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
        {
            Some(arg.as_str())
        } else {
            None
        };
        if let Some(kept) = kept {
            out.extend_from_slice(kept.as_bytes());
            out.push(0);
        }
    }
    out
}

/// Writes the fixture tree of a Linux scan into `dir` (`fixtures/games/README.md`).
fn write_linux_fixture(
    dir: &Path,
    scan: &Scan,
    games: &[Game],
    libraries: &[Library],
    home: &Path,
    uid: Option<u32>,
) -> io::Result<()> {
    fixture_dir(dir)?;
    let text = |text: &str| replace_home(text, home).into_bytes();
    if let Some(btime) = scan.btime {
        write_inside(
            dir,
            Path::new("proc/stat"),
            format!("btime {btime}\n").as_bytes(),
        )?;
    }
    for matched in &scan.matched {
        let facts = &matched.facts;
        let base = PathBuf::from("proc").join(facts.pid.to_string());
        write_inside(dir, &base.join("comm"), &text(&format!("{}\n", facts.comm)))?;
        write_inside(dir, &base.join("stat"), &text(&format!("{}\n", facts.stat)))?;
        write_inside(
            dir,
            &base.join("status"),
            format!("{}\n", facts.uid_line).as_bytes(),
        )?;
        let cmdline = fixture_cmdline(&facts.argv);
        write_inside(
            dir,
            &base.join("cmdline"),
            &text(&String::from_utf8_lossy(&cmdline)),
        )?;
        if let Some(environ) = &facts.environ {
            let environ = fixture_environ(environ);
            write_inside(
                dir,
                &base.join("environ"),
                &text(&String::from_utf8_lossy(&environ)),
            )?;
        }
    }

    // Library folders: under the home directory at their own place, any other one as
    // `~/.fixture-libraries/<n>`.
    let mut outside = 0;
    let placed: Vec<(PathBuf, String, &Library)> = libraries
        .iter()
        .map(|library| match under_home(&library.path, home) {
            Some(rest) => {
                let written = tilde(&library.path, home);
                (rest, written, library)
            }
            None => {
                outside += 1;
                (
                    PathBuf::from(format!(".fixture-libraries/{outside}")),
                    format!("~/.fixture-libraries/{outside}"),
                    library,
                )
            }
        })
        .collect();
    let keep: BTreeSet<u64> = games.iter().filter_map(|game| game.app_id).collect();
    let roots: BTreeSet<&PathBuf> = libraries.iter().map(|library| &library.root).collect();
    for root in roots {
        let Some(rest) = under_home(root, home) else {
            continue;
        };
        let folders: Vec<(String, &Library)> = placed
            .iter()
            .filter(|(_, _, library)| &library.root == root)
            .map(|(_, written, library)| (written.clone(), *library))
            .collect();
        let path = Path::new("home")
            .join(rest)
            .join("steamapps/libraryfolders.vdf");
        write_inside(dir, &path, &text(&reduced_library_list(&folders, &keep)))?;
    }
    for game in games {
        let Some(named) = &game.named else { continue };
        let Some((rest, _, _)) = placed
            .iter()
            .find(|(_, _, library)| library.path == named.library)
        else {
            continue;
        };
        let path = Path::new("home")
            .join(rest)
            .join("steamapps")
            .join(&named.manifest);
        write_inside(dir, &path, &text(&reduced_manifest(&named.state)))?;
    }

    let expected =
        serde_json::to_string_pretty(&expected_linux(games, uid)).map_err(io::Error::other)?;
    write_inside(
        dir,
        Path::new("expected.json"),
        &text(&format!("{expected}\n")),
    )
}

/// The `expected.json` of a fixture: what the feature should detect from it.
fn expected_linux(games: &[Game], uid: Option<u32>) -> Value {
    let named: Vec<Value> = games
        .iter()
        .filter_map(|game| {
            let named = game.named.as_ref()?;
            let variable = match game.source {
                GameSource::Environment(variable) => Value::from(variable),
                _ => Value::Null,
            };
            Some(json!({
                "app_id": game.app_id,
                "name": named.name,
                "source": game.source.key(),
                "variable": variable,
                "pids": game.pids,
                "started": game.started,
            }))
        })
        .collect();
    let unnamed: Vec<Value> = games
        .iter()
        .filter(|game| game.named.is_none())
        .filter_map(|game| game.app_id.map(Value::from))
        .collect();
    json!({ "uid": uid, "games": named, "unnamed_app_ids": unnamed })
}

// ---------------------------------------------------------------------------------------------
// Windows: the registry values and the process tree under steam.exe (pure; any OS)
// ---------------------------------------------------------------------------------------------

/// One entry of a process snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WinProcess {
    pid: u32,
    ppid: u32,
    exe: String,
}

/// What Windows tells without a process handle (spec §6.1), and the Steam files to read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct WinFacts {
    steam_path: Option<String>,
    running_app_id: Option<u32>,
    /// `Apps\<id>\Running` where present.
    apps_running: BTreeMap<u32, u32>,
    processes: Vec<WinProcess>,
    /// Full image paths, by process id: never read by the probe (it opens no process); a
    /// fixture gives them for the back end's ancestry fallback (plan Task 9).
    image_paths: BTreeMap<u32, String>,
    /// Steam's files, by path (fixtures only; the live probe reads the disk).
    files: BTreeMap<String, String>,
}

/// A Windows path compared without case, with `/` separators and no trailing one.
fn norm_path(path: &str) -> String {
    path.replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// The processes whose parent chain reaches `steam.exe` (bounded; cycles and missing
/// parents end the walk).
fn under_steam(processes: &[WinProcess]) -> Vec<&WinProcess> {
    let by_pid: BTreeMap<u32, &WinProcess> = processes
        .iter()
        .map(|process| (process.pid, process))
        .collect();
    processes
        .iter()
        .filter(|process| {
            let mut seen = BTreeSet::new();
            let mut current = process.ppid;
            for _ in 0..64 {
                if !seen.insert(current) {
                    return false;
                }
                let Some(parent) = by_pid.get(&current) else {
                    return false;
                };
                if parent.exe.eq_ignore_ascii_case("steam.exe") {
                    return true;
                }
                if parent.pid == parent.ppid {
                    return false;
                }
                current = parent.ppid;
            }
            false
        })
        .collect()
}

/// The library folders of a Windows Steam folder, through `read`.
fn windows_libraries(steam_path: &str, read: &dyn Fn(&str) -> Option<String>) -> Vec<Library> {
    let root = PathBuf::from(steam_path);
    let mut libraries = vec![Library {
        path: root.clone(),
        root: root.clone(),
        apps: Vec::new(),
    }];
    let vdf = read(&format!("{steam_path}/steamapps/libraryfolders.vdf"))
        .and_then(|text| vdf_parse(&text).ok());
    if let Some(folders) = vdf.as_ref().and_then(|vdf| vdf.get("libraryfolders")) {
        for (_, value) in folders.items() {
            let Some(path) = value.get("path").and_then(Vdf::str).or(value.str()) else {
                continue;
            };
            let apps = value
                .get("apps")
                .map(|apps| {
                    apps.items()
                        .iter()
                        .filter_map(|(id, _)| id.parse().ok())
                        .collect()
                })
                .unwrap_or_default();
            if let Some(known) = libraries
                .iter_mut()
                .find(|known| norm_path(&known.path.to_string_lossy()) == norm_path(path))
            {
                known.apps = apps;
            } else {
                libraries.push(Library {
                    path: PathBuf::from(path),
                    root: root.clone(),
                    apps,
                });
            }
        }
    }
    libraries
}

/// A manifest read through `read`.
fn windows_manifest(
    libraries: &[Library],
    app_id: u32,
    read: &dyn Fn(&str) -> Option<String>,
) -> Option<Named> {
    let file = manifest_file(app_id.into());
    libraries.iter().find_map(|library| {
        let path = format!("{}/steamapps/{file}", library.path.to_string_lossy());
        let state = vdf_parse(&read(&path)?).ok()?.get("AppState")?.clone();
        let name = state.get("name")?.str()?.trim().to_owned();
        (!name.is_empty()).then(|| Named {
            name,
            manifest: file.clone(),
            library: library.path.clone(),
            state,
        })
    })
}

/// What the feature would detect on Windows (spec §6.1): the registry's running app when the
/// values are there, else the processes under `steam.exe`, named through their image path's
/// `steamapps/common/<installdir>` where a fixture gives one.
fn windows_games(facts: &WinFacts, read: &dyn Fn(&str) -> Option<String>) -> Vec<Game> {
    let libraries = facts
        .steam_path
        .as_deref()
        .map(|path| windows_libraries(path, read))
        .unwrap_or_default();
    let under: Vec<&WinProcess> = under_steam(&facts.processes)
        .into_iter()
        .filter(|process| ignore_entry(&process.exe).is_none())
        .collect();
    let game = |app_id: Option<u32>, source: GameSource, members: &[&WinProcess]| Game {
        app_id: app_id.map(u64::from),
        named: app_id.and_then(|id| windows_manifest(&libraries, id, read)),
        source,
        pids: members.iter().map(|process| process.pid).collect(),
        exes: members
            .iter()
            .map(|process| process.exe.to_lowercase())
            .collect(),
        started: None,
    };
    let registry_present = facts.running_app_id.is_some() || !facts.apps_running.is_empty();
    let running = facts.running_app_id.filter(|&id| id != 0).or_else(|| {
        facts
            .apps_running
            .iter()
            .find(|&(_, &running)| running != 0)
            .map(|(&id, _)| id)
    });
    if let Some(app_id) = running {
        return vec![game(Some(app_id), GameSource::Registry, &under)];
    }
    if registry_present {
        return Vec::new();
    }
    let mut groups: BTreeMap<Option<u32>, Vec<&WinProcess>> = BTreeMap::new();
    for process in under {
        let app_id = facts
            .image_paths
            .get(&process.pid)
            .and_then(|path| app_by_install_dir(path, &libraries, read));
        groups.entry(app_id).or_default().push(process);
    }
    groups
        .into_iter()
        .map(|(app_id, members)| game(app_id, GameSource::Ancestry, &members))
        .collect()
}

/// The app whose manifest's `installdir` holds `image_path`
/// (`<library>\steamapps\common\<installdir>\…`), among the apps `libraryfolders.vdf` lists.
fn app_by_install_dir(
    image_path: &str,
    libraries: &[Library],
    read: &dyn Fn(&str) -> Option<String>,
) -> Option<u32> {
    let image = norm_path(image_path);
    libraries.iter().find_map(|library| {
        let library_path = library.path.to_string_lossy();
        let prefix = format!("{}/steamapps/common/", norm_path(&library_path));
        let install_dir = image.strip_prefix(&prefix)?.split('/').next()?;
        library.apps.iter().find_map(|&id| {
            let id = u32::try_from(id).ok()?;
            let path = format!("{library_path}/steamapps/{}", manifest_file(id.into()));
            let state = vdf_parse(&read(&path)?).ok()?.get("AppState")?.clone();
            let dir = state.get("installdir")?.str()?.to_ascii_lowercase();
            (dir == install_dir).then_some(id)
        })
    })
}

/// The `expected` member of a Windows fixture.
fn expected_windows(games: &[Game]) -> Value {
    let named: Vec<Value> = games
        .iter()
        .filter_map(|game| {
            let named = game.named.as_ref()?;
            Some(json!({
                "app_id": game.app_id,
                "name": named.name,
                "source": game.source.key(),
                "pids": game.pids,
            }))
        })
        .collect();
    json!({ "games": named })
}

/// A Windows fixture's facts.
fn windows_facts_from_json(value: &Value) -> Result<WinFacts, String> {
    let as_u32 = |value: &Value| value.as_u64().and_then(|value| u32::try_from(value).ok());
    let registry = &value["registry"];
    let mut facts = WinFacts {
        steam_path: registry["steam_path"].as_str().map(str::to_owned),
        running_app_id: as_u32(&registry["running_app_id"]),
        ..WinFacts::default()
    };
    for (id, app) in registry["apps"].as_object().into_iter().flatten() {
        let id = id
            .parse()
            .map_err(|_| format!("registry.apps: not an id: {id}"))?;
        if let Some(running) = as_u32(&app["running"]) {
            facts.apps_running.insert(id, running);
        }
    }
    for process in value["processes"].as_array().ok_or("no processes array")? {
        let (Some(pid), Some(ppid), Some(exe)) = (
            as_u32(&process["pid"]),
            as_u32(&process["ppid"]),
            process["exe"].as_str(),
        ) else {
            return Err(format!("a process without pid, ppid or exe: {process}"));
        };
        facts.processes.push(WinProcess {
            pid,
            ppid,
            exe: exe.to_owned(),
        });
    }
    for (pid, path) in value["image_paths"].as_object().into_iter().flatten() {
        let pid = pid
            .parse()
            .map_err(|_| format!("image_paths: not a pid: {pid}"))?;
        let path = path.as_str().ok_or("image_paths: not a string")?;
        facts.image_paths.insert(pid, path.to_owned());
    }
    for (path, text) in value["files"].as_object().into_iter().flatten() {
        let text = text.as_str().ok_or("files: not a string")?;
        facts.files.insert(norm_path(path), text.to_owned());
    }
    Ok(facts)
}

/// A Windows fixture (`fixtures/games/windows/<case>.json`) of `facts`: Steam's folder as
/// `C:/Steam`, its other library folders as `X:/Library<n>`, the processes under `steam.exe`
/// (and `steam.exe` itself) by file name, the registry values of the matched apps, the
/// reduced library list and manifests; `expected` is what the fixture itself gives.
fn windows_fixture(facts: &WinFacts, read: &dyn Fn(&str) -> Option<String>) -> Value {
    let libraries = facts
        .steam_path
        .as_deref()
        .map(|path| windows_libraries(path, read))
        .unwrap_or_default();
    let games = windows_games(facts, read);
    let keep: BTreeSet<u64> = games.iter().filter_map(|game| game.app_id).collect();
    let placed: Vec<(String, &Library)> = libraries
        .iter()
        .enumerate()
        .map(|(index, library)| {
            let written = if index == 0 {
                "C:/Steam".to_owned()
            } else {
                format!("X:/Library{index}")
            };
            (written, library)
        })
        .collect();
    let map_path = |path: &str| -> String {
        let normal = norm_path(path);
        for (written, library) in &placed {
            let base = norm_path(&library.path.to_string_lossy());
            if normal == base {
                return written.clone();
            }
            if let Some(rest) = normal.strip_prefix(&format!("{base}/")) {
                // `norm_path` keeps byte offsets (ASCII lower-casing), so the original case
                // of the rest survives.
                let original = path.replace('\\', "/");
                let original = original.trim_end_matches('/');
                return format!("{written}/{}", &original[original.len() - rest.len()..]);
            }
        }
        "X:/elsewhere".to_owned()
    };

    let mut processes: Vec<&WinProcess> = under_steam(&facts.processes);
    processes.extend(
        facts
            .processes
            .iter()
            .filter(|process| process.exe.eq_ignore_ascii_case("steam.exe")),
    );
    processes.sort_by_key(|process| process.pid);
    processes.dedup_by_key(|process| process.pid);
    let pids: BTreeSet<u32> = processes.iter().map(|process| process.pid).collect();

    let mut files = serde_json::Map::new();
    if !placed.is_empty() {
        let folders: Vec<(String, &Library)> = placed
            .iter()
            .map(|(written, library)| (written.replace('/', "\\"), *library))
            .collect();
        files.insert(
            "C:/Steam/steamapps/libraryfolders.vdf".into(),
            reduced_library_list(&folders, &keep).into(),
        );
    }
    for game in &games {
        let Some(named) = &game.named else { continue };
        let library = map_path(&named.library.to_string_lossy());
        files.insert(
            format!("{library}/steamapps/{}", named.manifest),
            reduced_manifest(&named.state).into(),
        );
    }
    let apps: serde_json::Map<String, Value> = facts
        .apps_running
        .iter()
        .filter(|&(&id, &running)| running != 0 || keep.contains(&u64::from(id)))
        .map(|(id, running)| (id.to_string(), json!({ "running": running })))
        .collect();
    let mut registry = serde_json::Map::new();
    if facts.steam_path.is_some() {
        registry.insert("steam_path".into(), "C:/Steam".into());
    }
    if let Some(id) = facts.running_app_id {
        registry.insert("running_app_id".into(), id.into());
    }
    registry.insert("apps".into(), apps.into());
    let image_paths: serde_json::Map<String, Value> = facts
        .image_paths
        .iter()
        .filter(|(pid, _)| pids.contains(pid))
        .map(|(pid, path)| (pid.to_string(), map_path(path).into()))
        .collect();
    let mut fixture = json!({
        "registry": registry,
        "processes": processes
            .iter()
            .map(|process| json!({ "pid": process.pid, "ppid": process.ppid, "exe": process.exe }))
            .collect::<Vec<_>>(),
        "image_paths": image_paths,
        "files": files,
    });
    // `expected` from the written facts, so that the fixture replays to itself.
    if let Ok(written) = windows_facts_from_json(&fixture) {
        let read = |path: &str| written.files.get(&norm_path(path)).cloned();
        fixture["expected"] = expected_windows(&windows_games(&written, &read));
    }
    fixture
}

/// The registry and process-tree facts of a Windows look (`--why`).
fn report_windows_facts(facts: &WinFacts, out: &mut dyn Write) -> io::Result<()> {
    let running: Vec<String> = facts
        .apps_running
        .iter()
        .filter(|&(_, &running)| running != 0)
        .map(|(id, running)| format!("{id} = {running}"))
        .collect();
    writeln!(
        out,
        "registry: SteamPath {}; RunningAppID {}; Apps\\<id>\\Running present for {} installed \
         app(s), non-zero for: {}",
        if facts.steam_path.is_some() {
            "present"
        } else {
            "absent"
        },
        facts
            .running_app_id
            .map_or_else(|| "absent".to_owned(), |id| format!("= {id}")),
        facts.apps_running.len(),
        if running.is_empty() {
            "none".to_owned()
        } else {
            running.join(", ")
        }
    )?;
    let under = under_steam(&facts.processes);
    let ignored = under
        .iter()
        .filter(|process| ignore_entry(&process.exe).is_some())
        .count();
    writeln!(
        out,
        "processes: {} in the snapshot, {} under steam.exe ({ignored} of them ignored by the list)",
        facts.processes.len(),
        under.len()
    )
}

// ---------------------------------------------------------------------------------------------
// Windows, live: the user's registry hive and a process snapshot (no process handle)
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
mod live_windows {
    use std::collections::{BTreeMap, BTreeSet};
    use std::io::{self, Read};

    use flaxative_platform::desktop_entry::registry::{Registry, SystemRegistry};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    use super::{MAX_PROCESSES, MAX_STEAM_FILE, WinFacts, WinProcess, windows_libraries};

    /// Steam's key under `HKEY_CURRENT_USER` (spec §6.1; its values are undocumented).
    const STEAM_KEY: &str = r"Software\Valve\Steam";

    /// A process snapshot, closed when dropped.
    struct Snapshot(HANDLE);

    impl Drop for Snapshot {
        fn drop(&mut self) {
            // SAFETY: the handle came from `CreateToolhelp32Snapshot`, is owned by this value
            // alone and is closed once, here.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// Every process's id, parent id and executable file name (`TH32CS_SNAPPROCESS`: no
    /// module or heap snapshot, no process handle).
    fn processes() -> io::Result<Vec<WinProcess>> {
        // SAFETY: plain flags; the returned handle is owned by `Snapshot` from here on.
        let handle =
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(io::Error::other)?;
        let snapshot = Snapshot(handle);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..PROCESSENTRY32W::default()
        };
        let mut processes = Vec::new();
        // SAFETY: `entry` is a valid, writable `PROCESSENTRY32W` whose `dwSize` is set, and
        // the snapshot handle is open for the whole loop.
        let mut more = unsafe { Process32FirstW(snapshot.0, &raw mut entry) }.is_ok();
        while more && processes.len() < MAX_PROCESSES {
            let name = &entry.szExeFile;
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            processes.push(WinProcess {
                pid: entry.th32ProcessID,
                ppid: entry.th32ParentProcessID,
                exe: String::from_utf16_lossy(&name[..len]),
            });
            // SAFETY: as for `Process32FirstW`.
            more = unsafe { Process32NextW(snapshot.0, &raw mut entry) }.is_ok();
        }
        Ok(processes)
    }

    /// A Steam file from the disk, bounded.
    pub(super) fn read_disk(path: &str) -> Option<String> {
        let mut text = String::new();
        std::fs::File::open(path)
            .ok()?
            .take(MAX_STEAM_FILE)
            .read_to_string(&mut text)
            .ok()?;
        Some(text)
    }

    /// One look: Steam's values in the user's hive, `Apps\<id>\Running` of the installed apps,
    /// and the process snapshot. A value of another type counts as absent.
    pub(super) fn facts() -> io::Result<WinFacts> {
        let registry = SystemRegistry;
        let steam_path = registry.get_string(STEAM_KEY, "SteamPath").ok().flatten();
        let running_app_id = registry.get_dword(STEAM_KEY, "RunningAppID").ok().flatten();
        let mut ids: BTreeSet<u32> = running_app_id.into_iter().filter(|&id| id != 0).collect();
        if let Some(path) = &steam_path {
            for library in windows_libraries(path, &read_disk) {
                ids.extend(library.apps.iter().filter_map(|&id| u32::try_from(id).ok()));
            }
        }
        let mut apps_running = BTreeMap::new();
        for id in ids {
            let key = format!(r"{STEAM_KEY}\Apps\{id}");
            if let Some(running) = registry.get_dword(&key, "Running").ok().flatten() {
                apps_running.insert(id, running);
            }
        }
        Ok(WinFacts {
            steam_path,
            running_app_id,
            apps_running,
            processes: processes()?,
            image_paths: BTreeMap::new(),
            files: BTreeMap::new(),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// The run
// ---------------------------------------------------------------------------------------------

/// Everything the probe does, after the forbid switch.
fn run(
    args: &[String],
    forbid: Option<&OsStr>,
    fs: &dyn Fs,
    out: &mut dyn Write,
) -> Result<(), ProbeError> {
    // Before anything else, even the command line.
    if forbidden_value(forbid) {
        return Err(ProbeError::Forbidden);
    }
    let args = parse_args(args)?;
    if let Some(file) = &args.windows_fixture {
        let bytes = fs
            .read(file, 16 * MAX_STEAM_FILE)
            .map_err(|error| ProbeError::Failed(format!("{}: {error}", file.display())))?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|error| ProbeError::Failed(format!("{}: {error}", file.display())))?;
        let facts = windows_facts_from_json(&value).map_err(ProbeError::Failed)?;
        let read = |path: &str| facts.files.get(&norm_path(path)).cloned();
        return run_windows(
            &args,
            &mut || Ok(facts.clone()),
            &read,
            args.home.as_deref(),
            out,
        );
    }
    if args.proc_root.is_none()
        && let Some(result) = run_live_windows(&args, out)
    {
        return result;
    }
    run_linux(&args, fs, out)
}

/// The live Windows look, on Windows without a replay option.
#[cfg(windows)]
fn run_live_windows(args: &Args, out: &mut dyn Write) -> Option<Result<(), ProbeError>> {
    let home = args
        .home
        .clone()
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from));
    Some(run_windows(
        args,
        &mut live_windows::facts,
        &live_windows::read_disk,
        home.as_deref(),
        out,
    ))
}

#[cfg(not(windows))]
fn run_live_windows(_args: &Args, _out: &mut dyn Write) -> Option<Result<(), ProbeError>> {
    None
}

/// The probe's own user id, from the owner of `/proc/self` (the probe's own entry).
#[cfg(unix)]
fn own_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").ok().map(|meta| meta.uid())
}

#[cfg(not(unix))]
fn own_uid() -> Option<u32> {
    None
}

fn failed(error: io::Error) -> ProbeError {
    ProbeError::Failed(error.to_string())
}

/// The names of the games that would be shown.
fn shown_names(games: &[Game]) -> BTreeSet<String> {
    games
        .iter()
        .filter_map(|game| Some(game.named.as_ref()?.name.clone()))
        .collect()
}

/// `--watch`: what appeared and what went since the last look.
fn report_changes(
    previous: &BTreeSet<String>,
    current: &BTreeSet<String>,
    elapsed: Duration,
    out: &mut dyn Write,
) -> io::Result<()> {
    let at = duration_text(elapsed.as_secs());
    for name in current.difference(previous) {
        writeln!(out, "[{at}] appeared: {name}")?;
    }
    for name in previous.difference(current) {
        writeln!(out, "[{at}] gone: {name}")?;
    }
    Ok(())
}

fn run_linux(args: &Args, fs: &dyn Fs, out: &mut dyn Write) -> Result<(), ProbeError> {
    let proc_root = args
        .proc_root
        .clone()
        .unwrap_or_else(|| PathBuf::from("/proc"));
    let home = args
        .home
        .clone()
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .ok_or_else(|| ProbeError::Usage("no home directory: pass --home".into()))?;
    let uid = args.uid.or_else(|| {
        if args.proc_root.is_none() {
            own_uid()
        } else {
            None
        }
    });
    let begun = std::time::Instant::now();
    let mut previous: Option<BTreeSet<String>> = None;
    loop {
        let scan = scan_linux(fs, &proc_root, uid).map_err(|error| {
            ProbeError::Failed(format!("cannot list {}: {error}", proc_root.display()))
        })?;
        let libraries = linux_libraries(fs, &home);
        let games = linux_games(&scan, fs, &libraries);
        let names = shown_names(&games);
        match &previous {
            Some(previous) => report_changes(previous, &names, begun.elapsed(), out),
            None => report_games(&games, args.why, SystemTime::now(), &home, out).and_then(|()| {
                if args.why {
                    report_scan(&scan, &libraries, &home, out)
                } else {
                    Ok(())
                }
            }),
        }
        .map_err(failed)?;
        if previous.is_none()
            && let Some(dir) = &args.fixture
        {
            write_linux_fixture(dir, &scan, &games, &libraries, &home, uid).map_err(failed)?;
            writeln!(
                out,
                "fixture written to {}: {} matched process(es); read it before attaching it",
                dir.display(),
                scan.matched.len()
            )
            .map_err(failed)?;
        }
        if !args.watch {
            return Ok(());
        }
        previous = Some(names);
        std::thread::sleep(WATCH_PERIOD);
    }
}

/// The registry values `--watch` compares between looks.
type RegistryState = (Option<u32>, Vec<(u32, u32)>);

fn run_windows(
    args: &Args,
    look: &mut dyn FnMut() -> io::Result<WinFacts>,
    read: &dyn Fn(&str) -> Option<String>,
    home: Option<&Path>,
    out: &mut dyn Write,
) -> Result<(), ProbeError> {
    let begun = std::time::Instant::now();
    let mut previous: Option<(BTreeSet<String>, RegistryState)> = None;
    loop {
        let facts = look().map_err(failed)?;
        let games = windows_games(&facts, read);
        let names = shown_names(&games);
        let registry = (
            facts.running_app_id,
            facts
                .apps_running
                .iter()
                .map(|(&id, &running)| (id, running))
                .collect(),
        );
        match &previous {
            Some((previous_names, previous_registry)) => {
                report_changes(previous_names, &names, begun.elapsed(), out).map_err(failed)?;
                if *previous_registry != registry {
                    report_windows_facts(&facts, out).map_err(failed)?;
                }
            }
            None => {
                let home = home.unwrap_or(Path::new(""));
                report_games(&games, args.why, SystemTime::now(), home, out).map_err(failed)?;
                if args.why {
                    report_windows_facts(&facts, out).map_err(failed)?;
                }
                if let Some(dir) = &args.fixture {
                    fixture_dir(dir).map_err(failed)?;
                    let fixture = serde_json::to_string_pretty(&windows_fixture(&facts, read))
                        .map_err(|error| ProbeError::Failed(error.to_string()))?;
                    write_inside(
                        dir,
                        Path::new("windows.json"),
                        replace_home(&format!("{fixture}\n"), home).as_bytes(),
                    )
                    .map_err(failed)?;
                    writeln!(
                        out,
                        "fixture written to {}; read it before attaching it",
                        dir.display()
                    )
                    .map_err(failed)?;
                }
            }
        }
        if !args.watch {
            return Ok(());
        }
        previous = Some((names, registry));
        std::thread::sleep(WATCH_PERIOD);
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let forbid = std::env::var_os(FORBID_ENV);
    let mut stdout = io::stdout().lock();
    match run(&args, forbid.as_deref(), &RealFs, &mut stdout) {
        Ok(()) => ExitCode::SUCCESS,
        Err(ProbeError::Usage(message)) => {
            eprintln!("game_probe: {message}");
            ExitCode::from(2)
        }
        Err(ProbeError::Forbidden) => {
            eprintln!("game_probe: refused: {FORBID_ENV} is set");
            ExitCode::from(4)
        }
        Err(ProbeError::Failed(message)) => {
            eprintln!("game_probe: {message}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/games")
    }

    fn linux_case(case: &str) -> (Scan, Vec<Game>, Vec<Library>, PathBuf, Value) {
        let root = fixtures().join("linux").join(case);
        let expected: Value =
            serde_json::from_slice(&std::fs::read(root.join("expected.json")).unwrap()).unwrap();
        let uid = expected["uid"]
            .as_u64()
            .map(|uid| u32::try_from(uid).unwrap());
        let home = root.join("home");
        let scan = scan_linux(&RealFs, &root.join("proc"), uid).unwrap();
        let libraries = linux_libraries(&RealFs, &home);
        let games = linux_games(&scan, &RealFs, &libraries);
        (scan, games, libraries, home, expected)
    }

    const LINUX_CASES: [&str; 6] = [
        "native",
        "proton",
        "flatpak",
        "shortcut",
        "no_environ",
        "steam_only",
    ];

    #[test]
    fn every_linux_fixture_gives_its_expected_games() {
        for case in LINUX_CASES {
            let (_, games, _, _, expected) = linux_case(case);
            let uid = expected["uid"]
                .as_u64()
                .map(|uid| u32::try_from(uid).unwrap());
            assert_eq!(expected_linux(&games, uid), expected, "case {case}");
        }
    }

    #[test]
    fn every_windows_fixture_gives_its_expected_games() {
        for case in ["registry", "ancestry", "steam_only"] {
            let path = fixtures().join("windows").join(format!("{case}.json"));
            let value: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            let facts = windows_facts_from_json(&value).unwrap();
            let read = |path: &str| facts.files.get(&norm_path(path)).cloned();
            let games = windows_games(&facts, &read);
            assert_eq!(expected_windows(&games), value["expected"], "case {case}");
        }
    }

    #[test]
    fn windows_fixture_writer_replays_to_itself() {
        for case in ["registry", "ancestry", "steam_only"] {
            let path = fixtures().join("windows").join(format!("{case}.json"));
            let value: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            let mut facts = windows_facts_from_json(&value).unwrap();
            // A process that is not under steam.exe never reaches the fixture.
            facts.processes.push(WinProcess {
                pid: 9000,
                ppid: 1000,
                exe: "secretapp.exe".into(),
            });
            let read = |path: &str| facts.files.get(&norm_path(path)).cloned();
            let written = windows_fixture(&facts, &read);
            assert_eq!(written["expected"], value["expected"], "case {case}");
            assert!(!written.to_string().contains("secretapp"), "case {case}");
            assert!(
                !written.to_string().contains("examplebrowser"),
                "case {case}"
            );
        }
    }

    #[test]
    fn every_fixture_case_has_its_guessed_note() {
        for case in LINUX_CASES {
            assert!(
                fixtures()
                    .join("linux")
                    .join(case)
                    .join("GUESSED")
                    .is_file(),
                "{case}"
            );
        }
        assert!(fixtures().join("windows/GUESSED").is_file());
    }

    /// A process environment with variables that must never reach a fixture.
    fn secret_environ() -> Vec<(String, String)> {
        [
            ("SteamAppId", "4242420"),
            (
                "STEAM_COMPAT_DATA_PATH",
                "/home/someone/.local/share/Steam/steamapps/compatdata/4242420",
            ),
            ("SECRET_TOKEN", "hunter2"),
            ("HOME", "/home/someone"),
            ("GAMEID", "umu-4242420"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
    }

    #[test]
    fn fixture_writer_keeps_only_allowed_variables() {
        let written = parse_environ(&fixture_environ(&secret_environ()));
        let names: Vec<&str> = written.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["SteamAppId", "STEAM_COMPAT_DATA_PATH", "GAMEID"]);
        assert!(written.contains(&("STEAM_COMPAT_DATA_PATH".into(), "4242420".into())));

        // Through the whole writer: every environ of the tree holds allowed names only.
        let (scan, games, libraries, home, expected) = linux_case("native");
        let mut scan = scan;
        for matched in &mut scan.matched {
            let environ = matched.facts.environ.get_or_insert_with(Vec::new);
            environ.extend(secret_environ().into_iter().skip(2));
        }
        let dir = tempfile::tempdir().unwrap();
        let uid = expected["uid"]
            .as_u64()
            .map(|uid| u32::try_from(uid).unwrap());
        write_linux_fixture(dir.path(), &scan, &games, &libraries, &home, uid).unwrap();
        let mut environs = 0;
        for entry in std::fs::read_dir(dir.path().join("proc")).unwrap() {
            let path = entry.unwrap().path().join("environ");
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            environs += 1;
            for (name, _) in parse_environ(&bytes) {
                assert!(ALLOWED_VARIABLES.contains(&name.as_str()), "{name} written");
            }
        }
        assert!(
            environs > 0,
            "the matched processes' environments are written"
        );
    }

    /// Every file under `dir`, as text.
    fn tree_text(dir: &Path) -> Vec<(PathBuf, String)> {
        let mut files = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(path) = stack.pop() {
            for entry in std::fs::read_dir(&path).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
                    files.push((path, text));
                }
            }
        }
        files
    }

    #[test]
    fn fixture_writer_replaces_home() {
        // The fixture's own home stands for the user's: a probe run on it must write no path
        // that starts with it, only `~`.
        let (mut scan, games, libraries, home, expected) = linux_case("native");
        let home_text = home.to_string_lossy().into_owned();
        for matched in &mut scan.matched {
            matched
                .facts
                .argv
                .push(format!("{home_text}/games/examplequest.x86_64"));
        }
        let dir = tempfile::tempdir().unwrap();
        let uid = expected["uid"]
            .as_u64()
            .map(|uid| u32::try_from(uid).unwrap());
        write_linux_fixture(dir.path(), &scan, &games, &libraries, &home, uid).unwrap();
        let files = tree_text(dir.path());
        assert!(!files.is_empty());
        for (path, text) in &files {
            assert!(
                !text.contains(&home_text),
                "{} names the home directory",
                path.display()
            );
        }
        let vdf = files
            .iter()
            .find(|(path, _)| path.ends_with("libraryfolders.vdf"))
            .expect("the library list is written");
        assert!(vdf.1.contains("\"~/.local/share/Steam\""), "{}", vdf.1);
        assert!(vdf.1.contains("\"~/.fixture-libraries/1\""), "{}", vdf.1);
        // The tree replays to the same games.
        let replay_scan = scan_linux(&RealFs, &dir.path().join("proc"), uid).unwrap();
        let replay_libraries = linux_libraries(&RealFs, &dir.path().join("home"));
        let replay = linux_games(&replay_scan, &RealFs, &replay_libraries);
        assert_eq!(expected_linux(&replay, uid), expected);
        let written: Value =
            serde_json::from_slice(&std::fs::read(dir.path().join("expected.json")).unwrap())
                .unwrap();
        assert_eq!(written, expected);
    }

    #[test]
    fn unmatched_processes_are_counted_not_named() {
        let (scan, games, libraries, home, expected) = linux_case("native");
        // 3000 examplebrowser and 3001 exampleshell carry no mark; 900 is another user's.
        assert_eq!(scan.without_mark, 2);
        assert_eq!(scan.other_user, 1);
        let mut out = Vec::new();
        report_games(
            &games,
            true,
            UNIX_EPOCH + Duration::from_secs(1_795_007_000),
            &home,
            &mut out,
        )
        .unwrap();
        report_scan(&scan, &libraries, &home, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("Example Quest"), "{text}");
        assert!(text.contains("2 without a mark"), "{text}");
        assert!(text.contains("1 of another user"), "{text}");
        for secret in [
            "examplebrowser",
            "exampleshell",
            "examplesysd",
            "3000",
            "3001",
        ] {
            assert!(!text.contains(secret), "{secret} named:\n{text}");
        }

        let dir = tempfile::tempdir().unwrap();
        let uid = expected["uid"]
            .as_u64()
            .map(|uid| u32::try_from(uid).unwrap());
        write_linux_fixture(dir.path(), &scan, &games, &libraries, &home, uid).unwrap();
        assert!(!dir.path().join("proc/3000").exists());
        assert!(!dir.path().join("proc/3001").exists());
        assert!(!dir.path().join("proc/900").exists());
        for (path, text) in tree_text(dir.path()) {
            for secret in ["examplebrowser", "exampleshell", "examplesysd"] {
                assert!(!text.contains(secret), "{secret} in {}", path.display());
            }
        }
    }

    /// Records every read, to show that none happens.
    #[derive(Default)]
    struct RecordingFs {
        calls: RefCell<Vec<PathBuf>>,
    }

    impl Fs for RecordingFs {
        fn read(&self, path: &Path, _limit: u64) -> io::Result<Vec<u8>> {
            self.calls.borrow_mut().push(path.to_path_buf());
            Err(io::ErrorKind::PermissionDenied.into())
        }

        fn list(&self, path: &Path) -> io::Result<Vec<OsString>> {
            self.calls.borrow_mut().push(path.to_path_buf());
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }

    #[test]
    fn forbidden_exits_before_reading() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("fixture");
        let native = fixtures().join("linux/native");
        let args: Vec<String> = [
            "--why",
            "--fixture",
            target.to_str().unwrap(),
            "--proc-root",
            native.join("proc").to_str().unwrap(),
            "--home",
            native.join("home").to_str().unwrap(),
        ]
        .map(str::to_owned)
        .to_vec();
        for value in ["1", "yes"] {
            let fs = RecordingFs::default();
            let mut out = Vec::new();
            assert_eq!(
                run(&args, Some(OsStr::new(value)), &fs, &mut out),
                Err(ProbeError::Forbidden)
            );
            assert!(fs.calls.borrow().is_empty(), "read under the switch");
            assert!(out.is_empty());
            assert!(!target.exists(), "wrote under the switch");
        }
        // Even a bad command line is refused as forbidden, before it is looked at.
        let fs = RecordingFs::default();
        assert_eq!(
            run(
                &["--bogus".to_owned()],
                Some(OsStr::new("1")),
                &fs,
                &mut Vec::new()
            ),
            Err(ProbeError::Forbidden)
        );
        // Empty and `0` do not refuse: the replay reads the fixture it was given.
        for value in [None, Some(OsStr::new("")), Some(OsStr::new("0"))] {
            let fs = RecordingFs::default();
            let mut out = Vec::new();
            let _ = run(
                &args[..1]
                    .iter()
                    .chain(&args[3..])
                    .cloned()
                    .collect::<Vec<_>>(),
                value,
                &fs,
                &mut out,
            );
            assert!(!fs.calls.borrow().is_empty(), "{value:?} refused");
        }
    }

    #[test]
    fn vdf_reads_escapes_comments_and_both_library_forms() {
        let text = "// a comment\n\"LibraryFolders\"\n{\n\t\"contentstatsid\" \"1\"\n\t\"1\"\t\"D:\\\\Steam Library\"\n\t\"2\" { \"path\" \"E:\\\\Games\" \"apps\" { \"7\" \"1\" } }\n\t\"x\" \"y\" [$WIN32]\n}\n";
        let vdf = vdf_parse(text).unwrap();
        let folders = vdf.get("libraryfolders").unwrap();
        assert_eq!(
            folders.get("1").and_then(Vdf::str),
            Some("D:\\Steam Library")
        );
        assert_eq!(
            folders
                .get("2")
                .and_then(|f| f.get("path"))
                .and_then(Vdf::str),
            Some("E:\\Games")
        );
        let mut written = String::new();
        vdf_write(vdf.items(), 0, &mut written);
        assert_eq!(vdf_parse(&written).unwrap(), vdf);
        for bad in [
            "\"a\" {",
            "}",
            "{",
            "\"a\"",
            "\"a",
            "/x",
            &"\"k\" {".repeat(40),
        ] {
            assert!(vdf_parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn marks_and_names() {
        let env = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect()
        };
        assert_eq!(
            environ_mark(&env(&[("SteamAppId", "0"), ("SteamGameId", "4242420")])),
            Some(Mark::Environment {
                variable: "SteamGameId",
                app_id: 4_242_420
            })
        );
        assert_eq!(environ_mark(&env(&[("SteamAppId", "x")])), None);
        let argv =
            |args: &[&str]| -> Vec<String> { args.iter().map(|a| (*a).to_owned()).collect() };
        assert_eq!(
            reaper_mark(&argv(&[
                "reaper",
                "SteamLaunch",
                "AppId=7",
                "--",
                "AppId=9"
            ])),
            Some(Mark::ReaperLine { app_id: 7 })
        );
        assert_eq!(reaper_mark(&argv(&["game", "AppId=7"])), None);
        assert_eq!(
            exe_name(&argv(&["Z:\\Games\\Example\\Game.EXE"])).as_deref(),
            Some("game.exe")
        );
        assert_eq!(
            stat_start_ticks("7 (a) b) c) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 99 x"),
            Some(99)
        );
        assert_eq!(
            ignore_entry("Pressure-Vessel-Wrap"),
            Some("pressure-vessel-*")
        );
        assert_eq!(ignore_entry("examplequest.x86_64"), None);
        assert_eq!(
            fixture_cmdline(&argv(&[
                "/home/u/Steam/reaper",
                "SteamLaunch",
                "AppId=7",
                "-token=abc",
                "--",
                "C:\\x\\Game.exe"
            ])),
            b"reaper\0SteamLaunch\0AppId=7\0--\0Game.exe\0".to_vec()
        );
    }
}
