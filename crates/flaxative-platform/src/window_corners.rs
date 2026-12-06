//! Whether the client's window may have rounded corners (#1500): `flaxative_ui` cuts the corners
//! of a window that draws its own title bar out of a transparent surface
//! (`flaxative_ui::widgets::window_corners`), and the cut is only invisible where the desktop
//! composites the window with its alpha. [`round_corners`] answers it once, at start, for
//! `flaxative_ui::Services::round_corners`.
//!
//! - **Wayland**: every compositor blends a surface with its alpha (KWin, Mutter, wlroots):
//!   rounded.
//! - **X11**: only with a compositing manager, the owner of the `_NET_WM_CM_S<screen>`
//!   selection (KWin, Mutter, picom, xfwm4's compositor). Without one the alpha is dropped
//!   and the cut corners would show black: square. Also square under NVIDIA's proprietary
//!   driver, whose Vulkan swap chains on X11 offer no alpha mode but opaque as far as known,
//!   which would show the same black corners (not verified on hardware; `FLUXER_SQUARE_WINDOW`
//!   covers any other driver that misbehaves).
//! - **Windows**: never: Windows 11's DWM rounds an undecorated window itself
//!   (`DWMWCP_ROUND`), the window stays opaque; Windows 10 stays square.
//! - Elsewhere (macOS, no display): square.
//!
//! [`SQUARE_WINDOW_ENV`] (`FLUXER_SQUARE_WINDOW`, anything but unset, empty or `0`) forces
//! square, opaque corners everywhere, before anything is asked of the display.

use std::ffi::OsStr;

/// Forces square, opaque window corners (anything but unset, empty or `0`).
pub const SQUARE_WINDOW_ENV: &str = "FLUXER_SQUARE_WINDOW";

/// Whether the window may have rounded corners, and why not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corners {
    Rounded,
    Square(Square),
}

impl Corners {
    /// Whether the corners may be rounded.
    #[must_use]
    pub fn rounded(self) -> bool {
        self == Self::Rounded
    }
}

/// Why the window keeps square corners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Square {
    /// `FLUXER_SQUARE_WINDOW` is set.
    Switch,
    /// Windows: the window manager rounds the window itself (Windows 11) or not at all.
    Windows,
    /// An X11 display without a compositing manager: the alpha would be dropped.
    NoCompositor,
    /// NVIDIA's proprietary driver on X11.
    NvidiaX11,
    /// No display the client knows (macOS, none at all).
    Unsupported,
}

/// The windowing session the window opens on, as winit picks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Wayland,
    X11,
    Windows,
    Other,
}

impl Session {
    /// The session of this process: Windows on Windows; on the other Unixes Wayland when
    /// `WAYLAND_DISPLAY` or `WAYLAND_SOCKET` is set and not empty (winit 0.30 tries Wayland
    /// first then), else X11 when `DISPLAY` is; else none.
    #[must_use]
    pub fn of_process() -> Self {
        Self::from_env(
            cfg!(windows),
            cfg!(all(unix, not(target_os = "macos"))),
            |name| std::env::var_os(name),
        )
    }

    /// [`Session::of_process`] on an OS that is Windows (`windows`) or a Unix with X11 and
    /// Wayland (`free_unix`), its environment read by `var`.
    pub fn from_env(
        windows: bool,
        free_unix: bool,
        var: impl Fn(&str) -> Option<std::ffi::OsString>,
    ) -> Self {
        let set = |name: &str| var(name).is_some_and(|value| !value.is_empty());
        if windows {
            Self::Windows
        } else if !free_unix {
            Self::Other
        } else if set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") {
            Self::Wayland
        } else if set("DISPLAY") {
            Self::X11
        } else {
            Self::Other
        }
    }
}

/// Whether [`SQUARE_WINDOW_ENV`]'s `value` forces square corners: anything but unset, empty or
/// `0`.
#[must_use]
pub fn forced_square(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| !value.is_empty() && value != "0")
}

/// The decision of [`round_corners`]: the switch's `value`, the `session`, whether NVIDIA's
/// proprietary driver is loaded (`nvidia`), and on X11 whether a compositing manager runs
/// (`compositing`, asked only there; `None` when the display could not be asked: square).
pub fn decide(
    switch: Option<&OsStr>,
    session: Session,
    nvidia: impl FnOnce() -> bool,
    compositing: impl FnOnce() -> Option<bool>,
) -> Corners {
    if forced_square(switch) {
        return Corners::Square(Square::Switch);
    }
    match session {
        Session::Windows => Corners::Square(Square::Windows),
        Session::Other => Corners::Square(Square::Unsupported),
        Session::Wayland => Corners::Rounded,
        Session::X11 => {
            if nvidia() {
                Corners::Square(Square::NvidiaX11)
            } else if compositing() == Some(true) {
                Corners::Rounded
            } else {
                Corners::Square(Square::NoCompositor)
            }
        }
    }
}

/// Whether this process's window may have rounded corners ([`decide`] on the process's
/// environment, `/proc/driver/nvidia/version` and, on X11, the display's
/// `_NET_WM_CM_S<screen>` selection). Asks the X server once, on a connection of its own that
/// is closed before it returns; reads nothing else.
#[must_use]
pub fn round_corners() -> Corners {
    decide(
        std::env::var_os(SQUARE_WINDOW_ENV).as_deref(),
        Session::of_process(),
        || std::path::Path::new("/proc/driver/nvidia/version").exists(),
        x11_compositing,
    )
}

/// Whether the X server of `DISPLAY` has a compositing manager: an owner of
/// `_NET_WM_CM_S<screen>`. `None` when it cannot be asked.
#[cfg(all(unix, not(target_os = "macos")))]
fn x11_compositing() -> Option<bool> {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::ConnectionExt as _;

    let (conn, screen) = x11rb::connect(None).ok()?;
    let atom = conn
        .intern_atom(false, format!("_NET_WM_CM_S{screen}").as_bytes())
        .ok()?
        .reply()
        .ok()?
        .atom;
    let owner = conn.get_selection_owner(atom).ok()?.reply().ok()?.owner;
    let _ = conn.flush();
    Some(owner != x11rb::NONE)
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn x11_compositing() -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    #[test]
    fn the_switch_is_anything_but_unset_empty_or_zero() {
        assert!(!forced_square(None));
        assert!(!forced_square(Some(OsStr::new(""))));
        assert!(!forced_square(Some(OsStr::new("0"))));
        assert!(forced_square(Some(OsStr::new("1"))));
        assert!(forced_square(Some(OsStr::new("yes"))));
    }

    #[test]
    fn the_switch_wins_before_the_display_is_asked() {
        for session in [
            Session::Wayland,
            Session::X11,
            Session::Windows,
            Session::Other,
        ] {
            assert_eq!(
                decide(
                    Some(OsStr::new("1")),
                    session,
                    || panic!("no driver check"),
                    || panic!("no display asked")
                ),
                Corners::Square(Square::Switch),
                "{session:?}"
            );
        }
    }

    #[test]
    fn rounded_on_wayland_and_on_a_composited_x11_display() {
        let never = || -> Option<bool> { panic!("Wayland asks no X server") };
        assert_eq!(
            decide(None, Session::Wayland, || false, never),
            Corners::Rounded
        );
        assert_eq!(
            decide(None, Session::X11, || false, || Some(true)),
            Corners::Rounded
        );
        assert!(decide(None, Session::Wayland, || true, never).rounded());
    }

    #[test]
    fn square_where_the_alpha_would_be_lost_or_windows_rounds() {
        assert_eq!(
            decide(None, Session::X11, || false, || Some(false)),
            Corners::Square(Square::NoCompositor)
        );
        assert_eq!(
            decide(None, Session::X11, || false, || None),
            Corners::Square(Square::NoCompositor)
        );
        assert_eq!(
            decide(None, Session::X11, || true, || Some(true)),
            Corners::Square(Square::NvidiaX11)
        );
        assert_eq!(
            decide(None, Session::Windows, || false, || Some(true)),
            Corners::Square(Square::Windows)
        );
        assert_eq!(
            decide(None, Session::Other, || false, || Some(true)),
            Corners::Square(Square::Unsupported)
        );
    }

    #[test]
    fn the_session_is_winits() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| OsString::from(value))
            }
        };
        assert_eq!(
            Session::from_env(
                false,
                true,
                env(&[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0")])
            ),
            Session::Wayland
        );
        assert_eq!(
            Session::from_env(
                false,
                true,
                env(&[("WAYLAND_DISPLAY", ""), ("DISPLAY", ":0")])
            ),
            Session::X11
        );
        assert_eq!(
            Session::from_env(false, true, env(&[("WAYLAND_SOCKET", "3")])),
            Session::Wayland
        );
        assert_eq!(Session::from_env(false, true, env(&[])), Session::Other);
        assert_eq!(
            Session::from_env(true, false, env(&[("DISPLAY", ":0")])),
            Session::Windows
        );
        assert_eq!(
            Session::from_env(false, false, env(&[("DISPLAY", ":0")])),
            Session::Other
        );
    }
}
