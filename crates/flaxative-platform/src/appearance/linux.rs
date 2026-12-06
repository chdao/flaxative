//! Linux and the BSDs: the XDG settings portal (see the module).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::StreamExt;
use iced::theme::Mode;
use tokio::sync::watch;
use zbus::connection::Builder;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant};

use super::{AppearanceReader, TIMEOUT, publish};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";

const APPEARANCE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME: &str = "color-scheme";
const REDUCED_MOTION: &str = "reduced-motion";
const GNOME_INTERFACE: &str = "org.gnome.desktop.interface";
const ENABLE_ANIMATIONS: &str = "enable-animations";
const KDE_GLOBALS: &str = "org.kde.kdeglobals.KDE";
const ANIMATION_DURATION_FACTOR: &str = "AnimationDurationFactor";

/// Every key read, as (namespace, key).
const KEYS: [(&str, &str); 4] = [
    (APPEARANCE, COLOR_SCHEME),
    (APPEARANCE, REDUCED_MOTION),
    (GNOME_INTERFACE, ENABLE_ANIMATIONS),
    (KDE_GLOBALS, ANIMATION_DURATION_FACTOR),
];

/// The portal's answer for a key it does not have.
const NOT_FOUND: &str = "org.freedesktop.portal.Error.NotFound";
/// A portal older than version 2 has no `ReadOne`.
const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";

/// Reads the portal on the session bus (`None`) or the bus at `address`.
pub(super) fn start(address: Option<String>) -> AppearanceReader {
    let (scheme_tx, scheme_rx) = watch::channel(None);
    let (motion_tx, motion_rx) = watch::channel(None);
    let read = Arc::new(AtomicBool::new(false));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let done = Arc::clone(&read);
    let thread = std::thread::Builder::new()
        .name("appearance".to_owned())
        .spawn(move || {
            zbus::block_on(async {
                let work = std::pin::pin!(run(address, &scheme_tx, &motion_tx, &done));
                // Ends when the reader drops its end of `stop`.
                futures_util::future::select(work, stopped).await;
            });
            done.store(true, Ordering::Release);
        });
    let thread = match thread {
        Ok(thread) => Some(thread),
        Err(error) => {
            tracing::info!(%error, "no thread for the appearance reader; the desktop's colour scheme and reduced motion are unknown");
            read.store(true, Ordering::Release);
            None
        }
    };
    AppearanceReader {
        scheme: Some(scheme_rx),
        reduced_motion: Some(motion_rx),
        read,
        stop: Some(Box::new(stop)),
        thread,
    }
}

async fn run(
    address: Option<String>,
    scheme: &watch::Sender<Option<Mode>>,
    motion: &watch::Sender<Option<bool>>,
    read: &AtomicBool,
) {
    let mut logged = false;
    let mut unreachable = |error: &zbus::Error| {
        if !logged {
            logged = true;
            tracing::info!(
                error = error_name(error),
                "the settings portal does not answer; the desktop's colour scheme and reduced motion are unknown"
            );
        }
    };
    let connected = async {
        let builder = match &address {
            Some(address) => Builder::address(address.as_str()),
            None => Builder::session(),
        };
        let connection = builder.method_timeout(TIMEOUT).build().await?;
        // Subscribed before the first reads, so no change between them is missed.
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .path(PATH)
            .interface(SETTINGS)
            .member("SettingChanged")
            .build()?;
        let stream = MessageStream::for_match_rule(rule, &connection, None).await?;
        zbus::Result::Ok((connection, stream))
    }
    .await;
    let (connection, mut stream) = match connected {
        Ok(connected) => connected,
        Err(error) => {
            unreachable(&error);
            read.store(true, Ordering::Release);
            return;
        }
    };

    let mut keys = Keys::default();
    for (namespace, key) in KEYS {
        match read_one(&connection, namespace, key).await {
            Ok(value) => {
                keys.apply(namespace, key, &value);
            }
            Err(error) if is_method_error(&error, NOT_FOUND) => {}
            Err(error) => unreachable(&error),
        }
    }
    publish(scheme, keys.scheme);
    publish(motion, keys.reduced_motion());
    read.store(true, Ordering::Release);

    while let Some(message) = stream.next().await {
        let Ok(message) = message else { continue };
        let Ok((namespace, key, value)) = message
            .body()
            .deserialize::<(String, String, OwnedVariant)>()
        else {
            continue;
        };
        if keys.apply(&namespace, &key, &value) {
            publish(scheme, keys.scheme);
            publish(motion, keys.reduced_motion());
        }
    }
}

/// `ReadOne`, or the deprecated `Read` on a portal older than version 2.
async fn read_one(
    connection: &Connection,
    namespace: &str,
    key: &str,
) -> zbus::Result<OwnedVariant> {
    let body = (namespace, key);
    let call = |method: &'static str| {
        connection.call_method(Some(PORTAL), PATH, Some(SETTINGS), method, &body)
    };
    let reply = match call("ReadOne").await {
        Err(error) if is_method_error(&error, UNKNOWN_METHOD) => call("Read").await?,
        reply => reply?,
    };
    reply.body().deserialize::<OwnedVariant>()
}

fn is_method_error(error: &zbus::Error, name: &str) -> bool {
    dbus_error_name(error).as_deref() == Some(name)
}

/// The D-Bus error's name, when the bus or the portal answered one (zbus turns the
/// `org.freedesktop.DBus.Error.*` ones into [`zbus::fdo::Error`]s).
fn dbus_error_name(error: &zbus::Error) -> Option<String> {
    match error {
        zbus::Error::MethodError(name, _, _) => Some(name.as_str().to_owned()),
        zbus::Error::FDO(error) => Some(zbus::DBusError::name(&**error).as_str().to_owned()),
        _ => None,
    }
}

/// What a log may say of `error`: the D-Bus error's name, or a word; never its text, which can
/// hold the bus's address.
fn error_name(error: &zbus::Error) -> String {
    if let Some(name) = dbus_error_name(error) {
        return name;
    }
    match error {
        zbus::Error::InputOutput(_) | zbus::Error::Connection(..) => "no session bus".to_owned(),
        zbus::Error::Address(_) => "no session bus address".to_owned(),
        _ => "other".to_owned(),
    }
}

/// What the portal answered for each key; `None` while it has not.
#[derive(Debug, Default)]
struct Keys {
    scheme: Option<Mode>,
    /// `reduced-motion`: reduced.
    reduced: Option<bool>,
    /// `enable-animations` off.
    animations_off: Option<bool>,
    /// `AnimationDurationFactor` 0.
    factor_zero: Option<bool>,
}

impl Keys {
    /// Takes `value` for `key` of `namespace`; whether it is one of the keys read.
    fn apply(&mut self, namespace: &str, key: &str, value: &Variant<'_>) -> bool {
        match (namespace, key) {
            (APPEARANCE, COLOR_SCHEME) => self.scheme = color_scheme(value),
            (APPEARANCE, REDUCED_MOTION) => self.reduced = reduced_motion(value),
            (GNOME_INTERFACE, ENABLE_ANIMATIONS) => self.animations_off = animations_off(value),
            (KDE_GLOBALS, ANIMATION_DURATION_FACTOR) => self.factor_zero = factor_zero(value),
            _ => return false,
        }
        true
    }

    /// Reduced when any answer says so; not when those that answered say not; unknown when
    /// none answered.
    fn reduced_motion(&self) -> Option<bool> {
        let answers = [self.reduced, self.animations_off, self.factor_zero];
        if answers.contains(&Some(true)) {
            Some(true)
        } else if answers.contains(&Some(false)) {
            Some(false)
        } else {
            None
        }
    }
}

/// The value inside any layers of variant (the deprecated `Read` adds one).
fn inner<'a, 'b>(value: &'a Variant<'b>) -> &'a Variant<'b> {
    match value {
        Variant::Variant(boxed) => inner(boxed),
        value => value,
    }
}

/// `color-scheme`: 1 dark, 2 light, any other number no preference; another type unknown.
fn color_scheme(value: &Variant<'_>) -> Option<Mode> {
    match inner(value) {
        Variant::U32(1) => Some(Mode::Dark),
        Variant::U32(2) => Some(Mode::Light),
        Variant::U32(_) => Some(Mode::None),
        _ => None,
    }
}

/// `reduced-motion`: 1 reduced, any other number not; another type unknown.
fn reduced_motion(value: &Variant<'_>) -> Option<bool> {
    match inner(value) {
        Variant::U32(value) => Some(*value == 1),
        _ => None,
    }
}

/// `enable-animations` (a boolean): off means reduced.
fn animations_off(value: &Variant<'_>) -> Option<bool> {
    match inner(value) {
        Variant::Bool(on) => Some(!on),
        _ => None,
    }
}

/// `AnimationDurationFactor`, a string as KDE relays kdeglobals (a number accepted too): 0
/// means reduced; an empty or unreadable entry is unknown.
fn factor_zero(value: &Variant<'_>) -> Option<bool> {
    let factor = match inner(value) {
        Variant::F64(factor) => *factor,
        Variant::Str(text) => text.as_str().trim().parse::<f64>().ok()?,
        _ => return None,
    };
    factor.is_finite().then_some(factor <= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_as_the_portal_documents() {
        assert_eq!(color_scheme(&Variant::U32(0)), Some(Mode::None));
        assert_eq!(color_scheme(&Variant::U32(1)), Some(Mode::Dark));
        assert_eq!(color_scheme(&Variant::U32(2)), Some(Mode::Light));
        assert_eq!(color_scheme(&Variant::U32(9)), Some(Mode::None));
        assert_eq!(color_scheme(&Variant::from("dark")), None);
        // `Read`'s extra layer.
        assert_eq!(
            color_scheme(&Variant::Variant(Box::new(Variant::U32(1)))),
            Some(Mode::Dark)
        );
        assert_eq!(reduced_motion(&Variant::U32(1)), Some(true));
        assert_eq!(reduced_motion(&Variant::U32(0)), Some(false));
        assert_eq!(reduced_motion(&Variant::U32(5)), Some(false));
        assert_eq!(animations_off(&Variant::Bool(false)), Some(true));
        assert_eq!(animations_off(&Variant::Bool(true)), Some(false));
        assert_eq!(factor_zero(&Variant::from("0")), Some(true));
        assert_eq!(factor_zero(&Variant::from("0.5")), Some(false));
        assert_eq!(factor_zero(&Variant::from("")), None);
        assert_eq!(factor_zero(&Variant::F64(0.0)), Some(true));
    }

    #[test]
    fn any_reduced_answer_wins_and_none_is_unknown() {
        let mut keys = Keys::default();
        assert_eq!(keys.reduced_motion(), None);
        keys.reduced = Some(false);
        assert_eq!(keys.reduced_motion(), Some(false));
        keys.animations_off = Some(true);
        assert_eq!(keys.reduced_motion(), Some(true));
        assert!(!keys.apply("org.example", "other", &Variant::U32(1)));
    }
}
