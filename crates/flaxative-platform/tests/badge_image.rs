//! Desktop shell 24: the Windows task bar badge's picture (`D/WindowsBadge.ts` and the fork's
//! `fluxer_desktop/scripts/generate-windows-badges.mjs`), the overlay's size and description,
//! the notification state that gates sounds (`D/NotificationState.ts:165-175`) and the work
//! areas `EnumDisplayMonitors` reports. Everything here is decided without Win32, so it runs on
//! every OS; the Win32 calls themselves are checked by hand (the PR's list).

use ::image::RgbaImage;
use flaxative_core::shell::{BadgeState, Rect};
use flaxative_platform::badge::image::{
    self, DARK_FILL_RGB, FILL_RGB, FRAME_SIZES, GLYPH_RGB, description, label, overlay_size,
};
use flaxative_platform::displays::work_area_from_edges;
use flaxative_platform::notify::UserNotificationState;

fn rgb(image: &RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let [r, g, b, _] = image.get_pixel(x, y).0;
    [r, g, b]
}

fn alpha(image: &RgbaImage, x: u32, y: u32) -> u8 {
    image.get_pixel(x, y).0[3]
}

/// A point inside the circle and above the label: the fill's colour, fully opaque.
fn fill_point(size: u32) -> (u32, u32) {
    (size / 2, (size as f32 * 0.15).floor() as u32)
}

/// The pixels of the glyph's colour (opaque enough to be the label, not the edge of the
/// circle): their columns' extent.
fn glyph_columns(image: &RgbaImage) -> Option<(u32, u32)> {
    let columns: Vec<u32> = image
        .enumerate_pixels()
        .filter(|(_, _, pixel)| {
            let [r, g, b, a] = pixel.0;
            a == 255 && r > 0xf0 && g > 0xf0 && b > 0xf0
        })
        .map(|(x, _, _)| x)
        .collect();
    Some((*columns.iter().min()?, *columns.iter().max()?))
}

fn glyph_pixels(image: &RgbaImage) -> usize {
    image
        .pixels()
        .filter(|pixel| {
            let [r, g, b, a] = pixel.0;
            a == 255 && [r, g, b] == GLYPH_RGB
        })
        .count()
}

#[test]
fn digits_and_dot_render() {
    let states: Vec<BadgeState> = (1..=9)
        .map(BadgeState::Count)
        .chain([BadgeState::Dot])
        .collect();
    for size in FRAME_SIZES {
        let mut seen: Vec<RgbaImage> = Vec::new();
        for state in &states {
            let picture = image::render(*state, false, size);
            assert_eq!(picture.dimensions(), (size, size), "{state:?} {size}");
            // The corners are outside the circle.
            for (x, y) in [(0, 0), (size - 1, 0), (0, size - 1), (size - 1, size - 1)] {
                assert_eq!(
                    alpha(&picture, x, y),
                    0,
                    "{state:?} {size} corner ({x}, {y})"
                );
            }
            // The circle in the original's red.
            let (x, y) = fill_point(size);
            assert_eq!(alpha(&picture, x, y), 255, "{state:?} {size} fill");
            assert_eq!(rgb(&picture, x, y), FILL_RGB, "{state:?} {size} fill");
            // A white label (or dot) on it.
            assert!(glyph_pixels(&picture) > 0, "{state:?} {size}: no glyph");
            // Every picture is its own.
            assert!(
                !seen.contains(&picture),
                "{state:?} {size}: same picture as another state"
            );
            seen.push(picture);
        }
        // The dot sits in the middle.
        let dot = image::render(BadgeState::Dot, false, size);
        let centre = size / 2;
        assert_eq!(rgb(&dot, centre, centre), GLYPH_RGB, "dot {size}");
        assert_eq!(alpha(&dot, centre, centre), 255, "dot {size}");
        // Nothing to show: a clear picture (the overlay is removed instead).
        for state in [BadgeState::None, BadgeState::Count(0)] {
            let picture = image::render(state, false, size);
            assert_eq!(picture.dimensions(), (size, size));
            assert!(picture.pixels().all(|pixel| pixel.0[3] == 0), "{state:?}");
        }
    }
    // A size of 0 is an empty picture, never a panic.
    assert_eq!(
        image::render(BadgeState::Count(3), false, 0).dimensions(),
        (0, 0)
    );
}

#[test]
fn ten_or_more_is_9_plus() {
    assert_eq!(label(BadgeState::Count(1)), Some("1"));
    assert_eq!(label(BadgeState::Count(9)), Some("9"));
    assert_eq!(label(BadgeState::Count(10)), Some("9+"));
    assert_eq!(label(BadgeState::Count(u32::MAX)), Some("9+"));
    assert_eq!(label(BadgeState::Dot), None);
    assert_eq!(label(BadgeState::None), None);
    assert_eq!(label(BadgeState::Count(0)), None);
    for size in FRAME_SIZES {
        let ten = image::render(BadgeState::Count(10), false, size);
        for more in [11, 99, 1000, u32::MAX] {
            assert_eq!(
                image::render(BadgeState::Count(more), false, size),
                ten,
                "{more} at {size}"
            );
        }
        assert_ne!(image::render(BadgeState::Count(9), false, size), ten);
        // "9+" is shrunk to 70 % of the width (`WIDE_LABEL_MAX_WIDTH_RATIO`), centred.
        let (left, right) = glyph_columns(&ten).expect("a label");
        let width = right - left + 1;
        assert!(
            width as f32 <= size as f32 * 0.7 + 1.0,
            "{size}: label {width} px wide"
        );
        let middle = (left + right + 1) as f32 / 2.0;
        assert!(
            (middle - size as f32 / 2.0).abs() <= 1.5,
            "{size}: label centred at {middle}"
        );
    }
}

#[test]
fn dark_variant() {
    for size in FRAME_SIZES {
        for state in [BadgeState::Count(4), BadgeState::Count(12), BadgeState::Dot] {
            let light = image::render(state, false, size);
            let dark = image::render(state, true, size);
            let (x, y) = fill_point(size);
            assert_eq!(rgb(&dark, x, y), DARK_FILL_RGB, "{state:?} {size}");
            assert_eq!(alpha(&dark, x, y), 255, "{state:?} {size}");
            // The same shapes, only the fill differs; the label stays white.
            for (l, d) in light.pixels().zip(dark.pixels()) {
                assert_eq!(l.0[3], d.0[3], "{state:?} {size}: alpha differs");
            }
            assert_eq!(
                glyph_pixels(&light),
                glyph_pixels(&dark),
                "{state:?} {size}"
            );
            assert_ne!(light, dark);
        }
    }
}

#[test]
fn notification_state_mapping() {
    // `SHQueryUserNotificationState`'s `QUERY_USER_NOTIFICATION_STATE` values, the label the
    // fork's `win-shell` gives each, and whether a sound may play (`WINDOWS_SUPPRESSING_STATES`).
    let table = [
        (1, UserNotificationState::NotPresent, false),
        (2, UserNotificationState::Busy, true),
        (3, UserNotificationState::RunningD3dFullScreen, true),
        (4, UserNotificationState::PresentationMode, false),
        (5, UserNotificationState::AcceptsNotifications, true),
        (6, UserNotificationState::QuietTime, false),
        (7, UserNotificationState::App, true),
        (0, UserNotificationState::Unknown, true),
        (8, UserNotificationState::Unknown, true),
        (-1, UserNotificationState::Unknown, true),
    ];
    for (raw, state, allowed) in table {
        assert_eq!(UserNotificationState::from_raw(raw), state, "{raw}");
        assert_eq!(state.allows_sound(), allowed, "{state:?}");
    }
    let labels = [
        (UserNotificationState::NotPresent, "not-present"),
        (UserNotificationState::Busy, "busy"),
        (
            UserNotificationState::RunningD3dFullScreen,
            "running-d3d-full-screen",
        ),
        (UserNotificationState::PresentationMode, "presentation-mode"),
        (
            UserNotificationState::AcceptsNotifications,
            "accepts-notifications",
        ),
        (UserNotificationState::QuietTime, "quiet-time"),
        (UserNotificationState::App, "app"),
        (UserNotificationState::Unknown, "unknown"),
    ];
    for (state, text) in labels {
        assert_eq!(state.label(), text);
    }
}

#[test]
fn overlay_frame_size_follows_the_scale() {
    // `pickBadgeFrameSize`: the smallest frame at least the small-icon size, else the largest.
    for (small_icon, frame) in [
        (0, 16),
        (16, 16),
        (17, 20),
        (20, 20),
        (24, 24),
        (28, 32),
        (40, 40),
        (48, 48),
        (64, 48),
    ] {
        assert_eq!(overlay_size(small_icon), frame, "{small_icon}");
    }
}

#[test]
fn overlay_description_is_the_originals() {
    assert_eq!(description(BadgeState::None), "No Notifications");
    assert_eq!(description(BadgeState::Count(0)), "No Notifications");
    assert_eq!(description(BadgeState::Dot), "Unread messages");
    assert_eq!(description(BadgeState::Count(3)), "Unread messages: 3");
    assert_eq!(
        description(BadgeState::Count(12345)),
        "Unread messages: 12,345"
    );
}

#[test]
fn work_areas_from_monitor_edges() {
    let rect = |x, y, width, height| Rect {
        x,
        y,
        width,
        height,
    };
    // A primary monitor with the task bar at the bottom, one to its left.
    assert_eq!(
        work_area_from_edges(0, 0, 1920, 1040),
        Some(rect(0, 0, 1920, 1040))
    );
    assert_eq!(
        work_area_from_edges(-2560, -200, 0, 1240),
        Some(rect(-2560, -200, 2560, 1440))
    );
    // Empty or inverted: dropped.
    assert_eq!(work_area_from_edges(10, 10, 10, 500), None);
    assert_eq!(work_area_from_edges(10, 10, 500, 5), None);
    // Extremes never overflow.
    assert_eq!(
        work_area_from_edges(i32::MIN, i32::MIN, i32::MAX, i32::MAX),
        Some(rect(i32::MIN, i32::MIN, u32::MAX, u32::MAX))
    );
}
