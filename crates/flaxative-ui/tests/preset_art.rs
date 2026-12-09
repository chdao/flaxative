//! The built-in banners' art (preset banners spec §5.1, §5.2; plan Task 5): every recipe draws
//! the same bytes every time and no number that is not one, and the catalogue keeps its rules:
//! muted, nothing that reads as a flag, the detail on the right, gradients that do not band.
//! The personal recipes (personal presets spec 2026-12-09) keep the same rules, with up to
//! `MAX_PERSONAL_OVERLAYS` overlays.
//! That the catalogue is the server's list is `tests/preset_banners.rs`'s
//! `the_catalogue_is_the_servers_list`.
//!
//! Luma here is Rec. 709's weights on the sRGB-encoded bytes (0 to 1), what the eye reads as
//! brightness.

use flaxative_ui::widgets::preset_banner::catalogue::{
    self, Base, Group, MAX_CORNER, MAX_OVERLAYS, MAX_PERSONAL_OVERLAYS, MAX_SATIN, MotionKind,
    Pattern, Recipe,
};
use flaxative_ui::widgets::preset_banner::paint;

/// The sizes a row's texture takes (`flag_banner::texture_for_row`): a plain row, a tall row,
/// a small one.
const SIZES: [(u32, u32); 3] = [(464, 80), (464, 120), (320, 64)];

/// Every recipe this build draws: the twenty shared ones, then the personal ones.
fn every() -> impl Iterator<Item = &'static Recipe> {
    catalogue::all().iter().chain(catalogue::personal())
}

fn luma(pixel: &[u8; 4]) -> f32 {
    (0.2126 * f32::from(pixel[0]) + 0.7152 * f32::from(pixel[1]) + 0.0722 * f32::from(pixel[2]))
        / 255.0
}

fn drawn(recipe: &Recipe, (width, height): (u32, u32)) -> Vec<u8> {
    paint::render(recipe, width, height).unwrap_or_else(|| panic!("{} drew nothing", recipe.code))
}

fn variance(values: &[f32]) -> f32 {
    let mean = values.iter().sum::<f32>() / values.len() as f32;
    values.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / values.len() as f32
}

/// Every colour a recipe names: its stops and its inks.
fn colours(recipe: &Recipe) -> Vec<u32> {
    recipe
        .base
        .stops()
        .iter()
        .map(|stop| stop.color)
        .chain(recipe.overlays.iter().map(|overlay| overlay.ink))
        .collect()
}

fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

#[test]
fn get_finds_every_code_and_nothing_else() {
    // The list itself is the server's: `tests/preset_banners.rs`,
    // `the_catalogue_is_the_servers_list` (the vendored `codes.json`).
    for code in every().map(|recipe| recipe.code) {
        assert_eq!(catalogue::get(code).map(|recipe| recipe.code), Some(code));
    }
    for other in ["", "Ocean", "ocean ", "zz_future", "rainbow", "CA"] {
        assert!(catalogue::get(other).is_none(), "{other:?}");
    }
}

#[test]
fn the_motion_is_the_specs() {
    let moving: Vec<&str> = catalogue::all()
        .iter()
        .filter(|recipe| recipe.motion != MotionKind::None)
        .map(|recipe| recipe.code)
        .collect();
    assert_eq!(moving.len(), 14, "fourteen move: {moving:?}");
    let twinkle: Vec<&str> = catalogue::all()
        .iter()
        .filter(|recipe| recipe.motion == MotionKind::Twinkle)
        .map(|recipe| recipe.code)
        .collect();
    assert_eq!(twinkle, ["starfield"]);
    // Space City's stars and windows pulse on the hovered row.
    let personal: Vec<(&str, MotionKind)> = catalogue::personal()
        .iter()
        .map(|recipe| (recipe.code, recipe.motion))
        .collect();
    assert_eq!(personal, [("spacecity", MotionKind::Twinkle)]);
}

#[test]
fn the_personal_recipes_are_apart_from_the_twenty() {
    assert_eq!(catalogue::all().len(), 20);
    assert!(
        catalogue::all()
            .iter()
            .all(|recipe| recipe.group != Group::Personal && recipe.max_overlays() == MAX_OVERLAYS)
    );
    assert!(!catalogue::personal().is_empty());
    for recipe in catalogue::personal() {
        assert_eq!(recipe.group, Group::Personal, "{}", recipe.code);
        assert_eq!(recipe.max_overlays(), MAX_PERSONAL_OVERLAYS);
        assert!(
            catalogue::all()
                .iter()
                .all(|shared| shared.code != recipe.code),
            "{} is shared too",
            recipe.code
        );
        assert!(
            catalogue::groups()
                .iter()
                .all(|(_, recipes)| recipes.iter().all(|shared| shared.code != recipe.code)),
            "{} in a shared group",
            recipe.code
        );
    }
}

#[test]
fn every_recipe_keeps_its_limits() {
    for recipe in every() {
        assert!(
            recipe.overlays.len() <= recipe.max_overlays(),
            "{}: too many overlays",
            recipe.code
        );
        let stops = recipe.base.stops();
        assert!(
            (2..=4).contains(&stops.len()),
            "{}: 2 to 4 stops",
            recipe.code
        );
        assert!(
            stops.windows(2).all(|pair| pair[0].at < pair[1].at)
                && stops.first().is_some_and(|stop| stop.at == 0.0)
                && stops.last().is_some_and(|stop| stop.at == 1.0),
            "{}: stops from 0 to 1, rising",
            recipe.code
        );
        assert!(
            (0.0..=MAX_SATIN).contains(&recipe.finish.satin)
                && (0.0..=MAX_CORNER).contains(&recipe.finish.corner),
            "{}: the finish within its caps",
            recipe.code
        );
        for overlay in recipe.overlays {
            assert!(
                (0.0..=1.0).contains(&overlay.alpha),
                "{}: alpha",
                recipe.code
            );
        }
    }
}

#[test]
fn every_recipe_renders_the_same_bytes_twice() {
    for recipe in every() {
        for size in SIZES {
            let first = drawn(recipe, size);
            assert_eq!(first.len(), (size.0 * size.1 * 4) as usize);
            assert!(
                first
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| pixel[3] == u8::MAX),
                "{} at {size:?}: not opaque",
                recipe.code
            );
            assert!(
                first == drawn(recipe, size),
                "{} at {size:?}: two renders differ",
                recipe.code
            );
        }
    }
}

#[test]
fn no_recipe_makes_a_nan() {
    for recipe in every() {
        for (width, height) in SIZES {
            let aspect = width as f32 / height as f32;
            for y in 0..height {
                for x in 0..width {
                    let u = (x as f32 + 0.5) / width as f32;
                    let v = (y as f32 + 0.5) / height as f32;
                    let pixel = paint::shade_px(recipe, u, v, aspect, 1.0 / height as f32);
                    assert!(
                        pixel
                            .iter()
                            .all(|c| c.is_finite() && (0.0..=1.0).contains(c)),
                        "{} at {u}, {v}: {pixel:?}",
                        recipe.code
                    );
                }
            }
        }
        // Outside the row as well (a later motion samples near the edges).
        for (u, v) in [(-0.1, 0.5), (1.1, 0.5), (0.5, -0.1), (0.5, 1.1), (0.0, 0.0)] {
            let pixel = paint::shade(recipe, u, v, 5.8);
            assert!(pixel.iter().all(|c| c.is_finite()), "{}", recipe.code);
        }
    }
}

#[test]
fn a_broken_recipe_draws_nothing() {
    static BROKEN: Recipe = Recipe {
        code: "broken",
        name: "Broken",
        group: Group::Tone,
        base: Base::Linear {
            angle: 0.0,
            stops: &[
                catalogue::Stop {
                    at: 0.0,
                    color: 0x20_2020,
                },
                catalogue::Stop {
                    at: 1.0,
                    color: 0x40_4040,
                },
            ],
        },
        // A glow around no point: every distance to it is not a number.
        overlays: &[catalogue::Overlay {
            pattern: Pattern::Glow {
                centre: (f32::NAN, 0.5),
                radius: 0.5,
            },
            ink: 0xff_ffff,
            alpha: 0.5,
        }],
        finish: catalogue::Finish {
            satin: 0.0,
            corner: 0.0,
        },
        motion: MotionKind::None,
    };
    assert_eq!(paint::render(&BROKEN, 64, 16), None);
}

#[test]
fn mean_luma_is_in_range() {
    for recipe in every() {
        let pixels = drawn(recipe, (464, 80));
        let lumas: Vec<f32> = pixels.as_chunks::<4>().0.iter().map(luma).collect();
        let mean = lumas.iter().sum::<f32>() / lumas.len() as f32;
        let most = if recipe.code == "pearl" { 0.80 } else { 0.60 };
        assert!(
            (0.10..=most).contains(&mean),
            "{}: mean luma {mean:.3}",
            recipe.code
        );
    }
}

#[test]
fn no_stop_is_too_saturated() {
    for recipe in every() {
        for colour in colours(recipe) {
            let chroma = paint::chroma(colour);
            assert!(
                chroma <= 0.19,
                "{}: #{colour:06x} has an OKLCH chroma of {chroma:.3}",
                recipe.code
            );
        }
    }
}

#[test]
fn nothing_reads_as_a_flag() {
    for recipe in every() {
        // Stripes in one hue family: their ink and every colour of the base under them.
        for overlay in recipe.overlays {
            if let Pattern::Stripes { .. } = overlay.pattern {
                for stop in recipe.base.stops() {
                    let distance = hue_distance(paint::hue(overlay.ink), paint::hue(stop.color));
                    assert!(
                        distance <= 30.0,
                        "{}: stripes {distance:.0} degrees apart",
                        recipe.code
                    );
                }
            }
        }
        // No hard stops: no two stops closer than 2 % of the axis.
        for pair in recipe.base.stops().windows(2) {
            assert!(
                pair[1].at - pair[0].at >= 0.02,
                "{}: a hard stop at {}",
                recipe.code,
                pair[1].at
            );
        }
    }
}

#[test]
fn the_left_third_is_quiet() {
    let (width, height) = (464_usize, 80_usize);
    let split = width * 3 / 10;
    for recipe in every().filter(|recipe| !recipe.overlays.is_empty()) {
        let pixels = drawn(recipe, (width as u32, height as u32));
        let (mut left, mut right) = (Vec::new(), Vec::new());
        for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            if i % width < split {
                left.push(luma(pixel));
            } else {
                right.push(luma(pixel));
            }
        }
        let (left, right) = (variance(&left), variance(&right));
        assert!(
            left <= right / 4.0,
            "{}: the left's luma variance {left:.5} against the right's {right:.5}",
            recipe.code
        );
    }
}

/// Along the middle of each gradient at 464 px, no channel holds one byte for more than 12 px
/// where it changes: in a run that long, no 13 px stretch may move the undithered colour from
/// its one end to the other by half a level or more (without the dither, a run of one byte
/// spans up to a whole level of change: the band). Flat stretches, and the top of a curtain
/// where a channel turns, may hold a byte.
#[test]
fn gradients_do_not_band() {
    let (width, height) = (464_u32, 80_u32);
    let y = height / 2;
    let aspect = width as f32 / height as f32;
    for recipe in every().filter(|recipe| matches!(recipe.group, Group::Gradient | Group::Personal))
    {
        let pixels = drawn(recipe, (width, height));
        let row = &pixels[(y * width * 4) as usize..((y + 1) * width * 4) as usize];
        let ideal: Vec<[f32; 3]> = (0..width)
            .map(|x| {
                let u = (x as f32 + 0.5) / width as f32;
                let v = (y as f32 + 0.5) / height as f32;
                paint::shade_px(recipe, u, v, aspect, 1.0 / height as f32)
                    .map(|c| paint::linear_to_srgb(c) * 255.0)
            })
            .collect();
        for channel in 0..3 {
            let mut start = 0_usize;
            for x in 1..=width as usize {
                let ended = x == width as usize || row[x * 4 + channel] != row[start * 4 + channel];
                if !ended {
                    continue;
                }
                if x - start > 12 {
                    // Inside the run: its end pixels may be the last of a slope the dither
                    // rounded its way.
                    for window in ideal[start + 1..x - 1].windows(13) {
                        let spread = (window[12][channel] - window[0][channel]).abs();
                        assert!(
                            spread < 0.5,
                            "{}: channel {channel} holds {} for {} px from x {start} while it moves {spread:.2}",
                            recipe.code,
                            row[start * 4 + channel],
                            x - start
                        );
                    }
                }
                start = x;
            }
        }
    }
}

#[test]
fn oklab_round_trips() {
    for hex in [
        0x00_0000, 0xff_ffff, 0x0d_1b3d, 0xb8_6240, 0x7a_1c26, 0x3c_5628, 0xc4_d8f0, 0x80_8080,
    ] {
        let linear = paint::hex_to_linear(hex);
        let back = paint::oklab_to_linear(paint::linear_to_oklab(linear));
        for (a, b) in linear.iter().zip(back) {
            assert!(
                (a - b).abs() < 1e-4,
                "#{hex:06x}: {linear:?} against {back:?}"
            );
        }
    }
    // White is lightness 1 with no chroma; black is 0.
    let [l, a, b] = paint::hex_to_oklab(0xff_ffff);
    assert!((l - 1.0).abs() < 1e-3 && a.abs() < 1e-3 && b.abs() < 1e-3);
    assert!(paint::hex_to_oklab(0).iter().all(|c| c.abs() < 1e-6));
}

#[test]
fn mixing_two_saturated_hues_stays_saturated() {
    // Sunset's magenta and orange: halfway in OKLab keeps most of their chroma, where the
    // halfway of their linear light loses more.
    let (from, to) = (0x74_2c62, 0xb8_6240);
    let (a, b) = (paint::hex_to_oklab(from), paint::hex_to_oklab(to));
    let middle = paint::mix(a, b, 0.5);
    let chroma = middle[1].hypot(middle[2]);
    let least = paint::chroma(from).min(paint::chroma(to));
    assert!(chroma >= 0.8 * least, "{chroma:.3} against {least:.3}");
    let (la, lb) = (paint::hex_to_linear(from), paint::hex_to_linear(to));
    let linear_middle = [0, 1, 2].map(|i| (la[i] + lb[i]) / 2.0);
    let [_, ma, mb] = paint::linear_to_oklab(linear_middle);
    assert!(chroma >= ma.hypot(mb) - 1e-3);
}

#[test]
fn a_bad_size_is_refused() {
    let recipe = &catalogue::all()[0];
    for (width, height) in [
        (0, 80),
        (464, 0),
        (1025, 80),
        (464, 1025),
        (u32::MAX, 80),
        (80, u32::MAX),
    ] {
        assert_eq!(
            paint::render(recipe, width, height),
            None,
            "{width} x {height}"
        );
    }
    assert!(paint::render(recipe, 1024, 1).is_some());
}

/// The time of all twenty and the personal ones at 464 × 120 (spec §6.2 estimates a millisecond or two each).
#[test]
#[ignore = "a timing, not a check: cargo test --release -- --ignored render_is_fast_enough"]
fn render_is_fast_enough() {
    let started = std::time::Instant::now();
    for recipe in every() {
        assert!(paint::render(recipe, 464, 120).is_some());
    }
    let elapsed = started.elapsed();
    let count = every().count() as u32;
    println!(
        "{count} presets at 464 x 120: {elapsed:?} ({:?} each)",
        elapsed / count
    );
}
