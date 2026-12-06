//! Streaming privacy's capture-program detector (Settings spec §11, §13.3; plan Task 21):
//! whether OBS or XSplit runs, for "Turn on automatically when OBS or XSplit is detected".
//!
//! [`CaptureAppDetector`] is what the streamer runtime drives, once on `auto_enable` and then
//! every [`SCAN_EVERY`] while it stays on. [`system_detector`] gives the back end for this
//! system; [`fake::FakeCaptureApps`] (feature `fake`) plays scripted answers for `--devserver`
//! and the tests.
//!
//! **No second reader.** The back end is [`ProcessList`]: the process list reader of
//! [`games`](crate::games) (`GameDetector`), told to look for the original's executable names
//! ([`CAPTURE_PROGRAMS`], `fluxer_desktop/src/main/StreamerModeProcessDetection.ts:22-33`) as
//! if they were games added by hand, and asked to [`scan`](crate::games::GameDetector::scan).
//! On Linux the reader is opened over [`NamesOnly`]: it lists `/proc` and reads `status`,
//! `comm` and `stat` of a process, and nothing else (its `cmdline` and `environ` reads are
//! refused, no Steam file is looked up), so a process matches by `comm` alone, as the
//! original's `pgrep -i -x` does. On Windows the reader is the games back end as it is: the
//! process snapshot's executable names (no command line, no environment, no memory).
//!
//! **The forbid switch.** With `FLUXER_GAMES_FORBID` set ([`games::forbidden`]),
//! [`system_detector`] returns [`Unavailable::Forbidden`] before any back end is opened or
//! anything is read.
//!
//! **No names in logs.** Nothing here logs a process, an executable, a path, a process id or a
//! window title; the `Debug` of every type prints kinds and counts only.
//!
//! [`games::forbidden`]: crate::games::forbidden

#[cfg(feature = "fake")]
pub mod fake;

use std::fmt;
use std::time::Duration;

use crate::games::{AddedExe, GameDetector, GameKey, GamesError, Unavailable};

#[cfg(target_os = "linux")]
pub use names_only::{NamesOnly, PROCESS_FILES};

/// The executable names the original matches (`MATCHED_PROCESS_NAMES`,
/// `StreamerModeProcessDetection.ts:22-33`), lower-case.
pub const CAPTURE_PROGRAMS: [&str; 10] = [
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

/// The time between two looks while `auto_enable` is on: the original's `POLL_INTERVAL_MS`
/// (`app/streamer_mode/state/StreamerMode.ts:10`). Never shorter.
pub const SCAN_EVERY: Duration = Duration::from_secs(15);

/// The name the games reader is given for each watched program (never shown, never logged).
const WATCHED_NAME: &str = "capture program";

/// Whether `exe` (a `comm` or an executable's file name) is one of [`CAPTURE_PROGRAMS`],
/// without case.
#[must_use]
pub fn is_capture_program(exe: &str) -> bool {
    let exe = exe.trim().to_lowercase();
    CAPTURE_PROGRAMS.contains(&exe.as_str())
}

/// A capture-program detector. Runs on the streamer runtime's own thread.
pub trait CaptureAppDetector: Send {
    /// One look: whether one of [`CAPTURE_PROGRAMS`] runs now.
    ///
    /// # Errors
    ///
    /// When the back end cannot look at all.
    fn detect(&mut self) -> Result<bool, GamesError>;

    /// The back end's name for logs ("linux", "windows", "fake").
    fn backend(&self) -> &'static str;
}

/// The detector over the games process reader.
pub struct ProcessList {
    games: Box<dyn GameDetector>,
}

impl fmt::Debug for ProcessList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessList")
            .field("backend", &self.games.capabilities().backend)
            .finish()
    }
}

impl ProcessList {
    /// Tells `games` to look for [`CAPTURE_PROGRAMS`] (and nothing the user added); reads
    /// nothing.
    #[must_use]
    pub fn new(mut games: Box<dyn GameDetector>) -> Self {
        games.set_added(&watched());
        Self { games }
    }
}

/// [`CAPTURE_PROGRAMS`] as the games reader's added games.
#[must_use]
pub fn watched() -> Vec<AddedExe> {
    CAPTURE_PROGRAMS
        .iter()
        .map(|exe| AddedExe {
            exe: (*exe).to_owned(),
            name: WATCHED_NAME.to_owned(),
        })
        .collect()
}

impl CaptureAppDetector for ProcessList {
    fn detect(&mut self) -> Result<bool, GamesError> {
        let seen = self.games.scan()?;
        Ok(seen
            .iter()
            .any(|game| matches!(&game.key, GameKey::Exe(exe) if is_capture_program(exe))))
    }

    fn backend(&self) -> &'static str {
        self.games.capabilities().backend
    }
}

/// The detector for this system: the forbid switch first, then the back end.
///
/// # Errors
///
/// Why there is none.
pub fn system_detector() -> Result<Box<dyn CaptureAppDetector>, Unavailable> {
    system_detector_with(crate::games::forbidden(), open_backend)
}

/// [`system_detector`] with the switch given and the games reader opened by `open`, which is
/// called only when the switch does not forbid (tests pass an `open` that records).
///
/// # Errors
///
/// Why there is none.
pub fn system_detector_with(
    forbidden: bool,
    open: impl FnOnce() -> Result<Box<dyn GameDetector>, Unavailable>,
) -> Result<Box<dyn CaptureAppDetector>, Unavailable> {
    if forbidden {
        return Err(Unavailable::Forbidden);
    }
    let games = open()?;
    Ok(Box::new(ProcessList::new(games)))
}

/// The games reader over `/proc`, restricted to the names of processes.
#[cfg(target_os = "linux")]
fn open_backend() -> Result<Box<dyn GameDetector>, Unavailable> {
    use crate::games::linux::{self, SystemFiles};
    linux::open_at_with(
        &|name| std::env::var_os(name),
        std::path::Path::new("/proc"),
        None,
        Box::new(NamesOnly(SystemFiles)),
    )
    .map(|games| Box::new(games) as Box<dyn GameDetector>)
}

/// The games reader of Windows, as it is.
#[cfg(windows)]
fn open_backend() -> Result<Box<dyn GameDetector>, Unavailable> {
    crate::games::windows::open(&crate::games::GamesOptions::default())
}

/// No back end on other systems.
#[cfg(not(any(target_os = "linux", windows)))]
fn open_backend() -> Result<Box<dyn GameDetector>, Unavailable> {
    Err(Unavailable::Unsupported)
}

#[cfg(target_os = "linux")]
mod names_only {
    use std::ffi::{OsStr, OsString};
    use std::io;
    use std::path::Path;
    use std::time::SystemTime;

    use crate::games::linux::Files;

    /// The files of a process the detector lets the games reader read: who owns it, its
    /// name, its start. Not `cmdline`, not `environ`, nothing else.
    pub const PROCESS_FILES: [&str; 3] = ["status", "comm", "stat"];

    /// The games reader's files, restricted to [`PROCESS_FILES`]: any other read is refused
    /// before it reaches `F` (so no command line, environment or Steam file is read), and no
    /// modification time is asked for.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct NamesOnly<F>(pub F);

    impl<F: Files> Files for NamesOnly<F> {
        fn list(&self, dir: &Path) -> io::Result<Vec<(OsString, u64)>> {
            self.0.list(dir)
        }

        fn read(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
            let allowed = path
                .file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|name| PROCESS_FILES.contains(&name));
            if allowed {
                self.0.read(path, limit)
            } else {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            }
        }

        fn modified(&self, _path: &Path) -> Option<SystemTime> {
            None
        }
    }
}
