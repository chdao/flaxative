//! "Detect while typing".

use flaxative_spell::{DETECT_MAX_CHARS, detect, detect_preferring};

const ENGLISH: &str =
    "I think we should meet tomorrow morning to talk about the new plan for the house.";
const FRENCH: &str = "Je pense que nous devrions nous retrouver demain matin pour parler du nouveau projet de la maison.";
const GERMAN: &str = "Ich denke, wir sollten uns morgen früh treffen, um über den neuen Plan für das Haus zu sprechen.";
const ALL: [&str; 6] = ["en-US", "en-GB", "fr", "de", "es", "it"];

#[test]
fn detect_among_available_only() {
    assert_eq!(detect(ENGLISH, &ALL), Some("en-US"));
    assert_eq!(detect(FRENCH, &ALL), Some("fr"));
    assert_eq!(detect(GERMAN, &ALL), Some("de"));
    assert_ne!(detect(ENGLISH, &["fr", "de"]), Some("en-US"));
    assert!(matches!(
        detect(ENGLISH, &["fr", "de"]),
        None | Some("fr" | "de")
    ));
    assert_eq!(detect(FRENCH, &[]), None);
    assert_eq!(
        detect(FRENCH, &["ja", "zh-CN"]),
        None,
        "no dictionary, no detection"
    );
    assert_eq!(
        detect(FRENCH, &["is", "gl"]),
        None,
        "languages whatlang cannot detect"
    );
    assert_eq!(detect(ENGLISH, &["en"]), Some("en-US"));
    assert_eq!(detect(GERMAN, &["de-AT", "fr"]), Some("de"));
}

#[test]
fn detect_needs_three_characters_and_reads_2000() {
    assert_eq!(detect("", &ALL), None);
    assert_eq!(detect("hi", &ALL), None);
    assert_eq!(detect("hi 12 34 :) `code`", &ALL), None);

    let mut english = String::new();
    while english.chars().count() < DETECT_MAX_CHARS {
        english.push_str(ENGLISH);
        english.push(' ');
    }
    let french = FRENCH.repeat(60);
    assert_eq!(detect(&format!("{english}{french}"), &ALL), Some("en-US"));
    assert_eq!(detect(&format!("{}{french}", ENGLISH), &ALL), Some("fr"));
    assert_eq!(
        detect(
            &format!("https://example.com/the/plan/house `the house` {FRENCH}"),
            &ALL
        ),
        Some("fr"),
        "links and code do not count"
    );
}

#[test]
fn english_prefers_en_gb_when_asked() {
    assert_eq!(detect_preferring(ENGLISH, &ALL, &["en-GB"]), Some("en-GB"));
    assert_eq!(
        detect_preferring(ENGLISH, &ALL, &["fr-FR", "en-GB"]),
        Some("en-GB")
    );
    assert_eq!(detect_preferring(ENGLISH, &ALL, &["en-US"]), Some("en-US"));
    assert_eq!(detect_preferring(ENGLISH, &ALL, &["en-AU"]), Some("en-US"));
    assert_eq!(
        detect_preferring(ENGLISH, &["en-US", "fr"], &["en-GB"]),
        Some("en-US")
    );
    assert_eq!(
        detect_preferring(ENGLISH, &["en-GB", "fr"], &[]),
        Some("en-GB")
    );
    assert_eq!(
        detect_preferring(
            "Eu acho que devemos nos encontrar amanhã de manhã para falar sobre o novo projeto da casa.",
            &["pt-BR", "pt-PT", "fr"],
            &["pt-PT"]
        ),
        Some("pt-PT")
    );
}
