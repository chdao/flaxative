//! Global shortcuts' back ends (Desktop shell spec §8.3, §12): what reads the keyboard and
//! the mouse while the window is not focused, behind one trait.
//!
//! [`ShortcutBackend`] is what the runtime (`apps/flaxative`'s `shortcuts_rt`) drives: it is
//! started with a [`ShortcutSink`], told the global bindings (the portal is the only back end
//! that uses them), told when the recorder is open, and stopped. It answers on the sink with
//! [`BackendOutput`]s: raw inputs, which `flaxative-core`'s matcher turns into shortcut events,
//! or (the portal) the events themselves, its status, the portal's own news, and the
//! session's lock and suspend. [`system_backend`] makes the OS's back end of a
//! [`BackendKind`]; [`FakeBackend`] is the scripted one tests use. [`keys`] holds the code
//! tables the back ends translate OS events with.
//!
//! **Keys never leave this module but as a [`BackendOutput`]** (spec §12): a back end logs no
//! key code, name or text, puts none in an error, and the `Debug` of every type here prints
//! `…` in place of key data ([`ShortcutInput`] and [`KeyCombo`] already do; [`PortalUpdate`]
//! leaves the desktop's trigger descriptions out).
//!
//! The OS back ends are added by later tasks, one file each, with an arm in
//! [`system_backend`]: `hook_windows` (Task 26), [`xrecord`] (Task 27: XRecord on pure X11
//! sessions), [`portal`] (Task 28, Linux), `evdev` (Task 29).
//!
//! Desktop shell 28 appended [`ShortcutBackend::portal_bind`] and
//! [`ShortcutBackend::portal_configure`] (no-ops but for the portal) and
//! [`PortalUpdate::Shell`], core's own portal update, which the portal back end reports.
//!
//! On Linux the XRecord and portal back ends come with `session_linux`'s monitor (#940):
//! logind's lock and `PrepareForSleep`, and the screen saver's `ActiveChanged`, as
//! [`BackendOutput::Session`].

pub mod evdev;
pub mod fake;
pub mod hook_windows;
pub mod keys;
#[cfg(target_os = "linux")]
pub mod portal;
#[cfg(all(unix, not(target_os = "macos")))]
pub mod session_linux;
pub mod xrecord;

use std::fmt;
use std::sync::{Arc, mpsc};

use flaxative_core::shell::{
    BackendFailure, BackendKind, BackendStatus, KeyCombo, SessionEvent, ShortcutAction,
    ShortcutEvent, ShortcutInput,
};

pub use fake::{FakeBackend, FakeControl};

/// Why a back end could not start (spec §8.3: `permission` / `start-failed`, and a session
/// it does not work in). Its message names no key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum BackendError {
    /// The OS refused access to the input (`/dev/input` not readable, a portal declined).
    #[error("not allowed to read input")]
    Permission,
    /// The back end could not be set up (a hook, a connection, a thread).
    #[error("the shortcut back end could not start")]
    StartFailed,
    /// The back end does not work in this session (XRecord under XWayland, no portal
    /// interface, another OS).
    #[error("this shortcut back end does not work in this session")]
    Unsupported,
}

impl BackendError {
    /// The failure as core's [`BackendStatus::Failed`] carries it.
    #[must_use]
    pub const fn failure(self) -> BackendFailure {
        match self {
            Self::Permission => BackendFailure::Permission,
            Self::StartFailed => BackendFailure::StartFailed,
            Self::Unsupported => BackendFailure::Unsupported,
        }
    }

    /// The status the runtime reports when a back end of `kind` failed so.
    #[must_use]
    pub const fn status(self, kind: BackendKind) -> BackendStatus {
        BackendStatus::Failed {
            kind,
            failure: self.failure(),
        }
    }
}

/// What the portal back end reports besides shortcut events (`D/LinuxGlobalShortcutsPortal.ts`;
/// core's portal state machine, Task 12, decides what each means). Append-only: Task 28 adds
/// what it needs at the end. A trigger is the desktop's description of the keys it assigned
/// (`trigger_description`), shown on the Keybinds page; the `Debug` prints the actions only.
#[derive(Clone, PartialEq, Eq)]
pub enum PortalUpdate {
    /// The `GlobalShortcuts` interface's version (1, or 2 with `ConfigureShortcuts`).
    Version(u32),
    /// The app id could not be registered with `host.portal.Registry` (no desktop entry).
    Unregistered,
    /// `BindShortcuts` answered: the triggers the desktop assigned, per action.
    Bound(Vec<(ShortcutAction, String)>),
    /// `BindShortcuts` was refused or cancelled.
    Denied,
    /// `ListShortcuts` answered, or `ShortcutsChanged` arrived: the triggers now, per action.
    Triggers(Vec<(ShortcutAction, String)>),
    /// The portal went away (its bus name changed owner); the back end reconnects.
    Reconnecting,
    // Task 28, appended.
    /// What core's portal machine takes (`ShellEvent::Portal`, Desktop shell 12): the portal
    /// back end reports everything this way, since core's shapes carry what the variants
    /// above do not (the open result as one update, cancelled and failed binds, unassigned
    /// triggers, the loss's reason, the portal appearing).
    Shell(flaxative_core::shell::PortalUpdate),
}

impl PortalUpdate {
    /// The update as core's portal machine takes it (`ShellEvent::Portal`); `None` for
    /// [`Version`](Self::Version) and [`Unregistered`](Self::Unregistered), which core
    /// receives inside `Opened`.
    #[must_use]
    pub fn into_shell(self) -> Option<flaxative_core::shell::PortalUpdate> {
        use flaxative_core::shell::{PortalBindOutcome, PortalLoss, PortalShortcut};
        let shortcuts = |triggers: Vec<(ShortcutAction, String)>| {
            triggers
                .into_iter()
                .map(|(action, trigger)| PortalShortcut {
                    action,
                    trigger: (!trigger.trim().is_empty()).then_some(trigger),
                })
                .collect()
        };
        match self {
            Self::Version(_) | Self::Unregistered => None,
            Self::Bound(triggers) => Some(flaxative_core::shell::PortalUpdate::Bind(
                PortalBindOutcome::Bound(shortcuts(triggers)),
            )),
            Self::Denied => Some(flaxative_core::shell::PortalUpdate::Bind(
                PortalBindOutcome::Denied,
            )),
            Self::Triggers(triggers) => Some(flaxative_core::shell::PortalUpdate::Triggers(
                shortcuts(triggers),
            )),
            Self::Reconnecting => Some(flaxative_core::shell::PortalUpdate::SessionLost(
                PortalLoss::PortalRestarted,
            )),
            Self::Shell(update) => Some(update),
        }
    }
}

/// Prints the actions of a trigger list, never the triggers.
fn redacted_triggers(
    f: &mut fmt::Formatter<'_>,
    name: &str,
    triggers: &[(ShortcutAction, String)],
) -> fmt::Result {
    let mut tuple = f.debug_tuple(name);
    for (action, _) in triggers {
        tuple.field(&format_args!("{action:?}: …"));
    }
    tuple.finish()
}

impl fmt::Debug for PortalUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version(version) => f.debug_tuple("Version").field(version).finish(),
            Self::Unregistered => f.write_str("Unregistered"),
            Self::Bound(triggers) => redacted_triggers(f, "Bound", triggers),
            Self::Denied => f.write_str("Denied"),
            Self::Triggers(triggers) => redacted_triggers(f, "Triggers", triggers),
            Self::Reconnecting => f.write_str("Reconnecting"),
            // Core's `PortalShortcut` prints no trigger.
            Self::Shell(update) => f.debug_tuple("Shell").field(update).finish(),
        }
    }
}

/// What a back end sends on its [`ShortcutSink`]. Its `Debug` prints no key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendOutput {
    /// A raw key or mouse input (hooks, XRecord, evdev), for core's matcher, or for the
    /// recorder while it is open.
    Input(ShortcutInput),
    /// A shortcut pressed or released (the portal, which knows the actions).
    Event(ShortcutEvent),
    /// The back end started, stopped (or was lost: every hold is released) or failed.
    Status(BackendStatus),
    /// The portal's news.
    Portal(PortalUpdate),
    /// The session was locked or is suspending (Windows' session notifications, logind):
    /// every hold is released.
    Session(SessionEvent),
}

/// Where a back end sends its [`BackendOutput`]s. Cheap to clone, callable from any thread;
/// a back end calls it from its own thread, never from inside an OS hook procedure (those
/// only queue). Its `Debug` prints `ShortcutSink`.
#[derive(Clone)]
pub struct ShortcutSink(Arc<dyn Fn(BackendOutput) + Send + Sync>);

impl ShortcutSink {
    /// A sink that calls `deliver` with each output.
    pub fn new(deliver: impl Fn(BackendOutput) + Send + Sync + 'static) -> Self {
        Self(Arc::new(deliver))
    }

    /// A sink feeding a channel, and the channel's receiver. Outputs sent after the receiver
    /// is dropped are dropped.
    #[must_use]
    pub fn channel() -> (Self, mpsc::Receiver<BackendOutput>) {
        let (sender, receiver) = mpsc::channel();
        let sink = Self::new(move |output| {
            // The receiver is gone: nobody listens any more, nothing to do.
            let _ = sender.send(output);
        });
        (sink, receiver)
    }

    /// Delivers one output.
    pub fn send(&self, output: BackendOutput) {
        (self.0)(output);
    }
}

impl fmt::Debug for ShortcutSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ShortcutSink")
    }
}

/// A source of global shortcuts (spec §8.3). The runtime keeps one running only while a
/// global binding exists or the recorder is open.
///
/// The contract every back end keeps:
/// - [`start`](Self::start) returns once the back end runs, then sends
///   `Status(Started(kind))`; an error means nothing runs and nothing was sent.
/// - It never swallows input: other programs see every key and button as before.
/// - It reports a loss while running as `Status(Stopped)` (holds are released by core).
/// - [`stop`](Self::stop) releases what it holds, sends `Status(Stopped)` once, and returns
///   after its threads are gone; a second stop does nothing.
/// - No key reaches a log, an error or a panic message.
pub trait ShortcutBackend: Send {
    /// Which back end this is.
    fn kind(&self) -> BackendKind;

    /// Starts reading, sending to `sink`.
    ///
    /// # Errors
    ///
    /// [`BackendError`]: not allowed, could not be set up, or not for this session.
    fn start(&mut self, sink: ShortcutSink) -> Result<(), BackendError>;

    /// The global bindings. Only the portal uses them (it binds actions, not keys); the
    /// others report raw inputs and ignore them.
    fn set_bindings(&mut self, bindings: &[(ShortcutAction, KeyCombo)]);

    /// The recorder is open (`true`) or closed: raw inputs are wanted for it.
    fn capture(&mut self, on: bool);

    /// Stops reading and releases everything held.
    fn stop(&mut self);

    // Task 28, appended: the portal's two requests (`ShortcutsCommand::{PortalBind,
    // PortalConfigure}`); the other back ends have no use for them.

    /// `BindShortcuts` with every global-capable action, after the user pressed "Set up";
    /// answered with `Portal(Shell(Bind(…)))`.
    fn portal_bind(&mut self) {}

    /// `ConfigureShortcuts` (portal version 2): the desktop's own dialog.
    fn portal_configure(&mut self) {}
}

/// `backend` with the session monitor of Linux next to it (#940: held shortcuts are let go on
/// a lock or a suspend), where there is one.
fn monitored(backend: Box<dyn ShortcutBackend>) -> Box<dyn ShortcutBackend> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Box::new(session_linux::Monitored::new(
            backend,
            session_linux::SessionBuses::system(),
        ))
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        backend
    }
}

/// The OS's back end of `kind`, not yet started; `None` for [`BackendKind::None`] and for a
/// kind this OS or build does not have.
#[must_use]
pub fn system_backend(kind: BackendKind) -> Option<Box<dyn ShortcutBackend>> {
    match kind {
        #[cfg(target_os = "linux")]
        BackendKind::Portal => Some(monitored(Box::new(portal::PortalBackend::new()))),
        BackendKind::HookWindows => hook_windows::system(),
        BackendKind::XRecord => xrecord::system().map(monitored),
        BackendKind::Evdev => self::evdev::system(),
        BackendKind::None => None,
        #[cfg(not(target_os = "linux"))]
        BackendKind::Portal => None,
    }
}
