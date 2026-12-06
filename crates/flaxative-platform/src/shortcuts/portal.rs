//! System-wide shortcuts on Wayland through the XDG desktop portal's `GlobalShortcuts`
//! interface (Desktop shell spec §8.3, plan Task 28), with `ashpd` 0.14 over zbus 6.
//!
//! The bus side of `D/LinuxGlobalShortcutsPortal.ts` and `N/linux-portals/src/global_shortcuts.rs`
//! (fork ba98441b4); the decisions (consent, when to bind, back-off, what a denied bind
//! means) are core's `system_shortcuts` (Desktop shell 12). This file:
//!
//! - opens the portal on [`ShortcutBackend::start`], and again on each later `start` (core's
//!   recovery): a new bus connection whose **first** portal call is
//!   `org.freedesktop.host.portal.Registry.Register("flaxative")` (xdg-desktop-portal refuses
//!   it after any other call on the connection; it needs the desktop entry of Desktop shell
//!   18, and a refusal is reported as `registered: false`, the session opening anyway; as the
//!   original's `register`, `org.freedesktop.portal.Error.Failed` is retried after each of
//!   [`REGISTER_RETRY_DELAYS`] before it counts as a refusal, and "already associated" is
//!   registered when an earlier connection of this back end was), then `CreateSession` and
//!   `ListShortcuts` (a non-zero response lists nothing, as the original's `list_shortcuts`),
//!   answered with `Opened { version, registered, listed }` or `OpenFailed` (classified as
//!   the original's `classifyOpenFailure`; 30 s without an answer is `Timeout`);
//! - binds on [`ShortcutBackend::portal_bind`] every global-capable action with its label and
//!   the XDG trigger of its first global combo as the preferred trigger, waiting as long as the
//!   user keeps the desktop's dialog open (an empty answer is checked with `ListShortcuts`:
//!   nothing listed is `Denied`, as the original's `bind_step`);
//! - opens the desktop's dialog on [`ShortcutBackend::portal_configure`] where the portal is
//!   version 2, and reports `ConfigureUnsupported` otherwise, or when the portal answers
//!   `UnknownMethod` or `org.freedesktop.portal.Error.Failed` (`classify_configure_error`);
//! - turns `Activated` / `Deactivated` into shortcut presses and releases. A repeated
//!   `Activated` without `Deactivated` is ignored for a hold, and for a toggle unless 1.5 s
//!   passed since the last one ([`TOGGLE_REARM`], `PORTAL_TOGGLE_REARM_MS`), when it is
//!   released and pressed again (`D/LinuxGlobalShortcutsPortal.ts:462-475`);
//! - **debounces a hold's release** by [`HOLD_RELEASE_DEBOUNCE`] (60 ms): KDE Plasma 6 sends
//!   `Deactivated` then `Activated` when another key is tapped during a hold (KDE bug 484525,
//!   open on Plasma 6.7), which would cut push-to-talk; a release is delivered 60 ms late
//!   unless a press of the same action comes first, in which case neither reaches core. A
//!   press is never invented: the release that is dropped belonged to a hold still held.
//!   Signals are timed when the connection's thread reads them, not when the control thread
//!   gets to them, so a busy control thread does not stretch the gap between the two;
//! - reports `ShortcutsChanged` as `Triggers` and releases at once every held action whose
//!   trigger changed or went away;
//! - reports the session closed by the portal (`Session.Closed`) and the portal's bus name
//!   changing owner (a restart or a crash) as `SessionLost`, after releasing every hold, and
//!   the portal appearing again as `Available`;
//! - releases everything and closes the session on [`ShortcutBackend::stop`].
//!
//! Everything goes out as [`BackendOutput::Event`] and [`PortalUpdate::Shell`]. Triggers are
//! the desktop's names of keys: shown on the Keybinds page, never logged (spec §12); nothing
//! here logs at all but the classification of a failure.
//!
//! The session's handle token is fixed, [`SESSION_HANDLE_TOKEN`], as the original's
//! `LINUX_PORTAL_SESSION_TOKEN`: when the session has no app id (`Register` refused),
//! xdg-desktop-portal-kde names the KGlobalAccel component after it (`token_<token>`), so a
//! random token would lose the user's triggers on every launch and leave stale components
//! behind. ashpd 0.14 picks a random one (its `CreateSessionOptions` cannot be set, and its
//! `Session` cannot be made from a path), so the session's calls (`CreateSession`,
//! `ListShortcuts`, `BindShortcuts`, `ConfigureShortcuts`, `Session.Close`) go through zbus
//! directly, the request objects' `Response` subscribed before each call ([`request`]); ashpd
//! still reads the version and delivers `Activated`, `Deactivated` and `ShortcutsChanged`.
//!
//! A session lost while a bind or a configure is waiting gives that call up, so no outcome of
//! the dead session reaches core after the loss (the original's `pendingLoss`, its native side
//! ending the request with `SessionLost`). Closing the session waits at most
//! [`TEARDOWN_TIMEOUT`].
//!
//! Threads: one control thread owns the state and the timers (the debounce, the open
//! timeout); each opened connection has a worker thread that opens the session and then
//! forwards its signals; a bind or a configure runs on a thread of its own, so a dialog the
//! user keeps open delays nothing. A connection's threads end when it is replaced or stopped.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::task::{Poll, Waker};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ashpd::desktop::ResponseError;
use ashpd::desktop::global_shortcuts::{
    BindShortcuts, GlobalShortcuts, ListShortcuts, NewShortcut, Shortcut,
};
use flaxative_core::shell::{
    BackendKind, BackendStatus, KeyCombo, PortalBindOutcome, PortalLoss, PortalOpenFailure,
    PortalShortcut, PortalUpdate as Update, ShortcutAction, ShortcutEvent, ShortcutKind,
};
use futures_util::StreamExt;
use futures_util::future::{self, Either};
use futures_util::stream::{self, BoxStream};
use serde::de::DeserializeOwned;
use zbus::wire::{ObjectPath, OwnedObjectPath, OwnedVariant, Type, Variant};
use zbus::{Connection, DBusError};

use super::{BackendError, BackendOutput, PortalUpdate, ShortcutBackend, ShortcutSink, keys};

/// How long a hold's `Deactivated` waits for an `Activated` that cancels it (KDE bug 484525:
/// another key tapped during a hold sends `Deactivated` then `Activated`). New, spec §8.3.
pub const HOLD_RELEASE_DEBOUNCE: Duration = Duration::from_millis(60);

/// A toggle's repeated `Activated` within this of the last one is a repeat, not a new press
/// (`PORTAL_TOGGLE_REARM_MS`).
pub const TOGGLE_REARM: Duration = Duration::from_millis(1_500);

/// How long opening may take (`SETUP_TIMEOUT` of `N/linux-portals`): register, create the
/// session, list. Also every method call's timeout on the back end's connection.
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// The waits before `Register` is tried again after `org.freedesktop.portal.Error.Failed`
/// (`REGISTER_RETRY_DELAYS` of `N/linux-portals`); after the last, it counts as refused.
pub const REGISTER_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_millis(250),
    Duration::from_millis(750),
    Duration::from_secs(2),
];

/// How long closing the session may take (`TEARDOWN_TIMEOUT` of `N/linux-portals`): a portal
/// that hangs does not hold the back end's control thread for [`OPEN_TIMEOUT`].
pub const TEARDOWN_TIMEOUT: Duration = Duration::from_secs(2);

/// The session's fixed handle token (the original's `LINUX_PORTAL_SESSION_TOKEN`,
/// `fluxer_global_shortcuts` for its stable channel), ours after the app id
/// ([`crate::APP_ID`]) so the client's shortcuts are not mixed with the Electron app's.
pub const SESSION_HANDLE_TOKEN: &str = "flaxative_global_shortcuts";

/// The app id registered with the portal: the desktop entry's basename (`crate::APP_ID`).
/// `ashpd::AppID` refuses a one-element id, xdg-desktop-portal accepts it, so `Register` is
/// called directly (Desktop shell 3).
const APP_ID: &str = crate::APP_ID;
const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const REGISTRY_INTERFACE: &str = "org.freedesktop.host.portal.Registry";
const SHORTCUTS_INTERFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const SESSION_INTERFACE: &str = "org.freedesktop.portal.Session";
const REQUEST_INTERFACE: &str = "org.freedesktop.portal.Request";
const REQUEST_PREFIX: &str = "/org/freedesktop/portal/desktop/request";
const SESSION_PREFIX: &str = "/org/freedesktop/portal/desktop/session";

// ---------------------------------------------------------------------------------------------
// Pure parts
// ---------------------------------------------------------------------------------------------

/// A shortcut as the back end asks the portal for it.
#[derive(Clone, PartialEq, Eq)]
pub struct Definition {
    pub action: ShortcutAction,
    /// The XDG trigger of the action's first global combo that has one (`CTRL+SHIFT+m`).
    pub preferred_trigger: Option<String>,
}

impl fmt::Debug for Definition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Definition")
            .field("action", &self.action)
            .field(
                "preferred_trigger",
                &self.preferred_trigger.as_ref().map(|_| "…"),
            )
            .finish()
    }
}

/// What `BindShortcuts` is sent: every global-capable action, in [`ShortcutAction::ALL`]'s
/// order, as the original binds all of `GLOBAL_SHORTCUT_ACTIONS` (`portalDefinitionsFromStored`).
#[must_use]
pub fn definitions(bindings: &[(ShortcutAction, KeyCombo)]) -> Vec<Definition> {
    ShortcutAction::ALL
        .into_iter()
        .filter(|action| action.global_capable())
        .map(|action| Definition {
            action,
            preferred_trigger: bindings
                .iter()
                .filter(|(bound, combo)| *bound == action && combo.global)
                .find_map(|(_, combo)| keys::xdg_trigger(combo)),
        })
        .collect()
}

/// The action of a portal shortcut id; `None` for an id that is not a global-capable action.
fn action_of(id: &str) -> Option<ShortcutAction> {
    ShortcutAction::from_id(id).filter(|action| action.global_capable())
}

/// The portal's shortcuts as core takes them: unknown ids dropped, a blank trigger `None`.
fn shortcuts_of(listed: &[Shortcut]) -> Vec<PortalShortcut> {
    listed
        .iter()
        .filter_map(|shortcut| {
            let trigger = shortcut.trigger_description();
            Some(PortalShortcut {
                action: action_of(shortcut.id())?,
                trigger: (!trigger.trim().is_empty()).then(|| trigger.to_owned()),
            })
        })
        .collect()
}

const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";
const UNKNOWN_INTERFACE: &str = "org.freedesktop.DBus.Error.UnknownInterface";
const UNKNOWN_PROPERTY: &str = "org.freedesktop.DBus.Error.UnknownProperty";
const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";
const SERVICE_UNKNOWN: &str = "org.freedesktop.DBus.Error.ServiceUnknown";
const NAME_HAS_NO_OWNER: &str = "org.freedesktop.DBus.Error.NameHasNoOwner";
const NO_REPLY: &str = "org.freedesktop.DBus.Error.NoReply";
const TIMED_OUT: &str = "org.freedesktop.DBus.Error.TimedOut";
const PORTAL_NOT_ALLOWED: &str = "org.freedesktop.portal.Error.NotAllowed";
const PORTAL_FAILED: &str = "org.freedesktop.portal.Error.Failed";
const ALREADY_ASSOCIATED: &str = "already associated";

/// What a failed `Register` means (the original's `RegisterFailure`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterFailure {
    /// Refused or not offered: the session opens anyway, without an app id of ours.
    Unregistered,
    /// The connection has an app id already: ours if an earlier connection registered.
    AlreadyAssociated,
    /// A portal failure that may pass: tried again after the next of [`REGISTER_RETRY_DELAYS`].
    Retry,
    /// No portal: the open fails.
    Fatal(PortalOpenFailure),
}

/// The original's `classify_register_error`, from the D-Bus error's name and message.
#[must_use]
pub fn classify_register_error(name: &str, message: &str) -> RegisterFailure {
    match name {
        SERVICE_UNKNOWN | NAME_HAS_NO_OWNER | NO_REPLY | TIMED_OUT => {
            RegisterFailure::Fatal(PortalOpenFailure::NoPortal)
        }
        PORTAL_FAILED if message.contains(ALREADY_ASSOCIATED) => RegisterFailure::AlreadyAssociated,
        PORTAL_FAILED => RegisterFailure::Retry,
        _ => RegisterFailure::Unregistered,
    }
}

/// A D-Bus error of an opening call, as `classify_interface_error` /
/// `classify_create_session_error` and then `classifyOpenFailure`: no interface is
/// `unsupported:interface` (unsupported), no portal is `no-portal`.
#[must_use]
pub fn classify_open_error(name: &str) -> PortalOpenFailure {
    match name {
        UNKNOWN_METHOD | UNKNOWN_INTERFACE | UNKNOWN_PROPERTY | INVALID_ARGS => {
            PortalOpenFailure::Unsupported
        }
        SERVICE_UNKNOWN | NAME_HAS_NO_OWNER => PortalOpenFailure::NoPortal,
        NO_REPLY | TIMED_OUT => PortalOpenFailure::Timeout,
        PORTAL_NOT_ALLOWED => PortalOpenFailure::Identity,
        _ => PortalOpenFailure::Failed,
    }
}

/// The D-Bus error name and message inside a zbus error, if it is one.
fn dbus_error(error: &zbus::Error) -> Option<(String, String)> {
    match error {
        zbus::Error::MethodError(name, message, _) => Some((
            name.as_str().to_owned(),
            message.clone().unwrap_or_default(),
        )),
        zbus::Error::FDO(error) => Some((
            error.name().as_str().to_owned(),
            error.description().unwrap_or_default().to_owned(),
        )),
        _ => None,
    }
}

/// The D-Bus error name inside a zbus error, if it is one.
fn error_name(error: &zbus::Error) -> Option<String> {
    dbus_error(error).map(|(name, _)| name)
}

/// Whether `ConfigureShortcuts`'s answer means the portal offers it: not below version 2,
/// and not `UnknownMethod` or `org.freedesktop.portal.Error.Failed` (the original's
/// `classify_configure_error`, `unsupported:version`). ashpd turns a D-Bus error of a portal
/// method into `Error::Portal`: a portal error by its variant, any other inside `ZBus`.
fn configure_offered(answer: &Result<(), ashpd::Error>) -> bool {
    let name = match answer {
        Ok(()) => return true,
        Err(
            ashpd::Error::RequiresVersion(..) | ashpd::Error::Portal(ashpd::PortalError::Failed(_)),
        ) => {
            return false;
        }
        Err(ashpd::Error::Portal(ashpd::PortalError::ZBus(error)) | ashpd::Error::Zbus(error)) => {
            error_name(error)
        }
        Err(_) => None,
    };
    !matches!(name.as_deref(), Some(UNKNOWN_METHOD | PORTAL_FAILED))
}

/// Waits `duration` on a thread of its own (zbus's runtime offers no timer).
async fn sleep(duration: Duration) {
    let state: Arc<Mutex<(bool, Option<Waker>)>> = Arc::default();
    let timer = Arc::clone(&state);
    let spawned = thread::Builder::new()
        .name("portal-shortcuts-timer".to_owned())
        .spawn(move || {
            thread::sleep(duration);
            let waker = {
                let mut state = timer.lock().unwrap_or_else(PoisonError::into_inner);
                state.0 = true;
                state.1.take()
            };
            if let Some(waker) = waker {
                waker.wake();
            }
        });
    if spawned.is_err() {
        return;
    }
    future::poll_fn(|cx| {
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.0 {
            Poll::Ready(())
        } else {
            state.1 = Some(cx.waker().clone());
            Poll::Pending
        }
    })
    .await;
}

/// An ashpd error of an opening call.
fn open_failure(error: &ashpd::Error) -> PortalOpenFailure {
    match error {
        ashpd::Error::Zbus(error) => {
            error_name(error).map_or(PortalOpenFailure::Failed, |name| classify_open_error(&name))
        }
        ashpd::Error::Portal(ashpd::PortalError::NotAllowed(_)) => PortalOpenFailure::Identity,
        ashpd::Error::Portal(ashpd::PortalError::ZBus(error)) => {
            error_name(error).map_or(PortalOpenFailure::Failed, |name| classify_open_error(&name))
        }
        // `unsupported:<code>`: a non-zero response to `CreateSession` (the original reads it
        // as no portal), and the interface missing.
        ashpd::Error::Response(_) => PortalOpenFailure::NoPortal,
        ashpd::Error::PortalNotFound(_) | ashpd::Error::RequiresVersion(..) => {
            PortalOpenFailure::Unsupported
        }
        _ => PortalOpenFailure::Failed,
    }
}

/// The presses and releases of the portal's shortcuts: which are held, the toggles' rearm and
/// the holds' debounced releases. Times are given, so it is tested without waiting.
#[derive(Debug, Default)]
pub struct Holds {
    active: BTreeSet<ShortcutAction>,
    last_activated: HashMap<ShortcutAction, Instant>,
    /// Holds whose release waits for the debounce, and when it is delivered.
    pending: BTreeMap<ShortcutAction, Instant>,
}

const fn event(action: ShortcutAction, pressed: bool) -> ShortcutEvent {
    ShortcutEvent { action, pressed }
}

impl Holds {
    /// `Activated` (`handleActivated`).
    pub fn activated(&mut self, action: ShortcutAction, now: Instant) -> Vec<ShortcutEvent> {
        let previous = self.last_activated.insert(action, now);
        if self.pending.remove(&action).is_some() {
            // KDE bug 484525: the release just before was not one. Still held.
            return Vec::new();
        }
        if self.active.contains(&action) {
            if action.kind() == ShortcutKind::Hold {
                return Vec::new();
            }
            if previous.is_some_and(|previous| now.duration_since(previous) < TOGGLE_REARM) {
                return Vec::new();
            }
            return vec![event(action, false), event(action, true)];
        }
        self.active.insert(action);
        vec![event(action, true)]
    }

    /// `Deactivated`: a toggle is released at once, a hold after the debounce.
    pub fn deactivated(&mut self, action: ShortcutAction, now: Instant) -> Vec<ShortcutEvent> {
        if !self.active.contains(&action) {
            return Vec::new();
        }
        if action.kind() == ShortcutKind::Hold {
            self.pending
                .entry(action)
                .or_insert(now + HOLD_RELEASE_DEBOUNCE);
            return Vec::new();
        }
        self.active.remove(&action);
        vec![event(action, false)]
    }

    /// When the next debounced release is due.
    #[must_use]
    pub fn next_deadline(&self) -> Option<Instant> {
        self.pending.values().min().copied()
    }

    /// The debounced releases due at `now`.
    pub fn due(&mut self, now: Instant) -> Vec<ShortcutEvent> {
        let due: Vec<ShortcutAction> = self
            .pending
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(action, _)| *action)
            .collect();
        due.into_iter()
            .filter_map(|action| self.release(action))
            .collect()
    }

    /// Releases `action` now if it is held (a pending debounce included).
    pub fn release(&mut self, action: ShortcutAction) -> Option<ShortcutEvent> {
        self.pending.remove(&action);
        self.active.remove(&action).then(|| event(action, false))
    }

    /// Releases everything held (`releaseAll`).
    pub fn release_all(&mut self) -> Vec<ShortcutEvent> {
        self.pending.clear();
        self.last_activated.clear();
        std::mem::take(&mut self.active)
            .into_iter()
            .map(|action| event(action, false))
            .collect()
    }

    /// What is held.
    pub fn held(&self) -> impl Iterator<Item = ShortcutAction> + '_ {
        self.active.iter().copied()
    }
}

/// The desktop's triggers, per action, as last listed, bound or changed.
#[derive(Debug, Default)]
struct Triggers(BTreeMap<ShortcutAction, Option<String>>);

impl Triggers {
    fn replace(&mut self, shortcuts: &[PortalShortcut]) {
        self.0.clear();
        self.merge(shortcuts);
    }

    fn merge(&mut self, shortcuts: &[PortalShortcut]) {
        for shortcut in shortcuts {
            self.0.insert(shortcut.action, shortcut.trigger.clone());
        }
    }

    fn get(&self, action: ShortcutAction) -> Option<&String> {
        self.0.get(&action).and_then(Option::as_ref)
    }
}

/// `handleShortcutsChanged`: merges `changed` and releases every held action whose trigger is
/// not the same assigned trigger as before.
fn changed(
    triggers: &mut Triggers,
    holds: &mut Holds,
    changed: &[PortalShortcut],
) -> Vec<ShortcutEvent> {
    let previous: BTreeMap<ShortcutAction, Option<String>> = triggers.0.clone();
    triggers.merge(changed);
    let held: Vec<ShortcutAction> = holds.held().collect();
    held.into_iter()
        .filter(|action| {
            let now = triggers.get(*action);
            now.is_none() || now != previous.get(action).and_then(Option::as_ref)
        })
        .filter_map(|action| holds.release(action))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The bus
// ---------------------------------------------------------------------------------------------

/// Which bus the back end talks to.
#[derive(Clone, Debug)]
enum Target {
    Session,
    Address(String),
}

/// Ends a connection's threads: their futures race [`Stop::wait`].
#[derive(Clone, Default)]
struct Stop(Arc<Mutex<StopState>>);

#[derive(Default)]
struct StopState {
    stopped: bool,
    wakers: Vec<Waker>,
}

impl Stop {
    fn signal(&self) {
        let wakers = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            state.stopped = true;
            std::mem::take(&mut state.wakers)
        };
        for waker in wakers {
            waker.wake();
        }
    }

    fn wait(&self) -> impl Future<Output = ()> + '_ {
        future::poll_fn(move |cx| {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if state.stopped {
                return Poll::Ready(());
            }
            if !state.wakers.iter().any(|waker| waker.will_wake(cx.waker())) {
                state.wakers.push(cx.waker().clone());
            }
            Poll::Pending
        })
    }

    /// Runs `work` until it ends or the stop is signalled; `None` when stopped.
    fn run<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        zbus::block_on(async {
            match future::select(pin!(work), pin!(self.wait())).await {
                Either::Left((value, _)) => Some(value),
                Either::Right(((), _)) => None,
            }
        })
    }
}

/// An open session.
struct Portal {
    conn: Connection,
    proxy: GlobalShortcuts,
    session_path: OwnedObjectPath,
    version: u32,
}

/// What the portal sends about the session.
#[derive(Debug)]
enum Signal {
    Activated(ShortcutAction),
    Deactivated(ShortcutAction),
    Changed(Vec<PortalShortcut>),
    Closed,
    PortalLost,
    PortalAppeared,
}

async fn connect(target: &Target) -> zbus::Result<Connection> {
    let builder = match target {
        Target::Session => zbus::connection::Builder::session(),
        Target::Address(address) => zbus::connection::Builder::address(address.as_str()),
    };
    builder.method_timeout(OPEN_TIMEOUT).build().await
}

/// `Register(app_id, {})`, the connection's first portal call, as the original's `register`:
/// `Ok(true)` registered, `Ok(false)` not, `Err` no portal. `registered_before`: an earlier
/// connection of this back end registered (what "already associated" then means).
async fn register(conn: &Connection, registered_before: bool) -> Result<bool, PortalOpenFailure> {
    let mut retries = REGISTER_RETRY_DELAYS.iter();
    loop {
        let options: HashMap<&str, zbus::Variant<'_>> = HashMap::new();
        let reply = conn
            .call_method(
                Some(DESTINATION),
                PATH,
                Some(REGISTRY_INTERFACE),
                "Register",
                &(APP_ID, options),
            )
            .await;
        let failure = match reply {
            Ok(_) => return Ok(true),
            Err(error) => match dbus_error(&error) {
                Some((name, message)) => classify_register_error(&name, &message),
                None => return Err(PortalOpenFailure::Failed),
            },
        };
        match failure {
            RegisterFailure::Unregistered => return Ok(false),
            RegisterFailure::AlreadyAssociated => return Ok(registered_before),
            RegisterFailure::Fatal(failure) => return Err(failure),
            RegisterFailure::Retry => match retries.next() {
                Some(delay) => sleep(*delay).await,
                None => return Ok(false),
            },
        }
    }
}

/// A request's handle token: unique in the process (each connection has its own unique
/// name besides), and valid as an object path element.
fn request_token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("flaxative_{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// `<prefix>/<the connection's unique name without ':' and with '.' as '_'>/<token>`: where
/// the portal puts a request or a session asked for with `token`.
fn handle_path(conn: &Connection, prefix: &str, token: &str) -> zbus::Result<OwnedObjectPath> {
    let unique = conn
        .unique_name()
        .ok_or_else(|| zbus::Error::Failure("no unique name".to_owned()))?;
    let unique = unique.as_str().trim_start_matches(':').replace('.', "_");
    OwnedObjectPath::try_from(format!("{prefix}/{unique}/{token}"))
}

/// A `GlobalShortcuts` method that answers with a request: the request's `Response` is
/// subscribed first, then `method` is called with `body` (whose options carry `token` as
/// `handle_token`), then the response is awaited. Code 0 is its results, 1 `Cancelled`,
/// anything else `Other` (as ashpd's `Request`).
async fn request<T>(
    conn: &Connection,
    token: &str,
    method: &str,
    body: &(impl serde::Serialize + Type),
) -> Result<T, ashpd::Error>
where
    T: DeserializeOwned + Type,
{
    let path = handle_path(conn, REQUEST_PREFIX, token)?;
    let proxy = zbus::Proxy::new(conn, DESTINATION, path, REQUEST_INTERFACE).await?;
    let mut responses = proxy.receive_signal("Response").await?;
    conn.call_method(
        Some(DESTINATION),
        PATH,
        Some(SHORTCUTS_INTERFACE),
        method,
        body,
    )
    .await?;
    let message = responses.next().await.ok_or(ashpd::Error::NoResponse)?;
    let (code, _): (u32, HashMap<String, OwnedVariant>) = message.body().deserialize()?;
    match code {
        0 => {
            let (_, results): (u32, T) = message.body().deserialize()?;
            Ok(results)
        }
        1 => Err(ashpd::Error::Response(ResponseError::Cancelled)),
        _ => Err(ashpd::Error::Response(ResponseError::Other)),
    }
}

/// The options of a request: its `handle_token`, and `extra`.
fn options<'a>(token: &'a str, extra: &[(&'a str, Variant<'a>)]) -> HashMap<&'a str, Variant<'a>> {
    let mut options = HashMap::from([("handle_token", Variant::from(token))]);
    options.extend(extra.iter().map(|(key, value)| (*key, value.clone())));
    options
}

/// `CreateSession` with [`SESSION_HANDLE_TOKEN`]; the session's path from its answer (a
/// string, as xdg-desktop-portal sends it, or an object path).
async fn create_session(conn: &Connection) -> Result<OwnedObjectPath, ashpd::Error> {
    let token = request_token();
    let body = (options(
        &token,
        &[("session_handle_token", Variant::from(SESSION_HANDLE_TOKEN))],
    ),);
    let results: HashMap<String, OwnedVariant> =
        request(conn, &token, "CreateSession", &body).await?;
    let handle = results
        .get("session_handle")
        .and_then(|value| match &**value {
            Variant::Str(path) => OwnedObjectPath::try_from(path.as_str()).ok(),
            Variant::ObjectPath(path) => Some(path.clone().into()),
            _ => None,
        });
    match handle {
        Some(handle) => Ok(handle),
        // An answer without a handle: where the token puts the session.
        None => Ok(handle_path(conn, SESSION_PREFIX, SESSION_HANDLE_TOKEN)?),
    }
}

/// Registers, creates the session and lists what the desktop has.
async fn open(
    conn: &Connection,
    registered_before: bool,
) -> Result<(Portal, bool, Vec<PortalShortcut>), PortalOpenFailure> {
    let registered = register(conn, registered_before).await?;
    let proxy = GlobalShortcuts::with_connection(conn.clone())
        .await
        .map_err(|error| open_failure(&error))?;
    let version = proxy.version();
    let session_path = create_session(conn)
        .await
        .map_err(|error| open_failure(&error))?;
    let portal = Portal {
        conn: conn.clone(),
        proxy,
        session_path,
        version,
    };
    let listed = portal.list().await.map_err(|error| open_failure(&error))?;
    Ok((portal, registered, listed))
}

/// The portal's owner changing: lost (it left, or another took it) or appeared.
async fn owner_changes(conn: &Connection) -> zbus::Result<BoxStream<'static, Signal>> {
    Ok(zbus::fdo::DBusProxy::new(conn)
        .await?
        .receive_name_owner_changed_with_args(&[(0, DESTINATION)])
        .await?
        .filter_map(|signal| {
            let event = signal.args().ok().map(|args| {
                if args.new_owner().is_none() || args.old_owner().is_some() {
                    Signal::PortalLost
                } else {
                    Signal::PortalAppeared
                }
            });
            async move { event }
        })
        .boxed())
}

impl Portal {
    fn session(&self) -> ObjectPath<'_> {
        self.session_path.as_ref()
    }

    /// `ListShortcuts`; a non-zero response is an empty list (the original's `list_shortcuts`).
    async fn list(&self) -> Result<Vec<PortalShortcut>, ashpd::Error> {
        let token = request_token();
        let body = (self.session(), options(&token, &[]));
        let answer: Result<ListShortcuts, _> =
            request(&self.conn, &token, "ListShortcuts", &body).await;
        match answer {
            Ok(listed) => Ok(shortcuts_of(listed.shortcuts())),
            Err(ashpd::Error::Response(_)) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// `BindShortcuts`, as the original's `bind_step` and `listed_outcome`.
    async fn bind(&self, definitions: &[Definition]) -> PortalBindOutcome {
        let shortcuts: Vec<NewShortcut> = definitions
            .iter()
            .map(|definition| {
                NewShortcut::new(definition.action.id(), definition.action.label())
                    .preferred_trigger(definition.preferred_trigger.as_deref())
            })
            .collect();
        let token = request_token();
        // No parent window: an empty identifier.
        let body = (self.session(), shortcuts, "", options(&token, &[]));
        let answer: Result<BindShortcuts, _> =
            request(&self.conn, &token, "BindShortcuts", &body).await;
        let bound = match answer {
            Ok(bound) => bound,
            Err(ashpd::Error::Response(ResponseError::Cancelled)) => {
                return PortalBindOutcome::Cancelled;
            }
            // Response code 2 (`bind_step`: denied).
            Err(ashpd::Error::Response(ResponseError::Other)) => return PortalBindOutcome::Denied,
            Err(_) => return PortalBindOutcome::Failed,
        };
        if !bound.shortcuts().is_empty() {
            return PortalBindOutcome::Bound(shortcuts_of(bound.shortcuts()));
        }
        match self.list().await {
            Ok(listed) if listed.is_empty() => PortalBindOutcome::Denied,
            Ok(listed) => PortalBindOutcome::Bound(listed),
            Err(_) => PortalBindOutcome::Failed,
        }
    }

    /// `ConfigureShortcuts`; `false` when the portal does not offer it
    /// (`classify_configure_error`: unknown method or a portal failure).
    async fn configure(&self) -> bool {
        let no_options: HashMap<&str, Variant<'_>> = HashMap::new();
        let answer = self
            .conn
            .call_method(
                Some(DESTINATION),
                PATH,
                Some(SHORTCUTS_INTERFACE),
                "ConfigureShortcuts",
                &(self.session(), "", no_options),
            )
            .await
            .map(|_| ())
            .map_err(ashpd::Error::Zbus);
        configure_offered(&answer)
    }

    /// `Session.Close`, waiting at most [`TEARDOWN_TIMEOUT`]; best effort (the portal also
    /// closes the session when the connection goes).
    async fn close(&self) {
        let close = self.conn.call_method(
            Some(DESTINATION),
            self.session(),
            Some(SESSION_INTERFACE),
            "Close",
            &(),
        );
        let _ = future::select(pin!(close), pin!(sleep(TEARDOWN_TIMEOUT))).await;
    }

    /// The session's signals and the portal's owner changing. Subscribed before it returns:
    /// nothing sent after this call is missed.
    async fn signals(&self, conn: &Connection) -> zbus::Result<BoxStream<'static, Signal>> {
        let path = self.session_path.clone();
        let ours = move |session: zbus::wire::ObjectPath<'_>| session == *path.as_ref();
        let activated = {
            let ours = ours.clone();
            self.proxy
                .receive_activated()
                .await
                .map_err(ashpd_to_zbus)?
                .filter_map(move |signal| {
                    let action =
                        action_of(signal.shortcut_id()).filter(|_| ours(signal.session_handle()));
                    async move { action.map(Signal::Activated) }
                })
        };
        let deactivated = {
            let ours = ours.clone();
            self.proxy
                .receive_deactivated()
                .await
                .map_err(ashpd_to_zbus)?
                .filter_map(move |signal| {
                    let action =
                        action_of(signal.shortcut_id()).filter(|_| ours(signal.session_handle()));
                    async move { action.map(Signal::Deactivated) }
                })
        };
        let changed = self
            .proxy
            .receive_shortcuts_changed()
            .await
            .map_err(ashpd_to_zbus)?
            .filter_map(move |signal| {
                let changed = ours(signal.session_handle())
                    .then(|| Signal::Changed(shortcuts_of(signal.shortcuts())));
                async move { changed }
            });
        // ashpd's `Session::receive_closed` borrows the session: a proxy of its own instead.
        let closed = zbus::Proxy::new(
            conn,
            DESTINATION,
            self.session_path.clone(),
            SESSION_INTERFACE,
        )
        .await?
        .receive_signal("Closed")
        .await?
        .map(|_| Signal::Closed);
        let streams: Vec<BoxStream<'static, Signal>> = vec![
            activated.boxed(),
            deactivated.boxed(),
            changed.boxed(),
            closed.boxed(),
            owner_changes(conn).await?,
        ];
        Ok(stream::select_all(streams).boxed())
    }
}

/// ashpd's subscriptions fail with zbus errors only; anything else is a generic failure.
fn ashpd_to_zbus(error: ashpd::Error) -> zbus::Error {
    match error {
        ashpd::Error::Zbus(error) => error,
        _ => zbus::Error::Failure("subscription failed".to_owned()),
    }
}

// ---------------------------------------------------------------------------------------------
// The control thread
// ---------------------------------------------------------------------------------------------

/// What the control thread is told.
enum Message {
    /// Open (again): `start`, the first time or for core's recovery.
    Open(ShortcutSink),
    Bindings(Vec<(ShortcutAction, KeyCombo)>),
    Bind,
    Configure,
    Stop,
    /// A connection's thread reports.
    Worker(u64, WorkerMessage),
}

enum WorkerMessage {
    Opened {
        portal: Arc<Portal>,
        registered: bool,
        listed: Vec<PortalShortcut>,
    },
    OpenFailed(PortalOpenFailure),
    /// A signal, and when the connection's thread read it.
    Signal(Signal, Instant),
    Bound(PortalBindOutcome),
    Configured(bool),
}

/// One connection: its threads, its session once open.
struct Link {
    id: u64,
    stop: Stop,
    /// Ends the bind and configure calls only: the session was lost, the worker still
    /// watches for the portal appearing.
    calls: Stop,
    portal: Option<Arc<Portal>>,
    /// The session is open (not closed or lost since).
    opened: bool,
    threads: Vec<JoinHandle<()>>,
}

struct Control {
    target: Target,
    sink: ShortcutSink,
    messages: mpsc::Sender<Message>,
    bindings: Vec<(ShortcutAction, KeyCombo)>,
    link: Option<Link>,
    next_id: u64,
    open_deadline: Option<Instant>,
    holds: Holds,
    triggers: Triggers,
    /// A connection of this back end registered the app id.
    registered: bool,
}

impl Control {
    fn run(mut self, inbox: &mpsc::Receiver<Message>) {
        self.open();
        loop {
            let deadline = match (self.holds.next_deadline(), self.open_deadline) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let message = match deadline {
                Some(deadline) => {
                    match inbox.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                        Ok(message) => Some(message),
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                None => match inbox.recv() {
                    Ok(message) => Some(message),
                    Err(_) => break,
                },
            };
            if let Some(message) = message
                && !self.handle(message)
            {
                return;
            }
            self.tick(Instant::now());
        }
        self.stop();
    }

    fn send(&self, output: BackendOutput) {
        self.sink.send(output);
    }

    fn update(&self, update: Update) {
        self.send(BackendOutput::Portal(PortalUpdate::Shell(update)));
    }

    fn events(&self, events: Vec<ShortcutEvent>) {
        for event in events {
            self.send(BackendOutput::Event(event));
        }
    }

    /// Handles one message; `false` once stopped.
    fn handle(&mut self, message: Message) -> bool {
        match message {
            Message::Open(sink) => {
                self.sink = sink;
                self.open();
            }
            Message::Bindings(bindings) => self.bindings = bindings,
            Message::Bind => self.bind(),
            Message::Configure => self.configure(),
            Message::Stop => {
                self.stop();
                return false;
            }
            Message::Worker(id, message) => {
                if self.link.as_ref().is_some_and(|link| link.id == id) {
                    self.worker(message);
                }
            }
        }
        true
    }

    fn tick(&mut self, now: Instant) {
        let due = self.holds.due(now);
        self.events(due);
        if self.open_deadline.is_some_and(|deadline| deadline <= now) {
            self.open_deadline = None;
            self.retire();
            self.update(Update::OpenFailed(PortalOpenFailure::Timeout));
        }
    }

    /// Releases every hold, closes the session and ends the connection's threads.
    fn retire(&mut self) {
        let released = self.holds.release_all();
        self.events(released);
        if let Some(mut link) = self.link.take() {
            link.calls.signal();
            if let Some(portal) = link.portal.take() {
                zbus::block_on(portal.close());
            }
            link.stop.signal();
            for thread in link.threads {
                let _ = thread.join();
            }
        }
    }

    fn open(&mut self) {
        self.retire();
        self.next_id += 1;
        let id = self.next_id;
        let stop = Stop::default();
        let thread = spawn_worker(
            id,
            self.target.clone(),
            self.registered,
            stop.clone(),
            self.messages.clone(),
        );
        self.link = Some(Link {
            id,
            stop,
            calls: Stop::default(),
            portal: None,
            opened: false,
            threads: thread.into_iter().collect(),
        });
        self.open_deadline = Some(Instant::now() + OPEN_TIMEOUT);
    }

    fn stop(&mut self) {
        self.open_deadline = None;
        self.retire();
        self.send(BackendOutput::Status(BackendStatus::Stopped));
    }

    fn open_portal(&self) -> Option<Arc<Portal>> {
        self.link
            .as_ref()
            .filter(|link| link.opened)
            .and_then(|link| link.portal.clone())
    }

    fn bind(&mut self) {
        let Some(portal) = self.open_portal() else {
            self.update(Update::Bind(PortalBindOutcome::Failed));
            return;
        };
        let definitions = definitions(&self.bindings);
        self.call(move || async move { WorkerMessage::Bound(portal.bind(&definitions).await) });
    }

    fn configure(&mut self) {
        let Some(portal) = self.open_portal() else {
            return;
        };
        if portal.version < 2 {
            self.update(Update::ConfigureUnsupported);
            return;
        }
        self.call(move || async move { WorkerMessage::Configured(portal.configure().await) });
    }

    /// Runs a call on a thread of its own, until it answers or the connection is retired
    /// (a dialog the user keeps open is then given up).
    fn call<F>(&mut self, work: impl FnOnce() -> F + Send + 'static)
    where
        F: Future<Output = WorkerMessage>,
    {
        let Some(link) = self.link.as_mut() else {
            return;
        };
        let id = link.id;
        let stop = link.calls.clone();
        let messages = self.messages.clone();
        let spawned = thread::Builder::new()
            .name("portal-shortcuts-call".to_owned())
            .spawn(move || {
                if let Some(answer) = stop.run(work()) {
                    let _ = messages.send(Message::Worker(id, answer));
                }
            });
        match spawned {
            Ok(thread) => link.threads.push(thread),
            Err(_) => tracing::warn!("portal shortcuts: could not start a thread"),
        }
    }

    fn worker(&mut self, message: WorkerMessage) {
        match message {
            WorkerMessage::Opened {
                portal,
                registered,
                listed,
            } => {
                self.open_deadline = None;
                self.registered |= registered;
                let version = portal.version;
                if let Some(link) = self.link.as_mut() {
                    link.portal = Some(portal);
                    link.opened = true;
                }
                self.triggers.replace(&listed);
                self.update(Update::Opened {
                    version,
                    registered,
                    listed,
                });
            }
            WorkerMessage::OpenFailed(failure) => {
                self.open_deadline = None;
                tracing::info!(?failure, "portal shortcuts: the session did not open");
                self.update(Update::OpenFailed(failure));
            }
            // An answer about a session lost meanwhile is not reported (the loss was).
            WorkerMessage::Bound(_) | WorkerMessage::Configured(_)
                if !self.link.as_ref().is_some_and(|link| link.opened) => {}
            WorkerMessage::Bound(outcome) => {
                if let PortalBindOutcome::Bound(shortcuts) = &outcome {
                    self.triggers.replace(shortcuts);
                }
                self.update(Update::Bind(outcome));
            }
            WorkerMessage::Configured(offered) => {
                if !offered {
                    self.update(Update::ConfigureUnsupported);
                }
            }
            WorkerMessage::Signal(signal, at) => self.signal(signal, at),
        }
    }

    fn signal(&mut self, signal: Signal, now: Instant) {
        let opened = self.link.as_ref().is_some_and(|link| link.opened);
        match signal {
            Signal::Activated(action) if opened => {
                let events = self.holds.activated(action, now);
                self.events(events);
            }
            Signal::Deactivated(action) if opened => {
                let events = self.holds.deactivated(action, now);
                self.events(events);
            }
            Signal::Changed(shortcuts) if opened => {
                let released = changed(&mut self.triggers, &mut self.holds, &shortcuts);
                self.events(released);
                self.update(Update::Triggers(shortcuts));
            }
            Signal::Closed if opened => self.lost(PortalLoss::Closed),
            Signal::PortalLost if opened => self.lost(PortalLoss::PortalRestarted),
            Signal::PortalAppeared => self.update(Update::Available),
            _ => {}
        }
    }
}

impl Control {
    /// The session went away: every hold released, then reported.
    fn lost(&mut self, reason: PortalLoss) {
        if let Some(link) = self.link.as_mut() {
            link.opened = false;
            // A bind or a configure waiting on the lost session is given up.
            link.calls.signal();
        }
        let released = self.holds.release_all();
        self.events(released);
        tracing::info!(?reason, "portal shortcuts: the session was lost");
        self.update(Update::SessionLost(reason));
    }
}

/// A connection's worker: opens, reports, then forwards the session's signals (or, when the
/// open failed, the portal appearing) until stopped.
fn spawn_worker(
    id: u64,
    target: Target,
    registered_before: bool,
    stop: Stop,
    messages: mpsc::Sender<Message>,
) -> Option<JoinHandle<()>> {
    let worker_messages = messages.clone();
    let spawned = thread::Builder::new()
        .name("portal-shortcuts".to_owned())
        .spawn(move || {
            let messages = worker_messages;
            let report = |message: WorkerMessage| {
                let _ = messages.send(Message::Worker(id, message));
            };
            stop.run(async {
                let conn = match connect(&target).await {
                    Ok(conn) => conn,
                    Err(_) => {
                        report(WorkerMessage::OpenFailed(PortalOpenFailure::NoPortal));
                        return;
                    }
                };
                let signals = match open(&conn, registered_before).await {
                    Ok((portal, registered, listed)) => match portal.signals(&conn).await {
                        Ok(signals) => {
                            report(WorkerMessage::Opened {
                                portal: Arc::new(portal),
                                registered,
                                listed,
                            });
                            signals
                        }
                        Err(_) => {
                            report(WorkerMessage::OpenFailed(PortalOpenFailure::Failed));
                            return;
                        }
                    },
                    Err(failure) => {
                        report(WorkerMessage::OpenFailed(failure));
                        match owner_changes(&conn).await {
                            Ok(changes) => changes,
                            Err(_) => return,
                        }
                    }
                };
                let mut signals = signals;
                while let Some(signal) = signals.next().await {
                    report(WorkerMessage::Signal(signal, Instant::now()));
                }
            });
        });
    match spawned {
        Ok(thread) => Some(thread),
        Err(_) => {
            let _ = messages.send(Message::Worker(
                id,
                WorkerMessage::OpenFailed(PortalOpenFailure::Failed),
            ));
            None
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The back end
// ---------------------------------------------------------------------------------------------

/// The `GlobalShortcuts` portal back end ([`BackendKind::Portal`]).
pub struct PortalBackend {
    target: Target,
    bindings: Vec<(ShortcutAction, KeyCombo)>,
    running: Option<(mpsc::Sender<Message>, JoinHandle<()>)>,
}

impl fmt::Debug for PortalBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PortalBackend")
            .field("target", &self.target)
            .field("running", &self.running.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for PortalBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl PortalBackend {
    /// The back end on the session bus.
    #[must_use]
    pub fn new() -> Self {
        Self {
            target: Target::Session,
            bindings: Vec::new(),
            running: None,
        }
    }

    /// The back end on the bus at `address` (tests: a private bus with a fake portal).
    #[must_use]
    pub fn on_bus(address: &str) -> Self {
        Self {
            target: Target::Address(address.to_owned()),
            bindings: Vec::new(),
            running: None,
        }
    }

    fn tell(&self, message: Message) {
        if let Some((messages, _)) = &self.running {
            let _ = messages.send(message);
        }
    }
}

impl ShortcutBackend for PortalBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Portal
    }

    /// Starts the back end and opens the portal; when it runs already, opens the portal again
    /// on a new connection (core's recovery). The open's result is reported as `Opened` or
    /// `OpenFailed`: a portal that is missing is not an error of `start`.
    fn start(&mut self, sink: ShortcutSink) -> Result<(), BackendError> {
        if self.running.is_some() {
            self.tell(Message::Open(sink));
            return Ok(());
        }
        let (messages, inbox) = mpsc::channel();
        let control = Control {
            target: self.target.clone(),
            sink: sink.clone(),
            messages: messages.clone(),
            bindings: self.bindings.clone(),
            link: None,
            next_id: 0,
            open_deadline: None,
            holds: Holds::default(),
            triggers: Triggers::default(),
            registered: false,
        };
        sink.send(BackendOutput::Status(BackendStatus::Started(
            BackendKind::Portal,
        )));
        let thread = thread::Builder::new()
            .name("portal-shortcuts-control".to_owned())
            .spawn(move || control.run(&inbox))
            .map_err(|_| BackendError::StartFailed)?;
        self.running = Some((messages, thread));
        Ok(())
    }

    fn set_bindings(&mut self, bindings: &[(ShortcutAction, KeyCombo)]) {
        self.bindings = bindings.to_vec();
        self.tell(Message::Bindings(self.bindings.clone()));
    }

    /// The portal reports actions, not keys: the recorder reads the window's keys.
    fn capture(&mut self, _on: bool) {}

    fn stop(&mut self) {
        if let Some((messages, thread)) = self.running.take() {
            let _ = messages.send(Message::Stop);
            let _ = thread.join();
        }
    }

    fn portal_bind(&mut self) {
        self.tell(Message::Bind);
    }

    fn portal_configure(&mut self) {
        self.tell(Message::Configure);
    }
}

impl Drop for PortalBackend {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    const PTT: ShortcutAction = ShortcutAction::PushToTalk;
    const MUTE: ShortcutAction = ShortcutAction::ToggleMute;

    #[test]
    fn hold_release_waits_for_the_debounce() {
        let start = Instant::now();
        let mut holds = Holds::default();
        assert_eq!(holds.activated(PTT, start), [event(PTT, true)]);
        assert!(holds.deactivated(PTT, at(start, 100)).is_empty());
        assert_eq!(holds.next_deadline(), Some(at(start, 160)));
        assert!(holds.due(at(start, 159)).is_empty());
        assert_eq!(holds.due(at(start, 160)), [event(PTT, false)]);
        assert_eq!(holds.next_deadline(), None);
        assert!(holds.deactivated(PTT, at(start, 200)).is_empty());
        assert_eq!(holds.next_deadline(), None);
    }

    #[test]
    fn press_inside_the_debounce_cancels_the_release() {
        let start = Instant::now();
        let mut holds = Holds::default();
        holds.activated(PTT, start);
        holds.deactivated(PTT, at(start, 100));
        assert!(holds.activated(PTT, at(start, 110)).is_empty());
        assert!(holds.due(at(start, 1_000)).is_empty());
        assert_eq!(holds.held().collect::<Vec<_>>(), [PTT]);
    }

    #[test]
    fn toggle_releases_at_once_and_rearms() {
        let start = Instant::now();
        let mut holds = Holds::default();
        assert_eq!(holds.activated(MUTE, start), [event(MUTE, true)]);
        assert!(holds.activated(MUTE, at(start, 1_000)).is_empty());
        // 1.5 s after the last repeat, not the first press.
        assert!(holds.activated(MUTE, at(start, 2_400)).is_empty());
        assert_eq!(
            holds.activated(MUTE, at(start, 3_900)),
            [event(MUTE, false), event(MUTE, true)]
        );
        assert_eq!(
            holds.deactivated(MUTE, at(start, 4_000)),
            [event(MUTE, false)]
        );
        assert!(holds.deactivated(MUTE, at(start, 4_100)).is_empty());
    }

    #[test]
    fn release_all_includes_pending() {
        let start = Instant::now();
        let mut holds = Holds::default();
        holds.activated(PTT, start);
        holds.activated(MUTE, start);
        holds.deactivated(PTT, at(start, 10));
        assert_eq!(holds.release_all(), [event(MUTE, false), event(PTT, false)]);
        assert_eq!(holds.next_deadline(), None);
    }

    #[test]
    fn changed_releases_what_changed_or_went() {
        let start = Instant::now();
        let shortcut = |action, trigger: Option<&str>| PortalShortcut {
            action,
            trigger: trigger.map(str::to_owned),
        };
        let mut triggers = Triggers::default();
        triggers.replace(&[
            shortcut(MUTE, Some("CTRL+m")),
            shortcut(PTT, Some("F9")),
            shortcut(ShortcutAction::PushToMute, Some("F8")),
        ]);
        let mut holds = Holds::default();
        holds.activated(MUTE, start);
        holds.activated(PTT, start);
        holds.activated(ShortcutAction::PushToMute, start);
        let released = changed(
            &mut triggers,
            &mut holds,
            &[
                shortcut(PTT, Some("F10")),
                shortcut(ShortcutAction::PushToMute, None),
                shortcut(MUTE, Some("CTRL+m")),
            ],
        );
        assert_eq!(
            released,
            [event(PTT, false), event(ShortcutAction::PushToMute, false)]
        );
        assert_eq!(holds.held().collect::<Vec<_>>(), [MUTE]);
    }

    #[test]
    fn definitions_cover_every_global_action_with_its_trigger() {
        let combo = |key: &str, code: &str, global| KeyCombo {
            code: Some(code.to_owned()),
            key: key.to_owned(),
            ctrl: true,
            global,
            ..KeyCombo::default()
        };
        let definitions = definitions(&[
            (ShortcutAction::ToggleDeafen, combo("D", "KeyD", false)),
            (ShortcutAction::ToggleDeafen, combo("E", "KeyE", true)),
            (ShortcutAction::ToggleSoundboard, combo("B", "KeyB", true)),
        ]);
        let actions: Vec<ShortcutAction> = definitions.iter().map(|d| d.action).collect();
        assert_eq!(
            actions,
            [
                ShortcutAction::ToggleMute,
                ShortcutAction::ToggleDeafen,
                ShortcutAction::PushToTalk,
                ShortcutAction::PushToMute,
                ShortcutAction::ToggleVoiceActivity,
                ShortcutAction::Disconnect,
                ShortcutAction::VoiceToggleCamera,
                ShortcutAction::ToggleOverlay,
                ShortcutAction::QuickShareGame,
            ]
        );
        assert_eq!(definitions[0].preferred_trigger, None);
        assert_eq!(definitions[1].preferred_trigger.as_deref(), Some("CTRL+e"));
        assert!(!format!("{definitions:?}").contains("CTRL"));
    }

    #[test]
    fn errors_are_classified_as_the_original() {
        assert_eq!(
            classify_register_error(SERVICE_UNKNOWN, ""),
            RegisterFailure::Fatal(PortalOpenFailure::NoPortal)
        );
        assert_eq!(
            classify_register_error(UNKNOWN_METHOD, ""),
            RegisterFailure::Unregistered
        );
        assert_eq!(
            classify_register_error(PORTAL_FAILED, "App info not found for 'flaxative'"),
            RegisterFailure::Retry
        );
        assert_eq!(
            classify_register_error(
                PORTAL_FAILED,
                "Could not register app ID: Connection already associated with an application ID"
            ),
            RegisterFailure::AlreadyAssociated
        );
        assert_eq!(
            classify_open_error(UNKNOWN_INTERFACE),
            PortalOpenFailure::Unsupported
        );
        assert_eq!(
            classify_open_error(NAME_HAS_NO_OWNER),
            PortalOpenFailure::NoPortal
        );
        assert_eq!(classify_open_error(NO_REPLY), PortalOpenFailure::Timeout);
        assert_eq!(
            classify_open_error(PORTAL_NOT_ALLOWED),
            PortalOpenFailure::Identity
        );
        assert_eq!(classify_open_error("x.y"), PortalOpenFailure::Failed);
    }

    #[test]
    fn configure_unsupported_as_the_original() {
        let fdo = |error| {
            ashpd::Error::Portal(ashpd::PortalError::ZBus(zbus::Error::FDO(Box::new(error))))
        };
        assert!(configure_offered(&Ok(())));
        assert!(!configure_offered(&Err(ashpd::Error::RequiresVersion(
            2, 1
        ))));
        assert!(!configure_offered(&Err(ashpd::Error::Portal(
            ashpd::PortalError::Failed("no".to_owned())
        ))));
        assert!(!configure_offered(&Err(fdo(
            zbus::fdo::Error::UnknownMethod("no".to_owned())
        ))));
        assert!(!configure_offered(&Err(ashpd::Error::Zbus(
            zbus::Error::FDO(Box::new(zbus::fdo::Error::UnknownMethod("no".to_owned())))
        ))));
        // Any other failure: the dialog was asked for, nothing to report.
        assert!(configure_offered(&Err(fdo(
            zbus::fdo::Error::AccessDenied("no".to_owned())
        ))));
        assert!(configure_offered(&Err(ashpd::Error::Portal(
            ashpd::PortalError::NotFound("no".to_owned())
        ))));
    }
}
