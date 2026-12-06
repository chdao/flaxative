//! X11 work areas through RandR and `_NET_WORKAREA`, read with `x11rb` (pure Rust, no libxcb).
//!
//! **Units (#1253).** RandR and `_NET_WORKAREA` speak physical pixels; the window's saved
//! position and size are the monitor's logical pixels (winit's physical over its scale
//! factor, #1222). So each monitor's work area is divided by the scale winit 0.30 uses for
//! that monitor, found the same way (`platform_impl/linux/x11/util/randr.rs:104-153`):
//! `WINIT_X11_SCALE_FACTOR` (a number, or `randr`), else `Xft/DPI` from XSETTINGS, else
//! `Xft.dpi` from the resource database, each over 96, else the monitor's physical DPI
//! quantised to twelfths ([`randr_scale`]).

use x11rb::connection::Connection as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;

use super::{BASE_DPI, Rect, logical_work_area, work_areas};

/// The work areas of the X server `display` (`":0"`); empty on any error.
pub(super) fn x11_work_areas(display: &str) -> Vec<Rect> {
    let (connection, screen) = match x11rb::connect(Some(display)) {
        Ok(connected) => connected,
        Err(error) => {
            tracing::debug!(%error, "no X server to read the displays from");
            return Vec::new();
        }
    };
    let Some(root) = connection
        .setup()
        .roots
        .get(screen)
        .map(|screen| (screen.root, screen.width_in_pixels, screen.height_in_pixels))
    else {
        return Vec::new();
    };
    let (root, width, height) = root;
    let monitors = monitors(&connection, root).unwrap_or_else(|| {
        // No RandR 1.5: the whole screen as one display, its size in millimetres unknown.
        vec![Monitor {
            rect: Rect {
                x: 0,
                y: 0,
                width: u32::from(width),
                height: u32::from(height),
            },
            millimetres: (0, 0),
        }]
    });
    let env = std::env::var("WINIT_X11_SCALE_FACTOR").ok();
    let xft_dpi = xsettings_dpi(&connection, screen).or_else(|| resource_dpi(&connection, root));
    logical_work_areas(
        &monitors,
        work_area(&connection, root),
        env.as_deref(),
        xft_dpi,
    )
}

/// Each monitor cut to the desktop's `work_area` ([`work_areas`]), then divided by the
/// scale winit gives that monitor ([`scale_factor`]): the work areas in the unit of the
/// window's saved position and size.
pub(super) fn logical_work_areas(
    monitors: &[Monitor],
    work_area: Option<Rect>,
    env: Option<&str>,
    xft_dpi: Option<f64>,
) -> Vec<Rect> {
    let rects: Vec<Rect> = monitors.iter().map(|monitor| monitor.rect).collect();
    // `work_areas` drops empty monitors only and keeps the order; keep the pairs in step.
    let live = monitors
        .iter()
        .filter(|monitor| monitor.rect.width > 0 && monitor.rect.height > 0);
    work_areas(&rects, work_area)
        .into_iter()
        .zip(live)
        .filter_map(|(area, monitor)| {
            logical_work_area(area, scale_dpi(scale_factor(env, xft_dpi, monitor)))
        })
        .collect()
}

/// A RandR monitor: its rectangle in physical pixels and its physical size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Monitor {
    pub rect: Rect,
    /// Width and height in millimetres; 0 when not known.
    pub millimetres: (u32, u32),
}

/// The scale factor winit 0.30 gives a window on `monitor`: the `WINIT_X11_SCALE_FACTOR`
/// override (`env`: a positive number, or `randr` for the monitor's own DPI; empty or
/// unreadable counts as not set, where winit would panic), else `xft_dpi` / 96, else
/// [`randr_scale`].
pub(super) fn scale_factor(env: Option<&str>, xft_dpi: Option<f64>, monitor: &Monitor) -> f64 {
    let randr = || randr_scale(monitor);
    match env.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) if value.eq_ignore_ascii_case("randr") => return randr(),
        Some(value) => {
            if let Ok(scale) = value.parse::<f64>()
                && scale.is_normal()
                && scale > 0.0
            {
                return scale;
            }
        }
        None => {}
    }
    match xft_dpi.filter(|dpi| dpi.is_normal() && *dpi > 0.0) {
        Some(dpi) => dpi / f64::from(BASE_DPI),
        None => randr(),
    }
}

/// winit's `calc_dpi_factor`: the monitor's pixels per millimetre as a scale, in twelfths,
/// at least 1 and 1 again above 20; 1 when the size in millimetres is not known.
pub(super) fn randr_scale(monitor: &Monitor) -> f64 {
    let (width_mm, height_mm) = monitor.millimetres;
    if width_mm == 0 || height_mm == 0 {
        return 1.0;
    }
    let pixels = f64::from(monitor.rect.width) * f64::from(monitor.rect.height);
    let ppmm = (pixels / (f64::from(width_mm) * f64::from(height_mm))).sqrt();
    let factor = ((ppmm * (12.0 * 25.4 / 96.0)).round() / 12.0).max(1.0);
    if factor <= 20.0 { factor } else { 1.0 }
}

/// A scale factor as the DPI [`logical_work_area`] divides by (1.5 is 144).
pub(super) fn scale_dpi(scale: f64) -> u32 {
    let dpi = (scale * f64::from(BASE_DPI)).round();
    if dpi.is_finite() && dpi >= 1.0 && dpi <= f64::from(u32::MAX) {
        // In range and whole, checked above.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let dpi = dpi as u32;
        dpi
    } else {
        BASE_DPI
    }
}

/// `Xft/DPI` from the screen's XSETTINGS manager (`_XSETTINGS_S{screen}`), in DPI.
fn xsettings_dpi(connection: &RustConnection, screen: usize) -> Option<f64> {
    let atom = |name: &[u8]| -> Option<u32> {
        let atom = connection.intern_atom(false, name).ok()?.reply().ok()?.atom;
        (atom != u32::from(AtomEnum::NONE)).then_some(atom)
    };
    let selection = atom(format!("_XSETTINGS_S{screen}").as_bytes())?;
    let owner = connection
        .get_selection_owner(selection)
        .ok()?
        .reply()
        .ok()?
        .owner;
    if owner == x11rb::NONE {
        return None;
    }
    let settings = atom(b"_XSETTINGS_SETTINGS")?;
    let reply = connection
        .get_property(false, owner, settings, settings, 0, u32::MAX / 4)
        .ok()?
        .reply()
        .ok()?;
    xsettings_xft_dpi(&reply.value)
}

/// The `Xft/DPI` integer of an `_XSETTINGS_SETTINGS` block, in DPI (it is stored in 1024ths);
/// `None` when it is missing, not an integer, or the block is malformed.
pub(super) fn xsettings_xft_dpi(data: &[u8]) -> Option<f64> {
    let (&order, rest) = data.split_first()?;
    let big = order == b'B';
    let read = |bytes: &[u8]| -> Option<u32> {
        let bytes: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        })
    };
    let read16 = |bytes: &[u8]| -> Option<usize> {
        let bytes: [u8; 2] = bytes.get(..2)?.try_into().ok()?;
        Some(usize::from(if big {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        }))
    };
    let padded = |len: usize| len.div_ceil(4) * 4;
    // Three bytes of padding and the serial, then the count.
    let count = read(rest.get(7..)?)?;
    let mut at = rest.get(11..)?;
    for _ in 0..count {
        let kind = *at.first()?;
        let name_len = read16(at.get(2..)?)?;
        let name = at.get(4..4 + name_len)?;
        // The value starts after the padded name and the setting's serial.
        let value = at.get(4 + padded(name_len) + 4..)?;
        let value_len = match kind {
            0 => 4,
            1 => 4 + padded(usize::try_from(read(value)?).ok()?),
            2 => 8,
            _ => return None,
        };
        if name == b"Xft/DPI" {
            if kind != 0 {
                return None;
            }
            #[allow(clippy::cast_possible_wrap)]
            let dpi = read(value)? as i32;
            return Some(f64::from(dpi) / 1024.0);
        }
        at = value.get(value_len..)?;
    }
    None
}

/// `Xft.dpi` from the root window's `RESOURCE_MANAGER` (the resource database `xrdb` loads).
fn resource_dpi(connection: &RustConnection, root: Window) -> Option<f64> {
    let reply = connection
        .get_property(
            false,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            u32::MAX / 4,
        )
        .ok()?
        .reply()
        .ok()?;
    resource_xft_dpi(&String::from_utf8_lossy(&reply.value))
}

/// The `Xft.dpi` entry of a resource database string (`Xft.dpi:\t144`).
pub(super) fn resource_xft_dpi(database: &str) -> Option<f64> {
    database.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "Xft.dpi")
            .then(|| value.trim().parse::<f64>().ok())
            .flatten()
    })
}

/// The RandR monitors (1.5, `RRGetMonitors`, active ones only).
fn monitors(connection: &RustConnection, root: Window) -> Option<Vec<Monitor>> {
    let reply = connection
        .randr_get_monitors(root, true)
        .ok()?
        .reply()
        .map_err(|error| tracing::debug!(%error, "RandR monitors not available"))
        .ok()?;
    let monitors: Vec<Monitor> = reply
        .monitors
        .iter()
        .map(|monitor| Monitor {
            rect: Rect {
                x: i32::from(monitor.x),
                y: i32::from(monitor.y),
                width: u32::from(monitor.width),
                height: u32::from(monitor.height),
            },
            millimetres: (monitor.width_in_millimeters, monitor.height_in_millimeters),
        })
        .collect();
    (!monitors.is_empty()).then_some(monitors)
}

/// The current desktop's `_NET_WORKAREA` (EWMH: four cardinals per desktop), when the window
/// manager publishes it.
fn work_area(connection: &RustConnection, root: Window) -> Option<Rect> {
    let atom = |name: &[u8]| -> Option<u32> {
        let atom = connection.intern_atom(true, name).ok()?.reply().ok()?.atom;
        (atom != u32::from(AtomEnum::NONE)).then_some(atom)
    };
    let cardinals = |property: u32| -> Option<Vec<u32>> {
        let reply = connection
            .get_property(false, root, property, AtomEnum::CARDINAL, 0, 1024)
            .ok()?
            .reply()
            .ok()?;
        Some(reply.value32()?.collect())
    };
    let desktop = atom(b"_NET_CURRENT_DESKTOP")
        .and_then(cardinals)
        .and_then(|values| values.first().copied())
        .unwrap_or(0);
    let areas = cardinals(atom(b"_NET_WORKAREA")?)?;
    let start = usize::try_from(desktop).ok()?.checked_mul(4)?;
    let area = areas
        .get(start..start.checked_add(4)?)
        .or(areas.get(0..4))?;
    // The values are CARDINALs; x and y are on the root window, never negative in practice.
    Some(Rect {
        x: i32::try_from(area[0]).ok()?,
        y: i32::try_from(area[1]).ok()?,
        width: area[2],
        height: area[3],
    })
}

#[cfg(test)]
mod tests {
    use flaxative_core::WindowSettings;
    use flaxative_core::shell::window::restore;

    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// Two 2560 × 1440 monitors of 597 × 336 mm (27", about 109 DPI) side by side.
    fn two_monitors() -> [Monitor; 2] {
        [
            Monitor {
                rect: rect(0, 0, 2560, 1440),
                millimetres: (597, 336),
            },
            Monitor {
                rect: rect(2560, 0, 2560, 1440),
                millimetres: (597, 336),
            },
        ]
    }

    #[test]
    fn the_scale_is_found_as_winit_finds_it() {
        let [monitor, _] = two_monitors();
        // The override wins, then Xft.dpi, then the monitor's own DPI.
        assert_eq!(scale_factor(Some("2"), Some(144.0), &monitor), 2.0);
        assert_eq!(scale_factor(Some("1.25"), None, &monitor), 1.25);
        assert_eq!(scale_factor(None, Some(144.0), &monitor), 1.5);
        assert_eq!(scale_factor(Some(""), Some(120.0), &monitor), 1.25);
        // 109 DPI is 4.29 px/mm, 13.6 twelfths: 14/12.
        let randr = 14.0 / 12.0;
        assert_eq!(scale_factor(None, None, &monitor), randr);
        assert_eq!(scale_factor(Some("randr"), Some(144.0), &monitor), randr);
        // Unreadable overrides (winit panics) and DPIs are not set.
        assert_eq!(scale_factor(Some("-1"), Some(96.0), &monitor), 1.0);
        assert_eq!(scale_factor(Some("big"), Some(0.0), &monitor), randr);
        // An unknown physical size, a low or an absurd DPI.
        let unknown = Monitor {
            millimetres: (0, 0),
            ..monitor
        };
        assert_eq!(randr_scale(&unknown), 1.0);
        let low = Monitor {
            millimetres: (1000, 600),
            ..monitor
        };
        assert_eq!(randr_scale(&low), 1.0);
        let absurd = Monitor {
            millimetres: (1, 1),
            ..monitor
        };
        assert_eq!(randr_scale(&absurd), 1.0);
        assert_eq!(scale_dpi(1.5), 144);
        assert_eq!(scale_dpi(randr), 112);
        assert_eq!(scale_dpi(f64::NAN), BASE_DPI);
    }

    /// The case of #1253: Xft.dpi 144 (KDE or GNOME on X11 at 150 %), a window saved at
    /// logical x 2000 (physical 3000, the right monitor), the right monitor unplugged.
    #[test]
    fn x11_work_areas_are_in_logical_pixels() {
        let [left, right] = two_monitors();
        let panel = Some(rect(0, 0, 5120, 1380));
        assert_eq!(
            logical_work_areas(&[left, right], panel, None, Some(144.0)),
            [rect(0, 0, 1707, 920), rect(1707, 0, 1706, 920)]
        );
        // At 100 % nothing changes.
        assert_eq!(
            logical_work_areas(&[left], None, Some("1"), Some(144.0)),
            [rect(0, 0, 2560, 1440)]
        );
        let saved = WindowSettings {
            x: Some(2000),
            y: Some(400),
            w: 640,
            h: 400,
            maximized: false,
        };
        // In physical pixels (the bug) the left monitor still holds x 2000.
        assert!(restore(saved, &[left.rect]).position.is_some(), "the bug");
        let displays = logical_work_areas(&[left], None, None, Some(144.0));
        assert_eq!(restore(saved, &displays).position, None);
        // Still plugged in, it comes back where it was.
        let displays = logical_work_areas(&[left, right], None, None, Some(144.0));
        assert_eq!(restore(saved, &displays).position, Some((2000, 400)));
        // An empty monitor does not shift the scales of the others.
        let empty = Monitor {
            rect: rect(0, 0, 0, 0),
            millimetres: (1, 1),
        };
        assert_eq!(
            logical_work_areas(&[empty, left], None, Some("randr"), None),
            logical_work_areas(&[left], None, Some("randr"), None)
        );
    }

    /// An `_XSETTINGS_SETTINGS` block: `order` byte, padding, serial, then the settings.
    fn xsettings(big: bool, settings: &[(u8, &[u8], Vec<u8>)]) -> Vec<u8> {
        let u32b = |value: u32| {
            if big {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            }
        };
        let mut data = vec![if big { b'B' } else { b'l' }, 0, 0, 0];
        data.extend(u32b(7));
        data.extend(u32b(u32::try_from(settings.len()).unwrap()));
        for (kind, name, value) in settings {
            data.push(*kind);
            data.push(0);
            let len = u16::try_from(name.len()).unwrap();
            data.extend(if big {
                len.to_be_bytes()
            } else {
                len.to_le_bytes()
            });
            data.extend(*name);
            data.resize(data.len().div_ceil(4) * 4, 0);
            data.extend(u32b(1));
            data.extend(value);
        }
        data
    }

    #[test]
    fn xft_dpi_is_read_from_xsettings_and_the_resource_database() {
        let string = |text: &[u8], big: bool| {
            let len = u32::try_from(text.len()).unwrap();
            let mut value = if big {
                len.to_be_bytes().to_vec()
            } else {
                len.to_le_bytes().to_vec()
            };
            value.extend(text);
            value.resize(value.len().div_ceil(4) * 4, 0);
            value
        };
        for big in [false, true] {
            let int = |value: u32| {
                if big {
                    value.to_be_bytes().to_vec()
                } else {
                    value.to_le_bytes().to_vec()
                }
            };
            let block = xsettings(
                big,
                &[
                    (1, b"Net/ThemeName", string(b"Breeze", big)),
                    (2, b"Gtk/Color", vec![0; 8]),
                    (0, b"Xft/Antialias", int(1)),
                    (0, b"Xft/DPI", int(144 * 1024)),
                ],
            );
            assert_eq!(xsettings_xft_dpi(&block), Some(144.0));
            let without = xsettings(big, &[(0, b"Xft/Hinting", int(1))]);
            assert_eq!(xsettings_xft_dpi(&without), None);
            // Cut short anywhere: nothing, and no panic.
            for end in 0..block.len() {
                assert_eq!(xsettings_xft_dpi(&block[..end]), None);
            }
        }
        assert_eq!(
            resource_xft_dpi("Xcursor.size:\t24\nXft.dpi:\t144\nXft.hinting:\t1\n"),
            Some(144.0)
        );
        assert_eq!(resource_xft_dpi("Xft.dpi: 120"), Some(120.0));
        assert_eq!(resource_xft_dpi("Xft.hinting:\t1"), None);
    }
}
