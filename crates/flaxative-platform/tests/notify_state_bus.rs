//! Whether a notification sound may play on Linux (Desktop shell 23, spec §9,
//! `D/NotificationState.ts:197-244`): `notify::sound_allowed_on_bus` against a fake
//! notification server with the `Inhibited` property and a fake settings portal with GNOME's
//! `org.gnome.desktop.notifications show-banners`, on a private bus.
//!
//! The bus is a `dbus-daemon` with a configuration that activates nothing, so no notification
//! daemon or portal of the desktop is started or asked.
//!
//! Needs `dbus-daemon` (Debian/Ubuntu package `dbus`).
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use flaxative_platform::notify::sound_allowed_on_bus;
use zbus::{Connection, interface};
use zbus::{OwnedVariant, Variant};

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

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

/// A notification server with the `Inhibited` property (specification 1.3; KDE, GNOME, dunst
/// and mako's do-not-disturb modes set it).
struct FakeNotifications {
    inhibited: bool,
}

#[interface(name = "org.freedesktop.Notifications")]
impl FakeNotifications {
    #[zbus(property)]
    fn inhibited(&self) -> bool {
        self.inhibited
    }
}

/// A notification server without the property (specification 1.2).
struct OldNotifications;

#[interface(name = "org.freedesktop.Notifications")]
impl OldNotifications {
    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "fake".to_owned(),
            "flaxative-tests".to_owned(),
            "1.0".to_owned(),
            "1.2".to_owned(),
        )
    }
}

/// The settings portal, version 2 (`ReadOne`), with GNOME's `show-banners`.
struct FakeSettings {
    show_banners: bool,
}

#[interface(name = "org.freedesktop.portal.Settings")]
impl FakeSettings {
    fn read_one(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedVariant> {
        if (namespace, key) == ("org.gnome.desktop.notifications", "show-banners") {
            Ok(OwnedVariant::from(self.show_banners))
        } else {
            Err(zbus::fdo::Error::Failed(
                "Requested setting not found".into(),
            ))
        }
    }
}

/// The settings portal, version 1: only `Read`, whose answer is a variant in a variant.
struct OldSettings {
    show_banners: bool,
}

#[interface(name = "org.freedesktop.portal.Settings")]
impl OldSettings {
    fn read(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedVariant> {
        if (namespace, key) == ("org.gnome.desktop.notifications", "show-banners") {
            let inner = Variant::from(self.show_banners);
            Ok(Variant::Variant(Box::new(inner))
                .try_into()
                .expect("an owned value"))
        } else {
            Err(zbus::fdo::Error::Failed(
                "Requested setting not found".into(),
            ))
        }
    }
}

fn serve<T: zbus::object_server::Interface>(
    bus: &Bus,
    name: &str,
    path: &str,
    object: T,
) -> Connection {
    zbus::block_on(async {
        zbus::connection::Builder::address(bus.address.as_str())
            .serve_at(path, object)
            .name(name)
            .build()
            .await
    })
    .expect("the fake service is up")
}

#[test]
fn inhibited_true_blocks() {
    let bus = Bus::start();
    let _server = serve(
        &bus,
        NOTIFICATIONS,
        NOTIFICATIONS_PATH,
        FakeNotifications { inhibited: true },
    );
    assert!(!sound_allowed_on_bus(&bus.address));
}

#[test]
fn inhibited_false_allows() {
    let bus = Bus::start();
    let _server = serve(
        &bus,
        NOTIFICATIONS,
        NOTIFICATIONS_PATH,
        FakeNotifications { inhibited: false },
    );
    assert!(sound_allowed_on_bus(&bus.address));
}

#[test]
fn no_server_allows() {
    // Nothing on the bus: unknown is allowed, as the original.
    let bus = Bus::start();
    assert!(sound_allowed_on_bus(&bus.address));
    // A server without the property: unknown too.
    let _server = serve(&bus, NOTIFICATIONS, NOTIFICATIONS_PATH, OldNotifications);
    assert!(sound_allowed_on_bus(&bus.address));
}

#[test]
fn no_bus_allows() {
    let dir = tempfile::tempdir().expect("temp dir");
    let address = format!("unix:path={}", dir.path().join("absent").display());
    assert!(sound_allowed_on_bus(&address));
}

#[test]
fn gnome_banners_off_blocks() {
    let bus = Bus::start();
    let _server = serve(
        &bus,
        NOTIFICATIONS,
        NOTIFICATIONS_PATH,
        FakeNotifications { inhibited: false },
    );
    let _portal = serve(
        &bus,
        PORTAL,
        PORTAL_PATH,
        FakeSettings {
            show_banners: false,
        },
    );
    assert!(!sound_allowed_on_bus(&bus.address));
}

#[test]
fn gnome_banners_on_allows() {
    let bus = Bus::start();
    let _portal = serve(
        &bus,
        PORTAL,
        PORTAL_PATH,
        FakeSettings { show_banners: true },
    );
    assert!(sound_allowed_on_bus(&bus.address));
}

#[test]
fn gnome_banners_through_the_old_read() {
    let bus = Bus::start();
    let _portal = serve(
        &bus,
        PORTAL,
        PORTAL_PATH,
        OldSettings {
            show_banners: false,
        },
    );
    assert!(!sound_allowed_on_bus(&bus.address));
}
