//! Search ranks like the original's `EmojiSearchIndex` behind `Emoji.search`.
//!
//! The expected lists were produced by running the fork's own
//! `features/emoji/state/EmojiSearchIndex.ts` and `normalizeEmojiSearchQuery`
//! (`features/emoji/state/Emoji.ts`) over the same `emojis.json` with no frecency, count 12.

use flaxative_emoji::{MatchTier, dataset, match_tier, normalize_query, search, search_with};

fn names(query: &str, limit: usize) -> Vec<String> {
    search(query, limit)
        .into_iter()
        .map(|e| e.names[0].clone())
        .collect()
}

#[test]
fn search_ranks_exact_then_prefix_then_keyword() {
    let cases: &[(&str, &[&str])] = &[
        (
            "smile",
            &[
                "smile",
                "smile_cat",
                "smiley",
                "smiley_cat",
                "slight_smile",
                "sweat_smile",
                "blush",
                "face_exhaling",
                "face_with_spiral_eyes",
                "grimacing",
                "grin",
                "grinning",
            ],
        ),
        (
            "cat",
            &[
                "cat",
                "cat2",
                "black_cat",
                "crying_cat_face",
                "heart_eyes_cat",
                "joy_cat",
                "kissing_cat",
                "pouting_cat",
                "scream_cat",
                "smile_cat",
                "smiley_cat",
                "smirk_cat",
            ],
        ),
        ("thumbs up", &["thumbsup"]),
        ("+1", &["thumbsup"]),
        (
            ":heart:",
            &[
                "heart",
                "heart_decoration",
                "heart_exclamation",
                "heart_eyes",
                "heart_eyes_cat",
                "heart_hands",
                "heart_on_fire",
                "heartbeat",
                "heartpulse",
                "hearts",
                "anatomical_heart",
                "black_heart",
            ],
        ),
        ("sob", &["sob"]),
        (
            "tone",
            &["curling_stone", "gem", "headstone", "moyai", "rock"],
        ),
        ("pinata", &["piñata"]),
        (
            "?",
            &[
                "question",
                "grey_question",
                "interrobang",
                "man_raising_hand",
                "person_raising_hand",
                "woman_raising_hand",
            ],
        ),
        (
            "flag_f",
            &[
                "flag_fi", "flag_fj", "flag_fk", "flag_fm", "flag_fo", "flag_fr",
            ],
        ),
        (
            "SMILE",
            &[
                "smile",
                "smile_cat",
                "smiley",
                "smiley_cat",
                "slight_smile",
                "sweat_smile",
                "blush",
                "face_exhaling",
                "face_with_spiral_eyes",
                "grimacing",
                "grin",
                "grinning",
            ],
        ),
        ("zzzzz", &[]),
        (
            "",
            &[
                "grinning",
                "smiley",
                "smile",
                "grin",
                "laughing",
                "sweat_smile",
                "rofl",
                "joy",
                "slight_smile",
                "upside_down",
                "melting_face",
                "wink",
            ],
        ),
        (
            "1",
            &[
                "100",
                "1234",
                "one",
                "clock1",
                "clock10",
                "clock1030",
                "clock11",
                "clock1130",
                "clock12",
                "clock1230",
                "clock130",
                "keycap_ten",
            ],
        ),
        (
            "a",
            &[
                "a",
                "ab",
                "abacus",
                "abc",
                "abcd",
                "accept",
                "accordion",
                "adhesive_bandage",
                "adult",
                "aerial_tramway",
                "airplane",
                "airplane_arriving",
            ],
        ),
        (
            "face",
            &[
                "cowboy",
                "face_exhaling",
                "face_holding_back_tears",
                "face_in_clouds",
                "face_vomiting",
                "face_with_bags_under_eyes",
                "face_with_diagonal_mouth",
                "face_with_hand_over_mouth",
                "face_with_monocle",
                "face_with_open_eyes_and_hand_over_mouth",
                "face_with_peeking_eye",
                "face_with_raised_eyebrow",
            ],
        ),
        (
            "hand",
            &[
                "fingers_crossed",
                "hand_splayed",
                "hand_with_index_finger_and_thumb_crossed",
                "handbag",
                "handshake",
                "person_playing_handball",
                "call_me",
                "face_with_hand_over_mouth",
                "face_with_open_eyes_and_hand_over_mouth",
                "folding_hand_fan",
                "heart_hands",
                "leftwards_hand",
            ],
        ),
    ];
    for (query, expected) in cases {
        assert_eq!(names(query, 12), *expected, "query {query:?}");
    }
}

#[test]
fn tiers_never_go_backwards() {
    for query in ["s", "smi", "eye", "hand", "flag", "o", "heart"] {
        let normalized = normalize_query(query);
        let results = search(query, 0);
        assert!(!results.is_empty());
        let tiers: Vec<MatchTier> = results
            .iter()
            .map(|e| {
                let names: Vec<&str> = e.names.iter().map(String::as_str).collect();
                let keywords: Vec<&str> = e.keywords.iter().map(String::as_str).collect();
                match_tier(&names, &keywords, &normalized).expect("every result matches")
            })
            .collect();
        assert!(tiers.is_sorted(), "{query}: {tiers:?}");
    }
}

#[test]
fn match_tiers() {
    let q = |s: &str| normalize_query(s);
    assert_eq!(
        match_tier(&["smile"], &[], &q("smile")),
        Some(MatchTier::ExactName)
    );
    assert_eq!(
        match_tier(&["smiley"], &[], &q("smile")),
        Some(MatchTier::NameStartsWith)
    );
    assert_eq!(
        match_tier(&["sweat_smile"], &[], &q("smile")),
        Some(MatchTier::NameBoundary)
    );
    // A trailing plural `s` still counts as a boundary.
    assert_eq!(
        match_tier(&["big_cats"], &[], &q("cat")),
        Some(MatchTier::NameBoundary)
    );
    // In camel-case custom emoji names, a capital after the match is a boundary; the
    // capital starting the match is not (the original checks the character before it).
    assert_eq!(
        match_tier(&["my_pogChamp"], &[], &q("pog")),
        Some(MatchTier::NameBoundary)
    );
    assert_eq!(
        match_tier(&["pogChamp"], &[], &q("champ")),
        Some(MatchTier::NameContains)
    );
    assert_eq!(
        match_tier(&["scatter"], &[], &q("cat")),
        Some(MatchTier::NameContains)
    );
    assert_eq!(
        match_tier(&["x"], &["catty"], &q("cat")),
        Some(MatchTier::KeywordStartsWith)
    );
    assert_eq!(
        match_tier(&["x"], &["bobcat"], &q("cat")),
        Some(MatchTier::KeywordContains)
    );
    assert_eq!(match_tier(&["x"], &["dog"], &q("cat")), None);
}

#[test]
fn query_normalisation() {
    assert_eq!(normalize_query("  :Thumbs Up:: "), "thumbs_up");
    assert_eq!(normalize_query("!!"), "bangbang");
    assert_eq!(normalize_query("-1"), "thumbsdown");
    assert_eq!(normalize_query(":::"), "");
}

#[test]
fn limits_and_frecency() {
    assert_eq!(search("smile", 3).len(), 3);
    assert_eq!(search("", 0).len(), dataset().all().len());
    assert!(search("smile", 0).len() > 12);

    // Within a tier, a higher frecency score goes first; tiers still win over frecency.
    let boosted = search_with("smile", 4, |e| {
        if e.names[0] == "smiley_cat" { 5.0 } else { 0.0 }
    });
    let boosted: Vec<&str> = boosted.iter().map(|e| e.names[0].as_str()).collect();
    assert_eq!(boosted, ["smile", "smiley_cat", "smile_cat", "smiley"]);
}
