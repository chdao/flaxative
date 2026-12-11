//! The freedesktop notification service (`org.freedesktop.Notifications` on the session
//! bus), through `notify-rust` over `zbus`. Used on Linux and the BSDs.
//!
//! What is sent follows the original (`desk/main/NotificationsIpc.ts:284-300`): the app name,
//! the hints `desktop-entry` (Flaxative's own, [`APP_ID`]), `category: im`, `urgency:
//! normal`, the avatar as `image-data`, and the `default` action labelled "Open".
//!
//! `notify-rust` builds the notification; the client sends `Notify` itself, on a connection of
//! its own that then waits for the answer (Desktop shell 30): `notify-rust`'s
//! `wait_for_response` hears only `ActionInvoked` and `NotificationClosed`, and the click's
//! activation token comes in a third signal, `ActivationToken(id, token)` (notification
//! specification 1.2, sent before `ActionInvoked`). Plasma sends these signals to the
//! connection that called `Notify` only, so the waiting is done on that connection. The match
//! rules and the message stream are set up before `Notify` is sent, so no answer comes too
//! early to be heard.

use std::collections::HashMap;
use std::sync::OnceLock;

use flaxative_core::shell::ActivationToken;
use flaxative_i18n::{msg, t};
use futures_util::StreamExt;
use notify_rust::{Hint, Image, Urgency};
use zbus::Variant;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream};

use super::{
    APP_DISPLAY_NAME, Answer, Clicks, Notification, NotificationIcon, Notifier, NotifyError,
    OnClick, Result,
};
use crate::APP_ID;

/// The notification service's well-known name, object and interface (notification
/// specification).
const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";
/// The signals that answer a notification.
const ACTION_INVOKED: &str = "ActionInvoked";
const NOTIFICATION_CLOSED: &str = "NotificationClosed";
const ACTIVATION_TOKEN: &str = "ActivationToken";

/// The action a click on the notification itself invokes (notification specification).
const DEFAULT_ACTION: &str = "default";
/// The label of the default action, for servers that show it as a button (the original's
/// `desktop.notifications.open`), in the interface language.
const DEFAULT_ACTION_LABEL: &str = msg!("Open");
/// The notification category the original sends for a message.
const CATEGORY: &str = "im";

/// What the notification server says it can do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Capabilities {
    /// The body is markup: `<`, `>` and `&` in text must be escaped.
    body_markup: bool,
    /// Notifications can carry actions, so a click can be reported.
    actions: bool,
}

impl Capabilities {
    fn from_names<S: AsRef<str>>(names: &[S]) -> Self {
        let has = |wanted: &str| names.iter().any(|name| name.as_ref() == wanted);
        Self {
            body_markup: has("body-markup"),
            actions: has("actions"),
        }
    }
}

pub(super) struct LinuxNotifier {
    clicks: Clicks,
    /// Asked once; a server that cannot be asked is asked again with the next notification.
    capabilities: OnceLock<Capabilities>,
}

impl LinuxNotifier {
    pub(super) fn new(on_click: OnClick) -> Self {
        Self {
            clicks: Clicks::new(on_click),
            capabilities: OnceLock::new(),
        }
    }

    fn capabilities(&self) -> Result<Capabilities> {
        if let Some(capabilities) = self.capabilities.get() {
            return Ok(*capabilities);
        }
        let names = notify_rust::get_capabilities().map_err(backend)?;
        server_spec_version();
        Ok(*self
            .capabilities
            .get_or_init(|| Capabilities::from_names(&names)))
    }
}

impl Notifier for LinuxNotifier {
    fn notify(&self, notification: &Notification) -> Result<()> {
        self.notify_with_icon(notification, None)
    }

    fn notify_with_icon(
        &self,
        notification: &Notification,
        icon: Option<&NotificationIcon>,
    ) -> Result<()> {
        let capabilities = self.capabilities()?;
        let toast = build(notification, icon, capabilities);
        // Built here, outside any `block_on`: the `image-data` hint reads `notify-rust`'s lazy
        // `SPEC_VERSION` (#752, `server_spec_version`).
        let hints: HashMap<&str, Variant<'_>> = toast.hints.iter().map(Into::into).collect();
        let shown = zbus::block_on(show(&toast, hints, capabilities.actions))
            .map_err(|error| NotifyError::Backend(error.to_string()))?;
        if let Some((connection, stream, id)) = shown {
            self.clicks.watch(notification, move || {
                zbus::block_on(wait_for_answer(connection, stream, id))
            });
        }
        Ok(())
    }
}

/// The notification [`LinuxNotifier`] sends for `notification`, as a server with actions
/// and without body markup gets it; built only, not sent (no bus is needed).
#[must_use]
pub fn freedesktop_notification(
    notification: &Notification,
    icon: Option<&NotificationIcon>,
) -> notify_rust::Notification {
    build(
        notification,
        icon,
        Capabilities {
            body_markup: false,
            actions: true,
        },
    )
}

fn build(
    notification: &Notification,
    icon: Option<&NotificationIcon>,
    capabilities: Capabilities,
) -> notify_rust::Notification {
    let mut toast = notify_rust::Notification::new();
    toast
        .appname(APP_DISPLAY_NAME)
        .summary(&notification.title)
        .body(&body_text(&notification.body, capabilities))
        .hint(Hint::DesktopEntry(APP_ID.to_owned()))
        .hint(Hint::Category(CATEGORY.to_owned()))
        .urgency(Urgency::Normal);
    if let Some(image) = icon.and_then(image_data) {
        toast.image_data(image);
    }
    if capabilities.actions {
        // Shown as a button by servers that have no notion of a default action.
        toast.action(DEFAULT_ACTION, t(DEFAULT_ACTION_LABEL));
    }
    toast
}

/// The icon as the `image-data` hint wants it; `None` (and a log line) when it does not
/// decode.
fn image_data(icon: &NotificationIcon) -> Option<Image> {
    let Some(pixels) = icon.pixels() else {
        tracing::debug!("a notification icon does not decode; shown without it");
        return None;
    };
    let width = i32::try_from(pixels.width()).ok()?;
    let height = i32::try_from(pixels.height()).ok()?;
    Image::from_rgba(width, height, pixels.into_raw()).ok()
}

/// Asks the server which version of the notification specification it follows, once per
/// process, here rather than where `notify-rust` would (#752).
///
/// `notify-rust` reads it into its lazy `SPEC_VERSION` the first time a notification with an
/// icon is sent, to name the `image-data` hint. That first read happens while
/// `Notification::show` is inside `zbus::block_on`, polling the send, and the read is a
/// `block_on` of its own (`get_server_information`): `zruntime`, zbus 6's runtime, refuses a
/// `block_on` on a thread that is already driving one, and panics. The panic also poisons the
/// lazy value, so every later notification with an icon would panic too. Read here, outside
/// any `block_on`, the value is there before the first send and the send never asks.
///
/// A server that does not answer gets the specification 1.1, as `notify-rust` assumes.
fn server_spec_version() {
    let version = *notify_rust::SPEC_VERSION;
    tracing::debug!(?version, "notification server's specification version");
}

/// Sends `Notify` for `toast` on a new session bus connection and returns the server's id.
/// With `watch`, the connection listens for the answer first, and is returned with its stream
/// to wait on ([`wait_for_answer`]).
async fn show(
    toast: &notify_rust::Notification,
    hints: HashMap<&str, Variant<'_>>,
    watch: bool,
) -> zbus::Result<Option<(Connection, MessageStream, u32)>> {
    let connection = Connection::session().await?;
    let stream = if watch {
        let bus = zbus::fdo::DBusProxy::new(&connection).await?;
        for member in [ACTIVATION_TOKEN, ACTION_INVOKED, NOTIFICATION_CLOSED] {
            let rule = MatchRule::builder()
                .msg_type(Type::Signal)
                .path(PATH)
                .interface(INTERFACE)
                .member(member)
                .build()?;
            bus.add_match_rule(rule).await?;
        }
        Some(MessageStream::from(&connection))
    } else {
        None
    };
    let reply = connection
        .call_method(
            Some(SERVICE),
            PATH,
            Some(INTERFACE),
            "Notify",
            &(
                &toast.appname,
                0u32,
                &toast.icon,
                &toast.summary,
                &toast.body,
                &toast.actions,
                hints,
                i32::from(toast.timeout),
            ),
        )
        .await?;
    let id: u32 = reply.body().deserialize()?;
    Ok(stream.map(|stream| (connection, stream, id)))
}

/// Waits on `connection` until notification `id` is clicked, answered otherwise or closed.
/// The `ActivationToken` of `id` that comes before the click goes with it.
async fn wait_for_answer(connection: Connection, mut stream: MessageStream, id: u32) -> Answer {
    // Kept open until the answer: the signals are addressed to it.
    let _kept = connection;
    let mut token = None;
    while let Some(message) = stream.next().await {
        let Ok(message) = message else {
            continue;
        };
        let header = message.header();
        if header.message_type() != Type::Signal
            || header.interface().map(|name| name.as_str()) != Some(INTERFACE)
        {
            continue;
        }
        match header.member().map(|name| name.as_str()) {
            Some(ACTIVATION_TOKEN) => {
                if let Ok((of, value)) = message.body().deserialize::<(u32, String)>()
                    && of == id
                    && !value.is_empty()
                {
                    token = Some(ActivationToken::new(value));
                }
            }
            Some(ACTION_INVOKED) => {
                if let Ok((of, action)) = message.body().deserialize::<(u32, String)>()
                    && of == id
                {
                    return if action == DEFAULT_ACTION {
                        Answer::Clicked(token)
                    } else {
                        Answer::Dismissed
                    };
                }
            }
            Some(NOTIFICATION_CLOSED) => {
                if let Ok((of, _reason)) = message.body().deserialize::<(u32, u32)>()
                    && of == id
                {
                    return Answer::Dismissed;
                }
            }
            _ => {}
        }
    }
    tracing::debug!("lost track of a notification");
    Answer::Dismissed
}

fn backend(error: notify_rust::error::Error) -> NotifyError {
    NotifyError::Backend(error.to_string())
}

/// The body as the server wants it: message text is never markup, so a server that reads
/// markup gets it escaped.
fn body_text(body: &str, capabilities: Capabilities) -> String {
    if !capabilities.body_markup {
        return body.to_owned();
    }
    let mut escaped = String::with_capacity(body.len());
    for c in body.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_are_read_from_the_servers_list() {
        // What KDE Plasma answers, shortened.
        let plasma = ["body", "body-markup", "actions", "inline-reply"];
        assert_eq!(
            Capabilities::from_names(&plasma),
            Capabilities {
                body_markup: true,
                actions: true,
            }
        );
        assert_eq!(Capabilities::from_names(&["body"]), Capabilities::default());
        assert_eq!(
            Capabilities::from_names::<&str>(&[]),
            Capabilities::default()
        );
    }

    #[test]
    fn body_is_escaped_only_for_servers_that_read_markup() {
        let body = "<b>1 < 2 && 3 > 2</b> <@999>";
        let markup = Capabilities {
            body_markup: true,
            actions: false,
        };
        assert_eq!(
            body_text(body, markup),
            "&lt;b&gt;1 &lt; 2 &amp;&amp; 3 &gt; 2&lt;/b&gt; &lt;@999&gt;"
        );
        assert_eq!(body_text(body, Capabilities::default()), body);
    }
}
