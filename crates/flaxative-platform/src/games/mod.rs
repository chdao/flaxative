//! Game detection (Game activity spec §6, §12, §13): which games run on this machine, from
//! process facts alone.
//!
//! [`GameDetector`] is what the games runtime drives: [`scan`](GameDetector::scan) every
//! 15 seconds while detection is on, [`candidates`](GameDetector::candidates) when "Add a
//! game" opens. [`system_games`] gives the back end for this system (Linux: `linux::LinuxGames`,
//! Game activity 8; Windows: [`windows`], Game activity 9; elsewhere [`Unavailable::Unsupported`]). The pure
//! readers they are built on are here and tested on every OS over `fixtures/games/`:
//! [`steam::vdf`] (Valve's KeyValues text), [`steam::libraries`], [`steam::manifest`],
//! [`proc::environ`], [`proc::cmdline`], [`proc::starttime`], [`ignore`] and [`ancestry`].
//! [`fake::FakeGames`] (feature `fake`) plays scripted scans for `--devserver` and the tests.
//!
//! **The hard rule (spec §12).** Detection reads lists; it never touches a process. The
//! readers take bytes and text the caller read; no function here opens anything but a path
//! the caller gives.
//!
//! **The forbid switch.** With [`FORBID_ENV`] set, [`system_games`] returns
//! [`Unavailable::Forbidden`] before any back end opens `/proc`, the registry or a snapshot.
//! `cargo xtask ci` sets it for everything it runs.
//!
//! **No names in logs (spec §9.4).** No game, executable, path, process id or app id is
//! logged, and the `Debug` of every type here prints kinds and counts only.

pub mod ancestry;
#[cfg(feature = "fake")]
pub mod fake;
pub mod ignore;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod windows;

/// Linux's `/proc` files of one process, as bytes or text the caller read.
pub mod proc {
    pub mod cmdline;
    pub mod environ;
    pub mod starttime;
}

/// Steam's own files: its KeyValues text, the library folders and the app manifests.
pub mod steam {
    pub mod libraries;
    pub mod manifest;
    pub mod vdf;
}

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::time::{SystemTime, UNIX_EPOCH};

use flaxative_core::games as core;

pub use flaxative_core::games::{GameKey, Source};

/// The environment variable that forbids every back end (spec §13): anything but unset,
/// empty or `0` does, as `FLUXER_OVERLAY_FORBID`.
pub const FORBID_ENV: &str = "FLUXER_GAMES_FORBID";

/// At most this many processes are looked at per scan; the rest are counted (spec §12).
pub const MAX_PROCESSES: usize = 4096;

/// Whether this value of [`FORBID_ENV`] forbids the back ends.
#[must_use]
pub fn forbidden_by(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| !value.is_empty() && value != "0")
}

/// Whether the environment forbids game detection ([`FORBID_ENV`]).
#[must_use]
pub fn forbidden() -> bool {
    forbidden_by(std::env::var_os(FORBID_ENV).as_deref())
}

/// A game one scan saw running (spec §13). Its `Debug` prints the source and counts only.
#[derive(Clone, PartialEq, Eq)]
pub struct SeenGame {
    pub key: GameKey,
    /// The display name: the Steam manifest's, or the one the user typed.
    pub name: String,
    pub source: Source,
    /// The game's processes, not on the ignore list.
    pub pids: Vec<u32>,
    /// When its oldest process started, where the system says without a handle (Linux).
    pub started: Option<SystemTime>,
}

impl fmt::Debug for SeenGame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeenGame")
            .field("source", &self.source)
            .field("pids", &self.pids.len())
            .field("started", &self.started.is_some())
            .finish_non_exhaustive()
    }
}

impl SeenGame {
    /// The game as the store keeps it (`CoreEvent::Games(Scan)`).
    #[must_use]
    pub fn into_core(self) -> core::SeenGame {
        core::SeenGame {
            key: self.key,
            name: self.name,
            source: self.source,
            pids: self.pids,
            started_ms: self.started.and_then(unix_ms),
        }
    }
}

/// A running program the user could add by hand (spec §7). Built on demand, never stored or
/// logged; its `Debug` prints nothing of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The executable's file name, lower-cased.
    pub exe: String,
    /// When it started, where the system says.
    pub started: Option<SystemTime>,
}

impl fmt::Debug for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Candidate(..)")
    }
}

impl Candidate {
    /// The candidate as the store keeps it (`CoreEvent::Games(Candidates)`).
    #[must_use]
    pub fn into_core(self) -> core::Candidate {
        core::Candidate {
            exe: self.exe,
            started_ms: self.started.and_then(unix_ms),
        }
    }
}

/// A game the user added, as the detector matches it: by executable file name (lower-cased),
/// shown with the name the user typed. Its `Debug` prints neither.
#[derive(Clone, PartialEq, Eq)]
pub struct AddedExe {
    pub exe: String,
    pub name: String,
}

impl fmt::Debug for AddedExe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AddedExe(..)")
    }
}

impl From<&core::AddedGame> for AddedExe {
    fn from(game: &core::AddedGame) -> Self {
        Self {
            exe: game.exe.clone(),
            name: game.name.clone(),
        }
    }
}

/// What a back end is and needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GamesCapabilities {
    /// The back end's name for logs and `--debug-info` ("linux", "windows", "fake").
    pub backend: &'static str,
    /// Whether the runtime must scan on its timer (every 5 s, 10 s while a game runs); `false` when the back end learns of
    /// changes another way (Windows: the registry's change event, no added games).
    pub needs_polling: bool,
}

/// Why there is no detector (spec §6.5). Append-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unavailable {
    /// [`FORBID_ENV`] is set.
    Forbidden,
    /// `--no-games` was given.
    Off,
    /// The client runs in a Flatpak or Snap sandbox.
    Sandboxed,
    /// `/proc` gives nothing.
    NoProc,
    /// No back end for this system.
    Unsupported,
}

impl Unavailable {
    /// Every reason (append-only).
    pub const ALL: [Self; 5] = [
        Self::Forbidden,
        Self::Off,
        Self::Sandboxed,
        Self::NoProc,
        Self::Unsupported,
    ];

    /// The reason as the store and the settings name it.
    #[must_use]
    pub const fn reason(self) -> core::Reason {
        match self {
            Self::Forbidden => core::Reason::Forbidden,
            Self::Off => core::Reason::Off,
            Self::Sandboxed => core::Reason::Sandboxed,
            Self::NoProc => core::Reason::NoProc,
            Self::Unsupported => core::Reason::Unsupported,
        }
    }
}

/// A scan or a candidates list that failed. It names no file, process or game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GamesError {
    /// A read the scan needed failed (the kind only, never the path).
    #[error("game detection: a read failed ({0:?})")]
    Io(io::ErrorKind),
    /// The back end failed for this reason.
    #[error("game detection: {0}")]
    Backend(&'static str),
}

impl From<io::Error> for GamesError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind())
    }
}

/// How the runtime wants detection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GamesOptions {
    /// `--no-games`.
    pub disabled: bool,
}

/// A game detector (spec §13). Runs on the games runtime's own thread.
pub trait GameDetector: Send {
    /// One look at what runs now. Cheap when nothing started since the last call.
    ///
    /// # Errors
    ///
    /// When the back end cannot look at all (a scan that skips an unreadable process is not
    /// an error).
    fn scan(&mut self) -> Result<Vec<SeenGame>, GamesError>;

    /// Running programs the user could add by hand, newest first. Built on demand, never
    /// cached.
    ///
    /// # Errors
    ///
    /// When the back end cannot list them.
    fn candidates(&mut self) -> Result<Vec<Candidate>, GamesError>;

    /// The user's added games, to match by executable name.
    fn set_added(&mut self, added: &[AddedExe]);

    fn capabilities(&self) -> GamesCapabilities;
}

/// The detector for this system, in the order of spec §6.5: forbidden, then `--no-games`,
/// then the back end's own checks.
///
/// # Errors
///
/// Why there is none.
pub fn system_games(options: &GamesOptions) -> Result<Box<dyn GameDetector>, Unavailable> {
    system_games_with(options, forbidden(), open_backend)
}

/// [`system_games`] with the switch given and the back end opened by `open`, which is called
/// only when neither the switch nor `--no-games` refuses (tests pass an `open` that records).
///
/// # Errors
///
/// Why there is none.
pub fn system_games_with(
    options: &GamesOptions,
    forbidden: bool,
    open: impl FnOnce(&GamesOptions) -> Result<Box<dyn GameDetector>, Unavailable>,
) -> Result<Box<dyn GameDetector>, Unavailable> {
    if forbidden {
        return Err(Unavailable::Forbidden);
    }
    if options.disabled {
        return Err(Unavailable::Off);
    }
    open(options)
}

/// The system's back end. Game activity 8 (Linux) and 9 (Windows) register here.
#[cfg(target_os = "linux")]
fn open_backend(_options: &GamesOptions) -> Result<Box<dyn GameDetector>, Unavailable> {
    linux::open_system().map(|games| Box::new(games) as Box<dyn GameDetector>)
}

/// The system's back end on Windows (Game activity 9).
#[cfg(windows)]
fn open_backend(options: &GamesOptions) -> Result<Box<dyn GameDetector>, Unavailable> {
    windows::open(options)
}

/// The system's back end: none on other systems.
#[cfg(not(any(target_os = "linux", windows)))]
fn open_backend(_options: &GamesOptions) -> Result<Box<dyn GameDetector>, Unavailable> {
    Err(Unavailable::Unsupported)
}

/// `time` in Unix milliseconds; `None` before the epoch or beyond `u64`.
fn unix_ms(time: SystemTime) -> Option<u64> {
    u64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}
