//! The overlay on Wayland, `zwlr_layer_shell_v1` (Overlay spec §6.1, §13; plan Task 7).
//!
//! The pure half runs on every OS: the anchor and margin per corner, the shared-memory
//! buffer's size, the surface's set-up as data (it must hold the empty input region and no
//! keyboard), the output choice.
//!
//! The other half is opt-in and runs only inside a private display that
//! `tools/overlay-private-display.sh` started for the run (`common/private_display.rs`
//! refuses anything else, before connecting):
//!
//! ```text
//! FLUXER_OVERLAY_TESTS=1 tools/overlay-private-display.sh sway -- \
//!     <the test binary> --test-threads=1
//! ```
//!
//! On `kwin` the screenshots and the virtual pointer do not exist (KWin offers neither
//! `zwlr_screencopy_manager_v1` nor `zwlr_virtual_pointer_v1`): those checks are sway-only and
//! the rest runs on both.

use flaxative_core::overlay::OverlayCorner;
use flaxative_platform::overlay::Placement;
use flaxative_platform::overlay::layer_shell::{
    Anchor, BufferLayout, InputRegion, KeyboardInteractivity, Layer, Margins, NAMESPACE,
    SCALE_DENOMINATOR, SetupRequest, SurfaceAction, anchor_and_margin, buffer_layout, fit_offset,
    layout_for, output_for, output_scale_120, setup_requests, surface_action, surface_scale,
    surface_scale_120, viewport_layout,
};

#[allow(dead_code, reason = "only the opt-in tests call `require`")]
#[path = "common/private_display.rs"]
mod private_display;

#[test]
fn anchor_and_margin_per_corner() {
    let none = Anchor {
        top: false,
        bottom: false,
        left: false,
        right: false,
    };
    for (corner, anchor, margins) in [
        (
            OverlayCorner::TopLeft,
            Anchor {
                top: true,
                left: true,
                ..none
            },
            Margins {
                top: 16,
                right: 0,
                bottom: 0,
                left: 16,
            },
        ),
        (
            OverlayCorner::TopRight,
            Anchor {
                top: true,
                right: true,
                ..none
            },
            Margins {
                top: 16,
                right: 16,
                bottom: 0,
                left: 0,
            },
        ),
        (
            OverlayCorner::BottomLeft,
            Anchor {
                bottom: true,
                left: true,
                ..none
            },
            Margins {
                top: 0,
                right: 0,
                bottom: 16,
                left: 16,
            },
        ),
        (
            OverlayCorner::BottomRight,
            Anchor {
                bottom: true,
                right: true,
                ..none
            },
            Margins {
                top: 0,
                right: 16,
                bottom: 16,
                left: 0,
            },
        ),
    ] {
        assert_eq!(
            anchor_and_margin(corner, (16, 16)),
            (anchor, margins),
            "{corner:?}"
        );
    }
    // The protocol's bits: top 1, bottom 2, left 4, right 8.
    assert_eq!(
        anchor_and_margin(OverlayCorner::TopLeft, (0, 0)).0.bits(),
        1 | 4
    );
    assert_eq!(
        anchor_and_margin(OverlayCorner::BottomRight, (0, 0))
            .0
            .bits(),
        2 | 8
    );
    // A margin too large for the protocol's `int` is held at its largest value.
    assert_eq!(
        anchor_and_margin(OverlayCorner::TopLeft, (u32::MAX, u32::MAX))
            .1
            .top,
        i32::MAX
    );
}

#[test]
fn shm_pool_size_for_bitmap() {
    assert_eq!(
        buffer_layout(240, 152, 1),
        Some(BufferLayout {
            width: 240,
            height: 152,
            stride: 960,
            pool_size: 960 * 152,
            logical_width: 240,
            logical_height: 152,
            scale: 1,
            viewport: false,
        })
    );
    // At scale 2 the buffer is padded to a multiple of the scale (wl_surface refuses a
    // buffer whose size is not), and the logical size is the buffer's over the scale.
    assert_eq!(
        buffer_layout(481, 305, 2),
        Some(BufferLayout {
            width: 482,
            height: 306,
            stride: 482 * 4,
            pool_size: 482 * 4 * 306,
            logical_width: 241,
            logical_height: 153,
            scale: 2,
            viewport: false,
        })
    );
    // A scale below 1 is 1.
    assert_eq!(buffer_layout(10, 10, 0).map(|layout| layout.scale), Some(1));
    // Nothing to show, or more than the protocol's `int` can say: no buffer.
    assert_eq!(buffer_layout(0, 10, 1), None);
    assert_eq!(buffer_layout(10, 0, 1), None);
    assert_eq!(buffer_layout(1 << 20, 1 << 20, 1), None);
}

/// #1059: the offsets add to the margins of the anchored edges, and are cut so the panel
/// stays on its output.
#[test]
fn offsets_are_margins_and_fit_the_output() {
    let (_, margins) = anchor_and_margin(OverlayCorner::BottomRight, (316, 56));
    assert_eq!(
        margins,
        Margins {
            top: 0,
            right: 316,
            bottom: 56,
            left: 0,
        }
    );
    let placement = Placement {
        offset: (300, 40),
        ..Placement::new(OverlayCorner::TopLeft)
    };
    // Room enough: as asked.
    assert_eq!(
        fit_offset(&placement, (240, 100), Some((1920, 1080))),
        placement
    );
    // A 640 × 120 output leaves 640 - 240 - 16 = 384 across and 120 - 100 - 16 = 4 down.
    assert_eq!(
        fit_offset(&placement, (240, 100), Some((640, 120))).offset,
        (300, 4)
    );
    assert_eq!(
        fit_offset(&placement, (500, 100), Some((640, 120))).offset,
        (124, 4)
    );
    // A panel larger than the output: no offset at all.
    assert_eq!(
        fit_offset(&placement, (700, 300), Some((640, 120))).offset,
        (0, 0)
    );
    // No output known yet: unchanged.
    assert_eq!(fit_offset(&placement, (240, 100), None), placement);
}

#[test]
fn requests_include_empty_input_region_and_no_keyboard() {
    let placement = Placement::new(OverlayCorner::TopRight);
    let requests = setup_requests(&placement, None, (240, 152));
    let (anchor, margins) = anchor_and_margin(OverlayCorner::TopRight, (16, 16));
    assert_eq!(
        requests,
        vec![
            SetupRequest::GetLayerSurface {
                layer: Layer::Overlay,
                namespace: NAMESPACE,
                output: None,
            },
            SetupRequest::SetAnchor(anchor),
            SetupRequest::SetMargin(margins),
            SetupRequest::SetSize(240, 152),
            SetupRequest::SetExclusiveZone(-1),
            SetupRequest::SetKeyboardInteractivity(KeyboardInteractivity::None),
            SetupRequest::SetInputRegion(InputRegion::Empty),
            SetupRequest::Commit,
        ]
    );
    // The click-through and no-focus parts, whatever else changes.
    assert!(requests.contains(&SetupRequest::SetInputRegion(InputRegion::Empty)));
    assert!(requests.contains(&SetupRequest::SetKeyboardInteractivity(
        KeyboardInteractivity::None
    )));
    assert_eq!(KeyboardInteractivity::None as u32, 0);
    assert_eq!(Layer::Overlay as u32, 3);
    // The output, when one is named and known, goes to `get_layer_surface`.
    let on_dp2 = setup_requests(&placement, Some("DP-2"), (10, 10));
    assert_eq!(
        on_dp2.first(),
        Some(&SetupRequest::GetLayerSurface {
            layer: Layer::Overlay,
            namespace: NAMESPACE,
            output: Some("DP-2".to_owned()),
        })
    );
    // The input region is set before the first commit.
    let region = requests
        .iter()
        .position(|request| *request == SetupRequest::SetInputRegion(InputRegion::Empty));
    let commit = requests
        .iter()
        .position(|request| *request == SetupRequest::Commit);
    assert!(region < commit);
}

#[test]
fn unknown_output_name_falls_back_to_automatic() {
    let known = ["DP-1", "HDMI-A-1"];
    assert_eq!(output_for(Some("HDMI-A-1"), known), Some(1));
    assert_eq!(output_for(Some("DP-1"), known), Some(0));
    assert_eq!(output_for(Some("DP-9"), known), None);
    assert_eq!(output_for(Some(""), known), None);
    assert_eq!(output_for(None, known), None);
}

#[test]
fn automatic_surface_is_made_anew_at_each_show() {
    use SurfaceAction::{Create, Keep, Recreate};
    // None yet: made.
    assert_eq!(surface_action(None, None), Create);
    assert_eq!(surface_action(None, Some("DP-2")), Create);
    // Automatic and shown: kept (a new frame does not move the panel).
    assert_eq!(surface_action(Some((None, true)), None), Keep);
    // Automatic and hidden: made anew, so the compositor puts it on the output active now
    // (the game's), not the one it was bound to when hidden (#705).
    assert_eq!(surface_action(Some((None, false)), None), Recreate);
    // A chosen output: kept through hide and show.
    assert_eq!(
        surface_action(Some((Some("DP-2"), true)), Some("DP-2")),
        Keep
    );
    assert_eq!(
        surface_action(Some((Some("DP-2"), false)), Some("DP-2")),
        Keep
    );
    // The choice changed, either way: made anew on the new one.
    assert_eq!(
        surface_action(Some((Some("DP-2"), true)), Some("DP-3")),
        Recreate
    );
    assert_eq!(surface_action(Some((Some("DP-2"), true)), None), Recreate);
    assert_eq!(surface_action(Some((None, true)), Some("DP-3")), Recreate);
}

#[test]
fn scale_prefers_the_compositors_then_the_outputs() {
    // `wl_surface.preferred_buffer_scale` wins.
    assert_eq!(surface_scale(Some(2), &[1], 1), 2);
    // Else the largest scale of the outputs the surface is on.
    assert_eq!(surface_scale(None, &[1, 2], 1), 2);
    // On none yet: the guess.
    assert_eq!(surface_scale(None, &[], 3), 3);
    // Never below 1.
    assert_eq!(surface_scale(Some(0), &[], 0), 1);
}

/// #1061: a fractional desktop's scale, in 120ths.
#[test]
fn fractional_scale_wins_then_the_output_guess_then_whole_numbers() {
    // The compositor's `wp_fractional_scale_v1.preferred_scale` wins: 150 % is 180.
    assert_eq!(
        surface_scale_120(Some(180), Some(150), Some(2), &[2], 2),
        180
    );
    // A scale of 0 is not one.
    assert_eq!(surface_scale_120(Some(0), None, None, &[2], 1), 240);
    // Before the surface has one, the output's own fractional scale.
    assert_eq!(surface_scale_120(None, Some(150), Some(2), &[], 2), 150);
    // Else the integer scale, in 120ths.
    assert_eq!(
        surface_scale_120(None, None, None, &[1, 2], 1),
        2 * SCALE_DENOMINATOR
    );
    assert_eq!(
        surface_scale_120(None, None, None, &[], 0),
        SCALE_DENOMINATOR
    );
    // An output's fractional scale from its mode and its logical width.
    assert_eq!(output_scale_120(2880, 1920), Some(180));
    assert_eq!(output_scale_120(2400, 1920), Some(150));
    assert_eq!(output_scale_120(1920, 1920), Some(120));
    assert_eq!(output_scale_120(0, 1920), None);
    assert_eq!(output_scale_120(1920, 0), None);
}

/// #1061: through a viewport the buffer is the bitmap as drawn, at buffer scale 1, and the
/// surface's logical size is the bitmap's over the scale, rounded.
#[test]
fn viewport_layout_keeps_the_bitmap_and_rounds_the_logical_size() {
    // 300 × 151 drawn at 150 %: 200 × 101 logical (100.67 rounds up).
    assert_eq!(
        viewport_layout(300, 151, 180),
        Some(BufferLayout {
            width: 300,
            height: 151,
            stride: 1200,
            pool_size: 1200 * 151,
            logical_width: 200,
            logical_height: 101,
            scale: 1,
            viewport: true,
        })
    );
    // 125 %: 250 × 125 → 200 × 100.
    let layout = viewport_layout(250, 125, 150).expect("layout");
    assert_eq!((layout.logical_width, layout.logical_height), (200, 100));
    // Never smaller than one logical pixel.
    let layout = viewport_layout(1, 1, 360).expect("layout");
    assert_eq!((layout.logical_width, layout.logical_height), (1, 1));
    assert_eq!(viewport_layout(0, 10, 180), None);
    // Without a viewport, the next integer buffer scale, as before.
    assert_eq!(layout_for(481, 305, 240, false), buffer_layout(481, 305, 2));
    assert_eq!(layout_for(481, 305, 180, false), buffer_layout(481, 305, 2));
    assert_eq!(
        layout_for(300, 151, 180, true),
        viewport_layout(300, 151, 180)
    );
}

/// The opt-in half: a real compositor in a private display.
#[cfg(target_os = "linux")]
mod private {
    use std::io::Read;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use flaxative_core::overlay::{OverlayBackend, OverlayCorner};
    use flaxative_platform::overlay::layer_shell::LayerShellOverlay;
    use flaxative_platform::overlay::{
        OverlayBitmap, OverlayError, OverlayOptions, OverlaySurface, Placement, SurfaceEvent,
        system_overlay,
    };

    use super::private_display::{PrivateDisplay, require};

    /// The panel's colour in the tests: opaque, and unlike anything foot draws.
    const COLOUR: [u8; 3] = [200, 30, 160];

    fn bitmap(width: u32, height: u32) -> OverlayBitmap {
        let pixel = [COLOUR[0], COLOUR[1], COLOUR[2], 255];
        OverlayBitmap::new(width, height, 1.0, pixel.repeat((width * height) as usize))
            .expect("bitmap")
    }

    fn is_sway(display: &PrivateDisplay) -> bool {
        display.kind == "sway"
    }

    /// Kills the child when the test ends, whatever happens.
    struct Kill(Child);

    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A fullscreen terminal: the "game" below the overlay.
    fn fullscreen_client(app_id: &str, command: &[&str]) -> Kill {
        let child = Command::new("foot")
            .args(["--fullscreen", "--app-id", app_id])
            .args(command)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("foot");
        // Let it map and go fullscreen.
        std::thread::sleep(Duration::from_millis(1500));
        Kill(child)
    }

    /// Waits up to 5 s for `check`.
    fn wait_for(mut check: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if check() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        check()
    }

    /// One pixel of the private output, through `grim` (wlr-screencopy; sway only).
    fn pixel(x: i32, y: i32) -> [u8; 3] {
        let output = Command::new("grim")
            .args(["-t", "ppm", "-g", &format!("{x},{y} 1x1"), "-"])
            .output()
            .expect("grim");
        assert!(output.status.success(), "grim failed");
        // P6\n1 1\n255\n then three bytes.
        let data = output.stdout;
        let rgb = &data[data.len() - 3..];
        [rgb[0], rgb[1], rgb[2]]
    }

    fn shows_colour_at(x: i32, y: i32) -> bool {
        wait_for(|| pixel(x, y) == COLOUR)
    }

    fn swaymsg(args: &[&str]) {
        let status = Command::new("swaymsg")
            .args(args)
            .stdout(Stdio::null())
            .status()
            .expect("swaymsg");
        assert!(status.success(), "swaymsg {args:?}");
    }

    #[test]
    fn maps_above_a_fullscreen_client() {
        let Some(display) = require() else { return };
        let _game = fullscreen_client("overlay-below", &["sleep", "60"]);
        // `system_overlay` picks this back end on a compositor with layer-shell.
        let chosen = system_overlay(&OverlayOptions::default()).expect("a back end");
        assert_eq!(chosen.capabilities().backend, OverlayBackend::LayerShell);
        drop(chosen);

        let mut overlay = LayerShellOverlay::connect().expect("connect");
        overlay
            .present(&bitmap(120, 80), &Placement::new(OverlayCorner::TopLeft))
            .expect("present");
        assert!(overlay.stats().mapped);
        assert!(
            wait_for(|| overlay.stats().entered_outputs > 0),
            "the surface never entered an output"
        );
        if is_sway(&display) {
            // Inside the panel (16 + 120, 16 + 80): its colour; outside: not.
            assert!(
                shows_colour_at(60, 50),
                "the overlay is not above the client"
            );
            assert_ne!(pixel(300, 300), COLOUR);
        }
    }

    #[test]
    fn click_reaches_the_client_below() {
        let Some(display) = require() else { return };
        if !is_sway(&display) {
            eprintln!("skipped: no virtual pointer on {}", display.kind);
            return;
        }
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let script = root.join("tools/overlay-click-check.py");
        let log =
            Path::new(&std::env::var("XDG_RUNTIME_DIR").expect("runtime dir")).join("clicks.log");
        let _ = std::fs::remove_file(&log);
        let _game = fullscreen_client(
            "click-target",
            &[
                "python3",
                "-I",
                script.to_str().expect("path"),
                "target",
                log.to_str().expect("path"),
            ],
        );
        assert!(wait_for(|| log.exists()), "the click target did not start");

        let mut overlay = LayerShellOverlay::connect().expect("connect");
        overlay
            .present(&bitmap(200, 120), &Placement::new(OverlayCorner::TopLeft))
            .expect("present");
        assert!(shows_colour_at(100, 70), "the overlay is not shown");

        // A click inside the overlay's rectangle (16..216, 16..136).
        let status = Command::new("python3")
            .arg("-I")
            .arg(&script)
            .args(["click", "100", "70"])
            .status()
            .expect("click");
        assert!(status.success(), "the virtual pointer failed");
        let clicked = wait_for(|| {
            let mut text = String::new();
            std::fs::File::open(&log)
                .and_then(|mut file| file.read_to_string(&mut text))
                .is_ok()
                && text.contains("press 1")
        });
        assert!(clicked, "the click stopped at the overlay");
    }

    /// On a scaled desktop the scale is known as soon as the back end is connected: the
    /// caller draws its first frame for it (it once never heard, and drew at 1 for good).
    /// Run on `sway` with `OVERLAY_SWAY_CONFIG='output * scale 2'` (KWin's `--scale` leaves
    /// `wl_output.scale` at 1).
    #[test]
    fn scaled_desktop_reports_its_scale_at_connect() {
        let Some(display) = require() else { return };
        let scaled = std::env::var("OVERLAY_SWAY_CONFIG").is_ok_and(|c| c.contains("scale 2"));
        if !is_sway(&display) || !scaled {
            eprintln!("skipped: needs sway with OVERLAY_SWAY_CONFIG='output * scale 2'");
            return;
        }
        let mut overlay = LayerShellOverlay::connect().expect("connect");
        let events = overlay.events();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, SurfaceEvent::Scale(scale) if (*scale - 2.0).abs() < f32::EPSILON)),
            "no scale 2 among {events:?}"
        );
        // And the surface is then twice the bitmap's pixels over two: a 200×120 bitmap
        // drawn for scale 2 is a 100×60 panel.
        overlay
            .present(&bitmap(200, 120), &Placement::new(OverlayCorner::TopLeft))
            .expect("present");
        assert!(overlay.stats().mapped);
    }

    #[test]
    fn hide_unmaps() {
        let Some(display) = require() else { return };
        let mut overlay = LayerShellOverlay::connect().expect("connect");
        let placement = Placement::new(OverlayCorner::BottomRight);
        overlay
            .present(&bitmap(100, 60), &placement)
            .expect("present");
        assert!(overlay.stats().mapped);
        // 1280×720: the panel is at (1164, 644)..(1264, 704).
        if is_sway(&display) {
            assert!(shows_colour_at(1200, 670));
        }
        overlay.hide().expect("hide");
        assert!(!overlay.stats().mapped);
        if is_sway(&display) {
            assert!(wait_for(|| pixel(1200, 670) != COLOUR));
        }
        // Hidden twice is still hidden, and it maps again.
        overlay.hide().expect("hide again");
        overlay
            .present(&bitmap(100, 60), &placement)
            .expect("present again");
        assert!(overlay.stats().mapped);
        if is_sway(&display) {
            assert!(shows_colour_at(1200, 670));
        }
    }

    /// #1061: on a 150 % desktop the panel is drawn at 1.5 and shown through a viewport at
    /// its logical size, not drawn at 2 and scaled down. Run on `sway` with
    /// `OVERLAY_SWAY_CONFIG='output * scale 1.5'`.
    #[test]
    fn fractional_desktop_draws_at_its_scale() {
        let Some(display) = require() else { return };
        let fractional =
            std::env::var("OVERLAY_SWAY_CONFIG").is_ok_and(|c| c.contains("scale 1.5"));
        if !is_sway(&display) || !fractional {
            eprintln!("skipped: needs sway with OVERLAY_SWAY_CONFIG='output * scale 1.5'");
            return;
        }
        let is_one_and_a_half = |event: &SurfaceEvent| matches!(event, SurfaceEvent::Scale(scale) if (*scale - 1.5).abs() < f32::EPSILON);
        let mut overlay = LayerShellOverlay::connect().expect("connect");
        let events = overlay.events();
        assert!(
            events.iter().any(is_one_and_a_half),
            "no scale 1.5 among {events:?}"
        );
        // 300 × 150 pixels drawn at 1.5 is a 200 × 100 panel: logical (16, 16)..(216, 116).
        // Drawn at 2 it would be 150 × 75 and end at x = 166.
        overlay
            .present(&bitmap(300, 150), &Placement::new(OverlayCorner::TopLeft))
            .expect("present");
        assert!(overlay.stats().mapped);
        assert!(
            wait_for(|| overlay.stats().entered_outputs > 0),
            "the surface never entered an output"
        );
        assert!(shows_colour_at(200, 100), "the panel is not 200 × 100");
        assert_ne!(pixel(230, 60), COLOUR, "the panel is wider than 200");
        assert_ne!(pixel(60, 130), COLOUR, "the panel is taller than 100");
        // The compositor's own fractional scale for the surface agrees: no other scale.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let later = overlay.events();
        assert!(
            later.iter().all(is_one_and_a_half),
            "the scale moved: {later:?}"
        );
    }

    /// #1059: the offsets move the panel; one too large keeps it on the output.
    #[test]
    fn offsets_move_the_panel() {
        let Some(display) = require() else { return };
        if !is_sway(&display) || std::env::var_os("OVERLAY_SWAY_CONFIG").is_some() {
            eprintln!("skipped: needs sway at 1280×720, scale 1");
            return;
        }
        let mut overlay = LayerShellOverlay::connect().expect("connect");
        let placement = Placement {
            offset: (300, 200),
            ..Placement::new(OverlayCorner::TopLeft)
        };
        overlay
            .present(&bitmap(100, 60), &placement)
            .expect("present");
        // At (316, 216)..(416, 276), not at the corner.
        assert!(shows_colour_at(360, 240), "the panel did not move");
        assert_ne!(pixel(40, 40), COLOUR);
        // Far beyond the output: held at its bottom-right edge, (1180, 660)..(1280, 720).
        let far = Placement {
            offset: (5000, 5000),
            ..Placement::new(OverlayCorner::TopLeft)
        };
        overlay.present(&bitmap(100, 60), &far).expect("present");
        assert!(shows_colour_at(1230, 690), "the panel left the output");
    }

    #[test]
    fn no_commit_between_identical_frames() {
        let Some(_display) = require() else { return };
        let mut overlay = LayerShellOverlay::connect().expect("connect");
        let placement = Placement::new(OverlayCorner::TopLeft);
        overlay
            .present(&bitmap(80, 40), &placement)
            .expect("present");
        let after_first = overlay.stats().commits;
        assert!(after_first > 0);
        for _ in 0..5 {
            overlay
                .present(&bitmap(80, 40), &placement)
                .expect("present the same");
        }
        assert_eq!(overlay.stats().commits, after_first);
        // A different frame commits.
        overlay
            .present(&bitmap(81, 40), &placement)
            .expect("present another");
        assert!(overlay.stats().commits > after_first);
    }

    #[test]
    fn survives_output_removal() {
        let Some(display) = require() else { return };
        if !is_sway(&display) {
            eprintln!("skipped: outputs are added and removed with swaymsg");
            return;
        }
        let mut overlay = LayerShellOverlay::connect().expect("connect");
        swaymsg(&["create_output"]);
        let mut second = None;
        assert!(
            wait_for(|| {
                for event in overlay.events() {
                    if let SurfaceEvent::Outputs(outputs) = event
                        && outputs.len() >= 2
                    {
                        second = outputs.last().map(|output| output.name.clone());
                    }
                }
                second.is_some()
            }),
            "the new output was not reported"
        );
        let name = second.expect("a second output");
        let placement = Placement {
            output: Some(name.clone()),
            ..Placement::new(OverlayCorner::TopLeft)
        };
        overlay
            .present(&bitmap(50, 50), &placement)
            .expect("present on the second output");
        swaymsg(&["output", &name, "unplug"]);
        let mut lost = false;
        assert!(
            wait_for(|| {
                lost |= overlay.events().contains(&SurfaceEvent::Lost);
                lost
            }),
            "the loss was not reported"
        );
        assert_eq!(
            overlay.present(&bitmap(50, 50), &placement),
            Err(OverlayError::Lost)
        );
        // A new surface works, on the remaining output (the name is unknown: automatic).
        let mut again = LayerShellOverlay::connect().expect("connect again");
        again
            .present(&bitmap(50, 50), &placement)
            .expect("present after the loss");
        assert!(again.stats().mapped);
        assert!(shows_colour_at(30, 30));
    }

    /// The root of the repository, for the tools the tests run.
    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// One pixel of the private display: `grim` on sway, KWin's screenshot interface on the
    /// nested KWin (`tools/overlay-kwin-shot.py`, on the script's private bus).
    fn pixel_on(display: &PrivateDisplay, x: i32, y: i32) -> [u8; 3] {
        if is_sway(display) {
            return pixel(x, y);
        }
        let output = Command::new("python3")
            .arg("-I")
            .arg(root().join("tools/overlay-kwin-shot.py"))
            .args(["--pixel", &x.to_string(), &y.to_string()])
            .output()
            .expect("overlay-kwin-shot");
        assert!(output.status.success(), "overlay-kwin-shot failed");
        let text = String::from_utf8_lossy(&output.stdout);
        let rgb: Vec<u8> = text
            .split_whitespace()
            .filter_map(|n| n.parse().ok())
            .collect();
        [rgb[0], rgb[1], rgb[2]]
    }

    /// Runs a KWin script in the nested KWin (`org.kde.kwin.Scripting` on the private bus).
    fn kwin_js(js: &str) {
        let runtime = std::env::var("XDG_RUNTIME_DIR").expect("runtime dir");
        static SCRIPTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = SCRIPTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("overlay-test-{}-{n}", std::process::id());
        let path = Path::new(&runtime).join(format!("{name}.js"));
        std::fs::write(&path, js).expect("script");
        let id = Command::new("qdbus6")
            .args([
                "org.kde.KWin",
                "/Scripting",
                "org.kde.kwin.Scripting.loadScript",
            ])
            .arg(&path)
            .arg(&name)
            .output()
            .expect("qdbus6");
        assert!(id.status.success(), "loadScript failed");
        let id = String::from_utf8_lossy(&id.stdout).trim().to_owned();
        let status = Command::new("qdbus6")
            .args([
                "org.kde.KWin",
                &format!("/Scripting/Script{id}"),
                "org.kde.kwin.Script.run",
            ])
            .status()
            .expect("qdbus6");
        assert!(status.success(), "Script.run failed");
        let _ = Command::new("qdbus6")
            .args([
                "org.kde.KWin",
                "/Scripting",
                "org.kde.kwin.Scripting.unloadScript",
                &name,
            ])
            .stdout(Stdio::null())
            .status();
        std::thread::sleep(Duration::from_millis(500));
    }

    /// Puts the window of `app_id` (Wayland app id or X11 class) on `output`, full screen or
    /// not, and makes it the active window (so the compositor's active output is its).
    fn place(display: &PrivateDisplay, app_id: &str, output: &str, fullscreen: bool) {
        if is_sway(display) {
            let criteria = format!("[app_id=\"{app_id}\"]");
            let class = format!("[class=\"{app_id}\"]");
            let title = format!("[title=\"{app_id}\"]");
            for criteria in [criteria, class, title] {
                let _ = Command::new("swaymsg")
                    .arg(format!("{criteria} move to output {output}"))
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                let _ = Command::new("swaymsg")
                    .arg(format!(
                        "{criteria} fullscreen {}",
                        if fullscreen { "enable" } else { "disable" }
                    ))
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                let _ = Command::new("swaymsg")
                    .arg(format!("{criteria} focus"))
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            std::thread::sleep(Duration::from_millis(500));
        } else {
            kwin_js(&format!(
                r#"const out = workspace.screens.find(o => o.name == "{output}");
for (const w of workspace.windowList()) {{
  if (w.resourceClass == "{app_id}" || w.resourceName == "{app_id}" || w.caption == "{app_id}") {{
    workspace.sendClientToScreen(w, out);
    w.fullScreen = {fullscreen};
    workspace.activeWindow = w;
  }}
}}"#
            ));
        }
    }

    /// Activates the window of `app_id` without moving it.
    fn activate(display: &PrivateDisplay, app_id: &str) {
        if is_sway(display) {
            for criteria in [
                format!("[app_id=\"{app_id}\"]"),
                format!("[class=\"{app_id}\"]"),
                format!("[title=\"{app_id}\"]"),
            ] {
                let _ = Command::new("swaymsg")
                    .arg(format!("{criteria} focus"))
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            std::thread::sleep(Duration::from_millis(500));
        } else {
            kwin_js(&format!(
                r#"for (const w of workspace.windowList()) {{
  if (w.resourceClass == "{app_id}" || w.resourceName == "{app_id}" || w.caption == "{app_id}") {{ workspace.activeWindow = w; }}
}}"#
            ));
        }
    }

    /// A window that is not full screen: the stand-in for the client's own window.
    fn plain_client(app_id: &str) -> Kill {
        let child = Command::new("foot")
            .args(["--app-id", app_id, "sleep", "60"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("foot");
        std::thread::sleep(Duration::from_millis(1500));
        Kill(child)
    }

    /// The outputs the overlay knows, waiting for at least `count` (sway: made with
    /// `create_output`); `None` when the display has fewer and cannot make more.
    fn outputs(
        display: &PrivateDisplay,
        overlay: &mut LayerShellOverlay,
        count: usize,
    ) -> Option<Vec<flaxative_core::overlay::OverlayOutput>> {
        let mut known = Vec::new();
        let read = |overlay: &mut LayerShellOverlay, known: &mut Vec<_>| {
            for event in overlay.events() {
                if let SurfaceEvent::Outputs(outputs) = event {
                    *known = outputs;
                }
            }
        };
        read(overlay, &mut known);
        if known.len() < count && is_sway(display) {
            for _ in known.len()..count {
                swaymsg(&["create_output"]);
            }
            wait_for(|| {
                read(overlay, &mut known);
                known.len() >= count
            });
        }
        known.sort_by_key(|output| output.x);
        (known.len() >= count).then_some(known)
    }

    /// The bug of #705: with Display = Automatic, the panel goes to the output that is
    /// active when it is shown (the one the user just went to), not the one it was first
    /// put on or the one active when it was hidden (KWin re-binds an unmapped layer surface to
    /// the output active at the unmap: the client's own window's).
    #[test]
    fn appears_on_the_output_active_at_show_time() {
        let Some(display) = require() else { return };
        let mut overlay = LayerShellOverlay::connect().expect("connect");
        let Some(outputs) = outputs(&display, &mut overlay, 2) else {
            eprintln!("skipped: one output (run kwin with OVERLAY_OUTPUTS=2)");
            return;
        };
        let (left, right) = (outputs[0].name.clone(), outputs[1].name.clone());
        let _game = fullscreen_client("overlay-game", &["sleep", "60"]);
        let _client = plain_client("overlay-client");
        place(&display, "overlay-client", &left, false);
        place(&display, "overlay-game", &right, true);
        let placement = Placement::new(OverlayCorner::TopLeft);
        // After the compositor had time to send its `enter` and `leave` (a stale list of the
        // surface's outputs would pass at once).
        let on = |overlay: &LayerShellOverlay, name: &str| {
            std::thread::sleep(Duration::from_millis(700));
            wait_for(|| overlay.stats().entered_names == [name.to_owned()])
        };

        // The game is active: shown on its output.
        overlay
            .present(&bitmap(120, 80), &placement)
            .expect("present");
        assert!(
            on(&overlay, &right),
            "first show: on {:?}, not {right}",
            overlay.stats().entered_names
        );
        // The client's window is focused: hidden (KWin now binds the unmapped surface to
        // the client's output).
        activate(&display, "overlay-client");
        overlay.hide().expect("hide");
        // Back to the game: shown on the game's output again.
        activate(&display, "overlay-game");
        overlay
            .present(&bitmap(120, 80), &placement)
            .expect("present again");
        assert!(
            on(&overlay, &right),
            "shown again: on {:?}, not {right} (the game's)",
            overlay.stats().entered_names
        );
        let created = overlay.stats().surfaces_created;
        // The game moves to the other output while hidden: the panel follows at the next
        // show.
        activate(&display, "overlay-client");
        overlay.hide().expect("hide");
        place(&display, "overlay-game", &left, true);
        overlay
            .present(&bitmap(120, 80), &placement)
            .expect("present on the other output");
        assert!(
            on(&overlay, &left),
            "after the game moved: on {:?}, not {left}",
            overlay.stats().entered_names
        );
        assert!(overlay.stats().surfaces_created > created);
        // While shown, a new frame does not make a new surface.
        let created = overlay.stats().surfaces_created;
        overlay
            .present(&bitmap(121, 80), &placement)
            .expect("another frame");
        assert_eq!(overlay.stats().surfaces_created, created);

        // A chosen Display wins over the active output.
        let chosen = Placement {
            output: Some(right.clone()),
            ..placement.clone()
        };
        overlay
            .present(&bitmap(120, 80), &chosen)
            .expect("present on the chosen output");
        assert!(
            on(&overlay, &right),
            "chosen display: on {:?}, not {right}",
            overlay.stats().entered_names
        );
        // ... and stays through a hide and a show while another output is active.
        overlay.hide().expect("hide");
        activate(&display, "overlay-game");
        let created = overlay.stats().surfaces_created;
        overlay
            .present(&bitmap(120, 80), &chosen)
            .expect("present on the chosen output again");
        assert!(on(&overlay, &right));
        assert_eq!(overlay.stats().surfaces_created, created);
    }

    /// The panel is drawn above an active full-screen client, native Wayland (foot) and
    /// XWayland (glxgears), on the output the client is on: checked on a screenshot of the
    /// private display.
    #[test]
    fn visible_above_fullscreen_clients() {
        let Some(display) = require() else { return };
        let mut overlay = LayerShellOverlay::connect().expect("connect");
        let Some(outputs) = outputs(&display, &mut overlay, 1) else {
            panic!("no output");
        };
        let target = outputs.last().expect("an output").clone();
        let placement = Placement::new(OverlayCorner::TopLeft);
        // Inside the panel: 16 + 60, 16 + 40 logical pixels from the output's corner.
        let (x, y) = (target.x + 60, target.y + 40);

        let wayland = fullscreen_client("overlay-wayland-game", &["sleep", "60"]);
        place(&display, "overlay-wayland-game", &target.name, true);
        overlay
            .present(&bitmap(120, 80), &placement)
            .expect("present");
        assert!(
            wait_for(|| pixel_on(&display, x, y) == COLOUR),
            "not above the full-screen Wayland client: {:?}",
            pixel_on(&display, x, y)
        );
        overlay.hide().expect("hide");
        assert!(wait_for(|| pixel_on(&display, x, y) != COLOUR));
        drop(wayland);

        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skipped the XWayland half: no XWayland");
            return;
        }
        let glxgears = Command::new("glxgears")
            .arg("-fullscreen")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(glxgears) = glxgears else {
            eprintln!("skipped the XWayland half: no glxgears");
            return;
        };
        let _glxgears = Kill(glxgears);
        std::thread::sleep(Duration::from_millis(2000));
        place(&display, "glxgears", &target.name, true);
        overlay
            .present(&bitmap(120, 80), &placement)
            .expect("present over XWayland");
        assert!(
            wait_for(|| pixel_on(&display, x, y) == COLOUR),
            "not above the full-screen XWayland client: {:?}",
            pixel_on(&display, x, y)
        );
    }
}
