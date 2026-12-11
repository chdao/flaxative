//! Keeping the display awake (#913): no dimming, no screen lock, no display sleep, for as
//! long as an [`Inhibition`] is held. `flaxative-core` decides when
//! (`selectors::keep_display_awake`); the runtime holds an inhibition from a [`KeepAwake`]
//! while that is true and drops it as soon as it is not.
//!
//! [`system`] is this OS's:
//!
//! - Linux and the BSDs, on the session bus, the first that answers of:
//!   1. the desktop portal's `org.freedesktop.portal.Inhibit.Inhibit` with the flag "idle"
//!      (released with `org.freedesktop.portal.Request.Close` on the handle it returns). This
//!      is what KDE Plasma (Wayland and X11, `xdg-desktop-portal-kde`) and GNOME
//!      (`xdg-desktop-portal-gnome`/`-gtk`, which hands it to `gnome-session`) answer;
//!   2. `org.freedesktop.ScreenSaver.Inhibit` (`UnInhibit` with its cookie): KDE without the
//!      portal, Xfce, LXQt and others;
//!   3. `org.gnome.SessionManager.Inhibit` with the flag "idle" (`Uninhibit`): GNOME without
//!      the portal.
//!
//!   Each of these ends the inhibition when the caller's bus connection closes, so it never
//!   outlives the process, a crash included. The [`Inhibition`] owns that connection.
//! - Windows: a power request (`PowerCreateRequest` with a reason string, `PowerSetRequest`
//!   for the display and the system; listed by `powercfg /requests`), cleared and closed when
//!   the inhibition is dropped. Windows closes the handle with the process.
//! - Anything else: [`Unsupported`].
//!
//! [`fake::FakeKeepAwake`] counts what is asked of it, for tests. [`Unsupported`] keeps
//! nothing awake: what the runtime uses unless it is given a [`KeepAwake`], so tests never
//! reach the desktop.
//!
//! [`KeepAwake::acquire`] and dropping an [`Inhibition`] block (on Linux a D-Bus round trip of
//! at most [`TIMEOUT`] per call): use them from a thread of their own, not an async task.

pub mod fake;
#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(windows)]
mod win32;

use std::sync::Arc;
use std::time::Duration;

/// Longest wait for one D-Bus answer.
pub const TIMEOUT: Duration = Duration::from_secs(2);

/// Why the display is kept awake, as the desktop shows it (the portal's and the screensaver's
/// reason, `powercfg /requests` on Windows); sent in the interface language (`t(REASON)`).
pub const REASON: &str = flaxative_i18n::msg!("Showing or sharing video");

/// How an inhibition keeps the display awake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// `org.freedesktop.portal.Inhibit`, flag "idle".
    Portal,
    /// `org.freedesktop.ScreenSaver.Inhibit`.
    ScreenSaver,
    /// `org.gnome.SessionManager.Inhibit`, flag "idle".
    GnomeSession,
    /// A Windows power request (display and system required).
    PowerRequest,
    /// [`fake::FakeKeepAwake`].
    Fake,
}

/// The display could not be kept awake.
#[derive(Debug, thiserror::Error)]
pub enum KeepAwakeError {
    /// No session bus to ask.
    #[error("no session bus: {0}")]
    NoBus(String),
    /// Nothing on this system keeps the display awake for the client.
    #[error("nothing keeps the display awake here")]
    Unsupported,
    /// The OS refused.
    #[error("the system refused to keep the display awake: {0}")]
    Refused(String),
}

/// Keeps the display awake: the OS's way, or a fake.
pub trait KeepAwake: Send + Sync {
    /// Keeps the display awake until the returned inhibition is dropped. Blocks.
    ///
    /// # Errors
    ///
    /// Nothing on this system keeps the display awake, or it refused.
    fn acquire(&self) -> Result<Box<dyn Inhibition>, KeepAwakeError>;
}

/// The display is kept awake while this lives; dropping it releases it (blocking).
pub trait Inhibition: Send {
    /// How.
    fn method(&self) -> Method;
}

/// Keeps nothing awake: every [`KeepAwake::acquire`] answers [`KeepAwakeError::Unsupported`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Unsupported;

impl KeepAwake for Unsupported {
    fn acquire(&self) -> Result<Box<dyn Inhibition>, KeepAwakeError> {
        Err(KeepAwakeError::Unsupported)
    }
}

/// This OS's way of keeping the display awake (see the module).
#[must_use]
pub fn system() -> Arc<dyn KeepAwake> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Arc::new(linux::SessionBus::new(None))
    }
    #[cfg(windows)]
    {
        Arc::new(win32::PowerRequests)
    }
    #[cfg(not(any(all(unix, not(target_os = "macos")), windows)))]
    {
        Arc::new(Unsupported)
    }
}

/// [`system`] on the session bus at `address` (a D-Bus address such as
/// `unix:path=/run/user/1000/bus`) instead of the session's own: for tests, on a private bus.
#[cfg(all(unix, not(target_os = "macos")))]
#[must_use]
pub fn on_bus(address: &str) -> Arc<dyn KeepAwake> {
    Arc::new(linux::SessionBus::new(Some(address.to_owned())))
}
