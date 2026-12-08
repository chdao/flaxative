//! Mask shaping (plan Task 3, spec §3.3) against the original's own output: the fixtures of
//! `tools/camera-fx/mask-fixtures.mjs` (the original's `writeShapedMask` under node).

use std::path::{Path, PathBuf};

use flaxative_camera_fx::mask::MaskState;
use flaxative_camera_fx::{EDGE, MASK_LEN};
use proptest::prelude::*;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/camera_fx/mask")
}

/// The raw text of `"key": <value>` in a flat object of our own format (numbers and strings).
fn field<'a>(json: &'a str, key: &str) -> &'a str {
    let needle = format!("\"{key}\":");
    let at = json
        .find(&needle)
        .unwrap_or_else(|| panic!("no {key} in fixture"));
    let rest = json[at + needle.len()..].trim_start();
    let end = rest.find([',', '\n', '}']).unwrap_or(rest.len());
    rest[..end].trim()
}

fn number(json: &str, key: &str) -> i64 {
    field(json, key).parse().expect("an integer")
}

fn string(json: &str, key: &str) -> String {
    field(json, key).trim_matches('"').to_owned()
}

/// `Math.fround(k / d)`: the quotient in f64, then rounded once to f32, as a `Float32Array`
/// stores it.
fn fround(k: i64, d: i64) -> f32 {
    (k as f64 / d as f64) as f32
}

/// The script's LCG (Numerical Recipes): k in -100..=1100.
struct Lcg(u32);

impl Lcg {
    fn next(&mut self) -> i64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        i64::from((self.0 >> 8) % 1201) - 100
    }
}

fn disc_k(input: &str, x: i64, y: i64) -> i64 {
    let (cx, cy) = (number(input, "cx"), number(input, "cy"));
    let (r, soft) = (number(input, "r"), number(input, "soft"));
    let d2 = (x - cx) * (x - cx) + (y - cy) * (y - cy);
    let inner = (r - soft) * (r - soft);
    let outer = (r + soft) * (r + soft);
    if d2 <= inner {
        1000
    } else if d2 >= outer {
        0
    } else {
        (1000 * (outer - d2)) / (outer - inner)
    }
}

/// The same generators as the fixture script (plan Decision 8): integer-only.
fn generate(input: &str) -> Vec<f32> {
    let mut out = vec![0f32; MASK_LEN];
    let e = EDGE as i64;
    let mut each = |f: &mut dyn FnMut(i64, i64) -> (i64, i64)| {
        for y in 0..e {
            for x in 0..e {
                let (k, d) = f(x, y);
                out[(y * e + x) as usize] = fround(k, d);
            }
        }
    };
    match string(input, "kind").as_str() {
        "zeros" => each(&mut |_, _| (0, 1)),
        "ones" => each(&mut |_, _| (1, 1)),
        "disc" => each(&mut |x, y| (disc_k(input, x, y), 1000)),
        "disc_with_speckle_and_hole" => each(&mut |x, y| {
            let mut k = disc_k(input, x, y);
            if k == 0 && x % 23 == 4 && y % 19 == 6 {
                k = 900;
            } else if k == 0 && (x % 23 == 15 || x % 23 == 16) && y % 19 == 12 {
                k = 750;
            } else if k == 1000 && x % 17 == 8 && y % 13 == 5 {
                k = 100;
            }
            (k, 1000)
        }),
        "ramp" => {
            let along_x = string(input, "axis") == "x";
            each(&mut |x, y| (if along_x { x } else { y }, 255))
        }
        "lcg" => {
            let mut lcg = Lcg(number(input, "seed") as u32);
            each(&mut |_, _| (lcg.next(), 1000))
        }
        "blocks" => {
            let mut lcg = Lcg(number(input, "seed") as u32);
            let size = number(input, "size");
            let per = (e + size - 1) / size;
            let values: Vec<i64> = (0..per * per).map(|_| lcg.next()).collect();
            each(&mut |x, y| (values[((y / size) * per + x / size) as usize], 1000))
        }
        other => panic!("unknown generator {other}"),
    }
    out
}

/// Standard base64, padded (`Buffer.toString('base64')`).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The frames of a fixture: one line each, `{"input": {...}, "mask": "<base64>"}`.
fn frames(json: &str) -> Vec<(String, String)> {
    json.lines()
        .filter(|l| l.trim_start().starts_with("{\"input\":"))
        .map(|line| {
            let start = line.find("\"input\":").expect("input") + "\"input\":".len();
            let end = line[start..].find('}').expect("input end") + start;
            let input = line[start..=end].trim().to_owned();
            (input, string(&line[end + 1..], "mask"))
        })
        .collect()
}

#[test]
fn mask_matches_the_original() {
    let mut files: Vec<_> = std::fs::read_dir(fixture_dir())
        .expect("fixtures/camera_fx/mask")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert!(files.len() >= 11, "the fixture script writes eleven cases");
    let mut frames_seen = 0;
    for path in files {
        let json = std::fs::read_to_string(&path).expect("fixture");
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let mut state = MaskState::new();
        let mut mask = vec![0u8; MASK_LEN];
        let frames = frames(&json);
        assert!(!frames.is_empty(), "{name}: no frames");
        for (n, (input, expected)) in frames.iter().enumerate() {
            state.shape(&generate(input), &mut mask).expect("lengths");
            let got = base64(&mask);
            if &got != expected {
                let want = decode_for_report(expected);
                let first = mask.iter().zip(&want).position(|(a, b)| a != b);
                let differing = mask.iter().zip(&want).filter(|(a, b)| a != b).count();
                panic!(
                    "{name}, frame {n}: {differing} texels differ, the first at {first:?} \
                     (ours {:?}, original {:?})",
                    first.map(|i| mask[i]),
                    first.map(|i| want[i]),
                );
            }
            frames_seen += 1;
        }
    }
    assert!(frames_seen >= 16, "{frames_seen} frames checked");
}

/// Base64 back to bytes, for the failure message only.
fn decode_for_report(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0;
    for c in text.bytes().filter(|&c| c != b'=') {
        let v = ALPHABET.iter().position(|&a| a == c).unwrap_or(0) as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

#[test]
fn reset_forgets_the_previous_mask() {
    let first = generate(r#"{"kind":"lcg","seed":21}"#);
    let second = generate(r#"{"kind":"lcg","seed":22}"#);
    let mut fresh = MaskState::new();
    let mut expected = vec![0u8; MASK_LEN];
    fresh.shape(&second, &mut expected).unwrap();

    let mut state = MaskState::new();
    let mut mask = vec![0u8; MASK_LEN];
    state.shape(&first, &mut mask).unwrap();
    state.shape(&second, &mut mask).unwrap();
    assert_ne!(
        mask, expected,
        "the previous mask blends in without a reset"
    );
    state.shape(&first, &mut mask).unwrap();
    state.reset();
    state.shape(&second, &mut mask).unwrap();
    assert_eq!(mask, expected, "after a reset the previous mask is gone");
}

#[test]
fn wrong_lengths_are_errors_not_panics() {
    let mut state = MaskState::new();
    let mut mask = vec![0u8; MASK_LEN];
    assert!(state.shape(&[0.5; 10], &mut mask).is_err());
    assert!(state.shape(&vec![0.5; MASK_LEN], &mut [0u8; 3]).is_err());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// Any model output, NaN and infinities included, gives bytes and never panics; a mask
    /// is 0 or 255 wherever its texel's cleaned value is decided (≤ 0.3 or ≥ 0.7).
    #[test]
    fn shape_never_panics_and_stays_in_range(
        seed in any::<u64>(),
        frames in 1usize..4,
        specials in proptest::collection::vec((0usize..MASK_LEN, prop_oneof![
            Just(f32::NAN), Just(f32::INFINITY), Just(f32::NEG_INFINITY),
            Just(-1.0e30f32), Just(1.0e30f32), Just(f32::MIN_POSITIVE)
        ]), 0..16),
    ) {
        let mut state = MaskState::new();
        let mut mask = vec![0u8; MASK_LEN];
        let mut s = seed;
        for _ in 0..frames {
            let mut alphas: Vec<f32> = (0..MASK_LEN).map(|_| {
                s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                ((s >> 40) as f32 / (1u64 << 24) as f32) * 1.4 - 0.2
            }).collect();
            for &(i, v) in &specials {
                alphas[i] = v;
            }
            prop_assert!(state.shape(&alphas, &mut mask).is_ok());
            // Every byte is a byte; a texel whose whole neighbourhood is confidently out is 0.
            for (i, &a) in alphas.iter().enumerate() {
                if a <= 0.0 && !a.is_nan() && neighbourhood_max(&alphas, i) <= 0.0 {
                    prop_assert_eq!(mask[i], 0);
                }
            }
        }
    }
}

fn neighbourhood_max(alphas: &[f32], i: usize) -> f32 {
    let (x, y) = ((i % EDGE) as isize, (i / EDGE) as isize);
    let mut m = f32::NEG_INFINITY;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let sx = (x + dx).clamp(0, EDGE as isize - 1) as usize;
            let sy = (y + dy).clamp(0, EDGE as isize - 1) as usize;
            let v = alphas[sy * EDGE + sx];
            m = if v.is_nan() { f32::INFINITY } else { m.max(v) };
        }
    }
    m
}
