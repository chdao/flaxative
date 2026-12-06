//! The launcher badge on Linux and the BSDs: the Unity LauncherEntry signal on the session bus.
//!
//! The signal is `com.canonical.Unity.LauncherEntry.Update(s app_uri, a{sv} properties)`,
//! with the URI `application://flaxative.desktop` and the properties `count` (`x`),
//! `count-visible` (`b`) and `urgent` (`b`), sent from
//! `/com/canonical/unity/launcherentry/<g_str_hash of the URI>` as libunity (and so Electron's
//! `app.setBadgeCount`) sends it. Checked against Plasma's task manager
//! (`plasma-desktop/applets/taskmanager/smartlauncherbackend.cpp`, commit e13b07de,
//! `Backend::setupUnity` and `Backend::update`): it listens on any sender and path, strips
//! `application://`, looks the rest up as a desktop file id, reads `count` with
//! `toLongLong()`, `count-visible` and `urgent` as booleans, and forgets the badge when the
//! sender leaves the bus. So the connection is kept open for as long as the badge lives.

use std::sync::{Mutex, PoisonError};

use zbus::Connection;
use zbus::Variant;
use zbus::connection::Builder;

use super::{Badge, BadgeState};

/// The interface of the signal.
pub const LAUNCHER_ENTRY_INTERFACE: &str = "com.canonical.Unity.LauncherEntry";

/// The application the badge belongs to: the desktop file `flaxative.desktop` (Desktop shell
/// 18 installs it).
pub const LAUNCHER_URI: &str = "application://flaxative.desktop";

/// The object path libunity sends the signal from: `g_str_hash` (djb2 over the bytes, 32
/// bits) of the URI. Docks do not check it; it is kept for those that might.
#[must_use]
pub fn launcher_entry_path(uri: &str) -> String {
    let hash = uri.bytes().fold(5381_u32, |hash, byte| {
        // `g_str_hash` reads `signed char`s; the URI is ASCII, where both agree.
        hash.wrapping_shl(5)
            .wrapping_add(hash)
            .wrapping_add(u32::from(byte))
    });
    format!("/com/canonical/unity/launcherentry/{hash}")
}

/// The properties of the `Update` signal for `state`: a count is shown; a dot and nothing
/// are a hidden count of 0, as the original's `app.setBadgeCount(Math.max(badge, 0))`.
/// `urgent` is always false: attention is the window's (`WindowCommand::Attention`).
#[must_use]
pub fn launcher_properties(state: BadgeState) -> [(&'static str, Variant<'static>); 3] {
    let count = match state {
        BadgeState::Count(count) => i64::from(count),
        BadgeState::Dot | BadgeState::None => 0,
    };
    [
        ("count", Variant::from(count)),
        ("count-visible", Variant::from(count > 0)),
        ("urgent", Variant::from(false)),
    ]
}

/// The launcher badge: emits `Update` on the session bus (or a given bus, for tests).
#[derive(Debug)]
pub struct LauncherBadge {
    /// `None`: the session bus.
    address: Option<String>,
    /// Opened at the first [`Badge::set`], kept open (the dock forgets a sender that left),
    /// dropped and opened again after a failed emit.
    connection: Mutex<Option<Connection>>,
}

impl LauncherBadge {
    /// The badge on the session bus.
    #[must_use]
    pub fn session() -> Self {
        Self {
            address: None,
            connection: Mutex::new(None),
        }
    }

    /// The badge on the bus at `address` (a D-Bus address), for tests.
    #[must_use]
    pub fn on_bus(address: &str) -> Self {
        Self {
            address: Some(address.to_owned()),
            connection: Mutex::new(None),
        }
    }

    async fn connect(&self) -> zbus::Result<Connection> {
        match &self.address {
            Some(address) => Builder::address(address.as_str()).build().await,
            None => Builder::session().build().await,
        }
    }

    async fn emit(connection: &Connection, state: BadgeState) -> zbus::Result<()> {
        let properties: std::collections::HashMap<&str, Variant<'_>> =
            launcher_properties(state).into_iter().collect();
        connection
            .emit_signal(
                None::<&str>,
                launcher_entry_path(LAUNCHER_URI).as_str(),
                LAUNCHER_ENTRY_INTERFACE,
                "Update",
                &(LAUNCHER_URI, properties),
            )
            .await
    }
}

impl Badge for LauncherBadge {
    fn set(&self, state: BadgeState) {
        let mut slot = self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let result = zbus::block_on(async {
            // One retry on a fresh connection: the bus may have restarted.
            for _ in 0..2 {
                let connection = match slot.take() {
                    Some(connection) => connection,
                    None => self.connect().await?,
                };
                match Self::emit(&connection, state).await {
                    Ok(()) => {
                        *slot = Some(connection);
                        return Ok(());
                    }
                    Err(error) => {
                        tracing::debug!(%error, "launcher badge signal failed; reconnecting");
                    }
                }
            }
            Err(zbus::Error::Failure(
                "the launcher badge signal failed twice".to_owned(),
            ))
        });
        if let Err(error) = result {
            tracing::debug!(%error, "cannot set the launcher badge");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_is_libunity_hash() {
        // djb2 of "a": 5381 * 33 + 97.
        assert_eq!(
            launcher_entry_path("a"),
            "/com/canonical/unity/launcherentry/177670"
        );
        let path = launcher_entry_path(LAUNCHER_URI);
        assert!(path.starts_with("/com/canonical/unity/launcherentry/"));
        assert!(zbus::ObjectPath::try_from(path.as_str()).is_ok());
    }

    #[test]
    fn properties_per_state() {
        assert_eq!(
            launcher_properties(BadgeState::Count(7)),
            [
                ("count", Variant::from(7_i64)),
                ("count-visible", Variant::from(true)),
                ("urgent", Variant::from(false)),
            ]
        );
        let hidden = [
            ("count", Variant::from(0_i64)),
            ("count-visible", Variant::from(false)),
            ("urgent", Variant::from(false)),
        ];
        assert_eq!(launcher_properties(BadgeState::Dot), hidden);
        assert_eq!(launcher_properties(BadgeState::None), hidden);
    }
}
