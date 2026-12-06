//! How long the user has not touched the computer, as the OS knows it (spec §17 Q4).
//!
//! [`system_idle`] asks, in this order:
//!
//! - Windows: `GetLastInputInfo` (the last keyboard or mouse input of the session).
//! - Linux and the BSDs, on the session bus: `org.gnome.Mutter.IdleMonitor.GetIdletime`
//!   (GNOME), then `org.freedesktop.ScreenSaver.GetSessionIdleTime` (KDE Plasma on X11, and
//!   other desktops that offer it). Both answer in milliseconds. KDE Plasma on Wayland answers
//!   the second with "not supported".
//! - Linux on Wayland, when the bus has no answer: the compositor's `ext-idle-notify-v1`
//!   ([`notify`], #1008; KWin offers it), watched on a connection and a thread of its own.
//! - Anything else: no answer.
//!
//! `None` is the usual answer where the session offers none of them; the runtime then uses
//! the time since the last input in the client's own windows (Daily use 28). The probe reads
//! an idle duration only, nothing about other applications. [`source`] names the one that
//! answers (for the debug information); the log says when it changes.
//!
//! The calls block (a D-Bus round trip of at most [`TIMEOUT`] per method): call them from a
//! blocking thread, not from an async task.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

#[cfg(target_os = "linux")]
pub mod notify;

/// Longest wait for one D-Bus answer.
pub const TIMEOUT: Duration = Duration::from_secs(2);

/// Where the idle time comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdleSource {
    /// Windows' `GetLastInputInfo`.
    LastInputInfo,
    /// GNOME's `org.gnome.Mutter.IdleMonitor`.
    Mutter,
    /// `org.freedesktop.ScreenSaver`.
    ScreenSaver,
    /// The Wayland compositor's `ext-idle-notify-v1`.
    IdleNotify,
    /// No answer: the runtime uses the client's own windows.
    None,
}

impl IdleSource {
    /// How the debug information names it.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::LastInputInfo => "GetLastInputInfo",
            Self::Mutter => "org.gnome.Mutter.IdleMonitor",
            Self::ScreenSaver => "org.freedesktop.ScreenSaver",
            Self::IdleNotify => "Wayland ext-idle-notify-v1",
            Self::None => "none (input in the client's own windows)",
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::LastInputInfo => 1,
            Self::Mutter => 2,
            Self::ScreenSaver => 3,
            Self::IdleNotify => 4,
            Self::None => 5,
        }
    }
}

/// How long the session has been idle, or `None` when the OS does not say.
#[must_use]
pub fn system_idle() -> Option<Duration> {
    let (idle, source) = measure();
    // The source in use, logged when it changes.
    static LAST: AtomicU8 = AtomicU8::new(0);
    if LAST.swap(source.code(), Ordering::Relaxed) != source.code() {
        tracing::info!(source = source.describe(), "idle time source");
    }
    idle
}

/// Which source [`system_idle`] reads now. On Wayland it waits up to [`TIMEOUT`] for the
/// compositor watcher's first connection.
#[must_use]
pub fn source() -> IdleSource {
    #[cfg(target_os = "linux")]
    {
        let _ = notify::status(TIMEOUT);
    }
    measure().1
}

fn measure() -> (Option<Duration>, IdleSource) {
    #[cfg(windows)]
    {
        match win32::last_input_idle() {
            Some(idle) => (Some(idle), IdleSource::LastInputInfo),
            None => (None, IdleSource::None),
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some((idle, source)) = bus::idle(None) {
            return (Some(idle), source);
        }
        #[cfg(target_os = "linux")]
        if let Some(idle) = notify::idle_for() {
            return (Some(idle), IdleSource::IdleNotify);
        }
        (None, IdleSource::None)
    }
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    {
        (None, IdleSource::None)
    }
}

/// [`system_idle`] asked of the session bus at `address` (a D-Bus address such as
/// `unix:path=/run/user/1000/bus`) instead of the session's own, and never of the
/// compositor: for tests.
#[cfg(all(unix, not(target_os = "macos")))]
#[must_use]
pub fn system_idle_on_bus(address: &str) -> Option<Duration> {
    bus::idle(Some(address)).map(|(idle, _)| idle)
}

#[cfg(all(unix, not(target_os = "macos")))]
mod bus {
    use std::time::Duration;

    use zbus::Connection;
    use zbus::connection::Builder;

    use super::{IdleSource, TIMEOUT};

    /// A method that answers the idle time in milliseconds.
    struct Probe {
        service: &'static str,
        path: &'static str,
        interface: &'static str,
        method: &'static str,
        source: IdleSource,
    }

    /// In the order they are asked.
    const PROBES: [Probe; 2] = [
        Probe {
            service: "org.gnome.Mutter.IdleMonitor",
            path: "/org/gnome/Mutter/IdleMonitor/Core",
            interface: "org.gnome.Mutter.IdleMonitor",
            method: "GetIdletime",
            source: IdleSource::Mutter,
        },
        Probe {
            service: "org.freedesktop.ScreenSaver",
            path: "/org/freedesktop/ScreenSaver",
            interface: "org.freedesktop.ScreenSaver",
            method: "GetSessionIdleTime",
            source: IdleSource::ScreenSaver,
        },
    ];

    pub(super) fn idle(address: Option<&str>) -> Option<(Duration, IdleSource)> {
        zbus::block_on(async move {
            let builder = match address {
                Some(address) => Builder::address(address),
                None => Builder::session(),
            };
            let connection = match builder.method_timeout(TIMEOUT).build().await {
                Ok(connection) => connection,
                Err(error) => {
                    tracing::debug!(%error, "no session bus to ask the idle time");
                    return None;
                }
            };
            for probe in &PROBES {
                if let Some(idle) = ask(&connection, probe).await {
                    return Some((idle, probe.source));
                }
            }
            None
        })
    }

    async fn ask(connection: &Connection, probe: &Probe) -> Option<Duration> {
        let reply = connection
            .call_method(
                Some(probe.service),
                probe.path,
                Some(probe.interface),
                probe.method,
                &(),
            )
            .await;
        let reply = match reply {
            Ok(reply) => reply,
            Err(error) => {
                tracing::trace!(%error, method = probe.method, "idle time not offered");
                return None;
            }
        };
        let body = reply.body();
        // Mutter answers a `t` (u64), the screensaver interface a `u` (u32).
        let millis = body
            .deserialize::<u64>()
            .ok()
            .or_else(|| body.deserialize::<u32>().ok().map(u64::from))?;
        Some(Duration::from_millis(millis))
    }
}

#[cfg(windows)]
mod win32 {
    use std::time::Duration;

    use ::windows::Win32::System::SystemInformation::GetTickCount;
    use ::windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    /// The time since the session's last input. The tick counts are 32-bit milliseconds
    /// (they wrap after 49.7 days); the difference is taken modulo that, as Windows intends.
    pub(super) fn last_input_idle() -> Option<Duration> {
        let mut info = LASTINPUTINFO {
            cbSize: u32::try_from(std::mem::size_of::<LASTINPUTINFO>()).ok()?,
            dwTime: 0,
        };
        // SAFETY: `info` is a valid LASTINPUTINFO with `cbSize` set, as the call requires.
        if !unsafe { GetLastInputInfo(&raw mut info) }.as_bool() {
            return None;
        }
        // SAFETY: no arguments, no preconditions.
        let now = unsafe { GetTickCount() };
        Some(Duration::from_millis(u64::from(
            now.wrapping_sub(info.dwTime),
        )))
    }
}
