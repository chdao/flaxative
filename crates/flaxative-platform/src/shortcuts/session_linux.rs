//! The session monitor of the Linux back ends (#940, spec §3 row 76): every held shortcut is
//! let go when the screen locks or the machine suspends, as the original does
//! (`D/GlobalShortcutsIpc.ts:156-170`: Electron's `suspend` and `lock-screen`, and the
//! portal's screen-saver state, `N/linux-portals/src/session_monitor.rs`). The Windows hook
//! has its own (session and power notifications); direct input stops by itself while its
//! logind session is inactive (Desktop shell 29).
//!
//! What is watched, each on a bus of its own, neither polled:
//!
//! - logind on the system bus ([`crate::overlay::lock_linux::watch_logind`]): the session's
//!   `LockedHint` and its `Lock` / `Unlock` signals, the manager's `PrepareForSleep`;
//! - the screen saver on the session bus: `ActiveChanged` of `org.freedesktop.ScreenSaver`
//!   (KDE, Xfce, and most others) and `org.gnome.ScreenSaver` (GNOME).
//!
//! [`SessionTracker`] turns what they say into [`SessionEvent`]s: one lock state for all of
//! them (any of them saying "locked" locks, any saying "unlocked" unlocks), reported only
//! when it changes; `PrepareForSleep(true)` is [`SessionEvent::Suspending`]. Where a bus or
//! logind is missing that part reports nothing.
//!
//! [`Monitored`] puts a monitor next to a back end: it starts with the back end's first
//! successful `start` and stops before the back end does. [`super::system_backend`] wraps the
//! XRecord and portal back ends in it.

use std::io;
use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use flaxative_core::shell::{BackendKind, KeyCombo, SessionEvent, ShortcutAction};
use futures_util::StreamExt;
use futures_util::future::{Either, select};
use zbus::MatchRule;
use zbus::message::Type as MessageType;

use super::{BackendError, BackendOutput, ShortcutBackend, ShortcutSink};
use crate::overlay::lock_linux::{self, LockBus, LogindChange, LogindWatch};

/// The screen savers' interfaces whose `ActiveChanged(bool)` is watched.
pub const SCREENSAVER_INTERFACES: [&str; 2] =
    ["org.freedesktop.ScreenSaver", "org.gnome.ScreenSaver"];

/// The screen savers' signal.
pub const ACTIVE_CHANGED: &str = "ActiveChanged";

/// What a monitor hears, from either bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionSignal {
    Logind(LogindChange),
    /// A screen saver's `ActiveChanged`.
    ScreenSaver(bool),
}

/// The lock state of the session from every source, and what to report of each signal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionTracker {
    locked: bool,
}

impl SessionTracker {
    /// What the store is told of `signal`, if anything.
    pub fn update(&mut self, signal: SessionSignal) -> Option<SessionEvent> {
        let locked = match signal {
            SessionSignal::Logind(LogindChange::PrepareForSleep(true)) => {
                return Some(SessionEvent::Suspending);
            }
            SessionSignal::Logind(LogindChange::PrepareForSleep(false)) => return None,
            SessionSignal::Logind(LogindChange::LockedHint(locked))
            | SessionSignal::ScreenSaver(locked) => locked,
            SessionSignal::Logind(LogindChange::Lock) => true,
            SessionSignal::Logind(LogindChange::Unlock) => false,
        };
        if locked == self.locked {
            return None;
        }
        self.locked = locked;
        Some(if locked {
            SessionEvent::Locked
        } else {
            SessionEvent::Unlocked
        })
    }
}

/// Where the screen savers are asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenSaverBus {
    /// The session bus.
    Session,
    /// The bus at this address (tests).
    Address(String),
    /// Nowhere.
    None,
}

/// Where a monitor listens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionBuses {
    pub logind: Option<LockBus>,
    pub screensaver: ScreenSaverBus,
}

impl SessionBuses {
    /// The system bus's logind and the session bus's screen savers.
    #[must_use]
    pub const fn system() -> Self {
        Self {
            logind: Some(LockBus::System),
            screensaver: ScreenSaverBus::Session,
        }
    }
}

/// A running monitor: stops its threads when dropped.
pub struct SessionMonitor {
    _logind: Option<LogindWatch>,
    screensaver: Option<ScreenSaverWatch>,
}

impl std::fmt::Debug for SessionMonitor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionMonitor")
    }
}

impl Drop for SessionMonitor {
    fn drop(&mut self) {
        self.screensaver.take();
    }
}

/// Starts a monitor on `buses`, sending what [`SessionTracker`] makes of it to `sink` as
/// [`BackendOutput::Session`].
///
/// # Errors
///
/// A thread could not be started.
pub fn monitor(buses: SessionBuses, sink: ShortcutSink) -> io::Result<SessionMonitor> {
    let tracker = Arc::new(Mutex::new(SessionTracker::default()));
    let deliver = move |signal: SessionSignal| {
        let event = tracker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .update(signal);
        if let Some(event) = event {
            sink.send(BackendOutput::Session(event));
        }
    };
    let deliver = Arc::new(deliver);
    let logind = match buses.logind {
        Some(bus) => {
            let deliver = Arc::clone(&deliver);
            Some(lock_linux::watch_logind(
                bus,
                "flaxative-shortcuts-logind",
                move |change| deliver(SessionSignal::Logind(change)),
            )?)
        }
        None => None,
    };
    let screensaver = match buses.screensaver {
        ScreenSaverBus::None => None,
        ScreenSaverBus::Session => Some(ScreenSaverWatch::start(None, deliver)?),
        ScreenSaverBus::Address(address) => Some(ScreenSaverWatch::start(Some(address), deliver)?),
    };
    Ok(SessionMonitor {
        _logind: logind,
        screensaver,
    })
}

/// The screen savers' `ActiveChanged`, on a thread.
struct ScreenSaverWatch {
    stop: Arc<tokio::sync::Notify>,
    thread: Option<JoinHandle<()>>,
}

impl ScreenSaverWatch {
    fn start(
        address: Option<String>,
        deliver: Arc<impl Fn(SessionSignal) + Send + Sync + 'static>,
    ) -> io::Result<Self> {
        let stop = Arc::new(tokio::sync::Notify::new());
        let thread_stop = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("flaxative-shortcuts-screensaver".to_owned())
            .spawn(move || {
                zbus::block_on(async {
                    let run = pin!(watch_screensavers(address.as_deref(), &*deliver));
                    let stopped = pin!(thread_stop.notified());
                    if let Either::Left((Err(error), _)) = select(run, stopped).await {
                        tracing::info!(%error, "no screen saver state, not watched");
                    }
                });
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for ScreenSaverWatch {
    fn drop(&mut self) {
        // `notify_one` stores a permit: a watch not yet waiting still sees it.
        self.stop.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Hands each screen saver's `ActiveChanged` to `deliver` until the bus is lost. Whichever
/// service sends it (none needs to exist when the watch starts).
async fn watch_screensavers(
    address: Option<&str>,
    deliver: &(impl Fn(SessionSignal) + Sync),
) -> zbus::Result<()> {
    let connection = match address {
        Some(address) => zbus::connection::Builder::address(address).build().await?,
        None => zbus::Connection::session().await?,
    };
    let mut streams = Vec::new();
    for interface in SCREENSAVER_INTERFACES {
        let rule = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .interface(interface)
            .member(ACTIVE_CHANGED)
            .build()?;
        streams.push(zbus::MessageStream::for_match_rule(rule, &connection, None).await?);
    }
    let mut signals = futures_util::stream::select_all(streams);
    while let Some(message) = signals.next().await {
        let Ok(message) = message else {
            continue;
        };
        if let Ok(active) = message.body().deserialize::<bool>() {
            deliver(SessionSignal::ScreenSaver(active));
        }
    }
    tracing::info!("the screen saver watch ended");
    Ok(())
}

/// A back end with a [`SessionMonitor`] next to it (see the module's documentation). The
/// monitor sends on the sink of the back end's first successful start and is dropped before
/// the back end stops, so nothing is sent after the back end's `Stopped`.
pub struct Monitored {
    inner: Box<dyn ShortcutBackend>,
    buses: SessionBuses,
    monitor: Option<SessionMonitor>,
}

impl Monitored {
    /// `inner` with a monitor on `buses`.
    #[must_use]
    pub fn new(inner: Box<dyn ShortcutBackend>, buses: SessionBuses) -> Self {
        Self {
            inner,
            buses,
            monitor: None,
        }
    }

    /// Whether the monitor runs.
    #[must_use]
    pub const fn monitoring(&self) -> bool {
        self.monitor.is_some()
    }
}

impl ShortcutBackend for Monitored {
    fn kind(&self) -> BackendKind {
        self.inner.kind()
    }

    fn start(&mut self, sink: ShortcutSink) -> Result<(), BackendError> {
        self.inner.start(sink.clone())?;
        if self.monitor.is_none() {
            match monitor(self.buses.clone(), sink) {
                Ok(monitor) => self.monitor = Some(monitor),
                // The shortcuts work; only a lock or a suspend would not let go of them.
                Err(error) => tracing::warn!(%error, "global shortcuts: no session monitor"),
            }
        }
        Ok(())
    }

    fn set_bindings(&mut self, bindings: &[(ShortcutAction, KeyCombo)]) {
        self.inner.set_bindings(bindings);
    }

    fn capture(&mut self, on: bool) {
        self.inner.capture(on);
    }

    fn stop(&mut self) {
        self.monitor = None;
        self.inner.stop();
    }

    fn portal_bind(&mut self) {
        self.inner.portal_bind();
    }

    fn portal_configure(&mut self) {
        self.inner.portal_configure();
    }
}
