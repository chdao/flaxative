//! The X11 back end of the overlay (Overlay plan Task 8, spec §6.2).
//!
//! The pure parts run everywhere the back end compiles: where the panel goes on a RandR
//! monitor, the scale from `Xft.dpi`, the window's attributes and the empty input shape as
//! data, the `PutImage` strips.
//!
//! The rest is opt-in and runs **only inside a private Xvfb** that the same command started
//! (`tests/common/private_display.rs` refuses anything else):
//!
//! ```text
//! FLUXER_OVERLAY_TESTS=1 tools/overlay-private-display.sh xvfb -- \
//!     cargo test -p flaxative-platform --test overlay_x11
//! ```
#![cfg(all(unix, not(target_os = "macos")))]

#[path = "common/private_display.rs"]
mod private_display;

use flaxative_core::overlay::{CaptureExclusion, OverlayBackend, OverlayCorner, OverlayOutput};
use flaxative_platform::overlay::geometry::Rect;
use flaxative_platform::overlay::x11::{
    ARGB_DEPTH, X11Monitor, X11Options, X11Overlay, empty_input_region, input_shape_request,
    origin_on, outputs, put_image_rows, scale_from_resources, window_attributes,
};
use flaxative_platform::overlay::{OverlayBitmap, OverlaySurface, Placement, SurfaceEvent};
use x11rb::protocol::shape::SK;
use x11rb::protocol::xproto::EventMask;

fn monitor(name: &str, primary: bool, x: i32, y: i32, width: u32, height: u32) -> X11Monitor {
    X11Monitor {
        name: name.to_owned(),
        primary,
        rect: Rect {
            x,
            y,
            width,
            height,
        },
    }
}

/// Two monitors side by side, the right one primary.
fn two_monitors() -> Vec<X11Monitor> {
    vec![
        monitor("DP-1", false, 0, 0, 1920, 1080),
        monitor("HDMI-A-1", true, 1920, 0, 2560, 1440),
    ]
}

const SCREEN: Rect = Rect {
    x: 0,
    y: 0,
    width: 4480,
    height: 1440,
};

#[test]
fn origin_from_randr_monitor() {
    let monitors = two_monitors();
    let at = |corner, output: Option<&str>, scale| {
        let placement = Placement {
            output: output.map(str::to_owned),
            ..Placement::new(corner)
        };
        origin_on(&monitors, SCREEN, &placement, scale, (200, 100))
    };
    // Automatic is the primary monitor.
    assert_eq!(at(OverlayCorner::TopLeft, None, 1.0), (1920 + 16, 16));
    assert_eq!(
        at(OverlayCorner::BottomRight, None, 1.0),
        (1920 + 2560 - 200 - 16, 1440 - 100 - 16)
    );
    // By name.
    assert_eq!(at(OverlayCorner::TopLeft, Some("DP-1"), 1.0), (16, 16));
    assert_eq!(
        at(OverlayCorner::TopRight, Some("DP-1"), 1.0),
        (1920 - 200 - 16, 16)
    );
    assert_eq!(
        at(OverlayCorner::BottomLeft, Some("DP-1"), 1.0),
        (16, 1080 - 100 - 16)
    );
    // An unknown name is automatic.
    assert_eq!(
        at(OverlayCorner::TopLeft, Some("VGA-9"), 1.0),
        (1920 + 16, 16)
    );
    // The margin is in logical pixels: twice as many device pixels at scale 2.
    assert_eq!(at(OverlayCorner::TopLeft, Some("DP-1"), 2.0), (32, 32));
    assert_eq!(at(OverlayCorner::TopLeft, Some("DP-1"), 1.5), (24, 24));

    // No primary: the first monitor. No monitor at all (no RandR 1.5): the whole screen.
    let no_primary = vec![
        monitor("DP-1", false, 100, 50, 1920, 1080),
        monitor("DP-2", false, 2020, 50, 1920, 1080),
    ];
    let placement = Placement::new(OverlayCorner::TopLeft);
    assert_eq!(
        origin_on(&no_primary, SCREEN, &placement, 1.0, (200, 100)),
        (116, 66)
    );
    let placement = Placement::new(OverlayCorner::BottomRight);
    assert_eq!(
        origin_on(&[], SCREEN, &placement, 1.0, (200, 100)),
        (4480 - 200 - 16, 1440 - 100 - 16)
    );
}

#[test]
fn monitors_are_reported_as_outputs() {
    assert_eq!(
        outputs(&two_monitors()),
        vec![
            OverlayOutput {
                name: "DP-1".to_owned(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            OverlayOutput {
                name: "HDMI-A-1".to_owned(),
                x: 1920,
                y: 0,
                width: 2560,
                height: 1440,
            },
        ]
    );
}

#[test]
fn scale_from_xft_dpi() {
    assert!((scale_from_resources(Some("Xft.dpi:\t96\n")) - 1.0).abs() < f32::EPSILON);
    assert!((scale_from_resources(Some("Xft.dpi:\t192\n")) - 2.0).abs() < f32::EPSILON);
    assert!(
        (scale_from_resources(Some(
            "Xcursor.size:\t24\nXft.antialias:\t1\nXft.dpi:\t144\nXft.hinting:\t1\n"
        )) - 1.5)
            .abs()
            < f32::EPSILON
    );
    // Spaces around the colon, a fractional value.
    assert!((scale_from_resources(Some("Xft.dpi :  120.0")) - 1.25).abs() < f32::EPSILON);
    // Missing, unreadable or absurd: 1.
    for resources in [
        None,
        Some(""),
        Some("Xcursor.size:\t24\n"),
        Some("Xft.dpi:\tlots\n"),
        Some("Xft.dpi:\t0\n"),
        Some("Xft.dpi:\t-96\n"),
        Some("Xft.dpi:\tNaN\n"),
        Some("Xft.dpi:\tinf\n"),
        Some("NotXft.dpi:\t192\n"),
    ] {
        assert!(
            (scale_from_resources(resources) - 1.0).abs() < f32::EPSILON,
            "{resources:?}"
        );
    }
    // Brought into 1–4.
    assert!((scale_from_resources(Some("Xft.dpi: 48")) - 1.0).abs() < f32::EPSILON);
    assert!((scale_from_resources(Some("Xft.dpi: 960")) - 4.0).abs() < f32::EPSILON);
}

#[test]
fn window_attributes_include_override_redirect() {
    let attributes = window_attributes(0x42);
    // Never managed: no decoration, no focus, not in any task bar or switcher.
    assert_eq!(attributes.override_redirect, Some(1));
    // A visual other than the parent's needs its own colormap and border pixel.
    assert_eq!(attributes.colormap, Some(0x42));
    assert_eq!(attributes.border_pixel, Some(0));
    // Asks for no input event of any kind: no key, button, pointer, focus or crossing.
    let input = EventMask::KEY_PRESS
        | EventMask::KEY_RELEASE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION
        | EventMask::ENTER_WINDOW
        | EventMask::LEAVE_WINDOW
        | EventMask::FOCUS_CHANGE
        | EventMask::KEYMAP_STATE
        | EventMask::BUTTON_MOTION;
    let mask = attributes.event_mask.unwrap_or(EventMask::NO_EVENT);
    assert_eq!(u32::from(mask) & u32::from(input), 0, "{mask:?}");
    // Its picture comes from a background pixmap set at each frame: no Expose to redraw on.
    assert_eq!(u32::from(mask) & u32::from(EventMask::EXPOSURE), 0);
    assert_eq!(ARGB_DEPTH, 32);
}

#[test]
fn input_shape_is_empty() {
    let region = empty_input_region(7);
    assert_eq!(region.region, 7);
    assert!(region.rectangles.is_empty(), "the region has no rectangle");
    let shape = input_shape_request(0x0040_0001, 7);
    assert_eq!(shape.dest, 0x0040_0001);
    assert_eq!(
        shape.dest_kind,
        SK::INPUT,
        "the input shape, not the bounding one"
    );
    assert_eq!(shape.region, 7);
    assert_eq!((shape.x_offset, shape.y_offset), (0, 0));
}

#[test]
fn put_image_fits_the_request_limit() {
    // Without BIG-REQUESTS: 262 140 bytes, 24 of them the request's header.
    assert_eq!(
        put_image_rows(262_140, 320),
        204,
        "(262 140 - 24) / (320 × 4)"
    );
    // A row longer than a request still goes, one row at a time.
    assert_eq!(put_image_rows(1000, 320), 1);
    // BIG-REQUESTS (16 777 212 four-byte units): a 640-wide panel of any height at once.
    assert_eq!(put_image_rows(16_777_212 * 4, 640), 26_214);
    // Capped at the 16-bit height a request carries.
    assert_eq!(put_image_rows(1 << 32, 640), u16::MAX);
    assert_eq!(put_image_rows(0, 0), 1);
}

// ---------------------------------------------------------------------------------------
// Opt-in: a private Xvfb only.

/// A 64×32 panel: opaque white in the middle, transparent at the edges (premultiplied).
fn bitmap(scale: f32) -> OverlayBitmap {
    let (width, height) = (64u32, 32u32);
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let inside = (4..width - 4).contains(&x) && (4..height - 4).contains(&y);
            pixels.extend_from_slice(if inside {
                &[255, 255, 255, 255]
            } else {
                &[0, 0, 0, 0]
            });
        }
    }
    OverlayBitmap::new(width, height, scale, pixels).expect("a valid bitmap")
}

mod private {
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use std::time::{Duration, Instant};

    use x11rb::connection::Connection;
    use x11rb::protocol::shape::ConnectionExt as _;
    use x11rb::protocol::xproto::{
        ConnectionExt as _, CreateWindowAux, MapState, Window, WindowClass,
    };
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    use super::*;
    use crate::private_display::{PrivateDisplay, require};

    /// The tests share one display and look at its stacking: one at a time.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// The private X display (held for the test), or `None` when skipped.
    fn display() -> Option<(String, MutexGuard<'static, ()>)> {
        let PrivateDisplay { kind, x11, .. } = require()?;
        let Some(display) = x11 else {
            eprintln!("skipped: {kind} has no X display");
            return None;
        };
        Some((
            display,
            ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner),
        ))
    }

    fn overlay(display: &str) -> X11Overlay {
        X11Overlay::connect(&X11Options {
            display: Some(display.to_owned()),
            experimental: false,
            lock: None,
        })
        .expect("the private X server")
    }

    fn observer(display: &str) -> (RustConnection, Window) {
        let (conn, screen) = x11rb::connect(Some(display)).expect("the private X server");
        let root = conn.setup().roots[screen].root;
        (conn, root)
    }

    /// A plain window covering the screen, as a fullscreen game's.
    fn game(conn: &RustConnection, root: Window) -> Window {
        let screen = &conn.setup().roots[0];
        let window = conn.generate_id().expect("an id");
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            root,
            0,
            0,
            screen.width_in_pixels,
            screen.height_in_pixels,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().background_pixel(screen.black_pixel),
        )
        .expect("create");
        conn.map_window(window).expect("map");
        conn.sync().expect("sync");
        window
    }

    fn map_state(conn: &RustConnection, window: Window) -> MapState {
        conn.get_window_attributes(window)
            .expect("request")
            .reply()
            .expect("the window exists")
            .map_state
    }

    #[test]
    fn maps_and_has_no_input_rectangles() {
        let Some((display, _one)) = display() else {
            return;
        };
        let (conn, root) = observer(&display);
        let _game = game(&conn, root);
        let mut overlay = overlay(&display);
        let capabilities = overlay.capabilities();
        assert_eq!(capabilities.backend, OverlayBackend::X11);
        assert!(!capabilities.experimental);
        assert_eq!(capabilities.exclusion, CaptureExclusion::NotSupported);
        assert_eq!(
            overlay.set_capturable(false),
            CaptureExclusion::NotSupported
        );
        assert_eq!(
            overlay.window(),
            None,
            "nothing exists before the first frame"
        );

        overlay
            .present(&bitmap(1.0), &Placement::new(OverlayCorner::TopRight))
            .expect("present");
        let window = overlay.window().expect("a window");
        let attributes = conn
            .get_window_attributes(window)
            .expect("request")
            .reply()
            .expect("reply");
        assert_eq!(attributes.map_state, MapState::VIEWABLE);
        assert!(attributes.override_redirect);
        let input = conn
            .shape_get_rectangles(window, SK::INPUT)
            .expect("request")
            .reply()
            .expect("reply");
        assert!(input.rectangles.is_empty(), "{:?}", input.rectangles);
        // Top-right of the 1280-wide screen, 16 px from the edges, and stacked on top.
        let geometry = conn
            .get_geometry(window)
            .expect("request")
            .reply()
            .expect("reply");
        let width = conn.setup().roots[0].width_in_pixels;
        assert_eq!(
            (geometry.x, geometry.y, geometry.width, geometry.height),
            (
                i16::try_from(width - 64 - 16).expect("on screen"),
                16,
                64,
                32
            )
        );
        let tree = conn
            .query_tree(root)
            .expect("request")
            .reply()
            .expect("reply");
        assert_eq!(tree.children.last(), Some(&window), "above the game");
        let events = overlay.events();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, SurfaceEvent::Scale(_))),
            "{events:?}"
        );
    }

    #[test]
    fn pointer_inside_resolves_to_the_window_below() {
        let Some((display, _one)) = display() else {
            return;
        };
        let (conn, root) = observer(&display);
        let game = game(&conn, root);
        let mut overlay = overlay(&display);
        overlay
            .present(&bitmap(1.0), &Placement::new(OverlayCorner::TopLeft))
            .expect("present");
        let window = overlay.window().expect("a window");
        // The middle of the panel (16 + 32, 16 + 16).
        conn.warp_pointer(x11rb::NONE, root, 0, 0, 0, 0, 48, 32)
            .expect("warp");
        conn.sync().expect("sync");
        let pointer = conn
            .query_pointer(root)
            .expect("request")
            .reply()
            .expect("reply");
        assert_eq!((pointer.root_x, pointer.root_y), (48, 32));
        assert_ne!(pointer.child, window, "the overlay took the pointer");
        assert_eq!(pointer.child, game, "the pointer is over the window below");
    }

    #[test]
    fn hide_unmaps() {
        let Some((display, _one)) = display() else {
            return;
        };
        let (conn, _root) = observer(&display);
        let mut overlay = overlay(&display);
        overlay
            .present(&bitmap(1.0), &Placement::new(OverlayCorner::BottomLeft))
            .expect("present");
        let window = overlay.window().expect("a window");
        overlay.hide().expect("hide");
        conn.sync().expect("sync");
        assert_eq!(map_state(&conn, window), MapState::UNMAPPED);
        // Shown again: the same window, mapped.
        overlay
            .present(&bitmap(1.0), &Placement::new(OverlayCorner::BottomLeft))
            .expect("present");
        assert_eq!(overlay.window(), Some(window));
        conn.sync().expect("sync");
        assert_eq!(map_state(&conn, window), MapState::VIEWABLE);
        // Dropped for good: the window is gone.
        drop(overlay);
        conn.sync().expect("sync");
        assert!(
            conn.get_window_attributes(window)
                .expect("request")
                .reply()
                .is_err(),
            "the window outlived its surface"
        );
    }

    #[test]
    fn compositor_leaving_reports_transparency_false() {
        let Some((display, _one)) = display() else {
            return;
        };
        // A stand-in compositing manager: a client owning `_NET_WM_CM_S0`, as one does.
        let (cm, cm_root) = observer(&display);
        let atom = cm
            .intern_atom(false, b"_NET_WM_CM_S0")
            .expect("request")
            .reply()
            .expect("reply")
            .atom;
        let owner = cm.generate_id().expect("an id");
        cm.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            owner,
            cm_root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )
        .expect("create");
        cm.set_selection_owner(owner, atom, x11rb::CURRENT_TIME)
            .expect("own");
        cm.sync().expect("sync");

        let mut overlay = overlay(&display);
        assert!(overlay.capabilities().transparency, "a compositor is there");
        // The event reader wakes the runtime (#1062): here a channel stands in for its.
        let (woken, wakes) = std::sync::mpsc::channel();
        overlay.set_wake(std::sync::Arc::new(move || {
            let _ = woken.send(());
        }));
        overlay
            .present(&bitmap(1.0), &Placement::new(OverlayCorner::TopLeft))
            .expect("present");
        let _ = overlay.events();
        while wakes.try_recv().is_ok() {}

        // The compositor exits while the window is mapped: the surface wakes its runtime
        // with no call from it.
        drop(cm);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        while Instant::now() < deadline && !seen.contains(&SurfaceEvent::Transparency(false)) {
            wakes
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("a wake");
            seen.extend(overlay.events());
        }
        assert!(
            seen.contains(&SurfaceEvent::Transparency(false)),
            "{seen:?}"
        );
        assert!(!overlay.capabilities().transparency);
        assert!(!seen.contains(&SurfaceEvent::Lost), "{seen:?}");
    }

    /// #1553: the process of the window in front, from `_NET_ACTIVE_WINDOW` and the window's
    /// owner, and its changes, which come by themselves.
    #[test]
    fn front_window_is_followed() {
        let Some((display, _one)) = display() else {
            return;
        };
        // A stand-in window manager: the atoms exist, and a client sets the active window.
        let (wm, root) = observer(&display);
        let atom = |name: &[u8]| {
            wm.intern_atom(false, name)
                .expect("request")
                .reply()
                .expect("reply")
                .atom
        };
        let active = atom(b"_NET_ACTIVE_WINDOW");
        let pid = atom(b"_NET_WM_PID");
        let game = game(&wm, root);
        wm.change_property32(
            x11rb::protocol::xproto::PropMode::REPLACE,
            game,
            pid,
            x11rb::protocol::xproto::AtomEnum::CARDINAL,
            &[31_337],
        )
        .expect("pid");
        wm.sync().expect("sync");

        let mut overlay = overlay(&display);
        let (woken, wakes) = std::sync::mpsc::channel();
        overlay.set_wake(std::sync::Arc::new(move || {
            let _ = woken.send(());
        }));
        let _ = overlay.events();
        let set_active = |window: Window| {
            wm.change_property32(
                x11rb::protocol::xproto::PropMode::REPLACE,
                root,
                active,
                x11rb::protocol::xproto::AtomEnum::WINDOW,
                &[window],
            )
            .expect("active");
            wm.sync().expect("sync");
        };
        let wait_for = |overlay: &mut X11Overlay, wanted: &dyn Fn(&SurfaceEvent) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut seen = Vec::new();
            while Instant::now() < deadline && !seen.iter().any(wanted) {
                let _ = wakes.recv_timeout(Duration::from_millis(200));
                seen.extend(overlay.events());
            }
            seen
        };

        set_active(game);
        // The server's word (X-Resource: this test's own process) where it has it, else the
        // window's `_NET_WM_PID`.
        let own = std::process::id();
        let seen = wait_for(
            &mut overlay,
            &|event| matches!(event, SurfaceEvent::FrontWindow(Some(pid)) if *pid == own || *pid == 31_337),
        );
        assert!(
            seen.iter()
                .any(|event| matches!(event, SurfaceEvent::FrontWindow(Some(_)))),
            "{seen:?}"
        );
        // No active window: not known.
        set_active(x11rb::NONE);
        let seen = wait_for(&mut overlay, &|event| {
            *event == SurfaceEvent::FrontWindow(None)
        });
        assert!(seen.contains(&SurfaceEvent::FrontWindow(None)), "{seen:?}");
    }
}
