//! Whether a notification sound may play on Linux (Desktop shell 23, spec §9), as the
//! original's `getLinuxNotificationSoundPolicy` (`D/NotificationState.ts:197-244`): not when
//! the notification server says it is inhibited (do not disturb: the `Inhibited` property of
//! `org.freedesktop.Notifications`, specification 1.3), nor when GNOME's banners are off
//! (`org.gnome.desktop.notifications show-banners`). Anything unknown allows the sound.
//!
//! The original shells out to `gdbus` / `qdbus` and `gsettings`; this asks the session bus
//! directly: the property with `org.freedesktop.DBus.Properties.Get`, and the GNOME key
//! through the settings portal (`org.freedesktop.portal.Settings.ReadOne`, or `Read` on a
//! version 1 portal), which xdg-desktop-portal-gnome answers from GSettings. The notification
//! server is asked only when it already owns its name, so asking never starts one.

use std::time::Duration;

use zbus::Connection;
use zbus::connection::Builder;
use zbus::{OwnedVariant, Variant};

/// How long one call may take, as the original's `COMMAND_TIMEOUT_MS`.
const TIMEOUT: Duration = Duration::from_secs(1);

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_SETTINGS: &str = "org.freedesktop.portal.Settings";
const GNOME_NOTIFICATIONS: &str = "org.gnome.desktop.notifications";
const SHOW_BANNERS: &str = "show-banners";

/// The decision from what could be read: `inhibited` true blocks, `show_banners` false
/// blocks, unknown (`None`) allows (`getLinuxNotificationSoundPolicy`).
#[must_use]
pub(super) fn policy(inhibited: Option<bool>, show_banners: Option<bool>) -> bool {
    inhibited != Some(true) && show_banners != Some(false)
}

/// Asks the bus at `address`, or the session bus.
pub(super) fn sound_allowed(address: Option<&str>) -> bool {
    zbus::block_on(async move {
        let builder = match address {
            Some(address) => Builder::address(address),
            None => Builder::session(),
        };
        let connection = match builder.method_timeout(TIMEOUT).build().await {
            Ok(connection) => connection,
            Err(error) => {
                tracing::debug!(%error, "no session bus to ask the notification state");
                return true;
            }
        };
        let inhibited = inhibited(&connection).await;
        // An inhibited server decides alone (the original's first check); the portal is
        // asked only otherwise.
        let show_banners = if inhibited == Some(true) {
            None
        } else {
            show_banners(&connection).await
        };
        policy(inhibited, show_banners)
    })
}

/// The notification server's `Inhibited`; `None` without a server or the property.
async fn inhibited(connection: &Connection) -> Option<bool> {
    let dbus = zbus::fdo::DBusProxy::new(connection).await.ok()?;
    let name = zbus::names::BusName::try_from(NOTIFICATIONS).ok()?;
    if !dbus.name_has_owner(name).await.ok()? {
        return None;
    }
    let reply = connection
        .call_method(
            Some(NOTIFICATIONS),
            NOTIFICATIONS_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(NOTIFICATIONS, "Inhibited"),
        )
        .await
        .map_err(|error| tracing::trace!(%error, "no Inhibited property"))
        .ok()?;
    let value: OwnedVariant = reply.body().deserialize().ok()?;
    as_bool(&value)
}

/// GNOME's `show-banners` through the settings portal; `None` when it is not there.
async fn show_banners(connection: &Connection) -> Option<bool> {
    for method in ["ReadOne", "Read"] {
        let reply = connection
            .call_method(
                Some(PORTAL),
                PORTAL_PATH,
                Some(PORTAL_SETTINGS),
                method,
                &(GNOME_NOTIFICATIONS, SHOW_BANNERS),
            )
            .await;
        match reply {
            Ok(reply) => {
                let value: OwnedVariant = reply.body().deserialize().ok()?;
                return as_bool(&value);
            }
            Err(error) => {
                tracing::trace!(%error, method, "show-banners not read");
                // `ReadOne` unknown: a version 1 portal, try `Read`. Anything else (no
                // portal, no such key) is final.
                let unknown_method = match &error {
                    zbus::Error::FDO(error) => {
                        matches!(**error, zbus::fdo::Error::UnknownMethod(_))
                    }
                    zbus::Error::MethodError(name, _, _) => {
                        name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod"
                    }
                    _ => false,
                };
                if !unknown_method {
                    return None;
                }
            }
        }
    }
    None
}

/// A boolean, possibly in variants (`Read` answers a variant in a variant).
fn as_bool(value: &Variant<'_>) -> Option<bool> {
    match value {
        Variant::Bool(flag) => Some(*flag),
        Variant::Variant(inner) => as_bool(inner),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_as_the_original() {
        assert!(policy(None, None));
        assert!(policy(Some(false), Some(true)));
        assert!(!policy(Some(true), None));
        assert!(!policy(Some(true), Some(true)));
        assert!(!policy(None, Some(false)));
        assert!(!policy(Some(false), Some(false)));
    }

    #[test]
    fn booleans_in_variants() {
        assert_eq!(as_bool(&Variant::from(true)), Some(true));
        let nested = Variant::Variant(Box::new(Variant::Variant(Box::new(Variant::from(false)))));
        assert_eq!(as_bool(&nested), Some(false));
        assert_eq!(as_bool(&Variant::from("true")), None);
    }
}
