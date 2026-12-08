//! The bundled model and its session (camera backgrounds plan Task 4, spec §3.2, §6).
//!
//! ONNX Runtime comes from `FLUXER_ORT_DYLIB` (`cargo xtask ci` sets it to the pinned library);
//! without it the tests that run the model print one skip line each. No picture of a person:
//! the "person" is the synthetic figure of spec §15 (an ellipse head on a trapezoid torso over
//! noise), which the camera backgrounds spike (§4) found the model segments as a person.

use std::path::{Path, PathBuf};

use flaxative_camera_fx::input::{MODEL_INPUT_LEN, model_input};
use flaxative_camera_fx::model::{INPUT_NAME, MODEL, MODEL_SHA256, MODEL_SIZE, OUTPUT_NAME};
use flaxative_camera_fx::segment::{OrtSegmenter, SegmentError, Segmenter};
use flaxative_camera_fx::{EDGE, MASK_LEN, Planes};
use flaxative_onnx::DYLIB_ENV;
use sha2::{Digest, Sha256};

/// The library from `FLUXER_ORT_DYLIB`, or `None` after a skip line.
fn library(test: &str) -> Option<PathBuf> {
    let library = std::env::var_os(DYLIB_ENV).map(PathBuf::from);
    if library.is_none() {
        println!("skipped {test}: {DYLIB_ENV} is not set");
    }
    library
}

fn segmenter(library: &Path) -> OrtSegmenter {
    OrtSegmenter::load(Some(library)).expect("the bundled model loads")
}

/// A small deterministic generator (the spike's), so every run sees the same noise.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }

    fn unit(&mut self) -> f32 {
        (self.next() & 0xff_ffff) as f32 / 16_777_216.0
    }
}

fn noise_input(seed: u64) -> Vec<f32> {
    let mut rng = Lcg(seed);
    (0..MODEL_INPUT_LEN).map(|_| rng.unit()).collect()
}

#[test]
fn the_model_is_the_pinned_file() {
    assert_eq!(MODEL.len(), MODEL_SIZE);
    assert_eq!(MODEL_SIZE, 462_352);
    let digest = Sha256::digest(MODEL);
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(hex, MODEL_SHA256);
}

#[test]
fn the_notice_names_the_source_and_the_licence() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let packaged =
        crate_dir.join("../../packaging/licenses/mediapipe-selfie-segmentation/NOTICE.txt");
    for path in [crate_dir.join("assets/NOTICE.txt"), packaged] {
        let notice = std::fs::read_to_string(&path).expect("the notice is there");
        for needed in [
            "onnx-community/mediapipe_selfie_segmentation",
            "MediaPipe Selfie Segmentation",
            "Apache License 2.0",
            MODEL_SHA256,
            "462,352",
            "fluxer_app/src/features/voice/utils/camera-effects/models/",
            "ba98441b442f264fb3572d858e324244ec9e97ff",
        ] {
            assert!(
                notice.contains(needed),
                "{} lacks {needed:?}",
                path.display()
            );
        }
    }
}

#[test]
fn the_model_loads_and_has_the_expected_tensors() {
    let Some(library) = library("the_model_loads_and_has_the_expected_tensors") else {
        return;
    };
    let segmenter = segmenter(&library);
    assert_eq!(format!("{segmenter:?}"), "OrtSegmenter");

    let inputs = segmenter.inputs();
    assert_eq!(inputs.len(), 1, "{inputs:?}");
    assert_eq!(inputs[0].name, INPUT_NAME);
    assert!(inputs[0].float32, "{inputs:?}");
    assert_eq!(inputs[0].shape.len(), 4, "{inputs:?}");
    assert_eq!(inputs[0].shape[1..], [3, 256, 256], "{inputs:?}");

    let outputs = segmenter.outputs();
    assert_eq!(outputs.len(), 1, "{outputs:?}");
    assert_eq!(outputs[0].name, OUTPUT_NAME);
    assert!(outputs[0].float32, "{outputs:?}");
    assert_eq!(outputs[0].shape.len(), 4, "{outputs:?}");
    assert_eq!(outputs[0].shape[1..], [1, 256, 256], "{outputs:?}");
}

#[test]
fn output_is_256_square_in_0_to_1() {
    let Some(library) = library("output_is_256_square_in_0_to_1") else {
        return;
    };
    let mut segmenter = segmenter(&library);
    assert_eq!(MASK_LEN, EDGE * EDGE);
    for input in [
        noise_input(42),
        vec![0.0; MODEL_INPUT_LEN],
        vec![1.0; MODEL_INPUT_LEN],
    ] {
        let mut alphas = vec![-1.0; MASK_LEN];
        segmenter.segment(&input, &mut alphas).expect("a run");
        assert!(
            alphas.iter().all(|a| (0.0..=1.0).contains(a)),
            "an alpha outside 0..=1"
        );
    }
}

#[test]
fn two_runs_on_one_input_are_equal() {
    let Some(library) = library("two_runs_on_one_input_are_equal") else {
        return;
    };
    let mut segmenter = segmenter(&library);
    let input = noise_input(7);
    let mut first = vec![0.0; MASK_LEN];
    let mut second = vec![0.0; MASK_LEN];
    segmenter.segment(&input, &mut first).expect("a run");
    segmenter.segment(&input, &mut second).expect("a run");
    assert!(
        first
            .iter()
            .zip(&second)
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "two runs differ"
    );
}

#[test]
fn a_wrong_input_length_is_an_error() {
    let Some(library) = library("a_wrong_input_length_is_an_error") else {
        return;
    };
    let mut segmenter = segmenter(&library);
    let mut alphas = vec![0.0; MASK_LEN];
    for len in [0, 1, MODEL_INPUT_LEN - 1, MODEL_INPUT_LEN + 1, MASK_LEN] {
        let input = vec![0.5; len];
        assert_eq!(
            segmenter.segment(&input, &mut alphas),
            Err(SegmentError::Shape),
            "input of {len}"
        );
    }
    let input = vec![0.5; MODEL_INPUT_LEN];
    for len in [0, MASK_LEN - 1, MASK_LEN + 1] {
        let mut alphas = vec![0.0; len];
        assert_eq!(
            segmenter.segment(&input, &mut alphas),
            Err(SegmentError::Shape),
            "output of {len}"
        );
    }
    // The session is still good after the refusals.
    segmenter.segment(&input, &mut alphas).expect("a run");
}

#[test]
fn a_missing_library_is_an_error() {
    // Refused before `ort` sees the path, so the process's runtime is not poisoned for the
    // other tests (`flaxative-onnx`'s README).
    let missing = Path::new("/nonexistent/libonnxruntime.so.1");
    let result = OrtSegmenter::load(Some(missing));
    assert!(
        matches!(result, Err(SegmentError::Runtime(_))),
        "{result:?}"
    );
}

/// An I420 frame (BT.601 limited range, as a camera gives) and which pixels are the figure.
struct Figure {
    planes: Planes,
    inside: Vec<bool>,
}

/// The synthetic figure of spec §15 and the spike (§4): an ellipse head (centre (0.5 W,
/// 0.36 H)) on a neck and a trapezoid torso (from 0.56 H to the bottom edge, half-widths
/// 0.14 W at the top and 0.32 W at the bottom), flat colours, over a coarse noise texture.
fn figure(w: usize, h: usize, skin: (f32, f32, f32), shirt: (f32, f32, f32)) -> Figure {
    let mut rng = Lcg(11);
    let (wf, hf) = (w as f32, h as f32);
    let (hx, hy, rx, ry) = (0.5 * wf, 0.36 * hf, 0.11 * wf, 0.17 * hf * 0.95);
    let (top, half_top, half_bottom) = (0.56 * hf, 0.14 * wf, 0.32 * wf);
    let (bw, bh) = (w.div_ceil(8), h.div_ceil(8));
    let texture: Vec<(f32, f32, f32)> = (0..bw * bh)
        .map(|_| (rng.unit(), rng.unit(), rng.unit()))
        .collect();
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let (mut y_plane, mut u_plane, mut v_plane) =
        (vec![0; w * h], vec![128; cw * ch], vec![128; cw * ch]);
    let mut inside = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let (xf, yf) = (x as f32, y as f32);
            let head = ((xf - hx) / rx).powi(2) + ((yf - hy) / ry).powi(2) <= 1.0;
            let neck = (xf - hx).abs() < 0.05 * wf && yf > hy && yf < top;
            let torso = yf >= top && {
                let t = (yf - top) / (hf - top);
                (xf - hx).abs() <= half_top + t * (half_bottom - half_top)
            };
            let (r, g, b) = if head || neck {
                skin
            } else if torso {
                shirt
            } else {
                let t = texture[(y / 8) * bw + x / 8];
                let n = rng.unit() * 0.15;
                (
                    0.25 + 0.6 * t.0 + n,
                    0.25 + 0.6 * t.1 + n,
                    0.25 + 0.6 * t.2 + n,
                )
            };
            let (r, g, b) = (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
            inside[y * w + x] = head || neck || torso;
            let luma = 16.0 + 65.481 * r + 128.553 * g + 24.966 * b;
            y_plane[y * w + x] = luma.round().clamp(0.0, 255.0) as u8;
            if x % 2 == 0 && y % 2 == 0 {
                let cb = 128.0 - 37.797 * r - 74.203 * g + 112.0 * b;
                let cr = 128.0 + 112.0 * r - 93.786 * g - 18.214 * b;
                let i = (y / 2) * cw + x / 2;
                u_plane[i] = cb.round().clamp(0.0, 255.0) as u8;
                v_plane[i] = cr.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    let planes =
        Planes::new(w as u32, h as u32, y_plane, u_plane, v_plane).expect("consistent planes");
    Figure { planes, inside }
}

#[test]
fn the_synthetic_figure_is_mostly_person() {
    let Some(library) = library("the_synthetic_figure_is_mostly_person") else {
        return;
    };
    let mut segmenter = segmenter(&library);
    let colours = [
        ("skin, blue shirt", (0.87, 0.67, 0.55), (0.15, 0.25, 0.55)),
        (
            "darker skin, red shirt",
            (0.45, 0.30, 0.22),
            (0.70, 0.15, 0.15),
        ),
        ("grey figure", (0.6, 0.6, 0.6), (0.3, 0.3, 0.3)),
    ];
    let mut input = vec![0.0; MODEL_INPUT_LEN];
    let mut alphas = vec![0.0; MASK_LEN];
    for (name, skin, shirt) in colours {
        for (w, h) in [(640, 360), (256, 256), (360, 480)] {
            let figure = figure(w, h, skin, shirt);
            model_input(&figure.planes.to_frame(0), &mut input).expect("model input");
            segmenter.segment(&input, &mut alphas).expect("a run");
            // Inside or outside, per texel of the 256 × 256 grid (its nearest frame pixel).
            let (mut sum_in, mut n_in, mut sum_out, mut n_out) = (0.0f64, 0u32, 0.0f64, 0u32);
            for j in 0..EDGE {
                for i in 0..EDGE {
                    let x = ((i as f32 + 0.5) * w as f32 / EDGE as f32) as usize;
                    let y = ((j as f32 + 0.5) * h as f32 / EDGE as f32) as usize;
                    let alpha = f64::from(alphas[j * EDGE + i]);
                    if figure.inside[y * w + x] {
                        sum_in += alpha;
                        n_in += 1;
                    } else {
                        sum_out += alpha;
                        n_out += 1;
                    }
                }
            }
            let (mean_in, mean_out) = (sum_in / f64::from(n_in), sum_out / f64::from(n_out));
            println!("{name} {w}x{h}: mean alpha inside {mean_in:.3}, outside {mean_out:.3}");
            assert!(mean_in > 0.6, "{name} {w}x{h}: inside {mean_in:.3}");
            assert!(mean_out < 0.3, "{name} {w}x{h}: outside {mean_out:.3}");
        }
    }
}

#[test]
fn noise_is_not_a_person() {
    let Some(library) = library("noise_is_not_a_person") else {
        return;
    };
    let mut segmenter = segmenter(&library);
    let mut alphas = vec![0.0; MASK_LEN];
    segmenter
        .segment(&noise_input(5), &mut alphas)
        .expect("a run");
    let mean = alphas.iter().map(|&a| f64::from(a)).sum::<f64>() / MASK_LEN as f64;
    assert!(mean < 0.1, "uniform noise: mean alpha {mean:.3}");
}
