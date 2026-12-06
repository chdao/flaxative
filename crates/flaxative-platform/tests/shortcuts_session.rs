//! The Linux session monitor of the global shortcuts (#940): logind's lock and
//! `PrepareForSleep`, and the screen saver's `ActiveChanged`, reach the back end's sink as
//! `BackendOutput::Session`, so core lets go of every held shortcut.
//!
//! logind and the screen saver are fakes on a private bus (`dbus-daemon` with a configuration
//! that activates no service), as `tests/overlay_lock.rs` does: nothing reaches the system or
//! the session bus. Needs `dbus-daemon` (Debian/Ubuntu package `dbus`).
#![cfg(target_os = "linux")]

#[path = "common/private_bus.rs"]
#[allow(
    dead_code,
    reason = "the shared private bus has helpers this test does not use"
)]
mod private_bus;

use std::sync::mpsc::Receiver;
use std::time::Duration;

use flaxative_core::shell::{BackendKind, BackendStatus, SessionEvent};
use flaxative_platform::overlay::lock_linux::{LockBus, LogindChange};
use flaxative_platform::shortcuts::session_linux::{
    Monitored, ScreenSaverBus, SessionBuses, SessionSignal, SessionTracker, monitor,
};
use flaxative_platform::shortcuts::{BackendOutput, FakeBackend, ShortcutBackend, ShortcutSink};
use private_bus::Bus;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedObjectPath, interface};

const SESSION_PATH: &str = "/org/freedesktop/login1/session/c7";

/// `org.freedesktop.login1.Manager`: knows one session, `c7`; sends `PrepareForSleep`.
struct Manager;

#[interface(name = "org.freedesktop.login1.Manager")]
impl Manager {
    #[zbus(name = "GetSession")]
    fn get_session(&self, id: String) -> zbus::fdo::Result<OwnedObjectPath> {
        if id == "c7" {
            Ok(OwnedObjectPath::try_from(SESSION_PATH).expect("path"))
        } else {
            Err(zbus::fdo::Error::Failed(format!("No session '{id}' known")))
        }
    }

    #[zbus(signal, name = "PrepareForSleep")]
    async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
}

/// `org.freedesktop.login1.Session`: `LockedHint`, `Lock` and `Unlock`.
struct Session {
    locked: bool,
}

#[interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property, name = "LockedHint")]
    fn locked_hint(&self) -> bool {
        self.locked
    }

    #[zbus(signal, name = "Lock")]
    async fn lock(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "Unlock")]
    async fn unlock(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// `org.freedesktop.ScreenSaver`, as KDE serves it.
struct ScreenSaver;

#[interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaver {
    #[zbus(signal, name = "ActiveChanged")]
    async fn active_changed(emitter: &SignalEmitter<'_>, active: bool) -> zbus::Result<()>;
}

/// `org.gnome.ScreenSaver`, as GNOME serves it.
struct GnomeScreenSaver;

#[interface(name = "org.gnome.ScreenSaver")]
impl GnomeScreenSaver {
    #[zbus(signal, name = "ActiveChanged")]
    async fn active_changed(emitter: &SignalEmitter<'_>, active: bool) -> zbus::Result<()>;
}

struct Fakes {
    conn: Connection,
}

impl Fakes {
    fn start(bus: &Bus) -> Self {
        let conn = zbus::block_on(async {
            zbus::connection::Builder::address(bus.address.as_str())
                .serve_at("/org/freedesktop/login1", Manager)
                .serve_at(SESSION_PATH, Session { locked: false })
                .serve_at("/org/freedesktop/ScreenSaver", ScreenSaver)
                .serve_at("/org/gnome/ScreenSaver", GnomeScreenSaver)
                .name("org.freedesktop.login1")
                .build()
                .await
        })
        .expect("the fakes are up");
        Self { conn }
    }

    fn emitter(&self, path: &'static str) -> SignalEmitter<'static> {
        SignalEmitter::new(&self.conn, path).expect("emitter")
    }

    fn sleep(&self, start: bool) {
        let emitter = self.emitter("/org/freedesktop/login1");
        zbus::block_on(Manager::prepare_for_sleep(&emitter, start)).expect("PrepareForSleep");
    }

    fn lock_signal(&self) {
        zbus::block_on(Session::lock(&self.emitter(SESSION_PATH))).expect("Lock");
    }

    fn unlock_signal(&self) {
        zbus::block_on(Session::unlock(&self.emitter(SESSION_PATH))).expect("Unlock");
    }

    fn set_locked(&self, locked: bool) {
        zbus::block_on(async {
            let session = self
                .conn
                .object_server()
                .interface::<_, Session>(SESSION_PATH)
                .await
                .expect("the session");
            session.get_mut().await.locked = locked;
            session
                .get()
                .await
                .locked_hint_changed(session.signal_emitter())
                .await
                .expect("PropertiesChanged");
        });
    }

    fn screensaver(&self, active: bool) {
        let emitter = self.emitter("/org/freedesktop/ScreenSaver");
        zbus::block_on(ScreenSaver::active_changed(&emitter, active)).expect("ActiveChanged");
    }

    fn gnome_screensaver(&self, active: bool) {
        let emitter = self.emitter("/org/gnome/ScreenSaver");
        zbus::block_on(GnomeScreenSaver::active_changed(&emitter, active)).expect("ActiveChanged");
    }
}

fn buses(bus: &Bus) -> SessionBuses {
    SessionBuses {
        logind: Some(LockBus::Address {
            address: bus.address.clone(),
            session_id: Some("c7".to_owned()),
        }),
        screensaver: ScreenSaverBus::Address(bus.address.clone()),
    }
}

fn next(outputs: &Receiver<BackendOutput>) -> BackendOutput {
    outputs
        .recv_timeout(Duration::from_secs(10))
        .expect("an output")
}

fn none(outputs: &Receiver<BackendOutput>) {
    assert_eq!(
        outputs.recv_timeout(Duration::from_millis(300)).ok(),
        None,
        "nothing more"
    );
}

/// Waits until both watches are subscribed: a lock and an unlock come back.
fn settle(fakes: &Fakes, outputs: &Receiver<BackendOutput>) {
    // logind's start value (unlocked) is not reported. Its subscriptions are made before it
    // reads that value, so once a hint change comes back the signals are watched too.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        fakes.set_locked(true);
        if outputs.recv_timeout(Duration::from_millis(200)).is_ok() {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "logind never watched");
    }
    fakes.set_locked(false);
    assert_eq!(
        next(outputs),
        BackendOutput::Session(SessionEvent::Unlocked)
    );
    loop {
        fakes.screensaver(true);
        if outputs.recv_timeout(Duration::from_millis(200)).is_ok() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the screen saver never watched"
        );
    }
    fakes.screensaver(false);
    assert_eq!(
        next(outputs),
        BackendOutput::Session(SessionEvent::Unlocked)
    );
    none(outputs);
}

#[test]
fn lock_and_suspend_reach_the_sink() {
    let bus = Bus::start();
    let fakes = Fakes::start(&bus);
    let (sink, outputs) = ShortcutSink::channel();
    let watch = monitor(buses(&bus), sink).expect("the monitor runs");
    settle(&fakes, &outputs);

    // Suspend: let go, every time; waking up says nothing.
    fakes.sleep(true);
    assert_eq!(
        next(&outputs),
        BackendOutput::Session(SessionEvent::Suspending)
    );
    fakes.sleep(false);
    none(&outputs);

    // logind's `Lock` signal, then the locker's `LockedHint`: one lock.
    fakes.lock_signal();
    assert_eq!(next(&outputs), BackendOutput::Session(SessionEvent::Locked));
    fakes.set_locked(true);
    none(&outputs);
    fakes.unlock_signal();
    assert_eq!(
        next(&outputs),
        BackendOutput::Session(SessionEvent::Unlocked)
    );
    fakes.set_locked(false);
    none(&outputs);

    // GNOME's screen saver.
    fakes.gnome_screensaver(true);
    assert_eq!(next(&outputs), BackendOutput::Session(SessionEvent::Locked));
    fakes.gnome_screensaver(false);
    assert_eq!(
        next(&outputs),
        BackendOutput::Session(SessionEvent::Unlocked)
    );

    // Stopped: nothing more.
    drop(watch);
    fakes.sleep(true);
    none(&outputs);
}

#[test]
fn no_logind_and_no_screensaver_report_nothing() {
    let bus = Bus::start();
    let (sink, outputs) = ShortcutSink::channel();
    let watch = monitor(buses(&bus), sink).expect("the monitor runs");
    none(&outputs);
    drop(watch);

    // No bus at all.
    let dir = tempfile::tempdir().expect("temp dir");
    let address = format!("unix:path={}", dir.path().join("nobody").display());
    let (sink, outputs) = ShortcutSink::channel();
    let watch = monitor(
        SessionBuses {
            logind: Some(LockBus::Address {
                address: address.clone(),
                session_id: None,
            }),
            screensaver: ScreenSaverBus::Address(address),
        },
        sink,
    )
    .expect("the monitor runs");
    none(&outputs);
    drop(watch);
}

#[test]
fn the_monitor_runs_while_the_back_end_does() {
    let bus = Bus::start();
    let fakes = Fakes::start(&bus);
    let (backend, control) = FakeBackend::new(BackendKind::XRecord);
    let mut monitored = Monitored::new(Box::new(backend), buses(&bus));
    assert_eq!(monitored.kind(), BackendKind::XRecord);
    let (sink, outputs) = ShortcutSink::channel();
    monitored.start(sink).expect("started");
    assert!(monitored.monitoring());
    assert_eq!(
        next(&outputs),
        BackendOutput::Status(BackendStatus::Started(BackendKind::XRecord))
    );
    settle(&fakes, &outputs);
    fakes.sleep(true);
    assert_eq!(
        next(&outputs),
        BackendOutput::Session(SessionEvent::Suspending)
    );
    monitored.stop();
    assert!(!monitored.monitoring());
    assert_eq!(
        next(&outputs),
        BackendOutput::Status(BackendStatus::Stopped)
    );
    fakes.sleep(true);
    none(&outputs);
    drop(control);
}

#[test]
fn tracker_reports_changes_only() {
    let mut tracker = SessionTracker::default();
    let logind = |change| SessionSignal::Logind(change);
    assert_eq!(
        tracker.update(logind(LogindChange::LockedHint(false))),
        None
    );
    assert_eq!(
        tracker.update(logind(LogindChange::Lock)),
        Some(SessionEvent::Locked)
    );
    assert_eq!(tracker.update(SessionSignal::ScreenSaver(true)), None);
    assert_eq!(tracker.update(logind(LogindChange::LockedHint(true))), None);
    assert_eq!(
        tracker.update(logind(LogindChange::PrepareForSleep(true))),
        Some(SessionEvent::Suspending),
        "a suspend while locked is still let go of"
    );
    assert_eq!(
        tracker.update(logind(LogindChange::PrepareForSleep(false))),
        None
    );
    assert_eq!(
        tracker.update(SessionSignal::ScreenSaver(false)),
        Some(SessionEvent::Unlocked)
    );
    assert_eq!(tracker.update(logind(LogindChange::Unlock)), None);
    assert_eq!(
        tracker.update(logind(LogindChange::LockedHint(false))),
        None
    );
}
