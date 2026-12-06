//! The displays' work areas on Windows (Desktop shell 24): one per monitor
//! `EnumDisplayMonitors` lists, each `MONITORINFO::rcWork` (the monitor without the task bar
//! and docked bars), as Electron's `screen.getAllDisplays()` gives the original its work areas
//! (`D/Window.ts:189-277`).
//!
//! **Units (#1230).** The core compares them with the window's saved position and size,
//! which are the monitor's logical pixels: winit reports physical pixels divided by the
//! window's scale factor, the DPI of the monitor it is on over 96 (`Opened`, `Moved` and
//! `Resized` through iced, #1222). So each work area is read in physical pixels and divided
//! by its own monitor's scale ([`logical_work_area`]): a window that was on a monitor is then
//! inside that monitor's area in the same unit, whatever the display scale.
//!
//! The rectangles are read on a thread made per-monitor-v2 DPI aware for the call
//! (`SetThreadDpiAwarenessContext`), with each monitor's effective DPI (`GetDpiForMonitor`).
//! The read happens at start, before the window's event loop makes the process DPI aware
//! (winit's `become_dpi_aware`; the executable has no manifest that says so): without the
//! thread's own awareness Windows would answer with coordinates virtualised to 96 DPI, which
//! only match the saved ones while every monitor has the same scale.
//!
//! [`work_area_from_edges`] and [`logical_work_area`] are plain arithmetic, compiled and
//! tested on every OS; only [`monitor_work_areas`] calls Windows.

use super::Rect;

/// A Win32 `RECT` (left, top, right, bottom; right and bottom exclusive) as a [`Rect`];
/// `None` when it is empty or inverted. Never overflows.
#[must_use]
pub fn work_area_from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Option<Rect> {
    let width = i64::from(right) - i64::from(left);
    let height = i64::from(bottom) - i64::from(top);
    if width <= 0 || height <= 0 {
        return None;
    }
    Some(Rect {
        x: left,
        y: top,
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
    })
}

/// Windows' 100 %: 96 DPI.
pub const BASE_DPI: u32 = 96;

/// `area`, in physical virtual-screen pixels, in the logical pixels of its monitor whose
/// effective DPI is `dpi`: each edge divided by the scale (`dpi` / 96) and rounded to the
/// nearest pixel, the unit winit reports a window's position and size in while it is on that
/// monitor. A `dpi` of 0 (not known) counts as 96. `None` when nothing is left.
#[must_use]
pub fn logical_work_area(area: Rect, dpi: u32) -> Option<Rect> {
    let dpi = i64::from(if dpi == 0 { BASE_DPI } else { dpi });
    let base = i64::from(BASE_DPI);
    // `round(edge × 96 / dpi)`, halves up, for negative edges too.
    let scale = |edge: i64| (2 * edge * base + dpi).div_euclid(2 * dpi);
    let left = scale(i64::from(area.x));
    let top = scale(i64::from(area.y));
    let right = scale(i64::from(area.x) + i64::from(area.width));
    let bottom = scale(i64::from(area.y) + i64::from(area.height));
    work_area_from_edges(
        i32::try_from(left).ok()?,
        i32::try_from(top).ok()?,
        i32::try_from(right).ok()?,
        i32::try_from(bottom).ok()?,
    )
}

/// Every monitor's work area, in its logical pixels ([`logical_work_area`]); empty when
/// Windows does not answer.
#[cfg(windows)]
pub(super) fn monitor_work_areas() -> Vec<Rect> {
    use ::windows::Win32::Foundation::{LPARAM, RECT};
    use ::windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use ::windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
        SetThreadDpiAwarenessContext,
    };
    use ::windows::core::BOOL;

    /// Adds `monitor`'s work area to the `Vec<Rect>` that `data` points at; always goes on.
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _hdc: HDC,
        _clip: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        // SAFETY: `data` is the address of the `Vec<Rect>` below, which outlives the
        // `EnumDisplayMonitors` call that calls this, on this thread, one call at a time.
        let areas = unsafe { &mut *(data.0 as *mut Vec<Rect>) };
        let mut info = MONITORINFO {
            cbSize: u32::try_from(size_of::<MONITORINFO>()).unwrap_or(0),
            ..MONITORINFO::default()
        };
        // SAFETY: `monitor` comes from Windows for this enumeration; `info` is a live
        // `MONITORINFO` whose `cbSize` says which structure it is.
        if unsafe { GetMonitorInfoW(monitor, &raw mut info) }.as_bool() {
            let work = info.rcWork;
            let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
            // SAFETY: as above; the two out-values are locals. A failure leaves them 0,
            // which `logical_work_area` takes as 96.
            let _ = unsafe {
                GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y)
            };
            if let Some(area) = work_area_from_edges(work.left, work.top, work.right, work.bottom)
                .and_then(|area| logical_work_area(area, dpi_x))
            {
                areas.push(area);
            }
        }
        BOOL::from(true)
    }

    // Physical pixels and each monitor's own DPI, whatever the process's awareness is yet.
    // SAFETY: changes this thread's own DPI awareness only; it has no window, and the
    // previous context is put back below.
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if previous.0.is_null() {
        // Before Windows 10 1607: the process's own awareness applies; the DPI then matches
        // the coordinates Windows gives, so the division stays right.
        tracing::debug!("displays: per-monitor-v2 DPI awareness refused for the read");
    }
    let mut areas: Vec<Rect> = Vec::new();
    // SAFETY: no device context and no clip: every monitor of the virtual screen. `collect`
    // only reads `MONITORINFO` and the DPI and pushes onto `areas`, which lives until the call
    // returns.
    let listed =
        unsafe { EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut areas as isize)) };
    if !previous.0.is_null() {
        // SAFETY: the context this thread had before, from the call above.
        let _ = unsafe { SetThreadDpiAwarenessContext(previous) };
    }
    if listed.as_bool() { areas } else { Vec::new() }
}

#[cfg(all(test, windows))]
mod tests {
    /// The real monitors, printed for the person running it. Opt-in, `FLUXER_DESKTOP_TESTS=1`.
    #[test]
    fn real_monitor_work_areas() {
        if std::env::var_os("FLUXER_DESKTOP_TESTS").is_none() {
            return;
        }
        let found = super::monitor_work_areas();
        eprintln!("displays: {found:?}");
        assert!(!found.is_empty());
    }
}

/// The units at a display scale of 150 % (#1230), on every OS: the work areas Windows gives
/// in physical pixels become the monitor's logical pixels, the unit the window's saved
/// position and size are in, and `restore` then judges a saved window as Windows shows it.
#[cfg(test)]
mod units {
    use flaxative_core::WindowSettings;
    use flaxative_core::shell::window::{DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, restore};

    use super::{Rect, logical_work_area};

    /// 150 %.
    const DPI_150: u32 = 144;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// Two 2560 × 1440 monitors side by side at 150 %, a 60 px task bar on each, as
    /// `rcWork` gives them (physical virtual-screen pixels).
    fn physical() -> [Rect; 2] {
        [rect(0, 0, 2560, 1380), rect(2560, 0, 2560, 1380)]
    }

    #[test]
    fn work_areas_are_divided_by_their_monitors_scale() {
        let [left, right] = physical();
        assert_eq!(
            logical_work_area(left, DPI_150),
            Some(rect(0, 0, 1707, 920))
        );
        assert_eq!(
            logical_work_area(right, DPI_150),
            Some(rect(1707, 0, 1706, 920))
        );
        // 100 %, and a monitor that reports no DPI, are left as they are.
        assert_eq!(logical_work_area(left, 96), Some(left));
        assert_eq!(logical_work_area(left, 0), Some(left));
        // Negative coordinates (a monitor left of the primary) round the same way.
        assert_eq!(
            logical_work_area(rect(-2560, -300, 2560, 1380), DPI_150),
            Some(rect(-1707, -200, 1707, 920))
        );
    }

    #[test]
    fn a_window_saved_on_the_second_monitor_comes_back_there() {
        let displays: Vec<Rect> = physical()
            .into_iter()
            .filter_map(|area| logical_work_area(area, DPI_150))
            .collect();
        // At the far edge of the right monitor: physical (4480, 600), 960 × 600 logical
        // (1440 × 900 physical), saved as winit reports it (physical / 1.5).
        let saved = WindowSettings {
            x: Some(2987),
            y: Some(400),
            w: 640,
            h: 400,
            maximized: false,
        };
        let placement = restore(saved, &displays);
        assert_eq!(placement.position, Some((2987, 400)));
        assert_eq!(placement.size, (640, 400));
    }

    #[test]
    fn a_window_saved_on_a_monitor_now_gone_gets_the_default() {
        // The right monitor unplugged. In physical pixels (the bug) the logical position
        // (2000, 400) would still be on the left monitor, and the window would open off
        // every screen at physical (3000, 600).
        let saved = WindowSettings {
            x: Some(2000),
            y: Some(400),
            w: 640,
            h: 400,
            maximized: false,
        };
        let [left, _] = physical();
        assert!(restore(saved, &[left]).position.is_some(), "the bug");
        let displays: Vec<Rect> = logical_work_area(left, DPI_150).into_iter().collect();
        let placement = restore(saved, &displays);
        assert_eq!(placement.position, None);
        assert_eq!(
            placement.size,
            (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT)
        );
    }

    #[test]
    fn a_maximised_window_fits_its_logical_work_area() {
        // Maximised on the left monitor: winit reports the work area's logical size.
        let saved = WindowSettings {
            x: Some(0),
            y: Some(0),
            w: 1707,
            h: 920,
            maximized: true,
        };
        let displays: Vec<Rect> = physical()
            .into_iter()
            .filter_map(|area| logical_work_area(area, DPI_150))
            .collect();
        let placement = restore(saved, &displays);
        assert_eq!(placement.position, Some((0, 0)));
        assert_eq!(placement.size, (1707, 920));
        assert!(placement.maximized);
    }
}
