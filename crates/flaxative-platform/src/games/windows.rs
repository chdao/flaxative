//! The Windows back end (game activity spec §6.1, §12): which Steam game runs, from Steam's
//! values in the user's own registry hive, with the process tree under `steam.exe` as the
//! fallback when those values are not there; and the user's added games by executable file
//! name.
//!
//! The logic is the pure function [`detect`] over [`WindowsFacts`], tested on every OS over
//! `fixtures/games/windows/` (`tests/games_windows_logic.rs`). On Windows, [`WindowsGames`]
//! fills the facts with thin readers:
//!
//! - `HKCU\Software\Valve\Steam`: `SteamPath`, `RunningAppID` and `Apps\<id>\Running` of the
//!   apps Steam's library list names ([`steam_registry`], through the `Registry` trait),
//!   watched with `RegNotifyChangeKeyValue` on an event that [`GameDetector::scan`] checks
//!   without waiting. While the values answer, the event is not signalled and no game is
//!   added, a scan returns the last result and takes no snapshot.
//! - `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)`: process ids, parent ids and executable
//!   file names, with no process handle.
//! - One function, `image_path(pid)`, opens a process, with [`IMAGE_PATH_ACCESS`]
//!   (`PROCESS_QUERY_LIMITED_INFORMATION`) and nothing more, only for processes under
//!   `steam.exe` that own a visible top-level window, only in the ancestry fallback (the
//!   registry values absent); its answer, a refusal included, is kept per process.
//!
//! **The hard rule (spec §12).** No other access right, no module or heap snapshot, no hook,
//! nothing read from HKLM or another user's hive. Nothing here logs a game, a path, a process
//! id or an app id, and the `Debug` of every type prints kinds and counts only.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::Path;

use super::ignore::is_ignored;
use super::proc::cmdline::file_name;
use super::steam::libraries::{self, Library};
use super::steam::manifest;
use super::{AddedExe, Candidate, GameKey, MAX_PROCESSES, SeenGame, Source};
use crate::desktop_entry::registry::Registry;

/// The one access right a games module opens a process with: `PROCESS_QUERY_LIMITED_INFORMATION`
/// (Microsoft Learn, "Process Security and Access Rights": the right that is not denied for
/// protected processes, enough for `QueryFullProcessImageNameW`). On Windows the back end's
/// constant is checked against it when compiling.
pub const IMAGE_PATH_ACCESS: u32 = 0x1000;

/// Steam's key under `HKEY_CURRENT_USER` (spec §6.1; its values are undocumented).
pub const STEAM_KEY: &str = r"Software\Valve\Steam";

/// Steam's client, whose descendants the ancestry fallback looks at.
pub const STEAM_EXE: &str = "steam.exe";

/// At most this many `Apps\<id>\Running` values are read per look.
pub const MAX_APPS: usize = 1024;

/// Steam's values in the user's hive (spec §6.1). A member is `None` or empty when the value
/// is absent. Its `Debug` prints whether they answer, never an id or a path.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SteamRegistry {
    /// `SteamPath`: Steam's folder.
    pub steam_path: Option<String>,
    /// `RunningAppID`: the app Steam runs now, 0 for none.
    pub running_app_id: Option<u32>,
    /// `Apps\<id>\Running` (0 or 1) of the apps where the value is present.
    pub apps_running: BTreeMap<u32, u32>,
}

impl fmt::Debug for SteamRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SteamRegistry")
            .field("steam_path", &self.steam_path.is_some())
            .field("answers", &self.answers())
            .field("running", &self.running_app().is_some())
            .finish_non_exhaustive()
    }
}

impl SteamRegistry {
    /// Whether Steam's values are there to answer which app runs (else the ancestry
    /// fallback is used).
    #[must_use]
    pub fn answers(&self) -> bool {
        self.running_app_id.is_some() || !self.apps_running.is_empty()
    }

    /// The app Steam runs: `RunningAppID` when not 0, else the first app whose `Running` is
    /// not 0.
    #[must_use]
    pub fn running_app(&self) -> Option<u32> {
        self.running_app_id.filter(|&id| id != 0).or_else(|| {
            self.apps_running
                .iter()
                .find(|&(&id, &running)| id != 0 && running != 0)
                .map(|(&id, _)| id)
        })
    }
}

/// Steam's values from `registry` (`HKEY_CURRENT_USER`): `SteamPath`, `RunningAppID`, and
/// `Apps\<id>\Running` of the running app and of the apps the library list (read through
/// `read_file`) names, at most [`MAX_APPS`]. A value of another type counts as absent.
pub fn steam_registry(
    registry: &dyn Registry,
    read_file: &dyn Fn(&Path) -> Option<String>,
) -> SteamRegistry {
    let steam_path = registry
        .get_string(STEAM_KEY, "SteamPath")
        .ok()
        .flatten()
        .filter(|path| !path.trim().is_empty());
    let running_app_id = registry.get_dword(STEAM_KEY, "RunningAppID").ok().flatten();
    let mut ids: Vec<u32> = running_app_id.into_iter().filter(|&id| id != 0).collect();
    if let Some(path) = &steam_path {
        for library in libraries::folders(Path::new(path), read_file) {
            ids.extend(library.apps);
        }
    }
    let mut seen = HashSet::new();
    ids.retain(|&id| seen.insert(id));
    let mut apps_running = BTreeMap::new();
    for id in ids.into_iter().take(MAX_APPS) {
        let key = format!(r"{STEAM_KEY}\Apps\{id}");
        if let Some(running) = registry.get_dword(&key, "Running").ok().flatten() {
            apps_running.insert(id, running);
        }
    }
    SteamRegistry {
        steam_path,
        running_app_id,
        apps_running,
    }
}

/// What one look at Windows gives (spec §6.1), and Steam's files through `read_file`. Its
/// `Debug` prints counts only.
pub struct WindowsFacts<'a> {
    pub registry: SteamRegistry,
    /// The process snapshot: `(process id, parent id, executable file name)`.
    pub processes: Vec<(u32, u32, String)>,
    /// The user's added games.
    pub added: Vec<AddedExe>,
    /// Full image paths of processes, where the back end asked (the ancestry fallback only).
    pub image_paths: BTreeMap<u32, String>,
    /// Steam's files (`libraryfolders.vdf`, `appmanifest_<id>.acf`), by path.
    pub read_file: &'a dyn Fn(&Path) -> Option<String>,
}

impl fmt::Debug for WindowsFacts<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WindowsFacts")
            .field("registry", &self.registry)
            .field("processes", &self.processes.len())
            .field("added", &self.added.len())
            .field("image_paths", &self.image_paths.len())
            .finish_non_exhaustive()
    }
}

/// The games running, in the order of spec §6.1: the app Steam's registry values say runs
/// (named from its manifest; its processes are those under `steam.exe` not on the ignore
/// list); when the values are absent, the processes under `steam.exe` grouped by the app whose
/// `steamapps/common/<installdir>` holds their image path; then the added games, by
/// executable file name, among the processes no Steam game claimed. A Steam app without a
/// manifest name is not shown. Steam games first, then added games, each in a stable order.
#[must_use]
pub fn detect(facts: &WindowsFacts<'_>) -> Vec<SeenGame> {
    let processes = &facts.processes[..facts.processes.len().min(MAX_PROCESSES)];
    let read_file = facts.read_file;
    let folders = facts
        .registry
        .steam_path
        .as_deref()
        .map(|path| libraries::folders(Path::new(path), read_file))
        .unwrap_or_default();
    let under = ancestry_pids(processes);
    let mut games = Vec::new();
    if let Some(app_id) = facts.registry.running_app() {
        if let Some(name) = manifest::name(app_id, &folders, read_file) {
            games.push(steam_game(app_id, name, under));
        }
    } else if !facts.registry.answers() {
        let mut groups: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        let mut by_dir: HashMap<String, Option<u32>> = HashMap::new();
        for pid in under {
            let Some(path) = facts.image_paths.get(&pid) else {
                continue;
            };
            let Some((library, install_dir)) = install_dir_of(path, &folders) else {
                continue;
            };
            let app = *by_dir
                .entry(format!("{library}\u{0}{install_dir}"))
                .or_insert_with(|| app_by_install_dir(&folders[library], &install_dir, read_file));
            if let Some(app_id) = app {
                groups.entry(app_id).or_default().push(pid);
            }
        }
        for (app_id, pids) in groups {
            if let Some(name) = manifest::name(app_id, &folders, read_file) {
                games.push(steam_game(app_id, name, pids));
            }
        }
    }
    let claimed: HashSet<u32> = games
        .iter()
        .flat_map(|game| game.pids.iter().copied())
        .collect();
    let mut added_keys = HashSet::new();
    for added in &facts.added {
        let Some(exe) = file_name(&added.exe) else {
            continue;
        };
        if is_ignored(&exe) || added.name.trim().is_empty() {
            continue;
        }
        let Some(key) = GameKey::exe(&exe) else {
            continue;
        };
        if !added_keys.insert(key.clone()) {
            continue;
        }
        let pids: Vec<u32> = processes
            .iter()
            .filter(|(pid, _, name)| {
                !claimed.contains(pid) && file_name(name).as_deref() == Some(exe.as_str())
            })
            .map(|(pid, _, _)| *pid)
            .collect();
        if pids.is_empty() {
            continue;
        }
        games.push(SeenGame {
            key,
            name: added.name.clone(),
            source: Source::Added,
            pids,
            started: None,
        });
    }
    games
}

fn steam_game(app_id: u32, name: String, pids: Vec<u32>) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(app_id),
        name,
        source: Source::Steam,
        pids,
        // Windows gives a start time only through a process handle: the first scan that saw
        // the game counts (spec §6.0).
        started: None,
    }
}

/// A Windows path compared without case, with `/` separators and no trailing one.
fn normalized(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// The library (an index into `folders`) and the lower-cased install folder of an image path
/// `<library>/steamapps/common/<installdir>/…`.
fn install_dir_of(image_path: &str, folders: &[Library]) -> Option<(usize, String)> {
    let image = normalized(image_path);
    folders.iter().enumerate().find_map(|(index, library)| {
        let prefix = format!(
            "{}/steamapps/common/",
            normalized(&library.path.to_string_lossy())
        );
        let rest = image.strip_prefix(&prefix)?;
        let (dir, file) = rest.split_once('/')?;
        (!dir.is_empty() && !file.is_empty()).then(|| (index, dir.to_owned()))
    })
}

/// The app of `library`'s list whose manifest's `installdir` is `install_dir` (lower-cased).
fn app_by_install_dir(
    library: &Library,
    install_dir: &str,
    read_file: &dyn Fn(&Path) -> Option<String>,
) -> Option<u32> {
    library.apps.iter().take(MAX_APPS).copied().find(|&app_id| {
        manifest::read(app_id, std::slice::from_ref(library), read_file)
            .and_then(|manifest| manifest.install_dir)
            .is_some_and(|dir| dir.to_lowercase() == install_dir)
    })
}

/// The processes whose parent chain reaches `steam.exe` and that are not on the ignore
/// list, in the table's order. The walk is bounded: cycles, self-parents and missing parents
/// end it (as [`super::ancestry::descends_from`], over one map for the whole table).
#[must_use]
pub fn ancestry_pids(processes: &[(u32, u32, String)]) -> Vec<u32> {
    let processes = &processes[..processes.len().min(MAX_PROCESSES)];
    let parents: HashMap<u32, (u32, &str)> = processes
        .iter()
        .map(|(pid, ppid, exe)| (*pid, (*ppid, exe.as_str())))
        .collect();
    let mut steam_descendants: HashMap<u32, bool> = HashMap::new();
    processes
        .iter()
        .filter(|(_, _, exe)| !is_ignored(exe))
        .filter(|(pid, ppid, _)| {
            let mut seen = HashSet::from([*pid]);
            let mut chain = Vec::new();
            let mut current = *ppid;
            let mut found = false;
            for _ in 0..super::ancestry::MAX_DEPTH {
                if let Some(&known) = steam_descendants.get(&current) {
                    found = known;
                    break;
                }
                if !seen.insert(current) {
                    break;
                }
                let Some(&(parent, exe)) = parents.get(&current) else {
                    break;
                };
                if exe.eq_ignore_ascii_case(STEAM_EXE) {
                    found = true;
                    break;
                }
                chain.push(current);
                current = parent;
            }
            // What the walk learned about the parents it passed holds for them too, so a
            // deep tree is walked once.
            for pid in chain {
                steam_descendants.insert(pid, found);
            }
            found
        })
        .map(|(pid, _, _)| *pid)
        .collect()
}

/// Whether the runtime must scan on its timer (every 5 s, 10 s while a game runs; spec §13): unless Steam's values answer,
/// their key is watched and no game is added.
#[must_use]
pub fn needs_polling(registry: &SteamRegistry, watching: bool, added: &[AddedExe]) -> bool {
    !watching || !registry.answers() || !added.is_empty()
}

/// "Add a game"'s list (spec §7): the processes that own a visible top-level window
/// (`window_pids`), not on the ignore list and not in a detected game, one per executable
/// file name, the newest first (the snapshot's order reversed: Windows lists processes
/// roughly oldest first; unverified). Windows tells no start time without a handle.
#[must_use]
pub fn candidates(
    processes: &[(u32, u32, String)],
    window_pids: &HashSet<u32>,
    detected: &[SeenGame],
) -> Vec<Candidate> {
    let processes = &processes[..processes.len().min(MAX_PROCESSES)];
    let claimed: HashSet<u32> = detected
        .iter()
        .flat_map(|game| game.pids.iter().copied())
        .collect();
    let mut seen = HashSet::new();
    processes
        .iter()
        .rev()
        .filter(|(pid, _, _)| window_pids.contains(pid) && !claimed.contains(pid))
        .filter_map(|(_, _, exe)| file_name(exe))
        .filter(|exe| !is_ignored(exe) && seen.insert(exe.clone()))
        .map(|exe| Candidate { exe, started: None })
        .collect()
}

#[cfg(windows)]
pub use system::{WindowsGames, open};

#[cfg(windows)]
mod system {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, HashMap, HashSet};
    use std::fmt;
    use std::fs;
    use std::io::{self, Read};
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;

    use ::windows::Win32::Foundation::{
        CloseHandle, ERROR_SUCCESS, HANDLE, HWND, LPARAM, WAIT_OBJECT_0,
    };
    use ::windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use ::windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
        REG_NOTIFY_THREAD_AGNOSTIC, RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW,
    };
    use ::windows::Win32::System::Threading::{
        CreateEventW, GetCurrentProcessId, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, WaitForSingleObject,
    };
    use ::windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible,
    };
    use ::windows::core::{BOOL, PCWSTR, PWSTR};

    use super::{
        IMAGE_PATH_ACCESS, STEAM_KEY, SteamRegistry, WindowsFacts, ancestry_pids, candidates,
        detect, needs_polling, steam_registry,
    };
    use crate::desktop_entry::registry::SystemRegistry;
    use crate::games::{
        AddedExe, Candidate, GameDetector, GamesCapabilities, GamesError, GamesOptions,
        MAX_PROCESSES, SeenGame, Unavailable,
    };

    /// The access right of [`image_path`], the only `OpenProcess` of the games modules.
    const ACCESS: PROCESS_ACCESS_RIGHTS = PROCESS_QUERY_LIMITED_INFORMATION;
    const _: () = assert!(ACCESS.0 == IMAGE_PATH_ACCESS);

    /// A Steam file larger than this is not read.
    const MAX_STEAM_FILE: u64 = 4 * 1024 * 1024;

    /// At most this many Steam files are kept read.
    const MAX_CACHED_FILES: usize = 4096;

    /// A kernel handle (a process, a snapshot, an event), closed when dropped.
    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            // SAFETY: the handle was opened for this value alone and is closed once, here.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// The full image path of `pid` (`QueryFullProcessImageNameW`), opened with [`ACCESS`]
    /// and nothing more; `None` when Windows refuses (a protected process, another user's).
    fn image_path(pid: u32) -> Option<String> {
        // SAFETY: plain values; the handle is owned by `OwnedHandle` from here on and closed
        // on every path.
        let process = OwnedHandle(unsafe { OpenProcess(ACCESS, false, pid) }.ok()?);
        let mut buffer = vec![0u16; 32_768];
        let mut len = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        // SAFETY: the handle is open with `ACCESS`; `buffer` holds `len` UTF-16 units and
        // outlives the call, which writes at most that many and the count written to `len`.
        unsafe {
            QueryFullProcessImageNameW(
                process.0,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &raw mut len,
            )
        }
        .ok()?;
        let len = usize::try_from(len).map_or(0, |len| len.min(buffer.len()));
        Some(String::from_utf16_lossy(&buffer[..len]))
    }

    /// Every process's id, parent id and executable file name (`TH32CS_SNAPPROCESS`: no
    /// module or heap snapshot, no process handle), at most [`MAX_PROCESSES`].
    fn snapshot() -> io::Result<Vec<(u32, u32, String)>> {
        // SAFETY: plain flags; the returned handle is owned by `OwnedHandle` from here on.
        let handle =
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(io::Error::other)?;
        let snapshot = OwnedHandle(handle);
        let mut entry = PROCESSENTRY32W {
            dwSize: u32::try_from(size_of::<PROCESSENTRY32W>()).unwrap_or(u32::MAX),
            ..PROCESSENTRY32W::default()
        };
        let mut processes = Vec::new();
        // SAFETY: `entry` is a valid, writable `PROCESSENTRY32W` whose `dwSize` is set, and
        // the snapshot handle is open for the whole loop.
        let mut more = unsafe { Process32FirstW(snapshot.0, &raw mut entry) }.is_ok();
        while more && processes.len() < MAX_PROCESSES {
            let name = &entry.szExeFile;
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            processes.push((
                entry.th32ProcessID,
                entry.th32ParentProcessID,
                String::from_utf16_lossy(&name[..len]),
            ));
            // SAFETY: as for `Process32FirstW`.
            more = unsafe { Process32NextW(snapshot.0, &raw mut entry) }.is_ok();
        }
        Ok(processes)
    }

    /// `EnumWindows`' callback: adds the process of a visible, unowned top-level window to
    /// the set `lparam` points to.
    unsafe extern "system" fn collect_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the address of the `HashSet` that `window_pids` lends for its
        // `EnumWindows` call, which calls back on this thread only and only during the call.
        let pids = unsafe { &mut *(lparam.0 as *mut HashSet<u32>) };
        // SAFETY: both accept any value as a window handle.
        let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        // SAFETY: as above; a window without an owner gives an error, not a handle.
        let owned = unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok();
        if visible && !owned {
            let mut pid = 0u32;
            // SAFETY: any value is accepted as a window handle; `pid` outlives the call.
            unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
            if pid != 0 {
                pids.insert(pid);
            }
        }
        BOOL::from(pids.len() < MAX_PROCESSES)
    }

    /// The processes, other than this one, that own a visible top-level window (window
    /// queries need no access right).
    fn window_pids() -> HashSet<u32> {
        let mut pids: HashSet<u32> = HashSet::new();
        let address = std::ptr::from_mut(&mut pids) as isize;
        // SAFETY: the callback reads `address` back as `&mut HashSet<u32>`; `pids` lives
        // across the call and nothing else touches it until the call returns.
        let _ = unsafe { EnumWindows(Some(collect_window), LPARAM(address)) };
        // SAFETY: no arguments.
        pids.remove(&unsafe { GetCurrentProcessId() });
        pids
    }

    /// A watch on Steam's key and its subkeys: its event is signalled when a value there
    /// changes or a subkey comes or goes.
    struct SteamWatch {
        key: HKEY,
        event: OwnedHandle,
    }

    // SAFETY: a registry key handle and an event handle are valid on every thread of the
    // process; the notification is thread-agnostic (`REG_NOTIFY_THREAD_AGNOSTIC`), so it
    // outlives the thread that asked for it. Both are closed once, on drop.
    unsafe impl Send for SteamWatch {}

    impl SteamWatch {
        /// `None` when Steam's key cannot be opened for notifications (no Steam): the
        /// runtime then polls.
        fn open() -> Option<Self> {
            // SAFETY: no security attributes and no name; the handle is owned by
            // `OwnedHandle` from here on.
            let event =
                OwnedHandle(unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.ok()?);
            let path: Vec<u16> = STEAM_KEY.encode_utf16().chain(std::iter::once(0)).collect();
            let mut key = HKEY::default();
            // SAFETY: `path` is a NUL-terminated UTF-16 buffer that outlives the call; `key`
            // is a local the call writes the opened key to.
            let status = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(path.as_ptr()),
                    None,
                    KEY_NOTIFY,
                    &raw mut key,
                )
            };
            if status != ERROR_SUCCESS {
                return None;
            }
            let watch = Self { key, event };
            watch.arm().then_some(watch)
        }

        /// Asks for the next change (a notification fires once). Returns at once.
        fn arm(&self) -> bool {
            // SAFETY: `self.key` is open with `KEY_NOTIFY` and `self.event` is an open event,
            // both until `self` drops; asynchronous, so the call does not wait.
            let status = unsafe {
                RegNotifyChangeKeyValue(
                    self.key,
                    true,
                    REG_NOTIFY_CHANGE_NAME
                        | REG_NOTIFY_CHANGE_LAST_SET
                        | REG_NOTIFY_THREAD_AGNOSTIC,
                    Some(self.event.0),
                    true,
                )
            };
            status == ERROR_SUCCESS
        }

        /// Whether a change came since the last look, without waiting; the next change is
        /// asked for first. `None` when it can no longer be asked for.
        fn changed(&self) -> Option<bool> {
            // SAFETY: `self.event` is an open event; a zero timeout does not wait.
            let signalled = unsafe { WaitForSingleObject(self.event.0, 0) } == WAIT_OBJECT_0;
            if signalled && !self.arm() {
                return None;
            }
            Some(signalled)
        }
    }

    impl Drop for SteamWatch {
        fn drop(&mut self) {
            // SAFETY: the key was opened by `SteamWatch::open` and is closed once, here.
            let _ = unsafe { RegCloseKey(self.key) };
        }
    }

    /// One Steam file as last read.
    struct CachedFile {
        modified: Option<SystemTime>,
        len: u64,
        text: Option<String>,
    }

    /// Steam's files, read again only when their size or modification time changes.
    #[derive(Default)]
    struct FileCache(RefCell<HashMap<PathBuf, CachedFile>>);

    impl FileCache {
        fn read(&self, path: &Path) -> Option<String> {
            let Some(meta) = fs::metadata(path).ok().filter(fs::Metadata::is_file) else {
                self.0.borrow_mut().remove(path);
                return None;
            };
            let (modified, len) = (meta.modified().ok(), meta.len());
            let cached = self
                .0
                .borrow()
                .get(path)
                .filter(|file| modified.is_some() && file.modified == modified && file.len == len)
                .map(|file| file.text.clone());
            if let Some(text) = cached {
                return text;
            }
            let text = (len <= MAX_STEAM_FILE)
                .then(|| read_bounded(path))
                .flatten();
            let mut files = self.0.borrow_mut();
            if files.len() >= MAX_CACHED_FILES {
                files.clear();
            }
            files.insert(
                path.to_path_buf(),
                CachedFile {
                    modified,
                    len,
                    text: text.clone(),
                },
            );
            text
        }
    }

    fn read_bounded(path: &Path) -> Option<String> {
        let mut text = String::new();
        fs::File::open(path)
            .ok()?
            .take(MAX_STEAM_FILE)
            .read_to_string(&mut text)
            .ok()?;
        Some(text)
    }

    /// The Windows game detector (spec §6.1). Its `Debug` prints whether it watches and how
    /// many games are added.
    pub struct WindowsGames {
        watch: Option<SteamWatch>,
        added: Vec<AddedExe>,
        files: FileCache,
        /// Steam's values at the last look.
        registry: SteamRegistry,
        /// The games of the last full look; `None` forces the next scan to look.
        last: Option<Vec<SeenGame>>,
        /// Image paths asked for, by process id and file name (a refusal is `None`).
        image_paths: HashMap<(u32, String), Option<String>>,
    }

    impl fmt::Debug for WindowsGames {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("WindowsGames")
                .field("watching", &self.watch.is_some())
                .field("added", &self.added.len())
                .finish_non_exhaustive()
        }
    }

    /// The Windows back end for `system_games`.
    ///
    /// # Errors
    ///
    /// None so far: Windows needs no capability to look.
    pub fn open(_options: &GamesOptions) -> Result<Box<dyn GameDetector>, Unavailable> {
        Ok(Box::new(WindowsGames::new()))
    }

    impl Default for WindowsGames {
        fn default() -> Self {
            Self::new()
        }
    }

    impl WindowsGames {
        /// Opens the watch on Steam's key and reads its values once (to tell whether they
        /// answer); takes no snapshot.
        #[must_use]
        pub fn new() -> Self {
            let files = FileCache::default();
            let registry = steam_registry(&SystemRegistry, &|path| files.read(path));
            Self {
                watch: SteamWatch::open(),
                added: Vec::new(),
                files,
                registry,
                last: None,
                image_paths: HashMap::new(),
            }
        }

        /// The image paths of the processes under `steam.exe` that own a visible top-level
        /// window, each asked for once per process.
        fn image_paths_of(&mut self, processes: &[(u32, u32, String)]) -> BTreeMap<u32, String> {
            let wanted = ancestry_pids(processes);
            let present: HashSet<(u32, String)> = processes
                .iter()
                .map(|(pid, _, exe)| (*pid, exe.to_lowercase()))
                .collect();
            self.image_paths.retain(|key, _| present.contains(key));
            if wanted.is_empty() {
                return BTreeMap::new();
            }
            let windows = window_pids();
            let exe_of: HashMap<u32, &str> = processes
                .iter()
                .map(|(pid, _, exe)| (*pid, exe.as_str()))
                .collect();
            let mut paths = BTreeMap::new();
            for pid in wanted.into_iter().filter(|pid| windows.contains(pid)) {
                let exe = exe_of
                    .get(&pid)
                    .map(|exe| exe.to_lowercase())
                    .unwrap_or_default();
                let path = self
                    .image_paths
                    .entry((pid, exe))
                    .or_insert_with(|| image_path(pid));
                if let Some(path) = path {
                    paths.insert(pid, path.clone());
                }
            }
            paths
        }
    }

    impl GameDetector for WindowsGames {
        fn scan(&mut self) -> Result<Vec<SeenGame>, GamesError> {
            if self.watch.is_none() {
                self.watch = SteamWatch::open();
                self.last = None;
            }
            let changed = match self.watch.as_ref().map(SteamWatch::changed) {
                Some(Some(changed)) => changed,
                Some(None) => {
                    self.watch = None;
                    true
                }
                None => true,
            };
            if !changed
                && !needs_polling(&self.registry, self.watch.is_some(), &self.added)
                && let Some(last) = &self.last
            {
                return Ok(last.clone());
            }
            let registry = steam_registry(&SystemRegistry, &|path| self.files.read(path));
            let processes = snapshot()?;
            let image_paths = if registry.answers() {
                BTreeMap::new()
            } else {
                self.image_paths_of(&processes)
            };
            let games = detect(&WindowsFacts {
                registry: registry.clone(),
                processes,
                added: self.added.clone(),
                image_paths,
                read_file: &|path| self.files.read(path),
            });
            self.registry = registry;
            self.last = Some(games.clone());
            Ok(games)
        }

        fn candidates(&mut self) -> Result<Vec<Candidate>, GamesError> {
            let processes = snapshot()?;
            let detected = self.last.clone().unwrap_or_default();
            Ok(candidates(&processes, &window_pids(), &detected))
        }

        fn set_added(&mut self, added: &[AddedExe]) {
            self.added = added.to_vec();
            self.last = None;
        }

        fn capabilities(&self) -> GamesCapabilities {
            GamesCapabilities {
                backend: "windows",
                needs_polling: needs_polling(&self.registry, self.watch.is_some(), &self.added),
            }
        }
    }
}
