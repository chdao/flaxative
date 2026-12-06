//! The video widget (Screen share plan, Task 6; spec §8.2): a `FrameBus` key drawn by a wgpu
//! shader, or through an RGBA image on the software renderer.
//!
//! The tests on the software renderer (tiny-skia) run everywhere but Windows. The ones that
//! need iced's wgpu renderer are `#[ignore]`d like the screenshot tests: `cargo xtask ci` runs
//! them when `FLUXER_SCREENSHOT_TESTS=1` (lavapipe on the Linux runner).

use flaxative_ui::screens::main::call::VOICE_SURFACE_0;
use flaxative_ui::testing::Offscreen;
use flaxative_ui::widgets::video::{self, Fit, placement, upload_count};
use flaxative_video::pattern::{TestPattern, is_mirrored, read_counter};
use flaxative_video::{FrameBus, VideoFrame, VideoKey, convert};
use iced::{Rectangle, Size};
use image::RgbaImage;

fn key(name: &str) -> VideoKey {
    VideoKey::Source {
        id: format!("video-widget-test-{name}"),
    }
}

/// The surface colour as the renderer writes it.
fn surface() -> [u8; 4] {
    let [r, g, b, a] = VOICE_SURFACE_0.into_rgba8();
    [r, g, b, a]
}

fn close(a: [u8; 4], b: [u8; 4], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

fn px(image: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    image.get_pixel(x, y).0
}

/// A frame of three vertical stripes, red, green and blue, each a third of the width.
fn stripes(width: u32, height: u32) -> VideoFrame {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..height {
        for x in 0..width {
            let colour = match x * 3 / width {
                0 => [200, 40, 40, 255],
                1 => [40, 200, 40, 255],
                _ => [40, 40, 200, 255],
            };
            data.extend_from_slice(&colour);
        }
    }
    // As decoded video arrives: I420.
    convert::bgra_to_i420(&VideoFrame::bgra(width, height, 0, swap_rb(data))).expect("a frame")
}

/// RGBA bytes to BGRA bytes.
fn swap_rb(mut data: Vec<u8>) -> Vec<u8> {
    for px in data.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    data
}

/// What the CPU conversion makes of `frame`'s pixel at `(x, y)`: the reference colour.
fn reference(frame: &VideoFrame, x: u32, y: u32) -> [u8; 4] {
    let rgba = convert::i420_to_rgba(frame).expect("a valid frame");
    let flaxative_video::FrameData::Rgba { data, stride } = rgba.data else {
        unreachable!("i420_to_rgba gives RGBA")
    };
    let at = (y * stride + x * 4) as usize;
    [data[at], data[at + 1], data[at + 2], data[at + 3]]
}

fn draw(offscreen: &mut Offscreen, bus: &FrameBus, key: &VideoKey, fit: Fit) -> RgbaImage {
    offscreen.render(video::video(bus, key.clone(), fit), (200, 200))
}

// --- Geometry (no renderer) -------------------------------------------------------------

#[test]
fn placement_contain_letterboxes_and_cover_crops() {
    let bounds = Rectangle::new(iced::Point::new(10.0, 20.0), Size::new(200.0, 200.0));
    // A 2:1 frame in a square: bars above and below.
    let contain = placement((400, 200), bounds, Fit::Contain);
    assert_eq!(
        contain.dest,
        Rectangle::new(iced::Point::new(10.0, 70.0), Size::new(200.0, 100.0))
    );
    assert_eq!(
        contain.uv,
        Rectangle::new(iced::Point::ORIGIN, Size::new(1.0, 1.0))
    );
    // Cover fills the square and shows the middle half of the frame's width.
    let cover = placement((400, 200), bounds, Fit::Cover);
    assert_eq!(cover.dest, bounds);
    assert_eq!(
        cover.uv,
        Rectangle::new(iced::Point::new(0.25, 0.0), Size::new(0.5, 1.0))
    );
    // A tall frame: bars left and right.
    let tall = placement((100, 200), bounds, Fit::Contain);
    assert_eq!(
        tall.dest,
        Rectangle::new(iced::Point::new(60.0, 20.0), Size::new(100.0, 200.0))
    );
}

#[test]
fn placement_of_an_empty_frame_or_bounds_draws_nothing() {
    let bounds = Rectangle::new(iced::Point::ORIGIN, Size::new(200.0, 200.0));
    assert_eq!(placement((0, 10), bounds, Fit::Contain).dest.width, 0.0);
    let empty = Rectangle::new(iced::Point::ORIGIN, Size::new(0.0, 0.0));
    let p = placement((10, 10), empty, Fit::Cover);
    assert_eq!(p.dest.width * p.dest.height, 0.0);
}

// --- Both renderers ---------------------------------------------------------------------

fn missing_key_draws_surface_on(mut offscreen: Offscreen) {
    let bus = FrameBus::new();
    let image = draw(&mut offscreen, &bus, &key("missing"), Fit::Contain);
    for pixel in image.pixels() {
        assert!(
            close(pixel.0, surface(), 1),
            "{:?} is not the surface",
            pixel.0
        );
    }
}

#[test]
fn missing_key_draws_surface() {
    missing_key_draws_surface_on(Offscreen::tiny_skia());
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn missing_key_draws_surface_wgpu() {
    missing_key_draws_surface_on(Offscreen::wgpu());
}

fn malformed_frame_draws_surface_on(mut offscreen: Offscreen) {
    let bus = FrameBus::new();
    let key = key(&format!("malformed-{}", offscreen.backend()));
    // Planes far shorter than 64x64 needs, and an empty frame: server data never panics.
    bus.publish(
        key.clone(),
        VideoFrame::i420(64, 64, 0, vec![0; 10], vec![0; 2], vec![0; 2]),
    );
    let image = draw(&mut offscreen, &bus, &key, Fit::Cover);
    assert!(close(px(&image, 100, 100), surface(), 1));
    bus.publish(
        key.clone(),
        VideoFrame::i420(0, 0, 0, vec![], vec![], vec![]),
    );
    let image = draw(&mut offscreen, &bus, &key, Fit::Cover);
    assert!(close(px(&image, 100, 100), surface(), 1));
}

#[test]
fn malformed_frame_draws_surface() {
    malformed_frame_draws_surface_on(Offscreen::tiny_skia());
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn malformed_frame_draws_surface_wgpu() {
    malformed_frame_draws_surface_on(Offscreen::wgpu());
}

fn contain_letterboxes_and_cover_crops_on(mut offscreen: Offscreen) {
    let bus = FrameBus::new();
    let key = key(&format!("fit-{}", offscreen.backend()));
    // 600x200 in 200x200: contain shows all three stripes in a 200x67 band, cover the
    // middle third of the width, which is the green stripe only.
    let frame = stripes(600, 200);
    let (red, green, blue) = (
        reference(&frame, 45, 100),
        reference(&frame, 300, 100),
        reference(&frame, 555, 100),
    );
    bus.publish(key.clone(), frame);

    let contain = draw(&mut offscreen, &bus, &key, Fit::Contain);
    assert!(close(px(&contain, 100, 10), surface(), 1), "bar above");
    assert!(close(px(&contain, 100, 190), surface(), 1), "bar below");
    assert!(
        close(px(&contain, 15, 100), red, 6),
        "{:?}",
        px(&contain, 15, 100)
    );
    assert!(
        close(px(&contain, 100, 100), green, 6),
        "{:?}",
        px(&contain, 100, 100)
    );
    assert!(
        close(px(&contain, 185, 100), blue, 6),
        "{:?}",
        px(&contain, 185, 100)
    );

    let cover = draw(&mut offscreen, &bus, &key, Fit::Cover);
    for (x, y) in [(2, 2), (100, 10), (197, 100), (100, 197), (2, 197)] {
        assert!(
            close(px(&cover, x, y), green, 6),
            "({x}, {y}): {:?}",
            px(&cover, x, y)
        );
    }
}

#[test]
fn contain_letterboxes_and_cover_crops() {
    contain_letterboxes_and_cover_crops_on(Offscreen::tiny_skia());
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn contain_letterboxes_and_cover_crops_wgpu() {
    contain_letterboxes_and_cover_crops_on(Offscreen::wgpu());
}

fn uploads_only_on_new_generation_on(mut offscreen: Offscreen) {
    let bus = FrameBus::new();
    let key = key(&format!("uploads-{}", offscreen.backend()));
    let pattern = TestPattern::new(320, 180);
    bus.publish(key.clone(), pattern.frame(1));
    assert_eq!(upload_count(&key), 0);

    let _ = draw(&mut offscreen, &bus, &key, Fit::Contain);
    assert_eq!(upload_count(&key), 1, "the first frame is uploaded");
    let _ = draw(&mut offscreen, &bus, &key, Fit::Contain);
    let _ = draw(&mut offscreen, &bus, &key, Fit::Contain);
    assert_eq!(
        upload_count(&key),
        1,
        "the same generation is not uploaded again"
    );

    bus.publish(key.clone(), pattern.frame(2));
    let _ = draw(&mut offscreen, &bus, &key, Fit::Contain);
    assert_eq!(upload_count(&key), 2, "a new generation is uploaded once");
    let _ = draw(&mut offscreen, &bus, &key, Fit::Contain);
    assert_eq!(upload_count(&key), 2);
}

#[test]
fn uploads_only_on_new_generation() {
    uploads_only_on_new_generation_on(Offscreen::tiny_skia());
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn uploads_only_on_new_generation_wgpu() {
    uploads_only_on_new_generation_on(Offscreen::wgpu());
}

// --- wgpu against the fallback ----------------------------------------------------------

/// Mean absolute difference per channel (RGB) between two images of the same size.
fn mean_error(a: &RgbaImage, b: &RgbaImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    let sum: u64 = a
        .pixels()
        .zip(b.pixels())
        .map(|(a, b)| {
            (0..3)
                .map(|c| u64::from(a.0[c].abs_diff(b.0[c])))
                .sum::<u64>()
        })
        .sum();
    sum as f64 / (f64::from(a.width()) * f64::from(a.height()) * 3.0)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn fallback_matches_wgpu_within_tolerance() {
    let bus = FrameBus::new();
    let key = key("fallback-vs-wgpu");
    let frame = TestPattern::new(640, 360).frame(42);
    bus.publish(key.clone(), frame.clone());
    let size = (640, 360);

    let gpu = Offscreen::wgpu().render(video::video(&bus, key.clone(), Fit::Contain), size);
    let cpu = Offscreen::tiny_skia().render(video::video(&bus, key.clone(), Fit::Contain), size);
    let rgba = convert::i420_to_rgba(&frame).expect("a valid frame");
    let flaxative_video::FrameData::Rgba { data, .. } = rgba.data else {
        unreachable!("i420_to_rgba gives RGBA")
    };
    let exact = RgbaImage::from_raw(640, 360, data.to_vec()).expect("640x360 pixels");

    let gpu_error = mean_error(&gpu, &exact);
    let cpu_error = mean_error(&cpu, &exact);
    let between = mean_error(&gpu, &cpu);
    assert!(
        gpu_error < 2.0,
        "the shader is {gpu_error:.2} levels off libyuv on average"
    );
    assert!(
        cpu_error < 2.0,
        "the fallback is {cpu_error:.2} levels off libyuv on average"
    );
    assert!(
        between < 2.0,
        "the two paths are {between:.2} levels apart on average"
    );
    // The counter survives both paths.
    for image in [&gpu, &cpu] {
        let frame = VideoFrame::rgba(640, 360, 0, image.as_raw().clone());
        assert_eq!(flaxative_video::pattern::read_counter(&frame), Some(42));
    }
}

// --- Mirroring (Camera plan, Task 13; spec §10.2) ---------------------------------------

#[test]
fn mirrored_placement_flips_uv_only() {
    let bounds = Rectangle::new(iced::Point::new(10.0, 20.0), Size::new(200.0, 200.0));
    for fit in [Fit::Contain, Fit::Cover] {
        let plain = placement((400, 200), bounds, fit);
        let mirrored = plain.mirrored();
        // Where the frame goes does not move; only which side of it is drawn where.
        assert_eq!(mirrored.dest, plain.dest, "{fit:?}");
        assert_eq!(mirrored.uv.y, plain.uv.y, "{fit:?}");
        assert_eq!(mirrored.uv.height, plain.uv.height, "{fit:?}");
        assert_eq!(mirrored.uv.x, plain.uv.x + plain.uv.width, "{fit:?}");
        assert_eq!(mirrored.uv.width, -plain.uv.width, "{fit:?}");
        // Twice is the original.
        assert_eq!(mirrored.mirrored(), plain, "{fit:?}");
    }
}

/// `image` as a frame `flaxative_video::pattern` can read.
fn as_frame(image: &RgbaImage) -> VideoFrame {
    VideoFrame::rgba(image.width(), image.height(), 0, image.as_raw().clone())
}

/// The camera pattern drawn plainly and mirrored: the mirrored picture is the plain one
/// flipped left to right, its marker on the right; the plain one is untouched.
fn mirror_differs_from_plain_and_matches_flip_on(mut offscreen: Offscreen) {
    let bus = FrameBus::new();
    let key = key(&format!("mirror-{}", offscreen.backend()));
    bus.publish(key.clone(), TestPattern::camera(320, 180).frame(5));
    let size = (320, 180);

    let plain = offscreen.render(video::video(&bus, key.clone(), Fit::Contain), size);
    let mirrored = offscreen.render(
        video::video(&bus, key.clone(), Fit::Contain).mirrored(true),
        size,
    );
    let not_mirrored = offscreen.render(
        video::video(&bus, key.clone(), Fit::Contain).mirrored(false),
        size,
    );

    assert_eq!(is_mirrored(&as_frame(&plain)), Some(false));
    assert_eq!(is_mirrored(&as_frame(&mirrored)), Some(true));
    assert_eq!(read_counter(&as_frame(&plain)), Some(5));
    assert!(
        mean_error(&not_mirrored, &plain) < 0.5,
        "mirrored(false) is plain"
    );
    let flipped = image::imageops::flip_horizontal(&plain);
    let to_flip = mean_error(&mirrored, &flipped);
    let to_plain = mean_error(&mirrored, &plain);
    assert!(to_flip < 2.0, "{to_flip:.2} levels off the flipped picture");
    assert!(
        to_plain > 10.0,
        "only {to_plain:.2} levels off the plain picture"
    );
}

#[test]
fn mirror_golden_differs_from_plain_and_matches_flip() {
    mirror_differs_from_plain_and_matches_flip_on(Offscreen::tiny_skia());
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn mirror_golden_differs_from_plain_and_matches_flip_wgpu() {
    mirror_differs_from_plain_and_matches_flip_on(Offscreen::wgpu());
}

/// Cover crops the middle of the frame; mirrored, the same middle, flipped.
fn mirror_with_cover_on(mut offscreen: Offscreen) {
    let bus = FrameBus::new();
    let key = key(&format!("mirror-cover-{}", offscreen.backend()));
    bus.publish(key.clone(), TestPattern::camera(640, 240).frame(9));
    let size = (320, 180);
    let plain = offscreen.render(video::video(&bus, key.clone(), Fit::Cover), size);
    let mirrored = offscreen.render(
        video::video(&bus, key.clone(), Fit::Cover).mirrored(true),
        size,
    );
    let flipped = image::imageops::flip_horizontal(&plain);
    let error = mean_error(&mirrored, &flipped);
    assert!(error < 2.0, "{error:.2} levels off the flipped picture");
}

#[test]
fn mirror_with_cover_crops_the_same_middle() {
    mirror_with_cover_on(Offscreen::tiny_skia());
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn mirror_with_cover_crops_the_same_middle_wgpu() {
    mirror_with_cover_on(Offscreen::wgpu());
}

// --- Redraw subscription ----------------------------------------------------------------

#[test]
fn watch_reports_a_generation_once() {
    let bus = FrameBus::new();
    let key = key("watch");
    let watch = video::Watch::new(&bus, [key.clone()]);
    assert!(!watch.moved(), "no frame yet");
    bus.publish(key.clone(), TestPattern::new(16, 16).frame(0));
    assert!(watch.moved(), "the first frame");
    assert!(!watch.moved(), "nothing new since");
    bus.publish(key.clone(), TestPattern::new(16, 16).frame(1));
    assert!(watch.moved(), "a new generation");
    bus.remove(&key);
    assert!(
        watch.moved(),
        "the key left the bus: one redraw to show the surface"
    );
    assert!(!watch.moved());
}

// --- Spike measurement (spikes §4) ------------------------------------------------------

/// Frame time of drawing a 1080p I420 frame that is new every frame (so its three planes are
/// uploaded every frame) in a 1280x720 window, against the same frame drawn again (no
/// upload). Prints the numbers; asserts only that a frame takes less than a second, so a
/// slow software adapter does not fail CI.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn upload_1080p_frame_time() {
    use std::time::{Duration, Instant};

    const FRAMES: u32 = 30;
    let bus = FrameBus::new();
    let key = key("frame-time");
    let pattern = TestPattern::new(1920, 1080);
    let frames: Vec<VideoFrame> = (0..FRAMES).map(|n| pattern.frame(n)).collect();
    let mut offscreen = Offscreen::wgpu();
    bus.publish(key.clone(), frames[0].clone());
    let _ = offscreen.render(video::video(&bus, key.clone(), Fit::Contain), (1280, 720));

    let time = |offscreen: &mut Offscreen, new_frames: bool| {
        let start = Instant::now();
        for frame in &frames {
            if new_frames {
                bus.publish(key.clone(), frame.clone());
            }
            let _ = offscreen.render(video::video(&bus, key.clone(), Fit::Contain), (1280, 720));
        }
        start.elapsed() / FRAMES
    };
    let uploads_before = upload_count(&key);
    let with_upload = time(&mut offscreen, true);
    assert_eq!(upload_count(&key) - uploads_before, u64::from(FRAMES));
    let without_upload = time(&mut offscreen, false);
    assert_eq!(upload_count(&key) - uploads_before, u64::from(FRAMES));
    eprintln!(
        "1080p I420 on {}: {with_upload:?} per frame with upload, {without_upload:?} without \
         (offscreen render + readback of 1280x720 included)",
        offscreen.name()
    );
    assert!(with_upload < Duration::from_secs(1));
}
