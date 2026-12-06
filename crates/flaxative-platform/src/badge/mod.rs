//! The task bar badge (Desktop shell 23 and 24, spec §9): the value `flaxative_core::shell::badge`
//! computes ([`BadgeState`]) shown where the desktop shows an application's count.
//!
//! [`Badge`] is what the runtime holds; [`system_badge`] returns the one of this desktop:
//!
//! - Linux and the BSDs: [`LauncherBadge`], the `com.canonical.Unity.LauncherEntry.Update`
//!   signal on the session bus, which Plasma's task manager, Dash to Dock and Ubuntu Dock show
//!   (the original's `app.setBadgeCount`, `D/IpcHandlers.ts:181-190`). A dot is not shown there
//!   (the original sets the count to 0; the tray shows the dot).
//! - Windows: `OverlayBadge`, the overlay icon on the window's task bar button
//!   (`ITaskbarList3::SetOverlayIcon`, the original's `D/WindowsBadge.ts`), drawn at run time
//!   by [`image::render`]: white 1–9, "9+" or a dot on red, or on dark grey with "Use dark
//!   taskbar badge" ([`Badge::set_dark`]). Without a window, and on other systems, a badge
//!   that shows nothing.
//!
//! [`FakeBadge`] records what it was asked, for the runtime's tests.

mod fake;
pub mod image;
#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(windows)]
mod windows;

pub use flaxative_core::shell::BadgeState;

pub use fake::FakeBadge;
#[cfg(all(unix, not(target_os = "macos")))]
pub use linux::{
    LAUNCHER_ENTRY_INTERFACE, LAUNCHER_URI, LauncherBadge, launcher_entry_path, launcher_properties,
};
#[cfg(windows)]
pub use windows::OverlayBadge;

use flaxative_ui::shell::WindowRef;

/// Shows the app badge. Calls may block on a D-Bus or Win32 round trip: call from a
/// blocking thread. A failure is logged and never fatal.
pub trait Badge: Send + Sync {
    /// Shows `state` (replacing what was shown).
    fn set(&self, state: BadgeState);

    /// Shows the last state again, for a window that was shown again (the Windows overlay
    /// icon belongs to the window's button). Nothing to do where the badge does not belong
    /// to a window.
    fn reapply(&self) {}

    /// Draws the badge dark ("Use dark taskbar badge", `ShellSettings::dark_taskbar_badge`) or
    /// not, from now on. Only the Windows overlay icon has colours; elsewhere nothing to do.
    fn set_dark(&self, _dark: bool) {}
}

/// A badge that shows nothing: systems without one.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoBadge;

impl Badge for NoBadge {
    fn set(&self, _state: BadgeState) {}
}

/// The badge of this desktop. `window` is the client's window when one is open (the
/// `WindowHost`'s [`WindowRef`]): the Windows overlay icon is put on it, so the runtime makes
/// a new badge for each window it is given (and drops it when the window closes); the Linux
/// launcher badge does not need it.
#[must_use]
pub fn system_badge(window: Option<WindowRef>) -> Box<dyn Badge> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = window;
        Box::new(LauncherBadge::session())
    }
    #[cfg(windows)]
    {
        match window.and_then(OverlayBadge::new) {
            Some(badge) => Box::new(badge),
            None => Box::new(NoBadge),
        }
    }
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    {
        let _ = window;
        Box::new(NoBadge)
    }
}
