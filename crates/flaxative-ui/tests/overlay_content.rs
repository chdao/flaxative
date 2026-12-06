//! The in-game overlay's content (Overlay plan Task 6, #1025; spec §8.1-§8.3, §13 "UI"): the
//! panel of an `OverlayFrame` drawn by iced's software renderer into a bitmap.
//!
//! The goldens are `fixtures/golden/overlay/*.png` (premultiplied RGBA, as the renderer hands
//! them to the back ends). They are compared with no pixel allowed to differ: the software
//! renderer is deterministic, and every name here is drawn with the bundled fonts only (a
//! right-to-left or emoji name would fall back to the machine's fonts, so `rtl_name` is a
//! bidi override of Latin letters, and real Arabic and emoji names are only checked for size
//! and alpha). Redraw them with `UPDATE_GOLDEN=1 cargo test -p flaxative-ui --test
//! overlay_content` and look at them before committing. The users are made up.

use flaxative_core::media_urls::default_avatar_index;
use flaxative_core::overlay::{
    AvatarRef, Banner, DeafMark, MuteMark, NoteKind, OverlayCorner, OverlayFrame, OverlayNote,
    OverlayRow, OverlaySize,
};
use flaxative_ui::overlay::{self, Avatars, MAX_AVATARS, OverlayBitmap, PANEL_MAX_WIDTH, Renderer};
use flaxative_ui::testing::assert_matches_golden;
use fluxer_proto::Snowflake;
use image::{Rgba, RgbaImage};
use proptest::prelude::*;

/// No pixel may differ from the golden (beyond `CHANNEL_TOLERANCE` per channel).
const EXACT: f32 = 0.0;

fn avatar_url(id: u64) -> String {
    format!("https://media.example.test/avatars/{id}/picture.png")
}

fn row(id: u64, name: &str) -> OverlayRow {
    OverlayRow {
        user_id: id.to_string(),
        name: name.to_owned(),
        avatar: AvatarRef::Url(avatar_url(id)),
        speaking: false,
        mute: MuteMark::Unmuted,
        deaf: DeafMark::Hearing,
        live: false,
        camera: false,
        is_self: false,
    }
}

fn frame(rows: Vec<OverlayRow>) -> OverlayFrame {
    OverlayFrame {
        rows,
        more: 0,
        notes: Vec::new(),
        banner: None,
        corner: OverlayCorner::TopLeft,
        size: OverlaySize::Medium,
        opacity: 85,
        opaque: false,
    }
}

/// A made-up picture for user `id`: two colours split diagonally, so a wrong crop or a
/// missing picture shows.
fn picture(id: u64) -> RgbaImage {
    let hue = u8::try_from(id.wrapping_mul(53) % 200).unwrap_or(0);
    RgbaImage::from_fn(64, 64, |x, y| {
        if x > y {
            Rgba([40 + hue, 90, 200 - hue / 2, 255])
        } else {
            Rgba([230, 180 - hue / 2, 60 + hue / 3, 255])
        }
    })
}

/// Every avatar of `frame`, loaded.
fn avatars_for(frame: &OverlayFrame) -> Avatars {
    let mut avatars = Avatars::new();
    for url in overlay::urls(frame) {
        let id = url
            .path_segments()
            .and_then(|mut segments| segments.nth(1))
            .and_then(|id| id.parse().ok())
            .unwrap_or(0);
        avatars.insert_rgba(&url, picture(id));
    }
    avatars
}

fn draw(frame: &OverlayFrame, scale: f32) -> OverlayBitmap {
    Renderer::new().render(frame, &avatars_for(frame), scale, frame.opaque)
}

fn image(bitmap: &OverlayBitmap) -> RgbaImage {
    RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.pixels.clone())
        .expect("width x height RGBA pixels")
}

fn golden(name: &str, frame: &OverlayFrame) {
    golden_at(name, frame, 1.0);
}

fn golden_at(name: &str, frame: &OverlayFrame, scale: f32) {
    let bitmap = draw(frame, scale);
    assert_matches_golden(&format!("overlay/{name}"), &image(&bitmap), EXACT);
}

fn alpha(bitmap: &OverlayBitmap, x: u32, y: u32) -> u8 {
    image(bitmap).get_pixel(x, y).0[3]
}

/// Six users of a call, as the panel lists them.
fn crowd() -> Vec<OverlayRow> {
    [
        "Ada Lovelace",
        "Grace",
        "charles",
        "Edsger",
        "Barbara Liskov",
        "Ken",
        "Margaret",
        "Alan",
        "Hedy",
        "Linus",
    ]
    .iter()
    .zip(1..)
    .map(|(name, id)| row(id, name))
    .collect()
}

// --- Goldens (spec §13 "UI") ---------------------------------------------------------------

#[test]
fn one_row_matches_golden() {
    golden("one_row", &frame(vec![row(1, "Ada Lovelace")]));
}

#[test]
fn speaking_matches_golden() {
    let mut ada = row(1, "Ada Lovelace");
    ada.speaking = true;
    golden("speaking", &frame(vec![ada, row(2, "Grace")]));
}

#[test]
fn muted_matches_golden() {
    let mut ada = row(1, "Ada Lovelace");
    ada.mute = MuteMark::Muted;
    golden("mark_muted", &frame(vec![ada]));
}

#[test]
fn server_muted_matches_golden() {
    let mut ada = row(1, "Ada Lovelace");
    ada.mute = MuteMark::ServerMuted;
    golden("mark_server_muted", &frame(vec![ada]));
}

#[test]
fn deafened_matches_golden() {
    let mut ada = row(1, "Ada Lovelace");
    ada.deaf = DeafMark::Deafened;
    golden("mark_deafened", &frame(vec![ada]));
}

#[test]
fn server_deafened_matches_golden() {
    let mut ada = row(1, "Ada Lovelace");
    ada.deaf = DeafMark::ServerDeafened;
    golden("mark_server_deafened", &frame(vec![ada]));
}

#[test]
fn live_matches_golden() {
    let mut ada = row(1, "Ada Lovelace");
    ada.live = true;
    ada.mute = MuteMark::Muted;
    golden("mark_live", &frame(vec![ada]));
}

#[test]
fn camera_matches_golden() {
    let mut ada = row(1, "Ada Lovelace");
    ada.camera = true;
    golden("mark_camera", &frame(vec![ada]));
}

#[test]
fn long_name_ellipsis_matches_golden() {
    let mut long = row(1, "Bartholomew Featherstonehaugh-Winterbottom the Third");
    long.mute = MuteMark::Muted;
    long.live = true;
    golden("long_name_ellipsis", &frame(vec![long, row(2, "Grace")]));
}

#[test]
fn rtl_name_matches_golden() {
    // A right-to-left override of Latin letters: drawn right to left with the bundled font.
    golden(
        "rtl_name",
        &frame(vec![row(1, "\u{202E}Ada Lovelace"), row(2, "Grace")]),
    );
}

#[test]
fn ten_rows_plus_three_matches_golden() {
    let mut rows = crowd();
    rows[2].speaking = true;
    rows[4].mute = MuteMark::Muted;
    rows[6].deaf = DeafMark::Deafened;
    rows[7].live = true;
    let mut panel = frame(rows);
    panel.more = 3;
    golden("ten_rows_plus_three", &panel);
}

#[test]
fn notes_match_golden() {
    let mut panel = frame(vec![row(1, "Ada Lovelace"), row(2, "Grace")]);
    panel.notes = vec![
        OverlayNote {
            user_id: "3".into(),
            name: "Linus".into(),
            avatar: AvatarRef::Url(avatar_url(3)),
            kind: NoteKind::Joined,
        },
        OverlayNote {
            user_id: "4".into(),
            name: "Hedy".into(),
            avatar: AvatarRef::Default(default_avatar_index(Snowflake(4))),
            kind: NoteKind::Left,
        },
    ];
    golden("notes", &panel);
}

#[test]
fn banner_matches_golden() {
    let mut panel = frame(vec![row(1, "Ada Lovelace"), row(2, "Grace")]);
    panel.banner = Some(Banner::Reconnecting);
    golden("banner", &panel);
}

fn sized(size: OverlaySize) -> OverlayFrame {
    let mut ada = row(1, "Ada Lovelace");
    ada.speaking = true;
    let mut grace = row(2, "Grace");
    grace.mute = MuteMark::Muted;
    let mut panel = frame(vec![ada, grace]);
    panel.size = size;
    panel
}

#[test]
fn size_small_matches_golden() {
    golden("size_small", &sized(OverlaySize::Small));
}

#[test]
fn size_medium_matches_golden() {
    golden("size_medium", &sized(OverlaySize::Medium));
}

#[test]
fn size_large_matches_golden() {
    golden("size_large", &sized(OverlaySize::Large));
}

#[test]
fn opacity_30_matches_golden() {
    let mut panel = sized(OverlaySize::Medium);
    panel.opacity = 30;
    golden("opacity_30", &panel);
}

#[test]
fn opacity_100_matches_golden() {
    let mut panel = sized(OverlaySize::Medium);
    panel.opacity = 100;
    golden("opacity_100", &panel);
}

#[test]
fn opaque_matches_golden() {
    let mut panel = sized(OverlaySize::Medium);
    panel.opaque = true;
    golden("opaque", &panel);
}

#[test]
fn scale_two_matches_golden() {
    golden_at("scale_two", &sized(OverlaySize::Medium), 2.0);
}

#[test]
fn right_corner_aligns_the_pills_right() {
    let mut panel = frame(vec![row(1, "Ada Lovelace"), row(2, "Al")]);
    panel.corner = OverlayCorner::TopRight;
    let bitmap = draw(&panel, 1.0);
    // The short second pill hugs the right edge; its left part is empty.
    let second_row_y = 32 + 4 + 16;
    assert!(alpha(&bitmap, bitmap.width - 3, second_row_y) > 0);
    assert_eq!(alpha(&bitmap, 2, second_row_y), 0);
    golden("corner_right", &panel);
}

// --- Bitmap properties -----------------------------------------------------------------------

#[test]
fn outside_the_pills_alpha_is_zero() {
    let short = draw(&frame(vec![row(1, "Al")]), 1.0);
    let bitmap = draw(&frame(vec![row(1, "Al"), row(2, "Ada Lovelace")]), 1.0);
    assert!(bitmap.width > short.width, "the long row is wider");
    // The rounded corners of the first pill.
    assert_eq!(alpha(&bitmap, 0, 0), 0);
    assert_eq!(alpha(&bitmap, short.width - 1, 0), 0);
    // Right of the short pill, along its middle.
    for x in short.width + 1..bitmap.width {
        assert_eq!(alpha(&bitmap, x, 16), 0, "x = {x}");
    }
    // The 4 px between the rows.
    for y in 32..36 {
        for x in 0..bitmap.width {
            assert_eq!(alpha(&bitmap, x, y), 0, "({x}, {y})");
        }
    }
    // Inside a pill: drawn, and not opaque at 85 %.
    let inside = alpha(&bitmap, 3, 16);
    assert!(inside > 0 && inside < 255, "{inside}");
}

#[test]
fn pixels_are_premultiplied() {
    let bitmap = draw(&frame(vec![row(1, "Ada Lovelace")]), 1.0);
    for pixel in image(&bitmap).pixels() {
        let [r, g, b, a] = pixel.0;
        assert!(r <= a && g <= a && b <= a, "{pixel:?}");
    }
}

#[test]
fn bitmap_is_as_small_as_its_content() {
    let bitmap = draw(&frame(vec![row(1, "Ada Lovelace")]), 1.0);
    // One row: the 24 px avatar with 4 px above and below.
    assert_eq!(bitmap.height, 32);
    assert!(bitmap.width < 200, "{}", bitmap.width);
    let img = image(&bitmap);
    let column_drawn = |x: u32| (0..bitmap.height).any(|y| img.get_pixel(x, y).0[3] > 0);
    let row_drawn = |y: u32| (0..bitmap.width).any(|x| img.get_pixel(x, y).0[3] > 0);
    assert!(column_drawn(0) && column_drawn(bitmap.width - 1));
    assert!(row_drawn(0) && row_drawn(bitmap.height - 1));
    assert_eq!(
        bitmap.pixels.len(),
        (bitmap.width * bitmap.height * 4) as usize
    );
    assert!((bitmap.scale - 1.0).abs() < f32::EPSILON);

    let ten = draw(&frame(crowd()), 1.0);
    assert_eq!(ten.height, 10 * 32 + 9 * 4);
}

#[test]
fn width_is_capped() {
    let long = row(1, &"Featherstonehaugh ".repeat(12));
    let medium = draw(&frame(vec![long.clone()]), 1.0);
    assert!(
        medium.width <= 240 && medium.width >= 230,
        "{}",
        medium.width
    );
    assert!((PANEL_MAX_WIDTH - 240.0).abs() < f32::EPSILON);

    let mut large = frame(vec![long.clone()]);
    large.size = OverlaySize::Large;
    let large = draw(&large, 1.0);
    assert!(large.width <= 300 && large.width >= 285, "{}", large.width);

    let doubled = draw(&frame(vec![long]), 2.0);
    assert!(doubled.width <= 480, "{}", doubled.width);
    assert!((doubled.scale - 2.0).abs() < f32::EPSILON);
}

#[test]
fn scale_and_size_scale_the_bitmap() {
    let one = draw(&sized(OverlaySize::Medium), 1.0);
    let two = draw(&sized(OverlaySize::Medium), 2.0);
    assert_eq!((two.width, two.height), (one.width * 2, one.height * 2));
    let small = draw(&sized(OverlaySize::Small), 1.0);
    assert!(small.height < one.height && small.width < one.width);
    // A scale that is not a positive number draws at 1.
    let odd = draw(&sized(OverlaySize::Medium), f32::NAN);
    assert_eq!((odd.width, odd.height), (one.width, one.height));
    let zero = draw(&sized(OverlaySize::Medium), 0.0);
    assert_eq!((zero.width, zero.height), (one.width, one.height));
}

#[test]
fn missing_avatar_draws_the_default() {
    let mut loaded = Renderer::new();
    let with_url = frame(vec![row(7, "Ada Lovelace")]);
    let unloaded = loaded.render(&with_url, &Avatars::new(), 1.0, false);
    let mut by_index = with_url.clone();
    by_index.rows[0].avatar = AvatarRef::Default(default_avatar_index(Snowflake(7)));
    let default = loaded.render(&by_index, &Avatars::new(), 1.0, false);
    assert_eq!(unloaded, default);
    // Once it has arrived, it is drawn instead.
    let arrived = loaded.render(&with_url, &avatars_for(&with_url), 1.0, false);
    assert_ne!(arrived, default);
}

#[test]
fn equal_frames_give_equal_bitmaps() {
    let panel = frame(crowd());
    let avatars = avatars_for(&panel);
    let mut renderer = Renderer::new();
    let first = renderer.render(&panel, &avatars, 1.0, false);
    let second = renderer.render(&panel, &avatars, 1.0, false);
    assert_eq!(first, second);
    let other = Renderer::new().render(&panel, &avatars, 1.0, false);
    assert_eq!(first, other);
}

#[test]
fn an_empty_frame_is_one_transparent_pixel() {
    let bitmap = draw(&frame(Vec::new()), 1.0);
    assert_eq!((bitmap.width, bitmap.height), (1, 1));
    assert_eq!(bitmap.pixels, [0, 0, 0, 0]);
}

#[test]
fn real_right_to_left_and_emoji_names_render() {
    // Drawn with whatever fonts the machine has: only the size is checked.
    let panel = frame(vec![row(1, "نور الهدى"), row(2, "Pixel 🎮"), row(3, "עדה")]);
    let bitmap = draw(&panel, 1.0);
    assert_eq!(bitmap.height, 3 * 32 + 2 * 4);
    assert!(bitmap.width <= 240);
    assert_eq!(alpha(&bitmap, 0, 0), 0);
}

/// A panel of two rows and a note with `name`, `reversed` and `name` again.
fn separated(name: &str, reversed: &str) -> OverlayFrame {
    let mut panel = frame(vec![row(1, name), row(2, reversed)]);
    panel.notes.push(OverlayNote {
        user_id: "3".into(),
        name: name.to_owned(),
        avatar: AvatarRef::Default(0),
        kind: NoteKind::Joined,
    });
    panel
}

/// #1363: a name with a paragraph separator between a left-to-right and a right-to-left part
/// (U+2029, or U+001C to U+001E and U+0085: bidi class B; the server's nickname check lets
/// them through) is two bidi paragraphs of opposite directions on one line, and cosmic-text
/// 0.15 asserts that they agree (`shape.rs:960`). The panic poisoned iced's font system lock,
/// after which every text the process drew panicked (the overlay's proptest then failed every
/// case it tried). Such a name is drawn on one line as if the separator were a space, and the
/// renderer keeps drawing afterwards.
#[test]
fn a_paragraph_separator_in_a_name_does_not_break_the_renderer() {
    let mut renderer = Renderer::new();
    let spaced = separated("Ada עדה", "עדה Ada");
    let expected = renderer.render(&spaced, &avatars_for(&spaced), 1.0, false);
    for separator in ['\u{2029}', '\u{1C}', '\u{1D}', '\u{1E}', '\u{85}'] {
        let panel = separated(&format!("Ada{separator}עדה"), &format!("עדה{separator}Ada"));
        let bitmap = renderer.render(&panel, &avatars_for(&panel), 1.0, false);
        assert_eq!(
            (bitmap.width, bitmap.height),
            (expected.width, expected.height),
            "U+{:04X}",
            u32::from(separator)
        );
        assert_eq!(
            bitmap.pixels,
            expected.pixels,
            "U+{:04X}",
            u32::from(separator)
        );
    }
    // The lock is not poisoned: the same renderer draws an ordinary frame afterwards.
    let after = renderer.render(&frame(vec![row(1, "Ada")]), &Avatars::new(), 1.0, false);
    assert_eq!(after.height, 32);
}

/// The "minimal failing input" run 546 printed for `any_frame_renders` (#1363) is not what
/// failed: it is where shrinking stopped, every case failing on the poisoned lock after the
/// first. Drawn on its own, that name is fine.
#[test]
fn the_name_run_546_printed_renders() {
    let mut panel = frame(Vec::new());
    panel.notes.push(OverlayNote {
        user_id: "0".into(),
        name: "?]Ⱥ𑴈𓂝Ã𖭂`𑊈I.e`ㄖj".into(),
        avatar: AvatarRef::Default(0),
        kind: NoteKind::Left,
    });
    panel.corner = OverlayCorner::BottomRight;
    panel.size = OverlaySize::Large;
    panel.opacity = 171;
    panel.opaque = true;
    let bitmap = draw(&panel, 1.538_789);
    assert!(bitmap.width >= 1 && bitmap.height >= 1);
}

// --- Avatars and URLs ----------------------------------------------------------------------

#[test]
fn urls_are_the_rows_and_notes_pictures_once_each() {
    let mut panel = frame(vec![row(1, "Ada"), row(2, "Grace"), row(1, "Ada again")]);
    panel.rows.push(OverlayRow {
        avatar: AvatarRef::Default(3),
        ..row(4, "Default")
    });
    panel.rows.push(OverlayRow {
        avatar: AvatarRef::Url("not a url".into()),
        ..row(5, "Broken")
    });
    panel.notes.push(OverlayNote {
        user_id: "6".into(),
        name: "Linus".into(),
        avatar: AvatarRef::Url(avatar_url(6)),
        kind: NoteKind::Joined,
    });
    let urls: Vec<String> = overlay::urls(&panel)
        .into_iter()
        .map(|url| url.to_string())
        .collect();
    assert_eq!(urls, [avatar_url(1), avatar_url(2), avatar_url(6)]);
}

#[test]
fn avatars_keep_at_most_32() {
    assert_eq!(MAX_AVATARS, 32);
    let mut avatars = Avatars::new();
    let urls: Vec<url::Url> = (0..40)
        .map(|id| url::Url::parse(&avatar_url(id)).expect("a URL"))
        .collect();
    for (id, url) in (0..).zip(&urls) {
        avatars.insert_rgba(url, picture(id));
    }
    assert_eq!(avatars.len(), MAX_AVATARS);
    // The oldest went first.
    assert!(!avatars.contains(&urls[0]));
    assert!(!avatars.contains(&urls[7]));
    assert!(avatars.contains(&urls[8]));
    assert!(avatars.contains(&urls[39]));
}

#[test]
fn avatars_take_a_loaded_image() {
    let url = url::Url::parse(&avatar_url(1)).expect("a URL");
    let mut avatars = Avatars::new();
    assert!(avatars.insert(&url, &flaxative_ui::images::LoadedImage::Still(picture(1))));
    assert!(avatars.contains(&url));
    let svg = url::Url::parse(&avatar_url(2)).expect("a URL");
    assert!(!avatars.insert(
        &svg,
        &flaxative_ui::images::LoadedImage::Svg(std::sync::Arc::from(&b"<svg/>"[..]))
    ));
    assert!(!avatars.contains(&svg));
}

// --- Any frame -----------------------------------------------------------------------------

fn any_row() -> impl Strategy<Value = OverlayRow> {
    (
        any::<u64>(),
        "\\PC{0,48}",
        any::<bool>(),
        0u8..3,
        0u8..3,
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(id, name, url, mute, deaf, speaking, live, camera, is_self)| OverlayRow {
                user_id: id.to_string(),
                name,
                avatar: if url {
                    AvatarRef::Url(avatar_url(id % 50))
                } else {
                    AvatarRef::Default(u8::try_from(id % 256).unwrap_or(0))
                },
                speaking,
                mute: [MuteMark::Unmuted, MuteMark::Muted, MuteMark::ServerMuted]
                    [usize::from(mute)],
                deaf: [
                    DeafMark::Hearing,
                    DeafMark::Deafened,
                    DeafMark::ServerDeafened,
                ][usize::from(deaf)],
                live,
                camera,
                is_self,
            },
        )
}

fn any_frame() -> impl Strategy<Value = OverlayFrame> {
    (
        prop::collection::vec(any_row(), 0..=10),
        any::<u16>(),
        prop::collection::vec(("\\PC{0,40}", any::<bool>()), 0..=3),
        any::<bool>(),
        0u8..3,
        any::<u8>(),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(rows, more, notes, banner, size, opacity, opaque, right)| OverlayFrame {
                rows,
                more,
                notes: notes
                    .into_iter()
                    .enumerate()
                    .map(|(index, (name, joined))| OverlayNote {
                        user_id: index.to_string(),
                        name,
                        avatar: AvatarRef::Default(u8::try_from(index).unwrap_or(0)),
                        kind: if joined {
                            NoteKind::Joined
                        } else {
                            NoteKind::Left
                        },
                    })
                    .collect(),
                banner: banner.then_some(Banner::Reconnecting),
                corner: if right {
                    OverlayCorner::BottomRight
                } else {
                    OverlayCorner::BottomLeft
                },
                size: [OverlaySize::Small, OverlaySize::Medium, OverlaySize::Large]
                    [usize::from(size)],
                opacity,
                opaque,
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 12, ..ProptestConfig::default() })]

    #[test]
    fn any_frame_renders(panel in any_frame(), scale in 0.5f32..3.0) {
        let mut renderer = Renderer::new();
        let bitmap = renderer.render(&panel, &avatars_for(&panel), scale, panel.opaque);
        prop_assert_eq!(bitmap.pixels.len(), (bitmap.width * bitmap.height * 4) as usize);
        let cap = (PANEL_MAX_WIDTH * panel.size.scale() * scale).ceil() + 1.0;
        #[expect(clippy::cast_precision_loss, reason = "bitmap sizes are small")]
        let width = bitmap.width as f32;
        prop_assert!(width <= cap, "{} > {}", width, cap);
        prop_assert!(bitmap.width >= 1 && bitmap.height >= 1);
    }
}
