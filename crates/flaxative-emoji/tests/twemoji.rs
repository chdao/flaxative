//! Twemoji file names follow the original's `EmojiCodepointUtils.ts`.

use flaxative_emoji::{dataset, twemoji_codepoints, twemoji_url};

#[test]
fn twemoji_codepoints_cases() {
    let cases = [
        // FE0F is stripped when the sequence has no ZWJ.
        ("\u{2764}\u{FE0F}", "2764"),
        (
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            "1f468-200d-1f469-200d-1f467",
        ),
        // With a ZWJ, FE0F is kept.
        (
            "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}",
            "1f3f3-fe0f-200d-1f308",
        ),
        ("\u{1F44D}\u{1F3FD}", "1f44d-1f3fd"),
        ("\u{1F1EB}\u{1F1F7}", "1f1eb-1f1f7"),
        ("\u{00A9}\u{FE0F}", "a9"),
        // …except the eye in speech bubble, whose Twemoji file has none.
        (
            "\u{1F441}\u{FE0F}\u{200D}\u{1F5E8}\u{FE0F}",
            "1f441-200d-1f5e8",
        ),
        ("\u{1F441}\u{200D}\u{1F5E8}", "1f441-200d-1f5e8"),
        // Keycaps: no ZWJ, so FE0F goes.
        ("1\u{FE0F}\u{20E3}", "31-20e3"),
        ("", ""),
    ];
    for (surrogates, expected) in cases {
        assert_eq!(twemoji_codepoints(surrogates), expected, "{surrogates:?}");
    }
}

#[test]
fn twemoji_url_shape() {
    assert_eq!(
        twemoji_url("https://fluxerstatic.com", "\u{2764}\u{FE0F}"),
        "https://fluxerstatic.com/emoji/2764.svg?v=2"
    );
    // Trailing slashes on the endpoint are dropped, as `getStaticOrigin` does.
    assert_eq!(
        twemoji_url("https://static.example//", "\u{1F44D}\u{1F3FD}"),
        "https://static.example/emoji/1f44d-1f3fd.svg?v=2"
    );
}

#[test]
fn every_dataset_emoji_has_codepoints() {
    for emoji in dataset().all() {
        let cp = twemoji_codepoints(&emoji.surrogates);
        assert!(!cp.is_empty());
        assert!(
            cp.split('-')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_hexdigit()))
        );
    }
}
