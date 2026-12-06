//! The lock state the X11 overlay hides on (Overlay plan Task 8, spec §6.2): logind's
//! `LockedHint` of the session, watched by `overlay::lock_linux::watch`.
//!
//! logind is a fake on a private bus (`dbus-daemon` with a configuration that activates no
//! service), as `tests/shortcuts_evdev.rs` does: nothing reaches the system bus.
//!
//! Needs `dbus-daemon` (Debian/Ubuntu package `dbus`).
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use flaxative_platform::overlay::SurfaceEvent;
use flaxative_platform::overlay::lock_linux::{LockBus, LockWatch, watch};
use zbus::OwnedObjectPath;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, interface};

/// A private bus: the daemon is killed when this is dropped.
struct Bus {
    daemon: Child,
    address: String,
    _dir: tempfile::TempDir,
}

impl Bus {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        // No <servicedir>: nothing is activated.
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>system</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
            dir.path().display()
        );
        let config_path = dir.path().join("bus.conf");
        std::fs::write(&config_path, config).expect("write bus config");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config_path.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dbus-daemon runs (Debian/Ubuntu package `dbus`)");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("stdout"))
            .read_line(&mut address)
            .expect("the bus address");
        let address = address.trim().to_owned();
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self {
            daemon,
            address,
            _dir: dir,
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

const SESSION_PATH: &str = "/org/freedesktop/login1/session/c7";

/// `org.freedesktop.login1.Manager`: knows one session, `c7`.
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

    #[zbus(name = "GetSessionByPID")]
    fn get_session_by_pid(&self, _pid: u32) -> zbus::fdo::Result<OwnedObjectPath> {
        Err(zbus::fdo::Error::Failed(
            "PID does not belong to any known session".to_owned(),
        ))
    }
}

/// `org.freedesktop.login1.Session` with its `LockedHint` property.
struct Session {
    locked: bool,
}

#[interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property, name = "LockedHint")]
    fn locked_hint(&self) -> bool {
        self.locked
    }
}

struct FakeLogind {
    conn: Connection,
}

impl FakeLogind {
    fn start(bus: &Bus, locked: bool) -> Self {
        let conn = zbus::block_on(async {
            zbus::connection::Builder::address(bus.address.as_str())
                .serve_at("/org/freedesktop/login1", Manager)
                .serve_at(SESSION_PATH, Session { locked })
                .name("org.freedesktop.login1")
                .build()
                .await
        })
        .expect("the fake logind is up");
        Self { conn }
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
            let emitter: &SignalEmitter<'_> = session.signal_emitter();
            session
                .get()
                .await
                .locked_hint_changed(emitter)
                .await
                .expect("PropertiesChanged");
        });
    }
}

fn start(bus: &Bus, session_id: &str) -> LockWatch {
    watch(LockBus::Address {
        address: bus.address.clone(),
        session_id: Some(session_id.to_owned()),
    })
    .expect("the watch runs")
}

fn next(watch: &LockWatch) -> SurfaceEvent {
    watch
        .next_timeout(Duration::from_secs(10))
        .expect("a lock state")
}

#[test]
fn locked_hint_true_reports_locked() {
    let bus = Bus::start();
    let logind = FakeLogind::start(&bus, false);
    let watch = start(&bus, "c7");
    assert_eq!(next(&watch), SurfaceEvent::Locked(false), "the start value");
    logind.set_locked(true);
    assert_eq!(next(&watch), SurfaceEvent::Locked(true), "locked");
    logind.set_locked(true);
    logind.set_locked(false);
    // A repeated value is not reported again.
    assert_eq!(next(&watch), SurfaceEvent::Locked(false), "unlocked");
    assert!(watch.events().is_empty());

    // Locked when the watch starts.
    let watch = start(&bus, "c7");
    logind.set_locked(true);
    let first = next(&watch);
    let state = if first == SurfaceEvent::Locked(false) {
        next(&watch)
    } else {
        first
    };
    assert_eq!(state, SurfaceEvent::Locked(true));
    drop(watch);
}

#[test]
fn no_logind_reports_nothing() {
    // No logind on the bus.
    let bus = Bus::start();
    let watch = start(&bus, "c7");
    assert_eq!(watch.next_timeout(Duration::from_millis(500)), None);
    assert!(watch.events().is_empty());
    drop(watch);

    // logind without a session for this process.
    let _logind = FakeLogind::start(&bus, true);
    let watch = start(&bus, "c9");
    assert_eq!(watch.next_timeout(Duration::from_millis(500)), None);
    drop(watch);

    // No bus at all.
    let watch = watch_unreachable();
    assert_eq!(watch.next_timeout(Duration::from_millis(500)), None);
}

fn watch_unreachable() -> LockWatch {
    let dir = tempfile::tempdir().expect("temp dir");
    let address = format!("unix:path={}", dir.path().join("nobody").display());
    watch(LockBus::Address {
        address,
        session_id: None,
    })
    .expect("the watch runs")
}
