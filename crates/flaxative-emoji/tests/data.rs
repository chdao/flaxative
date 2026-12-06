//! The vendored dataset: lookups, categories, skin tones, emoticons and the jumbo rule.

use std::borrow::Cow;

use flaxative_emoji::{Category, JumboToken, SkinTone, dataset, emoticon_at, is_jumbo};

#[test]
fn every_surrogate_maps_back_to_its_first_name() {
    let data = dataset();
    assert_eq!(data.all().len(), 1940);
    for emoji in data.all() {
        let found = data
            .by_surrogate(&emoji.surrogates)
            .unwrap_or_else(|| panic!("{} has no surrogate entry", emoji.names[0]));
        assert_eq!(found.names[0], emoji.names[0]);
        // FE0F is ignored on lookup, as the original's canonical surrogate map does.
        let bare: String = emoji
            .surrogates
            .chars()
            .filter(|&c| c != '\u{FE0F}')
            .collect();
        assert_eq!(
            data.by_surrogate(&bare).map(|e| &e.names[0]),
            Some(&emoji.names[0])
        );
        // Skin-toned variants resolve to their base emoji.
        for skin in &emoji.skins {
            assert_eq!(
                data.by_surrogate(&skin.surrogates).map(|e| &e.names[0]),
                Some(&emoji.names[0])
            );
        }
    }
    assert_eq!(
        data.by_surrogate("\u{2764}").map(|e| e.names()[0].as_str()),
        Some("heart")
    );
    assert!(data.by_surrogate("a").is_none());
    assert!(data.by_surrogate("").is_none());
}

#[test]
fn names_and_aliases_resolve() {
    let data = dataset();
    for name in ["thumbsup", "+1", "thumbs_up", "thumbup"] {
        assert_eq!(
            data.by_name(name).map(|e| e.surrogates()),
            Some("\u{1F44D}"),
            "{name}"
        );
    }
    assert_eq!(
        data.by_name("heart").map(|e| e.surrogates.as_str()),
        Some("\u{2764}\u{FE0F}")
    );
    assert_eq!(
        data.by_name("piñata").map(|e| e.category),
        Some(Category::Activity)
    );
    assert!(data.by_name("no_such_emoji").is_none());
    assert!(data.by_name("").is_none());

    let (wave, tone) = data
        .by_shortcode("wave::skin-tone-3")
        .expect("toned shortcode");
    assert_eq!(wave.names[0], "wave");
    assert_eq!(tone, SkinTone::Medium);
    assert_eq!(
        data.by_shortcode("wave").map(|(_, t)| t),
        Some(SkinTone::Default)
    );
    assert!(data.by_shortcode("wave::skin-tone-9").is_none());
}

#[test]
fn categories_in_original_order() {
    let data = dataset();
    let keys: Vec<&str> = Category::ALL.iter().map(|c| c.key()).collect();
    assert_eq!(
        keys,
        [
            "people", "nature", "food", "activity", "travel", "objects", "symbols", "flags"
        ]
    );
    let labels: Vec<&str> = Category::ALL.iter().map(|c| c.label()).collect();
    assert_eq!(
        labels,
        [
            "People",
            "Nature",
            "Food & drink",
            "Activities",
            "Travel & places",
            "Objects",
            "Symbols",
            "Flags"
        ]
    );
    let icons: Vec<&str> = Category::ALL.iter().map(|c| c.icon_name()).collect();
    assert_eq!(
        icons,
        [
            "Smiley",
            "Leaf",
            "BowlFood",
            "GameController",
            "Bicycle",
            "Magnet",
            "Heart",
            "Flag"
        ]
    );

    let expected = [
        (Category::People, 559, "grinning", "fingerprint"),
        (Category::Nature, 160, "monkey_face", "leafless_tree"),
        (Category::Food, 131, "grapes", "amphora"),
        (Category::Activity, 85, "jack_o_lantern", "knot"),
        (Category::Travel, 219, "earth_africa", "ocean"),
        (Category::Objects, 266, "eyeglasses", "identification_card"),
        (Category::Symbols, 250, "atm", "regional_indicator_a"),
        (Category::Flags, 270, "checkered_flag", "wales"),
    ];
    let mut flat = Vec::new();
    for (category, len, first, last) in expected {
        let emojis = data.in_category(category);
        assert_eq!(emojis.len(), len, "{category:?}");
        assert_eq!(emojis[0].names[0], first);
        assert_eq!(emojis[len - 1].names[0], last);
        assert!(emojis.iter().all(|e| e.category() == category));
        flat.extend(emojis.iter().map(|e| e.names[0].clone()));
        assert_eq!(Category::from_key(category.key()), Some(category));
    }
    let all: Vec<String> = data.all().iter().map(|e| e.names[0].clone()).collect();
    assert_eq!(flat, all, "all() is the categories concatenated in order");
}

#[test]
fn skin_tone_variants() {
    let data = dataset();
    let thumbs = data.by_name("thumbsup").unwrap();
    assert_eq!(
        thumbs.with_skin(SkinTone::Default),
        Cow::Borrowed("\u{1F44D}")
    );
    let modifiers = [
        "\u{1F3FB}",
        "\u{1F3FC}",
        "\u{1F3FD}",
        "\u{1F3FE}",
        "\u{1F3FF}",
    ];
    let tones = [
        SkinTone::Light,
        SkinTone::MediumLight,
        SkinTone::Medium,
        SkinTone::MediumDark,
        SkinTone::Dark,
    ];
    for (tone, modifier) in tones.into_iter().zip(modifiers) {
        assert_eq!(thumbs.with_skin(tone), format!("\u{1F44D}{modifier}"));
        assert_eq!(tone.modifier(), Some(modifier));
        assert_eq!(SkinTone::from_modifier(modifier), Some(tone));
    }
    assert_eq!(SkinTone::Default.modifier(), None);
    assert_eq!(SkinTone::from_modifier(""), Some(SkinTone::Default));
    assert_eq!(SkinTone::from_modifier("x"), None);
    assert_eq!(SkinTone::ALL.len(), 6);
    assert_eq!(SkinTone::ALL[0], SkinTone::Default);

    let diversity = thumbs.diversity().expect("thumbsup has skin tones");
    assert_eq!(diversity[2], "\u{1F44D}\u{1F3FD}");

    // An emoji without skin tones keeps its surrogates for every tone.
    let grinning = data.by_name("grinning").unwrap();
    assert!(grinning.diversity().is_none());
    assert_eq!(grinning.with_skin(SkinTone::Dark), "\u{1F600}");

    // Multi-person emoji list 25 combinations; the first five are the uniform tones.
    let holding = data.by_name("people_holding_hands").unwrap();
    assert_eq!(holding.skins.len(), 25);
    assert_eq!(
        holding.with_skin(SkinTone::Light),
        "\u{1F9D1}\u{1F3FB}\u{200D}\u{1F91D}\u{200D}\u{1F9D1}\u{1F3FB}"
    );

    let with_skins = data
        .all()
        .iter()
        .filter(|e| e.diversity().is_some())
        .count();
    assert_eq!(with_skins, 330);
}

#[test]
fn emoticons_match_original_list() {
    let shortcuts = dataset().shortcuts();
    assert_eq!(shortcuts.len(), 128);
    assert_eq!(shortcuts[0], (">:(".to_owned(), "angry".to_owned()));
    assert_eq!(shortcuts[127], (";-)".to_owned(), "wink".to_owned()));
    for (text, name) in shortcuts {
        assert!(
            dataset().by_name(name).is_some(),
            "{text} -> {name} names a real emoji"
        );
    }

    assert_eq!(emoticon_at(":)"), Some(("slight_smile", 2)));
    assert_eq!(emoticon_at(":) and more"), Some(("slight_smile", 2)));
    assert_eq!(emoticon_at(":-D"), Some(("smile", 3)));
    assert_eq!(emoticon_at("<3"), Some(("heart", 2)));
    assert_eq!(emoticon_at("\u{2661}"), Some(("heart", 3)));
    assert_eq!(emoticon_at(">:("), Some(("angry", 3)));
    assert_eq!(emoticon_at(":'("), Some(("cry", 3)));
    assert_eq!(emoticon_at(":,'("), Some(("sob", 4)));
    assert_eq!(emoticon_at("O:)"), Some(("innocent", 3)));
    assert_eq!(emoticon_at(";)"), Some(("wink", 2)));
    // Anchored at the start, as the original's `^(…)` pattern.
    assert_eq!(emoticon_at(" :)"), None);
    assert_eq!(emoticon_at("hello"), None);
    assert_eq!(emoticon_at(""), None);
    assert_eq!(emoticon_at(":"), None);
}

#[test]
fn jumbo_rule_30_and_text() {
    use JumboToken::{Emoji, Other, Text};
    assert!(is_jumbo([Emoji]));
    assert!(is_jumbo([Emoji, Text(" "), Emoji, Text("\n\t "), Emoji]));
    assert!(is_jumbo(std::iter::repeat_n(Emoji, 30)));
    assert!(!is_jumbo(std::iter::repeat_n(Emoji, 31)));
    assert!(!is_jumbo([Emoji, Text(" hi")]));
    assert!(!is_jumbo([Emoji, Other]));
    assert!(!is_jumbo([]));
    assert!(!is_jumbo([Text("   ")]));
    // A text node that starts with a shortcode counts as an emoji (JumboDetector.ts).
    assert!(is_jumbo([Text(":unknown_custom:")]));
    assert!(is_jumbo([Text(":wave::skin-tone-2:"), Emoji]));
    assert!(!is_jumbo([Text(": not:")]));
    assert!(!is_jumbo([Text("::")]));
    // 29 emoji plus one shortcode text is 30; one more is too many.
    let mut tokens: Vec<JumboToken<'_>> = std::iter::repeat_n(Emoji, 29).collect();
    tokens.push(Text(":x:"));
    assert!(is_jumbo(tokens.clone()));
    tokens.push(Emoji);
    assert!(!is_jumbo(tokens));
}

/// Parsing the embedded JSON is cheap enough to do lazily on first use (spec §7). Timing is only
/// meaningful in release builds, so the test exists only there: as an `#[ignore]`d debug test it
/// ran in `cargo xtask ci`'s `--ignored` pass and failed on the shared Linux runner (run 221).
#[cfg(not(debug_assertions))]
#[test]
fn dataset_loads_fast() {
    let start = std::time::Instant::now();
    let data = flaxative_emoji::Dataset::embedded();
    let elapsed = start.elapsed();
    assert_eq!(data.all().len(), 1940);
    assert!(elapsed.as_millis() < 50, "dataset took {elapsed:?} to load");
}
