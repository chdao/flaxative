//! The displays' work areas (Desktop shell 23 and 24, spec §7.1): what
//! `flaxative_core::shell::window::restore` checks a saved window position against
//! (`ShellEvent::Displays`), as the original checks it against `screen.getAllDisplays()`'s
//! work areas (`D/Window.ts:189-277`).
//!
//! [`displays`] answers for this session:
//!
//! - X11: one work area per RandR monitor (`RRGetMonitors`), each cut to the desktop's
//!   `_NET_WORKAREA` (panels and docks taken off) when the window manager publishes it,
//!   then divided by the scale winit gives that monitor (`WINIT_X11_SCALE_FACTOR`, `Xft.dpi`
//!   or the monitor's DPI): the monitor's logical pixels, as on Windows (#1253).
//! - Wayland: none. A Wayland client has no global coordinates and cannot place its window,
//!   so there is nothing to check a position against; the core restores the size only.
//! - Windows: one work area per monitor `EnumDisplayMonitors` lists (`MONITORINFO::rcWork`),
//!   read in physical pixels and divided by the monitor's scale: the monitor's logical
//!   pixels, the unit the window's saved position and size are in (#1230).
//!
//! The call blocks on an X server round trip: call it from a blocking thread.

#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
mod windows;

pub use flaxative_core::shell::Rect;

pub use windows::{BASE_DPI, logical_work_area, work_area_from_edges};

/// The work areas of this session's displays; empty when they cannot be known (Wayland, no
/// X server, an error, a system without an implementation).
#[must_use]
pub fn displays() -> Vec<Rect> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let display = std::env::var("DISPLAY").ok();
        let wayland = std::env::var("WAYLAND_DISPLAY").ok();
        displays_on(display.as_deref(), wayland.as_deref())
    }
    #[cfg(windows)]
    {
        windows::monitor_work_areas()
    }
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    {
        Vec::new()
    }
}

/// [`displays`] for a session with these `DISPLAY` and `WAYLAND_DISPLAY` values: empty on
/// Wayland (even with XWayland, whose coordinates are not the desktop's) and without an X
/// display; else asks that X server.
#[cfg(all(unix, not(target_os = "macos")))]
#[must_use]
pub fn displays_on(x11_display: Option<&str>, wayland_display: Option<&str>) -> Vec<Rect> {
    if wayland_display.is_some_and(|display| !display.is_empty()) {
        return Vec::new();
    }
    match x11_display.filter(|display| !display.is_empty()) {
        Some(display) => linux::x11_work_areas(display),
        None => Vec::new(),
    }
}

/// Each monitor cut to the desktop's work area; a monitor the work area does not reach (a
/// window manager that publishes one area for the first monitor only, or a stale value) is
/// kept whole. Without a work area, the monitors as they are. Empty monitors are dropped.
#[must_use]
pub fn work_areas(monitors: &[Rect], work_area: Option<Rect>) -> Vec<Rect> {
    monitors
        .iter()
        .filter(|monitor| monitor.width > 0 && monitor.height > 0)
        .map(|monitor| {
            work_area
                .and_then(|area| intersect(*monitor, area))
                .unwrap_or(*monitor)
        })
        .collect()
}

/// The overlap of two rectangles; `None` when they do not overlap.
fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let right = |r: Rect| i64::from(r.x) + i64::from(r.width);
    let bottom = |r: Rect| i64::from(r.y) + i64::from(r.height);
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let width = right(a).min(right(b)) - i64::from(x);
    let height = bottom(a).min(bottom(b)) - i64::from(y);
    if width <= 0 || height <= 0 {
        return None;
    }
    Some(Rect {
        x,
        y,
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn displays_empty_without_x11() {
        assert!(displays_on(None, None).is_empty());
        assert!(displays_on(Some(""), None).is_empty());
        // Wayland, with or without XWayland: no global coordinates.
        assert!(displays_on(Some(":0"), Some("wayland-0")).is_empty());
        assert!(displays_on(None, Some("wayland-1")).is_empty());
        // An X display that is not there: nothing, and no panic.
        assert!(displays_on(Some(":4093"), None).is_empty());
        assert!(displays_on(Some("not a display"), Some("")).is_empty());
    }

    #[test]
    fn monitors_are_cut_to_the_work_area() {
        // Two 1920×1080 monitors side by side, a 32 px panel at the top of the whole desktop.
        let monitors = [rect(0, 0, 1920, 1080), rect(1920, 0, 1920, 1080)];
        let area = rect(0, 32, 3840, 1048);
        assert_eq!(
            work_areas(&monitors, Some(area)),
            [rect(0, 32, 1920, 1048), rect(1920, 32, 1920, 1048)]
        );
    }

    #[test]
    fn without_a_work_area_the_monitors() {
        let monitors = [rect(-1280, 0, 1280, 1024), rect(0, 0, 2560, 1440)];
        assert_eq!(work_areas(&monitors, None), monitors);
    }

    #[test]
    fn a_monitor_outside_the_work_area_is_kept_whole() {
        let monitors = [rect(0, 0, 1920, 1080), rect(1920, 0, 1280, 1024)];
        let area = rect(0, 0, 1920, 1040);
        assert_eq!(
            work_areas(&monitors, Some(area)),
            [rect(0, 0, 1920, 1040), rect(1920, 0, 1280, 1024)]
        );
    }

    #[test]
    fn empty_monitors_are_dropped() {
        let monitors = [rect(0, 0, 0, 1080), rect(0, 0, 1920, 1080)];
        assert_eq!(work_areas(&monitors, None), [rect(0, 0, 1920, 1080)]);
    }

    /// The real X server's displays, when one is there: prints them for the person running
    /// it. Opt-in, `FLUXER_DESKTOP_TESTS=1`; reads only.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn real_displays() {
        if std::env::var_os("FLUXER_DESKTOP_TESTS").is_none() {
            return;
        }
        let found = displays();
        eprintln!("displays: {found:?}");
        assert!(found.iter().all(|area| area.width > 0 && area.height > 0));
    }
}
