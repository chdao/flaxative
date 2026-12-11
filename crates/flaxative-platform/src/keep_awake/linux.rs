//! Linux and the BSDs: the inhibitors of the session bus, tried in order (see the module).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use flaxative_i18n::t;
use zbus::Connection;
use zbus::connection::Builder;
use zbus::{OwnedObjectPath, Variant};

use super::{Inhibition, KeepAwake, KeepAwakeError, Method, REASON, TIMEOUT};
use crate::{APP_DISPLAY_NAME, APP_ID};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_INHIBIT: &str = "org.freedesktop.portal.Inhibit";
const PORTAL_REQUEST: &str = "org.freedesktop.portal.Request";
const SCREENSAVER: &str = "org.freedesktop.ScreenSaver";
const SCREENSAVER_PATH: &str = "/org/freedesktop/ScreenSaver";
const GNOME_SESSION: &str = "org.gnome.SessionManager";
const GNOME_SESSION_PATH: &str = "/org/gnome/SessionManager";
/// The "idle" flag of the portal's and gnome-session's `Inhibit`.
const IDLE: u32 = 8;

/// Makes each portal request's handle token unique in the process.
static TOKENS: AtomicU32 = AtomicU32::new(0);

/// The session bus, or the one at `address`.
pub(super) struct SessionBus {
    address: Option<String>,
}

impl SessionBus {
    pub(super) fn new(address: Option<String>) -> Self {
        Self { address }
    }
}

impl KeepAwake for SessionBus {
    fn acquire(&self) -> Result<Box<dyn Inhibition>, KeepAwakeError> {
        let address = self.address.clone();
        zbus::block_on(async move {
            let builder = match &address {
                Some(address) => Builder::address(address.as_str()),
                None => Builder::session(),
            };
            let connection = builder
                .method_timeout(TIMEOUT)
                .build()
                .await
                .map_err(|error| KeepAwakeError::NoBus(error.to_string()))?;
            let held = match portal(&connection).await {
                Ok(handle) => Held::Portal(handle),
                Err(error) => {
                    tracing::debug!(%error, "no portal inhibitor; trying the screensaver");
                    match cookie(
                        &connection,
                        SCREENSAVER,
                        SCREENSAVER_PATH,
                        &(APP_DISPLAY_NAME, t(REASON)),
                    )
                    .await
                    {
                        Ok(cookie) => Held::ScreenSaver(cookie),
                        Err(error) => {
                            tracing::debug!(%error, "no screensaver inhibitor; trying gnome-session");
                            match cookie(
                                &connection,
                                GNOME_SESSION,
                                GNOME_SESSION_PATH,
                                &(APP_ID, 0_u32, t(REASON), IDLE),
                            )
                            .await
                            {
                                Ok(cookie) => Held::GnomeSession(cookie),
                                Err(error) => {
                                    tracing::debug!(%error, "no gnome-session inhibitor");
                                    return Err(KeepAwakeError::Unsupported);
                                }
                            }
                        }
                    }
                }
            };
            let inhibition = BusInhibition { connection, held };
            tracing::info!(method = ?inhibition.method(), "keeping the display awake");
            Ok(Box::new(inhibition) as Box<dyn Inhibition>)
        })
    }
}

async fn portal(connection: &Connection) -> zbus::Result<OwnedObjectPath> {
    let token = format!(
        "flaxative_keep_awake_{}",
        TOKENS.fetch_add(1, Ordering::Relaxed)
    );
    let options: HashMap<&str, Variant<'_>> = HashMap::from([
        ("handle_token", Variant::from(token.as_str())),
        ("reason", Variant::from(t(REASON))),
    ]);
    let reply = connection
        .call_method(
            Some(PORTAL),
            PORTAL_PATH,
            Some(PORTAL_INHIBIT),
            "Inhibit",
            &("", IDLE, options),
        )
        .await?;
    reply.body().deserialize::<OwnedObjectPath>()
}

/// `Inhibit` of `service` (its interface has the service's name), answering a cookie.
async fn cookie<B>(
    connection: &Connection,
    service: &str,
    path: &str,
    body: &B,
) -> zbus::Result<u32>
where
    B: serde::Serialize + zbus::DynamicType,
{
    let reply = connection
        .call_method(Some(service), path, Some(service), "Inhibit", body)
        .await?;
    reply.body().deserialize::<u32>()
}

enum Held {
    Portal(OwnedObjectPath),
    ScreenSaver(u32),
    GnomeSession(u32),
}

/// Holds the bus connection the inhibition is tied to: should the release call fail, closing
/// the connection ends it all the same.
struct BusInhibition {
    connection: Connection,
    held: Held,
}

impl Inhibition for BusInhibition {
    fn method(&self) -> Method {
        match self.held {
            Held::Portal(_) => Method::Portal,
            Held::ScreenSaver(_) => Method::ScreenSaver,
            Held::GnomeSession(_) => Method::GnomeSession,
        }
    }
}

impl Drop for BusInhibition {
    fn drop(&mut self) {
        let connection = &self.connection;
        let released = zbus::block_on(async {
            match &self.held {
                Held::Portal(handle) => connection
                    .call_method(
                        Some(PORTAL),
                        handle.as_str(),
                        Some(PORTAL_REQUEST),
                        "Close",
                        &(),
                    )
                    .await
                    .map(drop),
                Held::ScreenSaver(cookie) => connection
                    .call_method(
                        Some(SCREENSAVER),
                        SCREENSAVER_PATH,
                        Some(SCREENSAVER),
                        "UnInhibit",
                        &(*cookie,),
                    )
                    .await
                    .map(drop),
                Held::GnomeSession(cookie) => connection
                    .call_method(
                        Some(GNOME_SESSION),
                        GNOME_SESSION_PATH,
                        Some(GNOME_SESSION),
                        "Uninhibit",
                        &(*cookie,),
                    )
                    .await
                    .map(drop),
            }
        });
        match released {
            Ok(()) => tracing::info!("the display may sleep again"),
            // The connection closes next, which ends the inhibition too.
            Err(error) => {
                tracing::warn!(%error, "releasing the inhibitor failed; closing its connection")
            }
        }
    }
}
