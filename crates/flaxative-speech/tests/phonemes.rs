//! The Kokoro text pipeline against the fork's (read aloud plan Task 5): pure steps without
//! eSpeak NG, then the whole pipeline with the pinned eSpeak NG (`FLUXER_ESPEAK_NG_DIR`, set by
//! `cargo xtask ci`) byte for byte against `fixtures/kokoro/phonemes.json`, which the fork's
//! TypeScript wrote with `phonemizer` 1.2.1 (`tools/kokoro-fixtures`).

use std::path::PathBuf;

use flaxative_speech::espeak::{Espeak, ffi_text};
use flaxative_speech::kokoro::text::{
    Accent, MAX_PHONEMES, Piece, chunk_phonemes, normalize, phoneme_string, phonemize, postprocess,
    split, tokens,
};
use flaxative_speech::kokoro::vocab::VOCAB;
use proptest::prelude::*;
use serde_json::Value;

const FIXTURES: &str = include_str!("../../../fixtures/kokoro/phonemes.json");

fn fixtures() -> Vec<Value> {
    let value: Value = serde_json::from_str(FIXTURES).expect("the fixture parses");
    value["fixtures"]
        .as_array()
        .expect("a fixtures array")
        .clone()
}

fn espeak() -> &'static Espeak {
    let dir = std::env::var_os("FLUXER_ESPEAK_NG_DIR").expect(
        "FLUXER_ESPEAK_NG_DIR: run under `cargo xtask ci` or `eval \"$(cargo xtask espeak-ng env)\"`",
    );
    Espeak::init(&PathBuf::from(dir)).expect("eSpeak NG initialises with the pinned data")
}

fn accent(language: &str) -> Accent {
    match language {
        "en-gb" => Accent::Uk,
        _ => Accent::Us,
    }
}

#[test]
fn normalize_cases() {
    for fixture in fixtures() {
        let text = fixture["text"].as_str().unwrap();
        assert_eq!(
            normalize(text),
            fixture["normalized"].as_str().unwrap(),
            "normalised form of fixture {:?}",
            fixture["text"]
                .as_str()
                .map(|t| t.chars().take(20).collect::<String>())
        );
    }
    // The cases the plan names, by their meaning.
    assert_eq!(normalize("$3.50"), "3 dollars and 50 cents");
    assert_eq!(normalize("£2.01"), "2 pounds and 1 penny");
    assert_eq!(normalize("$1"), "1 dollar");
    assert_eq!(normalize("1985"), "19 85");
    assert_eq!(normalize("2000s"), "2000s");
    assert_eq!(normalize("1900s"), "19 hundreds");
    assert_eq!(normalize("10:05"), "10 oh 5");
    assert_eq!(normalize("9:00"), "9 o'clock");
    assert_eq!(normalize("1-2"), "1 to 2");
    assert_eq!(normalize("Dr. Who"), "Doctor Who");
    assert_eq!(normalize("1,000"), "1000");
    assert_eq!(normalize("3.14"), "3 point 1 4");
    assert_eq!(normalize("U.S.A."), "U-S-A.");
    assert_eq!(normalize("CEO's"), "CEO's", "after a vowel: kept");
    assert_eq!(normalize("ABCs"), "ABC'S");
    assert_eq!(
        normalize("\u{2018}hi\u{2019} \u{201c}yo\u{201d}"),
        "'hi' \"yo\""
    );
    assert_eq!(normalize("a (b) c"), "a «b» c");
    assert_eq!(normalize("a\tb  \u{a0}c"), "a b c");
}

#[test]
fn split_keeps_punctuation_runs() {
    assert_eq!(
        split("Hi, there! ok"),
        vec![
            Piece::Text("Hi".to_owned()),
            Piece::Punct(", ".to_owned()),
            Piece::Text("there".to_owned()),
            Piece::Punct("! ".to_owned()),
            Piece::Text("ok".to_owned()),
        ]
    );
    assert_eq!(split("a . . b").len(), 3);
    assert_eq!(split("...")[0], Piece::Punct("...".to_owned()));
    assert!(split("").is_empty());
}

#[test]
fn postprocess_cases() {
    assert_eq!(postprocess("kəkˈoːɹoʊ", Accent::Us), "kˈoʊkəɹoʊ");
    assert_eq!(postprocess("kəkˈɔːɹəʊ", Accent::Uk), "kˈəʊkəɹəʊ");
    assert_eq!(postprocess("ʲrxɬ", Accent::Us), "jɹkl");
    assert_eq!(postprocess("wʌnhˈʌndɹɪd", Accent::Us), "wʌn hˈʌndɹɪd");
    assert_eq!(postprocess("ɪt iz z.", Accent::Us), "ɪt izz.");
    assert_eq!(postprocess("a z", Accent::Us), "az");
    assert_eq!(postprocess("nˈaɪnti", Accent::Us), "nˈaɪndi");
    assert_eq!(postprocess("nˈaɪnti", Accent::Uk), "nˈaɪnti");
    assert_eq!(postprocess("nˈaɪntiːn", Accent::Us), "nˈaɪntiːn");
}

#[test]
fn vocab_has_114_symbols_and_pads() {
    assert_eq!(VOCAB.iter().filter(|(c, _)| *c != '$').count(), 114);
    assert_eq!(tokens(""), vec![0, 0]);
    assert_eq!(
        tokens("a\u{1F600}b"),
        vec![0, 43, 44, 0],
        "the emoji is dropped"
    );
    let ids: std::collections::BTreeSet<i64> = VOCAB.iter().map(|(_, id)| *id).collect();
    assert_eq!(ids.len(), VOCAB.len(), "ids are distinct");
}

#[test]
fn chunks_cut_at_a_space_past_half() {
    let long: String = std::iter::repeat_n("ab ", 400).collect();
    let chunks = chunk_phonemes(&long);
    assert!(chunks.iter().all(|c| c.chars().count() <= MAX_PHONEMES));
    assert_eq!(chunks.concat().replace(' ', ""), long.replace(' ', ""));
    let word: String = "a".repeat(1200);
    let chunks = chunk_phonemes(&word);
    assert_eq!(chunks.len(), 3);
    assert_eq!(chunks[0].chars().count(), MAX_PHONEMES);
}

/// The first symbol where `actual` and `expected` part, with a little context.
fn diff(actual: &str, expected: &str) -> String {
    let a: Vec<char> = actual.chars().collect();
    let e: Vec<char> = expected.chars().collect();
    let at = a
        .iter()
        .zip(&e)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(e.len()));
    let window = |v: &[char]| -> String {
        v[at.saturating_sub(8)..(at + 8).min(v.len())]
            .iter()
            .map(|c| format!("{c}(U+{:04X})", u32::from(*c)))
            .collect::<Vec<_>>()
            .join(" ")
    };
    format!(
        "first difference at symbol {at} (lengths {} / {}):\n  got      {}\n  expected {}",
        a.len(),
        e.len(),
        window(&a),
        window(&e)
    )
}

#[test]
fn matches_kokoro_js() {
    let espeak = espeak();
    let mut failures = Vec::new();
    for fixture in fixtures() {
        let text = fixture["text"].as_str().unwrap();
        let language = fixture["language"].as_str().unwrap();
        let expected = fixture["phonemes"].as_str().unwrap();
        let actual = phoneme_string(espeak, text, accent(language)).unwrap();
        if actual != expected {
            failures.push(format!(
                "{language} {:?}: {}",
                text.chars().take(24).collect::<String>(),
                diff(&actual, expected)
            ));
            continue;
        }
        let chunks = phonemize(espeak, text, accent(language)).unwrap();
        let expected_chunks: Vec<String> = fixture["chunks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(chunks, expected_chunks, "chunks of {language} fixture");
        let ids: Vec<Vec<i64>> = chunks.iter().map(|c| tokens(c)).collect();
        let expected_ids: Vec<Vec<i64>> = fixture["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                t.as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_i64().unwrap())
                    .collect()
            })
            .collect();
        assert_eq!(ids, expected_ids, "tokens of {language} fixture");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn nul_and_controls_are_stripped_before_ffi() {
    assert_eq!(ffi_text("a\0b\u{7}c\u{85}").to_str().unwrap(), "abc");
    assert_eq!(ffi_text("a\nb\tc").to_str().unwrap(), "a\nb\tc");
    let _ = phonemize(espeak(), "a\0b\u{7}c\u{85}", Accent::Us).unwrap();
}

fn check_hostile(text: &str) {
    let chunks = phonemize(espeak(), text, Accent::Us).expect("phonemize returns Ok");
    for chunk in &chunks {
        assert!(chunk.chars().count() <= MAX_PHONEMES);
        assert!(!chunk.is_empty());
    }
}

#[test]
fn hostile_fixed_cases_never_panic() {
    let cases = [
        "a".repeat(4000),
        "\u{200f}\u{202e}abc\u{202c}".to_owned(),
        format!("e{}", "\u{301}".repeat(200)),
        "สวัสดีครับ".to_owned(),
        "!?.,;:…—".repeat(50),
        "😀🎉🔥".repeat(100),
        "1".repeat(4000),
        "$".repeat(1000) + "9",
        String::new(),
    ];
    for case in &cases {
        check_hostile(case);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    #[test]
    fn hostile_text_never_panics(text in ".{0,4000}") {
        check_hostile(&text);
    }
}

/// Text in a script eSpeak NG switches language for (it loads that language's dictionary).
/// With a pruned data set this read freed memory and crashed (SIGSEGV, found by
/// `hostile_text_never_panics`); the whole data set ships since revision 2.
#[test]
fn other_scripts_never_crash() {
    for text in [
        "আমি বাংলায় গান গাই",
        "తెలుగు",
        "தமிழ்",
        "ગુજરાતી",
        "ಕನ್ನಡ",
        "മലയാളം",
        "සිංහල",
        "Հայերեն",
        "ქართული",
        "አማርኛ",
        "ਪੰਜਾਬੀ",
        "ଓଡ଼ିଆ",
        "ລາວ",
        "ကမ္ဘာ",
        "ខ្មែរ",
        "བོད",
    ] {
        for accent in [Accent::Us, Accent::Uk] {
            for _ in 0..5 {
                check_hostile(text);
                let _ = phonemize(espeak(), text, accent).unwrap();
            }
        }
    }
}
