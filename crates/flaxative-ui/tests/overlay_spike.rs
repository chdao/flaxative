//! Spike of Overlay 1 (#1019; `docs/superpowers/research/2026-11-20-overlay-spikes.md` §1):
//! can the in-game overlay's rows be drawn by iced's software renderer without a window, into
//! a bitmap with a transparent background, on a thread of its own while the client's wgpu
//! renderer exists, cheaply enough?
//!
//! The alpha, thread and scale checks are ordinary tests (software renderer: no window, no
//! GPU). The measurements are `#[ignore]`d and print their numbers; run them in a release
//! build with
//! `cargo test --release -p flaxative-ui --test overlay_spike spike -- --ignored --nocapture`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use ::image::RgbaImage;
use flaxative_ui::testing::Offscreen;
use flaxative_ui::theme::DARK;
use flaxative_ui::theme::fonts::FONT_SANS_MEDIUM;
use flaxative_ui::widgets::avatar::{self, Source};
use flaxative_ui::widgets::speaking_ring::speaking_ring;
use flaxative_ui::widgets::voice_state_icons::{self, VoiceStateIcons};
use flaxative_ui::{Element, UiMessage};
use iced::widget::{Column, column, container, image, row, text};
use iced::{Alignment, Color, border};

/// The sidebar voice row's avatar edge (`voice_participants.rs`, `AVATAR_SIZE`).
const AVATAR: f32 = 24.0;
/// The sidebar voice row's name size and line height.
const NAME_SIZE: f32 = 14.0;
const NAME_LINE_HEIGHT: f32 = 20.0;
/// Rows are 4 px apart (spec §8.1).
const ROW_SPACING: f32 = 4.0;
/// The panel is at most 240 px wide at medium (spec §8.1).
const PANEL_WIDTH: u32 = 240;
/// Ten rows of 32 px (24 px avatar, 4 px padding above and below) with 4 px between them.
const PANEL_HEIGHT: u32 = 10 * 32 + 9 * 4;

/// A pill of `width` x `height` logical pixels at (`x`, `y`) inside a transparent frame:
/// `color` with corners of `radius`, nothing else.
fn pill<'a>(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    color: Color,
) -> Element<'a, UiMessage> {
    container(
        container(text(""))
            .width(width)
            .height(height)
            .style(move |_| container::Style {
                background: Some(color.into()),
                border: border::rounded(radius),
                ..container::Style::default()
            }),
    )
    .padding(iced::Padding {
        top: y,
        left: x,
        right: 0.0,
        bottom: 0.0,
    })
    .into()
}

/// A made-up avatar picture: a 64 px square in two colours, as a decoded image would be.
fn avatar_picture(seed: u8) -> image::Handle {
    let edge = 64;
    let mut pixels = Vec::with_capacity(edge * edge * 4);
    for y in 0..edge {
        for x in 0..edge {
            let on = (x / 16 + y / 16) % 2 == 0;
            pixels.extend(if on {
                [seed, 90, 200, 255]
            } else {
                [230, seed, 60, 255]
            });
        }
    }
    image::Handle::from_rgba(64, 64, pixels)
}

/// One overlay row as spec §8.1 draws it: the sidebar voice row's avatar with the speaking
/// ring, the name, two marks, on a rounded pill of the tooltip surface at `opacity`.
fn sample_row<'a>(index: u8, picture: image::Handle, opacity: f32) -> Element<'a, UiMessage> {
    let speaking = index.is_multiple_of(3);
    let face = speaking_ring(
        avatar::view(Source::Image(picture), AVATAR, None),
        AVATAR,
        speaking,
    );
    let name = text(format!("Test user {index}"))
        .size(NAME_SIZE)
        .line_height(iced::Pixels(NAME_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .wrapping(text::Wrapping::None);
    let marks = voice_state_icons::view(
        VoiceStateIcons {
            self_mute: true,
            camera: true,
            ..VoiceStateIcons::default()
        },
        false,
    );
    let surface = DARK.colors.background_tertiary.scale_alpha(opacity);
    container(
        row![face, name, marks]
            .spacing(6)
            .align_y(Alignment::Center),
    )
    .padding([4, 8])
    .style(move |_| container::Style {
        background: Some(surface.into()),
        border: border::rounded(16),
        ..container::Style::default()
    })
    .into()
}

/// The ten-row sample of the decision rule (c).
fn sample_panel<'a>(pictures: &[image::Handle]) -> Element<'a, UiMessage> {
    pictures
        .iter()
        .enumerate()
        .fold(
            Column::new().spacing(ROW_SPACING),
            |panel, (index, picture)| {
                #[expect(clippy::cast_possible_truncation, reason = "ten rows")]
                panel.push(sample_row(index as u8, picture.clone(), 0.8))
            },
        )
        .into()
}

fn pictures() -> Vec<image::Handle> {
    (0..10).map(|seed| avatar_picture(seed * 20)).collect()
}

fn alpha(image: &RgbaImage, x: u32, y: u32) -> u8 {
    image.get_pixel(x, y).0[3]
}

#[test]
fn transparent_background_has_zero_alpha() {
    let white = Color::WHITE;
    let image = Offscreen::tiny_skia().render_scaled(
        pill(20.0, 10.0, 60.0, 20.0, 4.0, white),
        (100, 40),
        1.0,
        Color::TRANSPARENT,
    );
    assert_eq!(image.dimensions(), (100, 40));
    for (x, y, pixel) in image.enumerate_pixels() {
        let inside = (20..80).contains(&x) && (10..30).contains(&y);
        if !inside {
            assert_eq!(pixel.0, [0, 0, 0, 0], "({x}, {y}) is outside the pill");
        }
    }
    assert_eq!(image.get_pixel(50, 20).0, [255, 255, 255, 255]);
}

#[test]
fn rounded_corner_has_partial_alpha() {
    let image = Offscreen::tiny_skia().render_scaled(
        pill(10.0, 10.0, 80.0, 40.0, 12.0, Color::WHITE),
        (100, 60),
        1.0,
        Color::TRANSPARENT,
    );
    // The bounding box's corner is outside the rounded corner; its middle is inside.
    assert_eq!(alpha(&image, 10, 10), 0);
    assert_eq!(alpha(&image, 50, 30), 255);
    let partial: Vec<_> = (10..22)
        .flat_map(|y| (10..22).map(move |x| (x, y)))
        .filter(|&(x, y)| (1..255).contains(&alpha(&image, x, y)))
        .collect();
    assert!(
        partial.len() >= 4,
        "the arc is anti-aliased: {} pixels of partial alpha",
        partial.len()
    );
    // White at partial coverage: premultiplied, the colour is no brighter than the alpha.
    for (x, y) in partial {
        let [r, g, b, a] = image.get_pixel(x, y).0;
        assert!(
            r <= a && g <= a && b <= a,
            "({x}, {y}) is {:?}",
            [r, g, b, a]
        );
    }
}

#[test]
fn output_is_premultiplied_rgba() {
    // Half-transparent pure red: straight alpha would read [255, 0, 0, 128].
    let image = Offscreen::tiny_skia().render_scaled(
        pill(
            0.0,
            0.0,
            40.0,
            20.0,
            0.0,
            Color::from_rgba(1.0, 0.0, 0.0, 0.5),
        ),
        (40, 20),
        1.0,
        Color::TRANSPARENT,
    );
    let [r, g, b, a] = image.get_pixel(20, 10).0;
    assert!((127..=129).contains(&a), "alpha {a}");
    assert_eq!(r, a, "red is premultiplied by the alpha");
    assert_eq!((g, b), (0, 0), "byte order is R, G, B, A");
}

#[test]
fn the_clear_colour_fills_the_background() {
    let image = Offscreen::tiny_skia().render_scaled(
        pill(10.0, 10.0, 10.0, 10.0, 0.0, Color::WHITE),
        (40, 40),
        1.0,
        Color::from_rgb8(0x10, 0x20, 0x30),
    );
    assert_eq!(image.get_pixel(0, 0).0, [0x10, 0x20, 0x30, 255]);
    assert_eq!(image.get_pixel(15, 15).0, [255, 255, 255, 255]);
}

#[test]
fn renders_on_a_second_thread_beside_wgpu() {
    let pictures = pictures();
    let size = (PANEL_WIDTH, PANEL_HEIGHT);
    let reference = Offscreen::tiny_skia().render_scaled(
        sample_panel(&pictures),
        size,
        1.0,
        Color::TRANSPARENT,
    );

    // The client's renderer, on this (the "UI") thread, when this machine has an adapter.
    let mut gpu = Offscreen::try_wgpu();
    if gpu.is_none() {
        eprintln!("no wgpu adapter: the wgpu half is skipped, the thread half still runs");
    }
    let gpu_frame = gpu
        .as_mut()
        .map(|gpu| gpu.render_scaled(sample_panel(&pictures), size, 1.0, Color::TRANSPARENT));

    let start = Arc::new(Barrier::new(2));
    let overlay = {
        let start = Arc::clone(&start);
        let pictures = pictures.clone();
        thread::Builder::new()
            .name("overlay".to_owned())
            .spawn(move || {
                let mut renderer = Offscreen::tiny_skia();
                start.wait();
                (0..10)
                    .map(|_| {
                        renderer.render_scaled(
                            sample_panel(&pictures),
                            size,
                            1.0,
                            Color::TRANSPARENT,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .expect("spawn the overlay thread")
    };
    start.wait();
    // Both renderers shape text through iced's one font system at the same time.
    if let Some(gpu) = gpu.as_mut() {
        for _ in 0..10 {
            let frame = gpu.render_scaled(sample_panel(&pictures), size, 1.0, Color::TRANSPARENT);
            assert_eq!(Some(&frame), gpu_frame.as_ref(), "wgpu frames are stable");
        }
    }
    let frames = overlay.join().expect("the overlay thread does not panic");
    for frame in frames {
        assert!(
            frame == reference,
            "a frame drawn on the overlay thread equals the one drawn on the test thread"
        );
    }
    assert_eq!(alpha(&reference, PANEL_WIDTH - 1, PANEL_HEIGHT - 1), 0);
}

#[test]
fn scale_two_doubles_the_bitmap() {
    let draw = |scale: f32| {
        Offscreen::tiny_skia().render_scaled(
            pill(8.0, 8.0, 40.0, 20.0, 0.0, Color::WHITE),
            (80, 40),
            scale,
            Color::TRANSPARENT,
        )
    };
    let opaque = |image: &RgbaImage| image.pixels().filter(|pixel| pixel.0[3] == 255).count();

    let one = draw(1.0);
    let two = draw(2.0);
    let one_and_a_quarter = draw(1.25);
    assert_eq!(one.dimensions(), (80, 40));
    assert_eq!(two.dimensions(), (160, 80));
    assert_eq!(one_and_a_quarter.dimensions(), (100, 50));
    // The pill covers 40 x 20 logical pixels at every scale.
    assert_eq!(opaque(&one), 40 * 20);
    assert_eq!(opaque(&two), 80 * 40);
    assert_eq!(opaque(&one_and_a_quarter), 50 * 25);
    assert_eq!(alpha(&two, 15, 15), 0);
    assert_eq!(alpha(&two, 16, 16), 255);
}

#[test]
fn a_fractional_logical_size_rounds_the_bitmap_up() {
    let image = Offscreen::tiny_skia().render_scaled(
        pill(0.0, 0.0, 5.0, 5.0, 0.0, Color::WHITE),
        (33, 7),
        1.5,
        Color::TRANSPARENT,
    );
    assert_eq!(image.dimensions(), (50, 11));
    let image = Offscreen::tiny_skia().render_scaled(
        pill(0.0, 0.0, 5.0, 5.0, 0.0, Color::WHITE),
        (100, 10),
        1.1,
        Color::TRANSPARENT,
    );
    assert_eq!(image.dimensions(), (110, 11), "1.1 is not exact in f32");
}

/// Median and the slowest of `times`.
fn summary(mut times: Vec<Duration>) -> (Duration, Duration) {
    times.sort();
    (times[times.len() / 2], times[times.len() - 1])
}

/// Times `frames` renders of the ten-row panel at `scale` by one renderer that lives across
/// them (as the overlay thread's will), the first one apart (cold caches).
fn time_panel(scale: f32, frames: usize) -> (Duration, Duration, Duration) {
    let pictures = pictures();
    let mut renderer = Offscreen::tiny_skia();
    let start = Instant::now();
    let first = renderer.render_scaled(
        sample_panel(&pictures),
        (PANEL_WIDTH, PANEL_HEIGHT),
        scale,
        Color::TRANSPARENT,
    );
    let cold = start.elapsed();
    assert_eq!(alpha(&first, 0, first.height() - 1), 0);
    let times = (0..frames)
        .map(|_| {
            let start = Instant::now();
            let _ = renderer.render_scaled(
                sample_panel(&pictures),
                (PANEL_WIDTH, PANEL_HEIGHT),
                scale,
                Color::TRANSPARENT,
            );
            start.elapsed()
        })
        .collect();
    let (median, slowest) = summary(times);
    (cold, median, slowest)
}

/// Decision rule (c): a ten-row frame under 5 ms at scale 1 and under 15 ms at scale 2.
#[test]
#[ignore = "a measurement, not a check; see the spike notes"]
fn spike_ten_rows_render_time() {
    // A fresh avatar picture each frame would also time the upload of the image to the
    // renderer's cache; the overlay keeps its decoded avatars (spec §8.4), so the handles are
    // reused here as they will be.
    for scale in [1.0, 1.25, 2.0] {
        let (cold, median, slowest) = time_panel(scale, 50);
        println!(
            "ten rows at scale {scale}: first frame {cold:?}, then median {median:?}, slowest {slowest:?} (of 50)"
        );
    }
}

/// Decision rule (b): how long one overlay frame holds iced's font system, which the UI
/// thread's renderer needs for every text it lays out or draws. A second thread takes the
/// write lock in a loop while the overlay thread renders; the longest it waited is the
/// longest single hold.
#[test]
#[ignore = "a measurement, not a check; see the spike notes"]
fn spike_font_system_lock_hold() {
    for scale in [1.0, 2.0] {
        let done = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(Barrier::new(2));
        let prober = {
            let done = Arc::clone(&done);
            let ready = Arc::clone(&ready);
            thread::spawn(move || {
                ready.wait();
                let mut waits = Vec::new();
                while !done.load(Ordering::Relaxed) {
                    let start = Instant::now();
                    let guard = iced::advanced::graphics::text::font_system()
                        .write()
                        .expect("the font system");
                    waits.push(start.elapsed());
                    drop(guard);
                    thread::yield_now();
                }
                waits
            })
        };
        let pictures = pictures();
        let mut renderer = Offscreen::tiny_skia();
        // Warm the caches first: the steady state is what a game sees.
        let _ = renderer.render_scaled(
            sample_panel(&pictures),
            (PANEL_WIDTH, PANEL_HEIGHT),
            scale,
            Color::TRANSPARENT,
        );
        ready.wait();
        let start = Instant::now();
        for _ in 0..50 {
            let _ = renderer.render_scaled(
                sample_panel(&pictures),
                (PANEL_WIDTH, PANEL_HEIGHT),
                scale,
                Color::TRANSPARENT,
            );
        }
        let rendering = start.elapsed();
        done.store(true, Ordering::Relaxed);
        let waits = prober.join().expect("the prober does not panic");
        let (median, slowest) = summary(waits.clone());
        println!(
            "scale {scale}: 50 frames in {rendering:?}; the other thread took the font lock {} times, \
             median wait {median:?}, longest wait {slowest:?}",
            waits.len()
        );
    }
}

/// The text-free part of a frame, for comparison: what the pills and pictures cost alone.
#[test]
#[ignore = "a measurement, not a check; see the spike notes"]
fn spike_pills_without_text() {
    let mut renderer = Offscreen::tiny_skia();
    let panel = || -> Element<'_, UiMessage> {
        column((0..10).map(|_| {
            container(text(""))
                .width(PANEL_WIDTH as f32)
                .height(32)
                .style(|_| container::Style {
                    background: Some(DARK.colors.background_tertiary.scale_alpha(0.8).into()),
                    border: border::rounded(16),
                    ..container::Style::default()
                })
                .into()
        }))
        .spacing(ROW_SPACING)
        .into()
    };
    let _ = renderer.render_scaled(
        panel(),
        (PANEL_WIDTH, PANEL_HEIGHT),
        1.0,
        Color::TRANSPARENT,
    );
    let times = (0..50)
        .map(|_| {
            let start = Instant::now();
            let _ = renderer.render_scaled(
                panel(),
                (PANEL_WIDTH, PANEL_HEIGHT),
                1.0,
                Color::TRANSPARENT,
            );
            start.elapsed()
        })
        .collect();
    let (median, slowest) = summary(times);
    println!("ten pills, no text or pictures, scale 1: median {median:?}, slowest {slowest:?}");
}
