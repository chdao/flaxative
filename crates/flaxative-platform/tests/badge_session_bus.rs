//! The Linux launcher badge (Desktop shell 23, spec §9): what `LauncherBadge` emits on a
//! private session bus, as a dock or task manager would hear it.
//!
//! The listener is a fake LauncherEntry consumer: it subscribes to
//! `com.canonical.Unity.LauncherEntry.Update` from any path, as Plasma's task manager does
//! (`smartlauncherbackend.cpp`, `Backend::setupUnity`), and records each signal. The bus is a
//! `dbus-daemon` with a configuration that activates nothing, so the desktop's own dock never
//! sees these badges.
//!
//! Needs `dbus-daemon` (Debian/Ubuntu package `dbus`).
#![cfg(all(unix, not(target_os = "macos")))]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use flaxative_core::shell::BadgeState;
use flaxative_platform::badge::{
    Badge, FakeBadge, LAUNCHER_ENTRY_INTERFACE, LAUNCHER_URI, LauncherBadge, launcher_entry_path,
};
use futures_util::StreamExt;
use zbus::MatchRule;
use zbus::OwnedVariant;
use zbus::message::Type;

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
  <type>session</type>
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

/// An `Update` signal as the listener heard it.
#[derive(Debug)]
struct Heard {
    path: String,
    uri: String,
    properties: HashMap<String, OwnedVariant>,
}

impl Heard {
    fn count(&self) -> i64 {
        i64::try_from(&self.properties["count"]).expect("count is an int64 (`x`)")
    }

    fn flag(&self, key: &str) -> bool {
        bool::try_from(&self.properties[key]).expect("a boolean")
    }
}

/// Listens for `Update` from any path on `address`, as Plasma does; returns once subscribed.
fn fake_launcher_listener(address: &str) -> mpsc::Receiver<Heard> {
    let (heard_tx, heard_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let address = address.to_owned();
    std::thread::spawn(move || {
        zbus::block_on(async move {
            let connection = zbus::connection::Builder::address(address.as_str())
                .build()
                .await
                .expect("connect to the private bus");
            let rule = MatchRule::builder()
                .msg_type(Type::Signal)
                .interface(LAUNCHER_ENTRY_INTERFACE)
                .member("Update")
                .build()
                .expect("a match rule");
            let mut signals = zbus::MessageStream::for_match_rule(rule, &connection, None)
                .await
                .expect("subscribe");
            ready_tx.send(()).expect("ready");
            while let Some(Ok(signal)) = signals.next().await {
                let path = signal
                    .header()
                    .path()
                    .map(|path| path.as_str().to_owned())
                    .unwrap_or_default();
                let (uri, properties): (String, HashMap<String, OwnedVariant>) = signal
                    .body()
                    .deserialize()
                    .expect("the signature is `sa{sv}`");
                if heard_tx
                    .send(Heard {
                        path,
                        uri,
                        properties,
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
    });
    ready_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the listener is up");
    heard_rx
}

#[test]
fn count_dot_and_none_signals() {
    let bus = Bus::start();
    let heard = fake_launcher_listener(&bus.address);
    let badge = LauncherBadge::on_bus(&bus.address);

    badge.set(BadgeState::Count(3));
    badge.set(BadgeState::Dot);
    badge.set(BadgeState::None);
    badge.set(BadgeState::Count(42));

    let signals: Vec<Heard> = (0..4)
        .map(|_| {
            heard
                .recv_timeout(Duration::from_secs(10))
                .expect("an Update signal")
        })
        .collect();
    for signal in &signals {
        assert_eq!(signal.uri, LAUNCHER_URI);
        assert_eq!(signal.uri, "application://flaxative.desktop");
        assert_eq!(signal.path, launcher_entry_path(LAUNCHER_URI));
        assert!(!signal.flag("urgent"), "{signal:?}");
    }
    // A count: shown.
    assert_eq!(signals[0].count(), 3);
    assert!(signals[0].flag("count-visible"));
    // A dot: the original sets the badge count to 0 on Linux (`D/IpcHandlers.ts:181-190`,
    // `app.setBadgeCount(Math.max(badge, 0))`); the tray shows the dot.
    assert_eq!(signals[1].count(), 0);
    assert!(!signals[1].flag("count-visible"));
    // None: hidden.
    assert_eq!(signals[2].count(), 0);
    assert!(!signals[2].flag("count-visible"));
    assert_eq!(signals[3].count(), 42);
    assert!(signals[3].flag("count-visible"));
}

#[test]
fn no_bus_is_not_fatal() {
    // A bus that is not there: setting the badge logs and goes on.
    let dir = tempfile::tempdir().expect("temp dir");
    let address = format!("unix:path={}", dir.path().join("absent").display());
    let badge = LauncherBadge::on_bus(&address);
    badge.set(BadgeState::Count(1));
    badge.set(BadgeState::None);
}

#[test]
fn fake_records_what_was_set() {
    let fake = FakeBadge::default();
    let badge: Box<dyn Badge> = Box::new(fake.clone());
    badge.set(BadgeState::Count(2));
    badge.set(BadgeState::Dot);
    badge.reapply();
    assert_eq!(fake.states(), [BadgeState::Count(2), BadgeState::Dot]);
    assert_eq!(fake.reapplied(), 1);
    assert_eq!(fake.current(), BadgeState::Dot);
}
