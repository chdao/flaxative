//! Whether the session's screen is locked, and whether the machine is about to sleep, from
//! logind.
//!
//! [`watch_logind`] starts a thread that finds the session (`XDG_SESSION_ID`, else this
//! process's, else the user's graphical session) on logind and hands each [`LogindChange`]
//! to a callback: the session's `LockedHint` once and then each change, the session's
//! `Lock` / `Unlock` signals and the manager's `PrepareForSleep`. Two users:
//!
//! - the X11 overlay (spec §6.2): an override-redirect window can sit above an X11 screen
//!   locker, so [`watch`] reports `LockedHint` as [`SurfaceEvent::Locked`] and the runtime
//!   hides the overlay while it is `true`;
//! - the global shortcuts' session monitor on Linux (`shortcuts::session_linux`, #940): every
//!   held shortcut is let go when the screen locks or the machine suspends.
//!
//! Where logind or the session cannot be found it reports nothing and ends: the overlay then
//! shows as if unlocked, which the owner's checklist covers *(unverified per desktop)*. A
//! watch lost later ends too, the last value standing. Nothing is polled: the thread waits on
//! the bus's signals.

use std::io;
use std::pin::pin;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use futures_util::future::{Either, select};
use futures_util::stream::{self, BoxStream, StreamExt};
use zbus::{Connection, OwnedObjectPath, Proxy};

use super::{SurfaceEvent, WakeSlot};

const LOGIND_DESTINATION: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const MANAGER_INTERFACE: &str = "org.freedesktop.login1.Manager";
const SESSION_INTERFACE: &str = "org.freedesktop.login1.Session";
const USER_INTERFACE: &str = "org.freedesktop.login1.User";
/// The session property watched.
pub const LOCKED_HINT: &str = "LockedHint";
/// The session's signals watched.
pub const LOCK_SIGNAL: &str = "Lock";
pub const UNLOCK_SIGNAL: &str = "Unlock";
/// The manager's signal watched.
pub const PREPARE_FOR_SLEEP: &str = "PrepareForSleep";

/// Which logind to ask.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockBus {
    /// The system bus's, for the session `XDG_SESSION_ID` (or this process's).
    System,
    /// The logind on the bus at `address` (tests), for `session_id` or this process's.
    Address {
        address: String,
        session_id: Option<String>,
    },
}

/// What logind said.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LogindChange {
    /// The session's `LockedHint`: once when the watch starts, then each change.
    LockedHint(bool),
    /// The session's `Lock` signal: the screen locker was asked to lock.
    Lock,
    /// The session's `Unlock` signal: the screen locker was asked to unlock.
    Unlock,
    /// The manager's `PrepareForSleep`: `true` right before the machine suspends or
    /// hibernates, `false` when it is back.
    PrepareForSleep(bool),
}

/// A running [`watch_logind`]: stops its thread when dropped.
pub struct LogindWatch {
    stop: Arc<tokio::sync::Notify>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for LogindWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LogindWatch")
    }
}

impl Drop for LogindWatch {
    fn drop(&mut self) {
        // `notify_one` stores a permit: a watch not yet waiting still sees it.
        self.stop.notify_one();
        if let Some(thread) = self.thread.take() {
            // A panicked watch has nothing to clean up.
            let _ = thread.join();
        }
    }
}

/// The watch: [`SurfaceEvent::Locked`] values, each change once. Stops its thread when
/// dropped.
pub struct LockWatch {
    events: Receiver<bool>,
    _watch: LogindWatch,
}

impl std::fmt::Debug for LockWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LockWatch")
    }
}

impl LockWatch {
    /// What changed since the last call, oldest first.
    #[must_use]
    pub fn events(&self) -> Vec<SurfaceEvent> {
        self.events.try_iter().map(SurfaceEvent::Locked).collect()
    }

    /// The next change, waiting at most `timeout`; `None` when none came or the watch ended.
    #[must_use]
    pub fn next_timeout(&self, timeout: Duration) -> Option<SurfaceEvent> {
        match self.events.recv_timeout(timeout) {
            Ok(locked) => Some(SurfaceEvent::Locked(locked)),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
        }
    }
}

/// Starts watching the session's lock on `bus`.
///
/// # Errors
///
/// The thread could not be started.
pub fn watch(bus: LockBus) -> io::Result<LockWatch> {
    watch_waking(bus, WakeSlot::default())
}

/// [`watch`], calling `wake` after each change is queued (#1062: the overlay's runtime
/// blocks on one receiver and reads [`LockWatch::events`] when woken).
///
/// # Errors
///
/// The thread could not be started.
pub fn watch_waking(bus: LockBus, wake: WakeSlot) -> io::Result<LockWatch> {
    let (sender, events) = mpsc::channel::<bool>();
    let watch = watch_logind(bus, "flaxative-overlay-lock", move |change| {
        if let LogindChange::LockedHint(locked) = change {
            // The receiver is gone: the surface is going too.
            if sender.send(locked).is_ok() {
                wake.wake();
            }
        }
    })?;
    Ok(LockWatch {
        events,
        _watch: watch,
    })
}

/// Starts watching logind on `bus` on a thread named `name`, handing each change to
/// `deliver` (on that thread). `LockedHint` is handed over once at the start and then only
/// when it changes.
///
/// # Errors
///
/// The thread could not be started.
pub fn watch_logind(
    bus: LockBus,
    name: &str,
    deliver: impl Fn(LogindChange) + Send + 'static,
) -> io::Result<LogindWatch> {
    let (address, session_id) = match bus {
        LockBus::System => (
            None,
            std::env::var("XDG_SESSION_ID")
                .ok()
                .filter(|id| !id.is_empty()),
        ),
        LockBus::Address {
            address,
            session_id,
        } => (Some(address), session_id),
    };
    let stop = Arc::new(tokio::sync::Notify::new());
    let thread_stop = Arc::clone(&stop);
    let thread = thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            zbus::block_on(async {
                let run = pin!(run(address.as_deref(), session_id.as_deref(), &deliver));
                let stopped = pin!(thread_stop.notified());
                if let Either::Left((Err(error), _)) = select(run, stopped).await {
                    tracing::info!(%error, "no logind session state, not watched");
                }
            });
        })?;
    Ok(LogindWatch {
        stop,
        thread: Some(thread),
    })
}

/// Reports `LockedHint`, then its changes and the signals until the watch is lost.
async fn run(
    address: Option<&str>,
    session_id: Option<&str>,
    deliver: &(impl Fn(LogindChange) + Send),
) -> zbus::Result<()> {
    let connection = match address {
        Some(address) => zbus::connection::Builder::address(address).build().await?,
        None => Connection::system().await?,
    };
    let manager = Proxy::new(
        &connection,
        LOGIND_DESTINATION,
        LOGIND_PATH,
        MANAGER_INTERFACE,
    )
    .await?;
    let path = session_path(&connection, &manager, session_id).await?;
    let session = Proxy::new(&connection, LOGIND_DESTINATION, path, SESSION_INTERFACE).await?;
    let hints: BoxStream<'_, zbus::Result<LogindChange>> = session
        .receive_property_changed::<bool>(LOCKED_HINT)
        .await
        .then(|change| async move { change.get().await.map(LogindChange::LockedHint) })
        .boxed();
    let locks = session
        .receive_signal(LOCK_SIGNAL)
        .await?
        .map(|_| Ok(LogindChange::Lock))
        .boxed();
    let unlocks = session
        .receive_signal(UNLOCK_SIGNAL)
        .await?
        .map(|_| Ok(LogindChange::Unlock))
        .boxed();
    let sleeps = manager
        .receive_signal(PREPARE_FOR_SLEEP)
        .await?
        .map(|message| {
            message
                .body()
                .deserialize::<bool>()
                .map(LogindChange::PrepareForSleep)
        })
        .boxed();
    let mut changes = stream::select_all([hints, locks, unlocks, sleeps]);
    let mut last = session.get_property::<bool>(LOCKED_HINT).await?;
    deliver(LogindChange::LockedHint(last));
    while let Some(change) = changes.next().await {
        let change = change?;
        if let LogindChange::LockedHint(locked) = change {
            if locked == last {
                continue;
            }
            last = locked;
        }
        deliver(change);
    }
    tracing::info!("the logind watch ended");
    Ok(())
}

/// The session's object: by id when given, else this process's, else the user's graphical
/// session (a client started outside any session, by a user service).
async fn session_path(
    connection: &Connection,
    manager: &Proxy<'_>,
    session_id: Option<&str>,
) -> zbus::Result<OwnedObjectPath> {
    if let Some(id) = session_id
        && let Ok(path) = manager
            .call::<_, _, OwnedObjectPath>("GetSession", &(id,))
            .await
    {
        return Ok(path);
    }
    if let Ok(path) = manager
        .call::<_, _, OwnedObjectPath>("GetSessionByPID", &(std::process::id(),))
        .await
    {
        return Ok(path);
    }
    let user: OwnedObjectPath = manager.call("GetUserByPID", &(std::process::id(),)).await?;
    let user = Proxy::new(connection, LOGIND_DESTINATION, user, USER_INTERFACE).await?;
    let (id, path): (String, OwnedObjectPath) = user.get_property("Display").await?;
    if id.is_empty() || path.as_str() == "/" {
        return Err(zbus::Error::Failure(
            "the user has no graphical session".to_owned(),
        ));
    }
    Ok(path)
}
