//! Whether the window can open at all (#98): `iced`'s windowing (winit 0.30) panics when it
//! cannot create its event loop, so the client asks first and, without a display, exits with
//! a message and status 1 instead of a panic and status 101.
//!
//! The check follows winit's own choice of back end on Linux and the BSDs
//! (`platform_impl/linux/mod.rs`, `EventLoop::new`): Wayland when `WAYLAND_DISPLAY` (or
//! `WAYLAND_SOCKET`) is set and not empty, else X11 when `DISPLAY` is, else none. A Wayland
//! socket is connected to (and closed); an X11 display is opened with `x11rb` (and closed).
//! An inherited `WAYLAND_SOCKET` is not touched: it is taken as reachable. Elsewhere
//! (Windows, macOS) there is always a display.

use std::path::{Path, PathBuf};

/// Why no window can open here; `None` when one can (as far as can be known without opening
/// it).
#[must_use]
pub fn no_display() -> Option<String> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        problem(
            |name| std::env::var(name).ok(),
            |path| std::os::unix::net::UnixStream::connect(path).is_ok(),
            || x11rb::connect(None).is_ok(),
        )
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        None
    }
}

/// [`no_display`] over `env` (a variable's value), `wayland` (whether a socket at that path
/// accepts a connection) and `x11` (whether the `DISPLAY` X server can be opened).
#[must_use]
pub fn problem(
    env: impl Fn(&str) -> Option<String>,
    wayland: impl Fn(&Path) -> bool,
    x11: impl Fn() -> bool,
) -> Option<String> {
    let set = |name: &str| env(name).filter(|value| !value.is_empty());
    if let Some(display) = set("WAYLAND_DISPLAY") {
        let path = wayland_socket(&display, set("XDG_RUNTIME_DIR").as_deref());
        return match path {
            Some(path) if wayland(&path) => None,
            Some(_) => Some(format!(
                "cannot connect to the Wayland compositor (WAYLAND_DISPLAY={display})"
            )),
            None => Some(format!(
                "cannot find the Wayland compositor's socket (WAYLAND_DISPLAY={display}, \
                 XDG_RUNTIME_DIR is not set)"
            )),
        };
    }
    if set("WAYLAND_SOCKET").is_some() {
        return None;
    }
    if let Some(display) = set("DISPLAY") {
        return (!x11()).then(|| format!("cannot open the X11 display (DISPLAY={display})"));
    }
    Some("no display: neither WAYLAND_DISPLAY nor DISPLAY is set".to_owned())
}

/// Where the Wayland socket `display` is (libwayland's rule): an absolute path as it is,
/// else under `XDG_RUNTIME_DIR`; `None` without one.
fn wayland_socket(display: &str, runtime_dir: Option<&str>) -> Option<PathBuf> {
    let display = Path::new(display);
    if display.is_absolute() {
        return Some(display.to_path_buf());
    }
    runtime_dir.map(|dir| Path::new(dir).join(display))
}
