//! `thumbhash::decode`: the placeholders the media proxy computes (`placeholder`, standard
//! base64 of a ThumbHash) decode as the web app's `thumbhash` package decodes them, and
//! anything else is `None`, never a panic.

use flaxative_platform::thumbhash;
use flaxative_ui::images::placeholder_from_thumbhash;

/// A reference vector: the hash and decoded pixels below come from the reference
/// implementation the web app runs (`thumbhash` 0.1.1, `fluxer_app/package.json`):
/// `rgbaToThumbHash` of a 40 x 24 gradient, then `thumbHashToRGBA` of that hash.
struct Reference {
    hash: &'static str,
    size: (u32, u32),
    /// (x, y, RGBA)
    pixels: [(u32, u32, [u8; 4]); 3],
    /// Sum of every channel of every pixel.
    sum: u64,
}

const OPAQUE_LANDSCAPE: Reference = Reference {
    hash: "4AcKPJpwd3eAeIiHiIdwcAf3iA==",
    size: (32, 18),
    pixels: [
        (0, 0, [16, 4, 170, 255]),
        (16, 9, [144, 145, 129, 255]),
        (31, 17, [238, 225, 108, 255]),
    ],
    sum: 370_698,
};

/// A 20 x 36 gradient with an alpha ramp.
const ALPHA_PORTRAIT: Reference = Reference {
    hash: "o+iFGw4okLGod4iQsQrpWHN3gHeHeHg=",
    size: (19, 32),
    pixels: [
        (0, 0, [113, 139, 132, 9]),
        (9, 16, [133, 139, 130, 143]),
        (18, 31, [223, 231, 120, 244]),
    ],
    sum: 339_862,
};

fn check(reference: &Reference) {
    let image = thumbhash::decode(reference.hash).expect("decodes");
    assert_eq!(image.dimensions(), reference.size, "{}", reference.hash);
    // The reference computes in f64, the Rust port in f32: a channel may differ by one.
    for (x, y, expected) in reference.pixels {
        let actual = image.get_pixel(x, y).0;
        for (a, e) in actual.iter().zip(expected) {
            assert!(
                a.abs_diff(e) <= 1,
                "{} ({x}, {y}): {actual:?} vs {expected:?}",
                reference.hash
            );
        }
    }
    let sum: u64 = image.as_raw().iter().map(|&v| u64::from(v)).sum();
    let pixels = u64::from(reference.size.0 * reference.size.1);
    assert!(
        sum.abs_diff(reference.sum) <= pixels * 4,
        "{}: {sum} vs {}",
        reference.hash,
        reference.sum
    );
    // The UI's function is the same decoder.
    assert_eq!(placeholder_from_thumbhash(reference.hash), Some(image));
}

#[test]
fn thumbhash_decodes_reference() {
    check(&OPAQUE_LANDSCAPE);
    check(&ALPHA_PORTRAIT);
}

#[test]
fn unpadded_base64_decodes_too() {
    // `atob`, which the web app uses, accepts both.
    let unpadded = OPAQUE_LANDSCAPE.hash.trim_end_matches('=');
    assert_eq!(
        thumbhash::decode(unpadded),
        thumbhash::decode(OPAQUE_LANDSCAPE.hash)
    );
}

#[test]
fn bad_placeholders_are_none_never_a_panic() {
    for bad in [
        "",
        "=",
        "not base64!",
        "AAAA",
        "4AcK",
        "////////",
        "\u{1F600}",
    ] {
        assert_eq!(thumbhash::decode(bad), None, "{bad:?}");
    }
    // Every truncation of a valid hash, and arbitrary bytes, decode or fail cleanly.
    let full = base64_decode(OPAQUE_LANDSCAPE.hash);
    for end in 0..full.len() {
        let _ = thumbhash::decode(&base64_encode(&full[..end]));
    }
    let mut state = 0x2545_f491_u32;
    for _ in 0..2000 {
        let len = (next(&mut state) % 40) as usize;
        let bytes: Vec<u8> = (0..len)
            .map(|_| next(&mut state).to_le_bytes()[0])
            .collect();
        if let Some(image) = thumbhash::decode(&base64_encode(&bytes)) {
            let (width, height) = image.dimensions();
            assert!((1..=32).contains(&width) && (1..=32).contains(&height));
        }
    }
}

/// xorshift32: deterministic noise without a dependency.
fn next(state: &mut u32) -> u32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state
}

fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn base64_decode(text: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .expect("base64")
}
