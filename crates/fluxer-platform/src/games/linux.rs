//! The Linux back end (Game activity spec §6.2, §6.5, §7, §8, §12): one look at a `/proc`
//! listing per scan, the same on Wayland and X11.
//!
//! [`LinuxGames`] keeps a table of the processes it has seen, keyed by process id and the
//! process folder's inode number (which `readdir` gives without opening anything; a process id
//! reused by a new process has a new folder, so a new inode). A **new** entry has its
//! `status`, `comm`, `stat` and `cmdline` read once, and, when it is the user's own and not on
//! the ignore list, its `environ` (at most 64 KiB); a known one is not read again. While
//! nothing starts, a scan is one directory listing and no file is read.
//!
//! A Steam game is a group of the user's processes whose environment names the same non-zero
//! app id ([`proc::environ::steam_app_id`]), or, where no environment names it, Steam's
//! launch wrapper (`reaper SteamLaunch AppId=<id> -- …`); ignored programs are left out of the
//! group. It is named from its manifest ([`steam::manifest`]) in the library folders of the
//! Steam roots given, the name cached per app id until the manifest's modification time
//! changes; an app id without a manifest (a non-Steam shortcut) is not a game. Added games
//! match by the executable's file name (the command line's first argument, either separator)
//! or by `comm`.
//!
//! **The hard rule (spec §12).** Only `readdir` of the process folder and reads of `status`,
//! `comm`, `stat`, `cmdline` and `environ` of a process; no other file of a process (not its
//! memory, its mappings, its descriptors or its executable link), no signal, no debugger
//! call. Every path is the root given joined with a process id (a number) and one of those
//! names, or a Steam file under a root or a library folder its list names.
//! Nothing here logs a name, a path, a process id or an app id: only counts.
//!
//! [`proc::environ::steam_app_id`]: super::proc::environ::steam_app_id
//! [`steam::manifest`]: super::steam::manifest

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::DirEntryExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::proc::{cmdline, environ, starttime};
use super::steam::libraries::{self, LIST_FILE, Library};
use super::steam::manifest;
use super::{
    AddedExe, Candidate, GameDetector, GameKey, GamesCapabilities, GamesError, MAX_PROCESSES,
    SeenGame, Source, Unavailable, ignore,
};

/// At most this many bytes of a process's `status`, `stat` or `comm` are read.
const SMALL_LIMIT: usize = 4096;

/// At most this many bytes of one of Steam's files are read.
pub const MAX_STEAM_FILE: usize = 1024 * 1024;

/// The variables that say the client itself runs in a sandbox (spec §6.5): it would see the
/// sandbox's processes, not the host's.
pub const SANDBOX_VARIABLES: [&str; 2] = ["FLATPAK_ID", "SNAP"];

/// How the back end reaches the files it reads. [`SystemFiles`] in the client; the tests
/// count and alter what it sees.
pub trait Files: Send {
    /// The entries of the folder `dir`: names and inode numbers, as `readdir` gives them.
    ///
    /// # Errors
    ///
    /// When the folder cannot be listed.
    fn list(&self, dir: &Path) -> io::Result<Vec<(OsString, u64)>>;

    /// At most `limit` bytes of the file `path`.
    ///
    /// # Errors
    ///
    /// When it cannot be read.
    fn read(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>>;

    /// The modification time of the file `path`, if it has one.
    fn modified(&self, path: &Path) -> Option<SystemTime>;
}

/// The system's files.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemFiles;

impl Files for SystemFiles {
    fn list(&self, dir: &Path) -> io::Result<Vec<(OsString, u64)>> {
        Ok(fs::read_dir(dir)?
            .filter_map(Result::ok)
            .map(|entry| (entry.file_name(), entry.ino()))
            .collect())
    }

    fn read(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(u64::try_from(limit).unwrap_or(u64::MAX))
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn modified(&self, path: &Path) -> Option<SystemTime> {
        fs::metadata(path).ok()?.modified().ok()
    }
}

/// The Steam roots under `home` where Steam keeps its folder on Linux
/// ([`libraries::LINUX_ROOTS`]: the usual one, its `.steam` links, Flatpak and Snap).
#[must_use]
pub fn steam_roots(home: &Path) -> Vec<PathBuf> {
    libraries::LINUX_ROOTS
        .iter()
        .map(|relative| home.join(relative))
        .collect()
}

/// Counts of the last scan. Its `Debug` prints numbers only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanStats {
    /// Process folders listed.
    pub listed: usize,
    /// Process folders looked at (at most [`MAX_PROCESSES`]).
    pub looked_at: usize,
    /// Beyond the bound, not looked at.
    pub beyond: usize,
    /// Entries new since the last scan (their files read this scan).
    pub new: usize,
    /// Entries of another user.
    pub other_user: usize,
    /// Entries gone or unreadable when read.
    pub vanished: usize,
    /// Own entries whose environment could not be read.
    pub env_unreadable: usize,
}

/// How a process is tied to a Steam app.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// Its environment names the app.
    Environment(u32),
    /// It is Steam's launch wrapper for the app.
    Reaper(u32),
}

/// What was read about one of the user's processes, once.
struct Facts {
    /// `comm`, lower-cased.
    comm: String,
    /// The executable's file name from the command line, lower-cased.
    exe: Option<String>,
    start_ticks: Option<u64>,
    mark: Option<Mark>,
    ignored: bool,
}

impl Facts {
    fn matches(&self, exe: &str) -> bool {
        self.exe.as_deref() == Some(exe) || (!self.comm.is_empty() && self.comm == exe)
    }
}

/// One entry of the table: the folder's inode and, for the user's own processes, the facts.
struct Entry {
    inode: u64,
    /// `None`: another user's, or gone when read.
    facts: Option<Facts>,
}

/// A manifest looked up for an app id.
struct CachedName {
    /// The manifest's path and modification time when it was read; `None` when none was found.
    manifest: Option<(PathBuf, Option<SystemTime>)>,
    name: Option<String>,
}

/// The Linux game detector. Its `Debug` prints counts only.
pub struct LinuxGames {
    proc_root: PathBuf,
    steam_roots: Vec<PathBuf>,
    uid: u32,
    files: Box<dyn Files>,
    /// The boot time, read from `<proc_root>/stat` once (`None` until then).
    boot_time: Option<Option<u64>>,
    table: HashMap<u32, Entry>,
    names: HashMap<u32, CachedName>,
    added: Vec<AddedExe>,
    stats: ScanStats,
}

impl fmt::Debug for LinuxGames {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinuxGames")
            .field("roots", &self.steam_roots.len())
            .field("entries", &self.table.len())
            .field("names", &self.names.len())
            .field("added", &self.added.len())
            .finish_non_exhaustive()
    }
}

impl LinuxGames {
    /// A detector over the process folder `proc_root` (`/proc` in the client, a fixture tree in
    /// the tests) and the Steam roots `steam_roots` ([`steam_roots`]), for the processes of the
    /// user `uid`. Nothing is read until the first scan.
    #[must_use]
    pub fn new(proc_root: impl Into<PathBuf>, steam_roots: Vec<PathBuf>, uid: u32) -> Self {
        Self::with_files(proc_root, steam_roots, uid, Box::new(SystemFiles))
    }

    /// [`LinuxGames::new`], reading through `files`.
    #[must_use]
    pub fn with_files(
        proc_root: impl Into<PathBuf>,
        steam_roots: Vec<PathBuf>,
        uid: u32,
        files: Box<dyn Files>,
    ) -> Self {
        Self {
            proc_root: proc_root.into(),
            steam_roots,
            uid,
            files,
            boot_time: None,
            table: HashMap::new(),
            names: HashMap::new(),
            added: Vec::new(),
            stats: ScanStats::default(),
        }
    }

    /// The counts of the last scan.
    #[must_use]
    pub fn stats(&self) -> ScanStats {
        self.stats
    }

    /// Brings the table up to date with one listing of the process folder.
    fn refresh(&mut self) -> Result<(), GamesError> {
        let mut pids: Vec<(u32, u64)> = self
            .files
            .list(&self.proc_root)?
            .into_iter()
            .filter_map(|(name, inode)| Some((process_id(&name)?, inode)))
            .collect();
        pids.sort_unstable();
        let mut stats = ScanStats {
            listed: pids.len(),
            beyond: pids.len().saturating_sub(MAX_PROCESSES),
            ..ScanStats::default()
        };
        pids.truncate(MAX_PROCESSES);
        stats.looked_at = pids.len();

        let mut previous = std::mem::take(&mut self.table);
        let mut table = HashMap::with_capacity(pids.len());
        for (pid, inode) in pids {
            let entry = match previous.remove(&pid) {
                Some(entry) if entry.inode == inode => entry,
                _ => {
                    stats.new += 1;
                    Entry {
                        inode,
                        facts: self.read_facts(pid, &mut stats),
                    }
                }
            };
            table.insert(pid, entry);
        }
        self.table = table;
        self.stats = stats;
        tracing::trace!(
            listed = stats.listed,
            new = stats.new,
            beyond = stats.beyond,
            other_user = stats.other_user,
            vanished = stats.vanished,
            "games: process table refreshed"
        );
        Ok(())
    }

    /// Reads a new entry's files: `None` when it is another user's or gone.
    fn read_facts(&mut self, pid: u32, stats: &mut ScanStats) -> Option<Facts> {
        let dir = self.proc_root.join(pid.to_string());
        let read_text = |name: &str| {
            self.files
                .read(&dir.join(name), SMALL_LIMIT)
                .ok()
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        };
        let Some(uid) = read_text("status").as_deref().and_then(status_uid) else {
            stats.vanished += 1;
            return None;
        };
        if uid != self.uid {
            stats.other_user += 1;
            return None;
        }
        let comm = read_text("comm")
            .map(|comm| comm.trim().to_lowercase())
            .unwrap_or_default();
        let start_ticks = read_text("stat").and_then(|stat| starttime::start_ticks(&stat));
        let argv = self
            .files
            .read(&dir.join("cmdline"), cmdline::LIMIT)
            .unwrap_or_default();
        let exe = cmdline::exe_name(&argv);
        let ignored = ignore::is_ignored(&comm) || exe.as_deref().is_some_and(ignore::is_ignored);
        // An ignored program never counts as a game's process, so its environment is not read;
        // the launch wrapper is named by its command line.
        let from_environ = if ignored {
            None
        } else {
            match self.files.read(&dir.join("environ"), environ::LIMIT) {
                Ok(bytes) => environ::steam_app_id(&bytes),
                Err(_) => {
                    stats.env_unreadable += 1;
                    None
                }
            }
        };
        let mark = from_environ
            .map(Mark::Environment)
            .or_else(|| cmdline::reaper_app_id(&argv).map(Mark::Reaper));
        if self.boot_time.is_none() {
            self.boot_time = Some(
                self.files
                    .read(&self.proc_root.join("stat"), environ::LIMIT)
                    .ok()
                    .and_then(|bytes| starttime::boot_time(&String::from_utf8_lossy(&bytes))),
            );
        }
        Some(Facts {
            comm,
            exe,
            start_ticks,
            mark,
            ignored,
        })
    }

    /// When the process that started `ticks` after boot started.
    fn started(&self, ticks: Option<u64>) -> Option<SystemTime> {
        starttime::started(self.boot_time.flatten()?, ticks?)
    }

    /// The user's processes that have been read.
    fn own(&self) -> impl Iterator<Item = (u32, &Facts)> {
        self.table
            .iter()
            .filter_map(|(&pid, entry)| Some((pid, entry.facts.as_ref()?)))
    }

    /// The games the table shows.
    fn games(&mut self) -> Vec<SeenGame> {
        // Per app id: the processes its environment names, and its launch wrappers.
        let mut by_app: BTreeMap<u32, (Vec<u32>, Vec<u32>)> = BTreeMap::new();
        for (pid, facts) in self.own() {
            match facts.mark {
                Some(Mark::Environment(app_id)) if !facts.ignored => {
                    by_app.entry(app_id).or_default().0.push(pid);
                }
                Some(Mark::Reaper(app_id)) => by_app.entry(app_id).or_default().1.push(pid),
                _ => {}
            }
        }
        let new = self.stats.new > 0;
        self.names.retain(|app_id, _| by_app.contains_key(app_id));
        let mut games = Vec::new();
        let mut taken = HashSet::new();
        for (app_id, (environment, reaper)) in by_app {
            let mut pids = if environment.is_empty() {
                reaper
            } else {
                environment
            };
            let Some(name) = self.name_of(app_id, new) else {
                continue;
            };
            pids.sort_unstable();
            taken.extend(pids.iter().copied());
            games.push(SeenGame {
                key: GameKey::Steam(app_id),
                name,
                source: Source::Steam,
                started: self.earliest(&pids),
                pids,
            });
        }
        for added in &self.added {
            let mut pids: Vec<u32> = self
                .own()
                .filter(|(pid, facts)| {
                    !facts.ignored && !taken.contains(pid) && facts.matches(&added.exe)
                })
                .map(|(pid, _)| pid)
                .collect();
            if pids.is_empty() {
                continue;
            }
            pids.sort_unstable();
            taken.extend(pids.iter().copied());
            games.push(SeenGame {
                key: GameKey::Exe(added.exe.clone()),
                name: added.name.clone(),
                source: Source::Added,
                started: self.earliest(&pids),
                pids,
            });
        }
        tracing::trace!(games = games.len(), "games: scan done");
        games
    }

    /// The earliest start of the processes `pids`.
    fn earliest(&self, pids: &[u32]) -> Option<SystemTime> {
        pids.iter()
            .filter_map(|pid| self.table.get(pid)?.facts.as_ref())
            .filter_map(|facts| self.started(facts.start_ticks))
            .min()
    }

    /// The display name of `app_id`: from the cache while its manifest is unchanged; an app
    /// without a manifest is looked up again only in a scan that saw a new process.
    fn name_of(&mut self, app_id: u32, new_processes: bool) -> Option<String> {
        if let Some(cached) = self.names.get(&app_id) {
            match &cached.manifest {
                Some((path, modified)) => {
                    let now = self.files.modified(path);
                    if now.is_some() && now == *modified {
                        return cached.name.clone();
                    }
                }
                None if !new_processes => return None,
                None => {}
            }
        }
        let files = &*self.files;
        let read_file = |path: &Path| {
            files
                .read(path, MAX_STEAM_FILE)
                .ok()
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        };
        let folders = library_folders(&self.steam_roots, &read_file);
        let found = manifest::read(app_id, &folders, &read_file);
        let cached = match found {
            Some(found) => {
                let path = found
                    .folder
                    .join("steamapps")
                    .join(manifest::file_name(app_id));
                let modified = files.modified(&path);
                CachedName {
                    manifest: Some((path, modified)),
                    name: Some(found.name),
                }
            }
            None => CachedName {
                manifest: None,
                name: None,
            },
        };
        let name = cached.name.clone();
        self.names.insert(app_id, cached);
        name
    }
}

impl GameDetector for LinuxGames {
    fn scan(&mut self) -> Result<Vec<SeenGame>, GamesError> {
        self.refresh()?;
        Ok(self.games())
    }

    fn candidates(&mut self) -> Result<Vec<Candidate>, GamesError> {
        self.refresh()?;
        let taken: HashSet<u32> = self
            .games()
            .into_iter()
            .flat_map(|game| game.pids)
            .collect();
        let mut programs: Vec<(Option<u64>, u32, String)> = self
            .own()
            .filter(|(pid, facts)| !facts.ignored && !taken.contains(pid))
            .filter_map(|(pid, facts)| Some((facts.start_ticks, pid, facts.exe.clone()?)))
            .collect();
        // Newest first.
        programs.sort_unstable_by(|a, b| b.cmp(a));
        let mut seen = HashSet::new();
        let candidates: Vec<Candidate> = programs
            .into_iter()
            .filter(|(_, _, exe)| seen.insert(exe.clone()))
            .map(|(ticks, _, exe)| Candidate {
                exe,
                started: self.started(ticks),
            })
            .collect();
        tracing::trace!(candidates = candidates.len(), "games: candidates listed");
        Ok(candidates)
    }

    fn set_added(&mut self, added: &[AddedExe]) {
        let mut list: Vec<AddedExe> = Vec::with_capacity(added.len());
        for game in added {
            let Some(exe) = cmdline::file_name(&game.exe) else {
                continue;
            };
            if !list.iter().any(|known| known.exe == exe) {
                list.push(AddedExe {
                    exe,
                    name: game.name.clone(),
                });
            }
        }
        self.added = list;
    }

    fn capabilities(&self) -> GamesCapabilities {
        GamesCapabilities {
            backend: "linux",
            needs_polling: true,
        }
    }
}

/// A process folder's name as a process id.
fn process_id(name: &OsString) -> Option<u32> {
    let name = name.to_str()?;
    if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    name.parse().ok()
}

/// The real user id of a `status` file's `Uid:` line.
fn status_uid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The home folder a Steam root of [`steam_roots`] sits in, to resolve `~` in its list.
fn home_of(root: &Path) -> Option<&Path> {
    libraries::LINUX_ROOTS.iter().find_map(|relative| {
        let mut home = root;
        for _ in Path::new(relative).components() {
            home = home.parent()?;
        }
        (home.join(relative) == root).then_some(home)
    })
}

/// The library folders of every root whose list can be read, without repeats; a root whose
/// list names a folder already known (a link to a root already read) is skipped, as
/// [`libraries::linux_folders`] does.
fn library_folders(roots: &[PathBuf], read_file: &dyn Fn(&Path) -> Option<String>) -> Vec<Library> {
    let mut known: Vec<Library> = Vec::new();
    for root in roots {
        if read_file(&root.join(LIST_FILE)).is_none() {
            continue;
        }
        let found = match home_of(root) {
            Some(home) => libraries::folders_in_home(root, home, read_file),
            None => libraries::folders(root, read_file),
        };
        let is_link = found.iter().any(|library| {
            !libraries::same_path(&library.path, root)
                && known
                    .iter()
                    .any(|seen| libraries::same_path(&seen.path, &library.path))
        });
        if is_link {
            continue;
        }
        for library in found {
            if !known
                .iter()
                .any(|seen| libraries::same_path(&seen.path, &library.path))
            {
                known.push(library);
            }
        }
    }
    known
}

/// Whether the environment `env` says the client runs in a Flatpak or Snap sandbox.
#[must_use]
pub fn sandboxed(env: &dyn Fn(&str) -> Option<OsString>) -> bool {
    SANDBOX_VARIABLES
        .iter()
        .any(|name| env(name).is_some_and(|value| !value.is_empty()))
}

/// The back end over `proc_root`, in the order of spec §6.5 after the forbid switch and
/// `--no-games` (which [`super::system_games`] checks first): a sandboxed client
/// ([`SANDBOX_VARIABLES`] in `env`) → [`Unavailable::Sandboxed`], before anything is read;
/// no own user in `<proc_root>/self/status`, or no process folder in `proc_root` →
/// [`Unavailable::NoProc`]; else [`LinuxGames`] over the Steam roots under `home`.
///
/// # Errors
///
/// Why there is none.
pub fn open_at(
    env: &dyn Fn(&str) -> Option<OsString>,
    proc_root: &Path,
    home: Option<&Path>,
) -> Result<LinuxGames, Unavailable> {
    open_at_with(env, proc_root, home, Box::new(SystemFiles))
}

/// [`open_at`], every check and every later read made through `files` (streaming privacy's
/// detector passes the system's files restricted to the names of processes,
/// `streamer::NamesOnly`).
///
/// # Errors
///
/// Why there is none.
pub fn open_at_with(
    env: &dyn Fn(&str) -> Option<OsString>,
    proc_root: &Path,
    home: Option<&Path>,
    files: Box<dyn Files>,
) -> Result<LinuxGames, Unavailable> {
    if sandboxed(env) {
        return Err(Unavailable::Sandboxed);
    }
    let uid = files
        .read(&proc_root.join("self").join("status"), SMALL_LIMIT)
        .ok()
        .and_then(|bytes| status_uid(&String::from_utf8_lossy(&bytes)))
        .ok_or(Unavailable::NoProc)?;
    let listing = files.list(proc_root).map_err(|_| Unavailable::NoProc)?;
    if !listing.iter().any(|(name, _)| process_id(name).is_some()) {
        return Err(Unavailable::NoProc);
    }
    let roots = home.map(steam_roots).unwrap_or_default();
    Ok(LinuxGames::with_files(proc_root, roots, uid, files))
}

/// The back end of this system: [`open_at`] over `/proc`, the process's environment and the
/// user's home folder.
///
/// # Errors
///
/// Why there is none.
pub fn open_system() -> Result<LinuxGames, Unavailable> {
    let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
    open_at(
        &|name| std::env::var_os(name),
        Path::new("/proc"),
        home.as_deref(),
    )
}
