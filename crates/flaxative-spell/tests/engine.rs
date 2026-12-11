//! The engine over the bundled English dictionary and small inline ones; no file is read
//! and nothing is downloaded.

use flaxative_spell::{
    BUILT_IN_WORDS, BUNDLED_AFF, BUNDLED_DIC, BUNDLED_PACKAGE, Checker, Dictionary, LANGUAGES,
    MAX_SUGGESTIONS, PACKAGES, english, language_for, package_for,
};
use sha2::{Digest, Sha256};

fn english_checker() -> Checker {
    Checker::new(vec![english().clone()], Vec::<String>::new())
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn misspelled_words(checker: &Checker, text: &str) -> Vec<String> {
    checker
        .misspelled(text)
        .into_iter()
        .map(|range| text[range].to_owned())
        .collect()
}

#[test]
fn english_accepts_and_rejects() {
    let checker = english_checker();
    for word in [
        "the",
        "receive",
        "Receive",
        "RECEIVE",
        "dictionaries",
        "don't",
        "don’t",
        "London",
    ] {
        assert!(checker.is_correct(word), "{word} rejected");
    }
    for word in ["recieve", "teh", "definately", "seperate", "wierd"] {
        assert!(!checker.is_correct(word), "{word} accepted");
    }
    assert_eq!(
        misspelled_words(&checker, "I recieve teh message, don't worry."),
        ["recieve", "teh"]
    );
}

#[test]
fn any_dictionary_accepting_is_correct() {
    let french = Dictionary::parse("SET UTF-8\n", "2\nbonjour\nmerci\n").expect("parses");
    let checker = Checker::new(vec![english().clone(), french], Vec::<String>::new());
    assert!(checker.misspelled("hello bonjour merci thanks").is_empty());
    assert_eq!(misspelled_words(&checker, "bonjuor hello"), ["bonjuor"]);

    let nothing = Checker::new(Vec::new(), Vec::<String>::new());
    assert!(!nothing.has_dictionaries());
    assert!(
        nothing.misspelled("qwzx recieve").is_empty(),
        "no dictionary, no squiggle"
    );
    assert!(nothing.suggest("recieve").is_empty());
}

#[test]
fn personal_and_built_in_words_are_accepted() {
    let checker = Checker::new(vec![english().clone()], ["flaxify", "  ", "iPhoneX"]);
    for word in BUILT_IN_WORDS {
        assert!(checker.is_correct(word), "{word}");
    }
    for word in [
        "FLUXER", "flaxify", "Flaxify", "FLAXIFY", "iPhoneX", "IPHONEX",
    ] {
        assert!(checker.is_correct(word), "{word}");
    }
    assert!(!checker.is_correct("flaxifyy"));
    assert!(
        !checker.is_correct("hampus"),
        "a capitalised word is not accepted in lower case"
    );
    assert!(misspelled_words(&checker, "Fluxer and Flaxative flaxify it").is_empty());
}

#[test]
fn suggest_returns_at_most_twelve_deduplicated() {
    let single = english_checker();
    let first = single.suggest("recieve");
    assert!(first.iter().take(6).any(|s| s == "receive"), "{first:?}");

    let doubled = Checker::new(
        vec![english().clone(), english().clone()],
        Vec::<String>::new(),
    );
    for word in ["recieve", "teh", "aaa", "thier", "ot"] {
        let suggestions = doubled.suggest(word);
        assert!(
            suggestions.len() <= MAX_SUGGESTIONS,
            "{word}: {suggestions:?}"
        );
        let mut unique = suggestions.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), suggestions.len(), "{word}: {suggestions:?}");
        assert_eq!(suggestions, single.suggest(word), "{word}");
    }
}

#[test]
fn table_has_39_packages_and_43_tags() {
    // The plan and the spec say 44 tags; the original's `BUNDLED_DICTIONARIES` lists 43.
    assert_eq!(PACKAGES.len(), 39);
    assert_eq!(LANGUAGES.len(), 43);
    for language in &LANGUAGES {
        assert!(
            PACKAGES.iter().any(|p| p.name == language.package),
            "{} has no package",
            language.tag
        );
    }
    for package in &PACKAGES {
        assert!(
            LANGUAGES.iter().any(|l| l.package == package.name),
            "{} has no tag",
            package.name
        );
        assert_eq!(package.aff.sha256.len(), 64);
        assert_eq!(package.dic.sha256.len(), 64);
    }
    let package = |tag: &str| package_for(tag).map(|p| p.name);
    assert_eq!(package("en-US"), Some("dictionary-en"));
    assert_eq!(package("en"), Some("dictionary-en"));
    assert_eq!(package("en-gb"), Some("dictionary-en-gb"));
    assert_eq!(package("en_GB"), Some("dictionary-en-gb"));
    assert_eq!(package("no"), Some("dictionary-nb"));
    assert_eq!(package("pt-BR"), Some("dictionary-pt"));
    assert_eq!(package("pt-PT"), Some("dictionary-pt-pt"));
    assert_eq!(package("de-AT"), Some("dictionary-de"));
    assert_eq!(package("sv-SE"), Some("dictionary-sv"));
    assert_eq!(package("ja"), None);
    assert_eq!(package(""), None);
    assert_eq!(language_for("fr").map(|l| l.native_name), Some("Français"));
}

#[test]
fn bundled_english_matches_the_table_hash() {
    let package = PACKAGES
        .iter()
        .find(|p| p.name == BUNDLED_PACKAGE)
        .expect("the bundled package is in the table");
    assert_eq!(package.version, "4.0.0");
    assert_eq!(BUNDLED_AFF.len() as u64, package.aff.size);
    assert_eq!(BUNDLED_DIC.len() as u64, package.dic.size);
    assert_eq!(hex(BUNDLED_AFF.as_bytes()), package.aff.sha256);
    assert_eq!(hex(BUNDLED_DIC.as_bytes()), package.dic.sha256);
    assert_eq!(english().dropped_lines(), 0);
}

#[test]
fn a_malformed_aff_is_an_error_not_a_panic() {
    for aff in [
        "SET UTF-8\nFLAG num\nSFX 0 N 1\nSFX 0 0 de .\n",
        "SET UTF-8\nSFX A Y many\n",
        "SET UTF-8\nFLAG hexadecimal\n",
        "SET UTF-8\nPFX A Y 2\nPFX A 0 re .\n",
        "SET UTF-8\nFLAG long\nSFX A Y 1\nSFX A 0 s .\n",
    ] {
        let error = Dictionary::parse(aff, "1\nword\n").expect_err(aff);
        assert!(!error.to_string().is_empty());
    }
}

#[test]
fn a_malformed_dic_line_is_dropped() {
    let aff = "SET UTF-8\nFLAG num\nSFX 1 Y 1\nSFX 1 0 s .\n";
    let dictionary = Dictionary::parse(aff, "3\ncat/1\n\"A/S\"\ndog\n").expect("parses");
    assert_eq!(dictionary.dropped_lines(), 1);
    assert!(dictionary.check("cats"));
    assert!(dictionary.check("dog"));

    let hopeless: String = std::iter::once("100\n".to_owned())
        .chain((0..100).map(|i| format!("w{i}/x\n")))
        .collect();
    assert!(
        Dictionary::parse(aff, &hopeless).is_err(),
        "gives up after MAX_DROPPED_LINES"
    );
}

proptest::proptest! {
    #[test]
    fn arbitrary_files_never_panic(aff in "(SET UTF-8\n)?((FLAG|SFX|PFX|REP|TRY|KEY|COMPOUNDRULE|AF|BREAK) [ -~]{0,20}\n){0,8}", dic in "[0-9]{0,3}\n([ -~]{0,12}\n){0,6}") {
        let _ = Dictionary::parse(&aff, &dic);
    }
}
