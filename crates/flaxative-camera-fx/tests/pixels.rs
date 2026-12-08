//! The model's input, the blur and the composite (plan Task 3, spec §9).

use std::sync::Arc;

use flaxative_camera_fx::blur::{Blur, blur_pixels};
use flaxative_camera_fx::composite::{Compositor, composite};
use flaxative_camera_fx::input::{MODEL_INPUT_LEN, model_input};
use flaxative_camera_fx::mask::{Guide, refined_alpha};
use flaxative_camera_fx::{EDGE, MASK_LEN, PixelError, Planes};
use flaxative_video::convert::to_i420;
use flaxative_video::{FrameData, VideoFrame};
use proptest::prelude::*;

// ---------------------------------------------------------------------------------------
// Frames
// ---------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u8 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 56) as u8
    }
}

fn noise_planes(w: u32, h: u32, seed: u64) -> Planes {
    let mut rng = Rng(seed);
    let (cw, ch) = (w.div_ceil(2) as usize, h.div_ceil(2) as usize);
    let y = (0..w as usize * h as usize).map(|_| rng.next()).collect();
    let u = (0..cw * ch).map(|_| rng.next()).collect();
    let v = (0..cw * ch).map(|_| rng.next()).collect();
    Planes::new(w, h, y, u, v).expect("planes")
}

fn noise_frame(w: u32, h: u32, seed: u64) -> VideoFrame {
    noise_planes(w, h, seed).to_frame(7)
}

fn flat_frame(w: u32, h: u32, yuv: (u8, u8, u8)) -> VideoFrame {
    Planes::filled(w, h, yuv).expect("planes").to_frame(0)
}

/// The same pixels with each row `pad` bytes longer than it needs (garbage in the padding).
fn with_wide_strides(frame: &VideoFrame, pad: u32) -> VideoFrame {
    let FrameData::I420 { y, u, v, strides } = &frame.data else {
        panic!("I420")
    };
    let widen = |plane: &[u8], stride: u32, row: u32, rows: u32| {
        let mut out = Vec::new();
        for r in 0..rows {
            let s = (r * stride) as usize;
            out.extend_from_slice(&plane[s..s + row as usize]);
            out.extend(std::iter::repeat_n(0xA5, pad as usize));
        }
        out
    };
    let (w, h) = (frame.width, frame.height);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    VideoFrame {
        width: w,
        height: h,
        timestamp_us: frame.timestamp_us,
        data: FrameData::I420 {
            y: widen(y, strides[0], w, h).into(),
            u: widen(u, strides[1], cw, ch).into(),
            v: widen(v, strides[2], cw, ch).into(),
            strides: [w + pad, cw + pad, cw + pad],
        },
    }
}

fn planes_of(frame: &VideoFrame) -> Planes {
    Planes::from_frame(frame).expect("I420")
}

// ---------------------------------------------------------------------------------------
// The model's input
// ---------------------------------------------------------------------------------------

#[test]
fn model_input_is_rgb_0_to_1_nchw() {
    // One colour through the project's own RGB → I420 conversion.
    let (r, g, b) = (200u8, 100u8, 50u8);
    let rgba: Vec<u8> = std::iter::repeat_n([r, g, b, 255], 64 * 48)
        .flatten()
        .collect();
    let frame = to_i420(&VideoFrame::rgba(64, 48, 0, rgba)).unwrap();
    let mut out = vec![0f32; MODEL_INPUT_LEN];
    model_input(&frame, &mut out).unwrap();
    for (c, want) in [r, g, b].into_iter().enumerate() {
        let plane = &out[c * MASK_LEN..(c + 1) * MASK_LEN];
        let want = f32::from(want) / 255.0;
        for &v in plane {
            assert!(
                (v - want).abs() <= 3.0 / 255.0,
                "channel {c}: {v} for {want}"
            );
        }
    }
    // Limited-range black and white are 0 and 1.
    for (yuv, want) in [((16, 128, 128), 0.0f32), ((235, 128, 128), 1.0)] {
        model_input(&flat_frame(32, 18, yuv), &mut out).unwrap();
        assert!(
            out.iter().all(|&v| (v - want).abs() <= 1.0 / 255.0),
            "{yuv:?} → {want}"
        );
    }
}

#[test]
fn model_input_handles_strides_and_odd_sizes() {
    let mut packed = vec![0f32; MODEL_INPUT_LEN];
    let mut strided = vec![0f32; MODEL_INPUT_LEN];
    for (w, h) in [(1, 1), (2, 2), (3, 5), (255, 257), (641, 361), (1280, 720)] {
        let frame = noise_frame(w, h, u64::from(w * 31 + h));
        model_input(&frame, &mut packed).unwrap();
        model_input(&with_wide_strides(&frame, 13), &mut strided).unwrap();
        assert_eq!(packed, strided, "{w}x{h}");
        assert!(packed.iter().all(|v| (0.0..=1.0).contains(v)), "{w}x{h}");
    }
    // Not I420, or planes too short: an error, never a panic.
    let nv12 = VideoFrame::nv12(4, 4, 0, vec![0; 16], vec![128; 8]);
    assert!(model_input(&nv12, &mut packed).is_err());
    let short = VideoFrame {
        width: 64,
        height: 64,
        timestamp_us: 0,
        data: FrameData::I420 {
            y: Arc::from(vec![0u8; 100]),
            u: Arc::from(vec![0u8; 1024]),
            v: Arc::from(vec![0u8; 1024]),
            strides: [64, 32, 32],
        },
    };
    assert!(model_input(&short, &mut packed).is_err());
}

// ---------------------------------------------------------------------------------------
// Blur
// ---------------------------------------------------------------------------------------

#[test]
fn blur_pixels_at_0_50_100() {
    assert_eq!(blur_pixels(0), 4);
    assert_eq!(blur_pixels(50), 12);
    assert_eq!(blur_pixels(100), 20);
    assert_eq!(blur_pixels(25), 8);
    assert_eq!(blur_pixels(255), 20, "strength is clamped to 100");
}

/// The width of the spread of a point: the blurred step's derivative is the line spread
/// function, whose standard deviation is the Gaussian's (a step keeps the measure exact at
/// 8 bits, where a single bright pixel would be lost in rounding).
fn spread_of_a_step(w: u32, h: u32, sigma: u32, edge_at: u32) -> f64 {
    let (lo, hi) = (16u8, 235u8);
    let mut y = vec![0u8; (w * h) as usize];
    for row in 0..h {
        for col in 0..w {
            y[(row * w + col) as usize] = if col < edge_at { lo } else { hi };
        }
    }
    let (cw, ch) = (w.div_ceil(2) as usize, h.div_ceil(2) as usize);
    let frame = Planes::new(w, h, y, vec![128; cw * ch], vec![128; cw * ch])
        .unwrap()
        .to_frame(0);
    let out = Blur::new().apply(&frame, sigma).unwrap();
    let row = &out.y()[(h / 2 * w) as usize..((h / 2 + 1) * w) as usize];
    let d: Vec<f64> = row
        .windows(2)
        .map(|p| f64::from(p[1]) - f64::from(p[0]))
        .collect();
    let total: f64 = d.iter().sum();
    let mean: f64 = d.iter().enumerate().map(|(i, v)| i as f64 * v).sum::<f64>() / total;
    let var: f64 = d
        .iter()
        .enumerate()
        .map(|(i, v)| (i as f64 - mean).powi(2) * v)
        .sum::<f64>()
        / total;
    var.sqrt()
}

#[test]
fn an_impulse_spreads_like_a_gaussian() {
    for (w, h) in [(640, 360), (1280, 720), (1920, 1080)] {
        for sigma in [4u32, 12, 20] {
            for edge_at in [w / 2, w / 2 + 1, w / 2 + 2, w / 2 + 3] {
                let got = spread_of_a_step(w, h, sigma, edge_at);
                let err = (got - f64::from(sigma)).abs() / f64::from(sigma);
                assert!(
                    err <= 0.10,
                    "{w}x{h}, σ {sigma}, edge at {edge_at}: spread {got:.2} ({:.1} %)",
                    err * 100.0
                );
            }
        }
    }
}

#[test]
fn a_flat_plane_stays_flat() {
    let mut blur = Blur::new();
    for (w, h) in [(1, 1), (3, 3), (641, 361), (1280, 720), (1920, 1080)] {
        for yuv in [
            (0, 0, 0),
            (16, 128, 128),
            (77, 140, 90),
            (235, 16, 240),
            (255, 255, 255),
        ] {
            for sigma in [blur_pixels(0), blur_pixels(100)] {
                let frame = with_wide_strides(&flat_frame(w, h, yuv), 5);
                let out = blur.apply(&frame, sigma).unwrap();
                assert_eq!((out.width(), out.height()), (w, h));
                assert!(
                    out.y().iter().all(|&p| p == yuv.0),
                    "{w}x{h} {yuv:?} σ {sigma}: y"
                );
                assert!(
                    out.u().iter().all(|&p| p == yuv.1),
                    "{w}x{h} {yuv:?} σ {sigma}: u"
                );
                assert!(
                    out.v().iter().all(|&p| p == yuv.2),
                    "{w}x{h} {yuv:?} σ {sigma}: v"
                );
            }
        }
    }
}

#[test]
fn borders_do_not_darken() {
    // Bright everywhere but a dark square in the middle: the edges and corners keep their
    // value (the passes repeat the edge, they do not pad with black).
    for (w, h) in [(640u32, 360u32), (1280, 720)] {
        let mut y = vec![200u8; (w * h) as usize];
        for row in h / 2 - 20..h / 2 + 20 {
            for col in w / 2 - 20..w / 2 + 20 {
                y[(row * w + col) as usize] = 20;
            }
        }
        let (cw, ch) = (w.div_ceil(2) as usize, h.div_ceil(2) as usize);
        let frame = Planes::new(w, h, y, vec![128; cw * ch], vec![128; cw * ch])
            .unwrap()
            .to_frame(0);
        let out = Blur::new().apply(&frame, blur_pixels(100)).unwrap();
        let at = |x: u32, y: u32| out.y()[(y * w + x) as usize];
        for (x, y) in [
            (0, 0),
            (w - 1, 0),
            (0, h - 1),
            (w - 1, h - 1),
            (w / 2, 0),
            (0, h / 2),
        ] {
            assert_eq!(at(x, y), 200, "{w}x{h} at ({x}, {y})");
        }
        assert!(at(w / 2, h / 2) < 150, "the middle is blurred, not copied");
    }
}

#[test]
fn blur_refuses_what_is_not_an_i420_frame() {
    let nv12 = VideoFrame::nv12(4, 4, 0, vec![0; 16], vec![128; 8]);
    assert!(Blur::new().apply(&nv12, 12).is_err());
}

// ---------------------------------------------------------------------------------------
// Composite
// ---------------------------------------------------------------------------------------

#[test]
fn mask_one_is_the_frame_mask_zero_is_the_background() {
    for (w, h) in [(1, 1), (2, 2), (3, 7), (641, 361)] {
        let frame = noise_frame(w, h, 1);
        let bg = noise_planes(w, h, 2);
        for f in [frame.clone(), with_wide_strides(&frame, 9)] {
            let one = planes_of(&composite(&f, &bg, &[255; MASK_LEN]).unwrap());
            assert_eq!(one, planes_of(&frame), "{w}x{h}: mask 1 is the frame");
            let zero = planes_of(&composite(&f, &bg, &[0; MASK_LEN]).unwrap());
            assert_eq!(zero, bg, "{w}x{h}: mask 0 is the background");
        }
        let out = composite(&frame, &bg, &[0; MASK_LEN]).unwrap();
        assert_eq!(out.timestamp_us, frame.timestamp_us);
    }
}

/// A mask whose rows are all `row(x)`.
fn columns(row: impl Fn(usize) -> u8) -> Vec<u8> {
    (0..MASK_LEN).map(|i| row(i % EDGE)).collect()
}

/// A horizontal ramp from texel `from` (0) to texel `to` (255).
fn ramp_mask(from: usize, to: usize) -> Vec<u8> {
    columns(|x| {
        if x <= from {
            0
        } else if x >= to {
            255
        } else {
            ((x - from) * 255 / (to - from)) as u8
        }
    })
}

fn alpha_row(c: &Compositor, w: u32, row: u32) -> Vec<u8> {
    c.alpha()[(row * w) as usize..((row + 1) * w) as usize].to_vec()
}

#[test]
fn the_band_is_monotone() {
    let (w, h) = (1280, 720);
    let frame = flat_frame(w, h, (120, 128, 128));
    let bg = Planes::filled(w, h, (16, 128, 128)).unwrap();
    let mut c = Compositor::new();
    c.composite(&frame, &bg, &ramp_mask(100, 140)).unwrap();
    let row = alpha_row(&c, w, h / 2);
    assert!(
        row.windows(2).all(|p| p[0] <= p[1]),
        "alpha only grows along the ramp"
    );
    assert_eq!(row[0], 0);
    assert_eq!(row[w as usize - 1], 255);
    assert!(row.iter().any(|&a| a > 0 && a < 255), "the band is soft");
}

#[test]
fn refinement_follows_a_luma_edge() {
    // Four pixels per texel across; the mask ramps over 16 texels around texel 128, the
    // luma steps where texel 128 begins (pixel 512). With that guide the alpha's steepest
    // change is at the luma step, and much steeper there than without it.
    let (w, h) = (1024u32, 64u32);
    let step = 512usize;
    let mask = ramp_mask(120, 136);
    let (cw, ch) = (512usize, 32usize);
    let mut y = vec![0u8; (w * h) as usize];
    for (i, p) in y.iter_mut().enumerate() {
        *p = if i % w as usize >= step { 200 } else { 40 };
    }
    let edged = Planes::new(w, h, y, vec![128; cw * ch], vec![128; cw * ch])
        .unwrap()
        .to_frame(0);
    let flat = flat_frame(w, h, (120, 128, 128));
    let bg = Planes::filled(w, h, (16, 128, 128)).unwrap();

    let mut c = Compositor::new();
    c.composite(&edged, &bg, &mask).unwrap();
    let guided = alpha_row(&c, w, h / 2);
    c.composite(&flat, &bg, &mask).unwrap();
    let plain = alpha_row(&c, w, h / 2);

    let jump = |row: &[u8], at: usize| i32::from(row[at]) - i32::from(row[at - 1]);
    let steepest = (1..w as usize).max_by_key(|&x| jump(&guided, x)).unwrap();
    assert_eq!(steepest, step, "guided {guided:?}");
    assert!(
        jump(&guided, step) > jump(&plain, step) + 20,
        "the step sharpens the edge: {} against {}",
        jump(&guided, step),
        jump(&plain, step)
    );
}

#[test]
fn the_compositor_uses_refined_alpha() {
    for (w, h) in [(5, 3), (300, 200), (641, 361)] {
        let frame = noise_frame(w, h, 3);
        let bg = noise_planes(w, h, 4);
        let mut rng = Rng(9);
        // A disc with a ramp, plus noise in the band.
        let mask: Vec<u8> = (0..MASK_LEN)
            .map(|i| {
                let (x, y) = ((i % EDGE) as f32, (i / EDGE) as f32);
                let d = ((x - 128.0).powi(2) + (y - 140.0).powi(2)).sqrt() - 80.0;
                let base = (0.5 - d / 8.0).clamp(0.0, 1.0);
                if base > 0.0 && base < 1.0 {
                    rng.next()
                } else {
                    (base * 255.0) as u8
                }
            })
            .collect();
        let mut c = Compositor::new();
        c.composite(&frame, &bg, &mask).unwrap();
        let FrameData::I420 { y, strides, .. } = &frame.data else {
            panic!()
        };
        let guide = Guide {
            y,
            stride: strides[0] as usize,
        };
        for py in 0..h {
            for px in 0..w {
                assert_eq!(
                    c.alpha()[(py * w + px) as usize],
                    refined_alpha(&mask, &guide, px, py, w, h),
                    "{w}x{h} at ({px}, {py})"
                );
            }
        }
    }
}

#[test]
fn uniform_rows_are_copied() {
    // Top rows of the mask 255, bottom rows 0, a band between: rows of the frame far from
    // the band are the frame's (top) and the background's (bottom), byte for byte, chroma too.
    let (w, h) = (641u32, 361u32);
    let mask: Vec<u8> = (0..MASK_LEN)
        .map(|i| match i / EDGE {
            0..120 => 255,
            120..130 => 128,
            _ => 0,
        })
        .collect();
    let frame = noise_frame(w, h, 5);
    let fp = planes_of(&frame);
    let bg = noise_planes(w, h, 6);
    let out = planes_of(&composite(&with_wide_strides(&frame, 3), &bg, &mask).unwrap());
    let (wu, cw) = (w as usize, w.div_ceil(2) as usize);
    for row in [0usize, 50, 150] {
        assert_eq!(
            out.y()[row * wu..(row + 1) * wu],
            fp.y()[row * wu..(row + 1) * wu]
        );
        assert_eq!(
            out.u()[row / 2 * cw..(row / 2 + 1) * cw],
            fp.u()[row / 2 * cw..(row / 2 + 1) * cw]
        );
    }
    for row in [200usize, 300, 360] {
        assert_eq!(
            out.y()[row * wu..(row + 1) * wu],
            bg.y()[row * wu..(row + 1) * wu]
        );
        assert_eq!(
            out.v()[row / 2 * cw..(row / 2 + 1) * cw],
            bg.v()[row / 2 * cw..(row / 2 + 1) * cw]
        );
    }
}

#[test]
fn mismatched_inputs_are_errors() {
    let frame = noise_frame(64, 48, 1);
    let small = noise_planes(32, 24, 2);
    assert!(matches!(
        composite(&frame, &small, &[0; MASK_LEN]),
        Err(PixelError::SizeMismatch { .. })
    ));
    let bg = noise_planes(64, 48, 2);
    assert_eq!(
        composite(&frame, &bg, &[0; 10]),
        Err(PixelError::MaskLength { len: 10 })
    );
    let nv12 = VideoFrame::nv12(64, 48, 0, vec![0; 64 * 48], vec![128; 64 * 24]);
    assert!(matches!(
        composite(&nv12, &bg, &[0; MASK_LEN]),
        Err(PixelError::Frame(_))
    ));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn composite_never_panics(
        w in 1u32..40, h in 1u32..40, pad in 0u32..6, seed in any::<u64>(),
        mask_kind in 0u8..3,
    ) {
        let frame = with_wide_strides(&noise_frame(w, h, seed), pad);
        let bg = noise_planes(w, h, seed ^ 1);
        let mut rng = Rng(seed);
        let mask: Vec<u8> = (0..MASK_LEN).map(|i| match mask_kind {
            0 => rng.next(),
            1 => if (i % EDGE) < 128 { 0 } else { 255 },
            _ => [0, 255, 1, 254, 128][i % 5],
        }).collect();
        let out = composite(&frame, &bg, &mask).unwrap();
        prop_assert_eq!((out.width, out.height), (w, h));
        prop_assert!(out.validate().is_ok());
        let mut blur = Blur::new();
        let blurred = blur.apply(&frame, blur_pixels((seed % 101) as u8)).unwrap();
        prop_assert_eq!((blurred.width(), blurred.height()), (w, h));
    }
}
