//! `appearance::AppearanceReader` (#1201, #1227) against a fake `org.freedesktop.portal.Settings`
//! on a private bus, in the manner of `save_dialog_bus.rs`: the reader's own D-Bus code, so
//! what is proven is what the client runs on Linux.
//!
//! - each `color-scheme` value (0 no preference, 1 dark, 2 light), an unknown number (no
//!   preference, as the portal documents), a value of another type (unknown);
//! - a live `SettingChanged`;
//! - no portal on the bus: both unknown;
//! - a key the portal does not have: unknown;
//! - reduced motion on, off and unknown, from each key the desktops answer
//!   (`org.freedesktop.appearance reduced-motion`, GNOME's `enable-animations`, KDE's
//!   `AnimationDurationFactor`);
//! - a portal older than version 2 (`Read` only, its value inside two variants).
//!
//! Nothing can reach the desktop: each test's reader is handed the private bus's address
//! (`Source::Bus`); the session bus is never asked, and no environment is changed. The bus
//! activates no service. Needs `dbus-daemon` (Debian/Ubuntu package `dbus`).
#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flaxative_platform::appearance::{AppearanceReader, Source};
use iced::theme::Mode;
use tokio::sync::watch;
use zbus::wire::{OwnedVariant, Variant};
use zbus::{Connection, interface};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";

#[path = "common/private_bus.rs"]
mod private_bus;

use private_bus::Bus;

/// A reader of `bus`'s portal, once its first reads are done.
fn reader(bus: &Bus) -> AppearanceReader {
    let reader = AppearanceReader::start(Source::Bus(bus.address.clone()));
    assert!(
        reader.wait_read(Duration::from_secs(10)),
        "the first reads end"
    );
    reader
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.portal.Error")]
enum PortalError {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotFound(String),
}

type Values = Arc<Mutex<HashMap<(String, String), OwnedVariant>>>;

fn lookup(values: &Values, namespace: &str, key: &str) -> Result<OwnedVariant, PortalError> {
    values
        .lock()
        .expect("values")
        .get(&(namespace.to_owned(), key.to_owned()))
        .and_then(|value| value.try_clone().ok())
        .ok_or_else(|| PortalError::NotFound("Requested setting not found".to_owned()))
}

/// The portal of version 2: `ReadOne`, as `xdg-desktop-portal` 1.17 and later.
struct Settings(Values);

#[interface(name = "org.freedesktop.portal.Settings")]
impl Settings {
    async fn read_one(&self, namespace: String, key: String) -> Result<OwnedVariant, PortalError> {
        lookup(&self.0, &namespace, &key)
    }
}

/// A portal of version 1: only `Read`, which answers the value inside a second variant.
struct OldSettings(Values);

#[interface(name = "org.freedesktop.portal.Settings")]
impl OldSettings {
    async fn read(&self, namespace: String, key: String) -> Result<OwnedVariant, PortalError> {
        let value = lookup(&self.0, &namespace, &key)?;
        OwnedVariant::try_from(Variant::Variant(Box::new(Variant::from(value))))
            .map_err(PortalError::ZBus)
    }
}

/// A fake portal on `bus` serving `values`; `old`: version 1.
struct Portal {
    connection: Connection,
    values: Values,
}

impl Portal {
    fn serve(bus: &Bus, values: &[(&str, &str, Variant<'static>)], old: bool) -> Self {
        let values: Values = Arc::new(Mutex::new(
            values
                .iter()
                .map(|(namespace, key, value)| {
                    (
                        ((*namespace).to_owned(), (*key).to_owned()),
                        OwnedVariant::try_from(value.try_clone().expect("clone")).expect("owned"),
                    )
                })
                .collect(),
        ));
        let connection = bus.connect();
        zbus::block_on(async {
            let server = connection.object_server();
            let served = if old {
                server
                    .at(PATH, OldSettings(Arc::clone(&values)))
                    .await
                    .map(drop)
            } else {
                server
                    .at(PATH, Settings(Arc::clone(&values)))
                    .await
                    .map(drop)
            };
            served.expect("serve the settings");
            connection.request_name(PORTAL).await.expect("own the name");
        });
        Self { connection, values }
    }

    /// The desktop changes `key` of `namespace` to `value`: stored, then `SettingChanged`.
    fn change(&self, namespace: &str, key: &str, value: Variant<'static>) {
        self.values.lock().expect("values").insert(
            (namespace.to_owned(), key.to_owned()),
            OwnedVariant::try_from(value.try_clone().expect("clone")).expect("owned"),
        );
        zbus::block_on(self.connection.emit_signal(
            None::<&str>,
            PATH,
            SETTINGS,
            "SettingChanged",
            &(namespace, key, value),
        ))
        .expect("emit SettingChanged");
    }
}

/// Waits until `receiver` holds `want` (at most 10 s).
fn until<T: PartialEq + Debug + Clone>(receiver: &watch::Receiver<T>, want: T) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let held = receiver.borrow().clone();
        if held == want {
            return;
        }
        assert!(Instant::now() < deadline, "held {held:?}, wanted {want:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn scheme_of(reader: &AppearanceReader) -> Option<Mode> {
    *reader.scheme().expect("a scheme channel on Linux").borrow()
}

fn motion_of(reader: &AppearanceReader) -> Option<bool> {
    *reader
        .reduced_motion()
        .expect("a reduced-motion channel on Linux")
        .borrow()
}

#[test]
fn each_colour_scheme_value_reads_as_the_portal_documents() {
    for (value, want) in [
        (Variant::U32(0), Some(Mode::None)),
        (Variant::U32(1), Some(Mode::Dark)),
        (Variant::U32(2), Some(Mode::Light)),
        // Unknown numbers are "no preference", as the portal's documentation says.
        (Variant::U32(7), Some(Mode::None)),
        // Not a number: nothing usable was answered.
        (Variant::from("dark"), None),
    ] {
        let bus = Bus::start();
        let _portal = Portal::serve(&bus, &[(APPEARANCE, "color-scheme", value.clone())], false);
        let reader = reader(&bus);
        assert_eq!(scheme_of(&reader), want, "{value:?}");
        // The portal has no reduced-motion key: unknown.
        assert_eq!(motion_of(&reader), None, "{value:?}");
        reader.stop();
    }
}

#[test]
fn a_setting_changed_signal_is_followed_live() {
    let bus = Bus::start();
    let portal = Portal::serve(
        &bus,
        &[
            (APPEARANCE, "color-scheme", Variant::U32(1)),
            (APPEARANCE, "reduced-motion", Variant::U32(0)),
        ],
        false,
    );
    let reader = reader(&bus);
    let scheme = reader.scheme().expect("scheme");
    let motion = reader.reduced_motion().expect("motion");
    assert_eq!(*scheme.borrow(), Some(Mode::Dark));
    assert_eq!(*motion.borrow(), Some(false));

    portal.change(APPEARANCE, "color-scheme", Variant::U32(2));
    until(&scheme, Some(Mode::Light));
    portal.change(APPEARANCE, "reduced-motion", Variant::U32(1));
    until(&motion, Some(true));
    portal.change(APPEARANCE, "color-scheme", Variant::U32(0));
    until(&scheme, Some(Mode::None));
    // Another key changing leaves both as they are.
    portal.change(APPEARANCE, "accent-color", Variant::U32(3));
    portal.change(APPEARANCE, "reduced-motion", Variant::U32(0));
    until(&motion, Some(false));
    assert_eq!(*scheme.borrow(), Some(Mode::None));
    reader.stop();
}

#[test]
fn no_portal_on_the_bus_leaves_both_unknown() {
    let bus = Bus::start();
    let reader = reader(&bus);
    assert_eq!(scheme_of(&reader), None);
    assert_eq!(motion_of(&reader), None);
    reader.stop();
}

#[test]
fn no_bus_at_all_leaves_both_unknown() {
    let dir = tempfile::tempdir().expect("temp dir");
    let address = format!("unix:path={}", dir.path().join("no-bus").display());
    let reader = AppearanceReader::start(Source::Bus(address));
    assert!(reader.wait_read(Duration::from_secs(10)));
    assert_eq!(scheme_of(&reader), None);
    assert_eq!(motion_of(&reader), None);
}

#[test]
fn a_portal_without_the_keys_leaves_both_unknown() {
    let bus = Bus::start();
    let _portal = Portal::serve(&bus, &[("org.example", "other", Variant::U32(1))], false);
    let reader = reader(&bus);
    assert_eq!(scheme_of(&reader), None);
    assert_eq!(motion_of(&reader), None);
    reader.stop();
}

#[test]
fn reduced_motion_reads_on_off_and_unknown_from_each_desktops_key() {
    let gnome = "org.gnome.desktop.interface";
    let kde = "org.kde.kdeglobals.KDE";
    for (values, want) in [
        // The portal's own key (KDE's back end since it has one, GNOME's).
        (
            vec![(APPEARANCE, "reduced-motion", Variant::U32(1))],
            Some(true),
        ),
        (
            vec![(APPEARANCE, "reduced-motion", Variant::U32(0))],
            Some(false),
        ),
        // GNOME's "Animations" switch, which the GNOME and GTK back ends relay.
        (
            vec![(gnome, "enable-animations", Variant::Bool(false))],
            Some(true),
        ),
        (
            vec![(gnome, "enable-animations", Variant::Bool(true))],
            Some(false),
        ),
        // GNOME with animations off but no a11y preference: reduced.
        (
            vec![
                (APPEARANCE, "reduced-motion", Variant::U32(0)),
                (gnome, "enable-animations", Variant::Bool(false)),
            ],
            Some(true),
        ),
        // KDE's kdeglobals entry, a string as its back end relays it.
        (
            vec![(kde, "AnimationDurationFactor", Variant::from("0"))],
            Some(true),
        ),
        (
            vec![(kde, "AnimationDurationFactor", Variant::from("0.5"))],
            Some(false),
        ),
        (
            vec![(kde, "AnimationDurationFactor", Variant::from(""))],
            None,
        ),
        // Nothing answered.
        (vec![(APPEARANCE, "color-scheme", Variant::U32(1))], None),
    ] {
        let bus = Bus::start();
        let _portal = Portal::serve(&bus, &values, false);
        let reader = reader(&bus);
        assert_eq!(motion_of(&reader), want, "{values:?}");
        reader.stop();
    }
}

#[test]
fn a_portal_older_than_version_2_is_read_with_read() {
    let bus = Bus::start();
    let _portal = Portal::serve(
        &bus,
        &[
            (APPEARANCE, "color-scheme", Variant::U32(2)),
            (APPEARANCE, "reduced-motion", Variant::U32(1)),
        ],
        true,
    );
    let reader = reader(&bus);
    assert_eq!(scheme_of(&reader), Some(Mode::Light));
    assert_eq!(motion_of(&reader), Some(true));
    reader.stop();
}
