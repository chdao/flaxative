//! The overlay's pure helpers (Overlay spec §5.2, §6.4, §13 "Platform, pure"): where the
//! panel goes on an output, the pixel conversion every back end does, and which back end a
//! desktop gets. Nothing here touches a display; it runs on every OS.

use flaxative_core::overlay::{OverlayBackend, OverlayCorner, OverlayOutput, Unavailable};
use flaxative_platform::overlay::geometry::{Rect, origin};
use flaxative_platform::overlay::pixels::{premultiply, to_premultiplied_bgra};
use flaxative_platform::overlay::{Choice, DEFAULT_MARGIN, DesktopFacts, Placement, choose};

const OUTPUT: Rect = Rect {
    x: 0,
    y: 0,
    width: 1920,
    height: 1080,
};

#[test]
fn origin_per_corner_and_margin() {
    let size = (240, 100);
    for (corner, margin, expected) in [
        (OverlayCorner::TopLeft, 16, (16, 16)),
        (OverlayCorner::TopRight, 16, (1920 - 240 - 16, 16)),
        (OverlayCorner::BottomLeft, 16, (16, 1080 - 100 - 16)),
        (
            OverlayCorner::BottomRight,
            16,
            (1920 - 240 - 16, 1080 - 100 - 16),
        ),
        (OverlayCorner::TopLeft, 0, (0, 0)),
        (OverlayCorner::BottomRight, 0, (1920 - 240, 1080 - 100)),
    ] {
        assert_eq!(
            origin(corner, (margin, margin), OUTPUT, size),
            expected,
            "{corner:?} with margin {margin}"
        );
    }
    assert_eq!(DEFAULT_MARGIN, 16);
}

/// The panel never leaves its output: where the margin would push it past the far edge it
/// is brought back onto the output; a bitmap larger than the output starts at its top-left.
#[test]
fn origin_stays_on_the_output() {
    let small = Rect {
        x: 100,
        y: 50,
        width: 200,
        height: 120,
    };
    assert_eq!(
        origin(OverlayCorner::BottomRight, (16, 16), small, (190, 100)),
        (100, 54)
    );
    assert_eq!(
        origin(OverlayCorner::TopLeft, (500, 500), small, (100, 100)),
        (200, 70)
    );
    // Wider than the output: the left edge, whatever the corner.
    assert_eq!(
        origin(OverlayCorner::TopRight, (16, 16), small, (400, 300)),
        (100, 50)
    );
}

#[test]
fn origin_on_a_second_output() {
    // A second monitor right of the first, and one above-left with negative coordinates.
    let right = Rect {
        x: 1920,
        y: 0,
        width: 2560,
        height: 1440,
    };
    assert_eq!(
        origin(OverlayCorner::TopLeft, (16, 16), right, (240, 100)),
        (1936, 16)
    );
    assert_eq!(
        origin(OverlayCorner::BottomRight, (16, 16), right, (240, 100)),
        (1920 + 2560 - 240 - 16, 1440 - 100 - 16)
    );
    let above_left = Rect::from(&OverlayOutput {
        name: "DP-2".into(),
        x: -1280,
        y: -1024,
        width: 1280,
        height: 1024,
    });
    assert_eq!(
        origin(OverlayCorner::TopLeft, (16, 16), above_left, (240, 100)),
        (-1264, -1008)
    );
    assert_eq!(
        origin(OverlayCorner::BottomRight, (16, 16), above_left, (240, 100)),
        (-240 - 16, -100 - 16)
    );
}

/// #1059: the offsets move the panel away from its corner, each on its own axis, and it
/// stays on the output.
#[test]
fn offsets_move_the_panel_and_keep_it_on_the_output() {
    let size = (240, 100);
    let placement = Placement {
        offset: (300, 40),
        ..Placement::new(OverlayCorner::BottomRight)
    };
    assert_eq!(placement.margins(), (316, 56));
    assert_eq!(
        origin(placement.corner, placement.margins(), OUTPUT, size),
        (1920 - 240 - 316, 1080 - 100 - 56)
    );
    assert_eq!(
        origin(OverlayCorner::TopLeft, placement.margins(), OUTPUT, size),
        (316, 56)
    );
    // Too far: held at the far edge.
    assert_eq!(
        origin(OverlayCorner::TopLeft, (5000, 5000), OUTPUT, size),
        (1920 - 240, 1080 - 100)
    );
    // No overflow on the largest values.
    let far = Placement {
        margin: u32::MAX,
        offset: (u32::MAX, 1),
        ..Placement::new(OverlayCorner::TopLeft)
    };
    assert_eq!(far.margins(), (u32::MAX, u32::MAX));
}

#[test]
fn premultiply_known_pixels() {
    // Straight RGBA → premultiplied RGBA, rounded to nearest.
    let straight = [
        255, 0, 0, 128, // half-transparent red
        200, 100, 50, 0, // fully transparent: colour is dropped
        10, 20, 30, 255, // opaque: unchanged
        255, 255, 255, 1, // nearly transparent white
        100, 150, 200, 51, // 20 %
    ];
    assert_eq!(
        premultiply(&straight),
        vec![
            128, 0, 0, 128, //
            0, 0, 0, 0, //
            10, 20, 30, 255, //
            1, 1, 1, 1, //
            20, 30, 40, 51,
        ]
    );
    // Premultiplied RGBA (what the renderer hands over, spikes §1.3) → premultiplied BGRA:
    // red and blue swap, nothing else changes, no alpha arithmetic.
    let premultiplied = [128, 0, 0, 128, 1, 2, 3, 4, 0, 0, 0, 0, 10, 20, 30, 255];
    assert_eq!(
        to_premultiplied_bgra(&premultiplied),
        vec![0, 0, 128, 128, 3, 2, 1, 4, 0, 0, 0, 0, 30, 20, 10, 255]
    );
    // Converting twice gives the input back.
    assert_eq!(
        to_premultiplied_bgra(&to_premultiplied_bgra(&premultiplied)),
        premultiplied
    );
}

/// The facts of a Linux session: nothing set.
fn linux() -> DesktopFacts {
    DesktopFacts::default()
}

fn kde_wayland() -> DesktopFacts {
    DesktopFacts {
        current_desktop: Some("KDE".into()),
        wayland: true,
        x11: true,
        ..linux()
    }
}

fn backend(backend: OverlayBackend, experimental: bool) -> Choice {
    Choice::Backend {
        backend,
        experimental,
    }
}

#[test]
fn choose_table() {
    let rows: Vec<(&str, DesktopFacts, Choice)> = vec![
        (
            "KDE Wayland",
            kde_wayland(),
            backend(OverlayBackend::LayerShell, false),
        ),
        (
            "KDE Wayland, layer-shell announced",
            DesktopFacts {
                layer_shell: Some(true),
                ..kde_wayland()
            },
            backend(OverlayBackend::LayerShell, false),
        ),
        (
            "sway",
            DesktopFacts {
                current_desktop: Some("sway".into()),
                wayland: true,
                x11: true,
                layer_shell: Some(true),
                ..linux()
            },
            backend(OverlayBackend::LayerShell, false),
        ),
        (
            "GNOME Wayland with XWayland",
            DesktopFacts {
                current_desktop: Some("GNOME".into()),
                wayland: true,
                x11: true,
                ..linux()
            },
            Choice::Unavailable(Unavailable::Gnome),
        ),
        (
            "GNOME Wayland, Ubuntu's desktop name",
            DesktopFacts {
                current_desktop: Some("ubuntu:GNOME".into()),
                wayland: true,
                x11: true,
                ..linux()
            },
            Choice::Unavailable(Unavailable::Gnome),
        ),
        (
            "GNOME Wayland without XWayland",
            DesktopFacts {
                current_desktop: Some("GNOME".into()),
                wayland: true,
                ..linux()
            },
            Choice::Unavailable(Unavailable::Gnome),
        ),
        (
            "a Wayland compositor without layer-shell, with XWayland",
            DesktopFacts {
                current_desktop: Some("Weston".into()),
                wayland: true,
                x11: true,
                layer_shell: Some(false),
                ..linux()
            },
            backend(OverlayBackend::X11, true),
        ),
        (
            "X11 session",
            DesktopFacts {
                current_desktop: Some("XFCE".into()),
                x11: true,
                ..linux()
            },
            backend(OverlayBackend::X11, false),
        ),
        (
            "GNOME on X11",
            DesktopFacts {
                current_desktop: Some("GNOME".into()),
                x11: true,
                ..linux()
            },
            backend(OverlayBackend::X11, false),
        ),
        (
            "gamescope session",
            DesktopFacts {
                current_desktop: Some("gamescope".into()),
                wayland: true,
                x11: true,
                ..linux()
            },
            Choice::Unavailable(Unavailable::GamescopeSession),
        ),
        (
            "inside gamescope's own display",
            DesktopFacts {
                gamescope_wayland: true,
                x11: true,
                ..linux()
            },
            Choice::Unavailable(Unavailable::GamescopeSession),
        ),
        (
            // A game in a gamescope window on KDE: the client runs on KDE, not in gamescope.
            "nested gamescope on KDE",
            kde_wayland(),
            backend(OverlayBackend::LayerShell, false),
        ),
        (
            "Windows",
            DesktopFacts {
                windows: true,
                ..linux()
            },
            backend(OverlayBackend::Windows, false),
        ),
        (
            "no display",
            linux(),
            Choice::Unavailable(Unavailable::NoDisplay),
        ),
        (
            "forbidden",
            DesktopFacts {
                forbidden: true,
                ..kde_wayland()
            },
            Choice::Unavailable(Unavailable::Forbidden),
        ),
        (
            "forbidden wins over Windows and --no-overlay",
            DesktopFacts {
                forbidden: true,
                no_overlay: true,
                windows: true,
                ..linux()
            },
            Choice::Unavailable(Unavailable::Forbidden),
        ),
        (
            "--no-overlay",
            DesktopFacts {
                no_overlay: true,
                ..kde_wayland()
            },
            Choice::Unavailable(Unavailable::Off),
        ),
        (
            "--no-overlay on Windows",
            DesktopFacts {
                no_overlay: true,
                windows: true,
                ..linux()
            },
            Choice::Unavailable(Unavailable::Off),
        ),
    ];
    for (name, facts, expected) in rows {
        assert_eq!(choose(&facts), expected, "{name}: {facts:?}");
    }
}

/// `DesktopFacts` reads environment variables only, through the lookup it is given.
#[test]
fn facts_from_variables() {
    let vars = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| std::ffi::OsString::from(value))
        }
    };
    let facts = DesktopFacts::from_vars(vars(&[
        ("XDG_CURRENT_DESKTOP", "KDE"),
        ("WAYLAND_DISPLAY", "wayland-0"),
        ("DISPLAY", ":0"),
        ("FLUXER_OVERLAY_FORBID", "1"),
    ]));
    assert!(facts.forbidden);
    assert!(facts.wayland && facts.x11 && !facts.gamescope_wayland);
    assert_eq!(facts.current_desktop.as_deref(), Some("KDE"));
    assert_eq!(
        facts.layer_shell, None,
        "learnt from the compositor, not the env"
    );
    assert!(
        !facts.no_overlay,
        "a command-line option, set by the caller"
    );
    assert_eq!(facts.windows, cfg!(windows));

    // Empty values are unset; `0` does not forbid.
    let facts = DesktopFacts::from_vars(vars(&[
        ("WAYLAND_DISPLAY", ""),
        ("DISPLAY", ""),
        ("FLUXER_OVERLAY_FORBID", "0"),
        ("GAMESCOPE_WAYLAND_DISPLAY", "gamescope-0"),
    ]));
    assert!(!facts.forbidden && !facts.wayland && !facts.x11 && facts.gamescope_wayland);
}
