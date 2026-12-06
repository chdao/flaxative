//! The Windows back end of the overlay (Overlay plan Task 9, spec §6.3): its pure half, which
//! runs on every OS. The window's extended styles and the answers of its window procedure are
//! constants, so the click-through and no-focus parts are asserted here rather than only
//! written; the DIB's layout, where the panel goes on a monitor at its DPI and when the capture
//! exclusion may be asked for are plain functions.
//!
//! The window itself cannot be run by an agent: the Windows runner compiles and lints it and
//! the owner checks it with `overlay_probe` (spec §14 "Windows").

use std::time::Duration;

use flaxative_core::overlay::{CaptureExclusion, OverlayCorner, OverlayOutput};
use flaxative_platform::overlay::geometry::Rect;
use flaxative_platform::overlay::windows::{
    BASE_DPI, BLEND, EX_STYLES, EXCLUDE_FROM_CAPTURE_BUILD, HTTRANSPARENT, MA_NOACTIVATE,
    RAISE_FLAGS, RAISE_PERIOD, STYLE, ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE,
    WM_MOUSEACTIVATE, WM_NCHITTEST, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WindowsMonitor, affinity_for, answer, dib_header,
    dib_pixels, exclusion_for, monitor_for, monitor_rect, origin_on, outputs, parse_build,
    scale_from_dpi,
};
use flaxative_platform::overlay::{OverlayBitmap, Placement};

#[test]
fn ex_styles_are_layered_transparent_topmost_noactivate_toolwindow() {
    // The values of WinUser.h.
    assert_eq!(WS_EX_LAYERED, 0x0008_0000);
    assert_eq!(WS_EX_TRANSPARENT, 0x0000_0020);
    assert_eq!(WS_EX_TOPMOST, 0x0000_0008);
    assert_eq!(WS_EX_NOACTIVATE, 0x0800_0000);
    assert_eq!(WS_EX_TOOLWINDOW, 0x0000_0080);
    // Layered + transparent: click-through. No-activate: never focused. Tool window: not in
    // the task bar or Alt+Tab. Topmost: above normal windows.
    assert_eq!(
        EX_STYLES,
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
    );
    // Nothing else: in particular no WS_EX_APPWINDOW (which would put it in the task bar).
    assert_eq!(EX_STYLES, 0x0808_00a8);
    // A popup: no caption, no frame, no system menu.
    assert_eq!(WS_POPUP, 0x8000_0000);
    assert_eq!(STYLE, WS_POPUP);
}

#[test]
fn hit_test_answers_transparent() {
    assert_eq!(WM_NCHITTEST, 0x0084);
    assert_eq!(HTTRANSPARENT, -1);
    assert_eq!(answer(WM_NCHITTEST), Some(HTTRANSPARENT));
}

#[test]
fn mouse_activate_answers_noactivate() {
    assert_eq!(WM_MOUSEACTIVATE, 0x0021);
    assert_eq!(MA_NOACTIVATE, 3);
    assert_eq!(answer(WM_MOUSEACTIVATE), Some(MA_NOACTIVATE));
    // Every other message goes to the default procedure (WM_TIMER, WM_PAINT, WM_DPICHANGED
    // are handled by the back end or Windows, not answered here).
    for message in [0x0113, 0x000f, 0x02e0, 0x0001, 0x0002] {
        assert_eq!(answer(message), None, "message {message:#x}");
    }
}

#[test]
fn raise_keeps_position_size_and_focus() {
    assert_eq!(RAISE_PERIOD, Duration::from_secs(1));
    // SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE.
    assert_eq!(RAISE_FLAGS, 0x0001 | 0x0002 | 0x0010);
}

#[test]
fn dib_is_top_down_premultiplied_bgra() {
    let header = dib_header(3, 2).expect("a header");
    assert_eq!(header.width, 3);
    // Negative height: the rows go top to bottom, as the renderer stores them.
    assert_eq!(header.height, -2);
    assert_eq!(header.planes, 1);
    assert_eq!(header.bit_count, 32);
    // BI_RGB: uncompressed.
    assert_eq!(header.compression, 0);
    assert_eq!(header.image_bytes(), 3 * 2 * 4);
    assert_eq!(dib_header(0, 2), None);
    assert_eq!(dib_header(2, 0), None);
    assert_eq!(dib_header(u32::MAX, 1), None);

    // Premultiplied RGBA in, premultiplied BGRA out: red and blue swap, alpha untouched.
    let bitmap = OverlayBitmap::new(
        2,
        1,
        1.0,
        vec![
            200, 100, 50, 255, // opaque
            64, 32, 16, 128, // half covered, already premultiplied
        ],
    )
    .expect("bitmap");
    assert_eq!(
        dib_pixels(&bitmap),
        vec![50, 100, 200, 255, 16, 32, 64, 128]
    );

    // Per-pixel alpha over the screen: AC_SRC_OVER, AC_SRC_ALPHA, constant alpha 255;
    // UpdateLayeredWindow's ULW_ALPHA.
    assert_eq!(BLEND.op, 0);
    assert_eq!(BLEND.flags, 0);
    assert_eq!(BLEND.constant_alpha, 255);
    assert_eq!(BLEND.alpha_format, 1);
    assert_eq!(ULW_ALPHA, 2);
}

fn monitor(name: &str, primary: bool, rect: Rect, dpi: u32) -> WindowsMonitor {
    WindowsMonitor {
        name: name.to_owned(),
        primary,
        rect,
        dpi,
    }
}

/// A 150 % primary on the right of a 100 % monitor, in physical pixels (the thread is
/// per-monitor-v2 aware).
fn two_monitors() -> Vec<WindowsMonitor> {
    vec![
        monitor(
            r"\\.\DISPLAY2",
            false,
            Rect {
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
            },
            96,
        ),
        monitor(
            r"\\.\DISPLAY1",
            true,
            Rect {
                x: 0,
                y: 0,
                width: 3840,
                height: 2160,
            },
            144,
        ),
    ]
}

#[test]
fn origin_from_monitor_rect_and_dpi() {
    let monitors = two_monitors();
    let at = |corner, output: Option<&str>| {
        let placement = Placement {
            output: output.map(str::to_owned),
            ..Placement::new(corner)
        };
        origin_on(&monitors, &placement, (300, 120))
    };
    // Automatic is the primary; the 16 px margin is 24 device pixels at 144 dpi.
    assert_eq!(at(OverlayCorner::TopLeft, None), Some((24, 24)));
    assert_eq!(
        at(OverlayCorner::BottomRight, None),
        Some((3840 - 300 - 24, 2160 - 120 - 24))
    );
    // By device name, on the 96 dpi monitor left of the primary (negative coordinates).
    assert_eq!(
        at(OverlayCorner::TopLeft, Some(r"\\.\DISPLAY2")),
        Some((-1920 + 16, 16))
    );
    assert_eq!(
        at(OverlayCorner::TopRight, Some(r"\\.\DISPLAY2")),
        Some((-300 - 16, 16))
    );
    assert_eq!(
        at(OverlayCorner::BottomLeft, Some(r"\\.\DISPLAY2")),
        Some((-1920 + 16, 1080 - 120 - 16))
    );
    // An unknown name is automatic.
    assert_eq!(at(OverlayCorner::TopLeft, Some("gone")), Some((24, 24)));
    // No monitor at all: nowhere to go.
    let placement = Placement::new(OverlayCorner::TopLeft);
    assert_eq!(origin_on(&[], &placement, (300, 120)), None);
    // No primary flagged: the first.
    let mut unflagged = two_monitors();
    unflagged[1].primary = false;
    assert_eq!(
        monitor_for(&unflagged, None).map(|m| m.name.as_str()),
        Some(r"\\.\DISPLAY2")
    );
}

#[test]
fn scale_from_monitor_dpi() {
    assert_eq!(BASE_DPI, 96);
    assert!((scale_from_dpi(96) - 1.0).abs() < f32::EPSILON);
    assert!((scale_from_dpi(120) - 1.25).abs() < f32::EPSILON);
    assert!((scale_from_dpi(144) - 1.5).abs() < f32::EPSILON);
    assert!((scale_from_dpi(192) - 2.0).abs() < f32::EPSILON);
    // No answer is 100 %; a silly answer is brought into 1–4.
    assert!((scale_from_dpi(0) - 1.0).abs() < f32::EPSILON);
    assert!((scale_from_dpi(48) - 1.0).abs() < f32::EPSILON);
    assert!((scale_from_dpi(10_000) - 4.0).abs() < f32::EPSILON);
}

#[test]
fn monitors_as_outputs_and_rects() {
    assert_eq!(
        outputs(&two_monitors()),
        vec![
            OverlayOutput {
                name: r"\\.\DISPLAY2".to_owned(),
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
            },
            OverlayOutput {
                name: r"\\.\DISPLAY1".to_owned(),
                x: 0,
                y: 0,
                width: 3840,
                height: 2160,
            },
        ]
    );
    // A Win32 RECT (right and bottom exclusive).
    assert_eq!(
        monitor_rect(-1920, 0, 0, 1080),
        Some(Rect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        })
    );
    assert_eq!(monitor_rect(10, 10, 10, 20), None);
    assert_eq!(monitor_rect(10, 10, 5, 20), None);
    assert_eq!(monitor_rect(i32::MIN, 0, i32::MAX, 1), None);
}

#[test]
fn exclusion_needs_build_19041() {
    assert_eq!(EXCLUDE_FROM_CAPTURE_BUILD, 19041);
    assert_eq!(WDA_NONE, 0);
    assert_eq!(WDA_EXCLUDEFROMCAPTURE, 0x11);
    // Leaving it out of captures is asked for only from Windows 10 2004 on; before that the
    // value would act as WDA_MONITOR (a black box in captures), which is never used.
    assert_eq!(
        affinity_for(false, Some(19041)),
        Some(WDA_EXCLUDEFROMCAPTURE)
    );
    assert_eq!(
        affinity_for(false, Some(22631)),
        Some(WDA_EXCLUDEFROMCAPTURE)
    );
    assert_eq!(affinity_for(false, Some(19040)), None);
    assert_eq!(affinity_for(false, Some(17763)), None);
    assert_eq!(affinity_for(false, None), None);
    // Showing it in captures is the default affinity, on every build.
    assert_eq!(affinity_for(true, Some(17763)), Some(WDA_NONE));
    assert_eq!(affinity_for(true, None), Some(WDA_NONE));
    for build in [None, Some(0), Some(17763), Some(19041), Some(26100)] {
        for capturable in [false, true] {
            assert_ne!(affinity_for(capturable, build), Some(WDA_MONITOR));
        }
    }

    // What the settings are told. Until the owner has seen the exclusion work on a layered
    // window (spikes §4) it is `Unknown`, which the client treats as "cannot exclude".
    assert_eq!(exclusion_for(Some(19041), true), CaptureExclusion::Unknown);
    assert_eq!(exclusion_for(Some(26100), true), CaptureExclusion::Unknown);
    assert_eq!(
        exclusion_for(Some(19041), false),
        CaptureExclusion::NotSupported
    );
    assert_eq!(
        exclusion_for(Some(18363), true),
        CaptureExclusion::NotSupported
    );
    assert_eq!(exclusion_for(None, true), CaptureExclusion::NotSupported);
}

#[test]
fn build_number_from_the_registry_text() {
    assert_eq!(parse_build("19045"), Some(19045));
    assert_eq!(parse_build(" 26100 "), Some(26100));
    assert_eq!(parse_build(""), None);
    assert_eq!(parse_build("10.0.19045"), None);
    assert_eq!(parse_build("-1"), None);
}
