//! English does not move (spec §10, guard 1), and the language of one thread is not another's
//! (spec §5.2).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Barrier, LazyLock};
use std::thread;

use flaxative_i18n::{
    Catalogue, Direction, LOCALES, SOURCE, direction, language, lookup, msg, po, t, tc,
    with_catalogue, with_language,
};
use proptest::prelude::*;

static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_po(include_str!("data/fr.po")).expect("the test catalogue parses")
});

fn same(a: &str, b: &str) -> bool {
    std::ptr::eq(a, b)
}

#[test]
fn english_is_identity() {
    assert_eq!(language(), SOURCE);
    assert_eq!(direction(), Direction::Ltr);
    for source in [
        msg!("Settings"),
        msg!("Delete"),
        "",
        "⟦x⟧",
        "{count, plural, one {#} other {#}}",
    ] {
        assert!(same(t(source), source), "t({source:?})");
        assert!(
            same(tc("keyboard-key-name", source), source),
            "tc({source:?})"
        );
        assert_eq!(lookup(None, source), None);
    }
    // Every message the client knows, and every locale's English name.
    let pot = po::parse(include_str!("../locales/source.pot")).expect("source.pot parses");
    for entry in pot {
        let source: &'static str = Box::leak(entry.source.into_boxed_str());
        match entry.context {
            Some(context) => {
                let context: &'static str = Box::leak(context.into_boxed_str());
                assert!(same(tc(context, source), source), "{context}: {source:?}");
            }
            None => assert!(same(t(source), source), "{source:?}"),
        }
    }
    for locale in LOCALES {
        assert!(same(t(locale.english_name), locale.english_name));
    }
    // English is English inside `with_language` too.
    with_language("en-US", || {
        assert!(same(t(msg!("Settings")), "Settings"));
        assert_eq!(lookup(None, "Settings"), None);
    });
}

proptest! {
    #[test]
    fn english_is_identity_for_any_text(source in any::<String>(), context in any::<String>()) {
        let source: &'static str = Box::leak(source.into_boxed_str());
        let context: &'static str = Box::leak(context.into_boxed_str());
        prop_assert!(same(t(source), source));
        prop_assert!(same(tc(context, source), source));
        prop_assert_eq!(lookup(Some(context), source), None);
        prop_assert_eq!(lookup(None, source), None);
    }
}

#[test]
fn thread_override_does_not_leak() {
    let inside = Barrier::new(2);
    let checked = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            with_catalogue("fr", &FRENCH, || {
                assert_eq!(language(), "fr");
                assert_eq!(t("Settings"), "Réglages");
                inside.wait();
                // The other thread reads English while this one is French.
                checked.wait();
                assert_eq!(t("Settings"), "Réglages");
            });
            assert_eq!(language(), SOURCE);
            assert!(same(t("Settings"), "Settings"));
        });
        scope.spawn(|| {
            inside.wait();
            assert_eq!(language(), SOURCE);
            assert!(same(t("Settings"), "Settings"));
            assert_eq!(lookup(None, "Settings"), None);
            checked.wait();
        });
    });
    assert_eq!(language(), SOURCE);
}

#[test]
fn with_language_restores_on_panic() {
    let result = catch_unwind(|| with_language("fr", || panic!("inside")));
    assert!(result.is_err());
    assert_eq!(language(), SOURCE);

    with_language("de", || {
        let result = catch_unwind(AssertUnwindSafe(|| {
            with_catalogue("fr", &FRENCH, || {
                assert_eq!(t("Language"), "Langue");
                panic!("inside");
            })
        }));
        assert!(result.is_err());
        assert_eq!(language(), "de");
        let value = with_language("ar", || {
            assert_eq!(direction(), Direction::Rtl);
            7
        });
        assert_eq!(value, 7);
        assert_eq!(language(), "de");
    });
    assert_eq!(language(), SOURCE);
    assert!(same(t("Language"), "Language"));
}

#[test]
fn with_language_resolves_the_code() {
    with_language("fr-CA", || assert_eq!(language(), "fr"));
    with_language("zh-Hant-HK", || assert_eq!(language(), "zh-TW"));
    // Anything else is English.
    with_language("xx", || assert_eq!(language(), SOURCE));
    with_language("", || assert_eq!(language(), SOURCE));
}
