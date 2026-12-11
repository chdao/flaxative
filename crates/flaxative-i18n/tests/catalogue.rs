//! The catalogues: PO files, the build's table, lookups and the pseudo-locale (spec §5.4,
//! §10).

use std::sync::LazyLock;

use flaxative_i18n::po::{self, Entry};
use flaxative_i18n::{
    Catalogue, LOCALES, PSEUDO, SOURCE, find_locale, language, lookup, msg, t, tc, with_catalogue,
    with_language,
};

/// Entries of the original's French catalogue (`tests/data/fr.po`).
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_po(include_str!("data/fr.po")).expect("the test catalogue parses")
});

fn same(a: &str, b: &str) -> bool {
    std::ptr::eq(a, b)
}

fn entry(context: Option<&str>, source: &str, translation: &str) -> Entry {
    Entry {
        context: context.map(str::to_owned),
        source: source.to_owned(),
        translation: translation.to_owned(),
    }
}

#[test]
fn french_looks_up_and_context_separates() {
    with_catalogue("fr", &FRENCH, || {
        assert_eq!(language(), "fr");
        assert_eq!(t(msg!("Settings")), "Réglages");
        assert_eq!(t(msg!("(edited)")), "(modifié)");
        assert_eq!(
            t(msg!("\"{label}\" was saved but could not be loaded back.")),
            // The original writes no-break spaces inside the guillemets.
            "«\u{a0}{label}\u{a0}» a été enregistré mais n’a pas pu être rechargé."
        );
        assert_eq!(
            t(msg!("Appends ¯\\_(ツ)_/¯ to your message.")),
            "Ajoute ¯\\_(ツ)_/¯ à votre message."
        );
        // One English text, several messages.
        assert_eq!(t(msg!("Delete")), "Supprimer");
        assert_eq!(
            tc(
                "keyboard-key-name",
                msg!(ctx: "keyboard-key-name", "Delete")
            ),
            "Suppr"
        );
        assert_eq!(t("Home"), "Accueil");
        assert_eq!(tc("keyboard-key-name", "Home"), "Début");
        assert_eq!(t("Accept"), "Accepter");
        assert_eq!(tc("incoming-call-action", "Accept"), "Répondre");
        // Sources that are not 'static.
        let built = String::from("Lang") + "uage";
        assert_eq!(lookup(None, &built), Some("Langue"));
        assert_eq!(lookup(Some("keyboard-key-name"), "Home"), Some("Début"));
        // A translation is the same pointer every time.
        assert!(same(t("Settings"), t("Settings")));
    });
    assert_eq!(FRENCH.get(None, "Settings"), Some("Réglages"));
    assert_eq!(
        FRENCH.get(Some("keyboard-key-name"), "Delete"),
        Some("Suppr")
    );
    assert_eq!(FRENCH.len(), 13);
}

#[test]
fn missing_translation_is_the_source() {
    with_catalogue("fr", &FRENCH, || {
        let source = msg!("Voice and video");
        assert!(same(t(source), source));
        assert_eq!(lookup(None, source), None);
        // A context the catalogue lacks does not fall back to the message without one.
        assert!(same(tc("some-other-context", "Delete"), "Delete"));
        assert_eq!(lookup(Some("some-other-context"), "Delete"), None);
        // A context-only message is not found without its context.
        let only_ctx = Catalogue::from_entries([entry(Some("ctx"), "Mute", "Muet")]);
        assert_eq!(only_ctx.get(None, "Mute"), None);
    });
    // The embedded catalogues lack it too.
    let unknown = "A text no catalogue has (flaxative-i18n's tests)";
    for locale in LOCALES {
        with_language(locale.code, || {
            assert!(same(t(unknown), unknown), "{}", locale.code);
            assert!(
                same(tc("no-such-context", unknown), unknown),
                "{}",
                locale.code
            );
        });
    }
}

#[test]
fn po_parser_reads_multiline_and_escapes() {
    let text = r#"# translator comment
#. extracted comment
#: src/some/File.tsx
msgid ""
msgstr ""
"Language: fr\n"
"Plural-Forms: \n"

#: src/a.ts
msgctxt "a-"
"context"
msgid ""
"Line one\n"
"line two, \"quoted\", a tab\there"
msgstr "Ligne un\n"
"ligne deux, « citée », \\ et une tabulation\there"

msgid "Plain"
msgstr "Simple"

#, fuzzy
msgid "Fuzzy"
msgstr "Approximatif"

msgid "One file"
msgid_plural "{n} files"
msgstr[0] "Un fichier"
msgstr[1] "{n} fichiers"

#~ msgid "Obsolete"
#~ msgstr "Obsolète"

msgid "Untranslated"
msgstr ""
"#;
    let entries = po::parse(text).expect("parses");
    assert_eq!(
        entries,
        [
            entry(
                Some("a-context"),
                "Line one\nline two, \"quoted\", a tab\there",
                "Ligne un\nligne deux, « citée », \\ et une tabulation\there",
            ),
            entry(None, "Plain", "Simple"),
            entry(None, "Untranslated", ""),
        ]
    );

    // Errors name the line.
    let error = po::parse("msgid \"a\"\nmsgstr \"b\\q\"\n").expect_err("unknown escape");
    assert_eq!(error.line, 2);
    let error = po::parse("msgid \"a\"\nmsgstr b\n").expect_err("unquoted");
    assert_eq!(error.line, 2);
    let error = po::parse("msgid \"a\"\n").expect_err("no msgstr");
    assert_eq!(error.line, 1);
    let error = po::parse("\"stray\"\n").expect_err("stray string");
    assert_eq!(error.line, 1);
    let error = po::parse("msgid \"a\"\nmsgstr \"x\" \"y\"\n").expect_err("two strings");
    assert_eq!(error.line, 2);
    let error = po::parse("msgfoo \"a\"\n").expect_err("unknown keyword");
    assert_eq!(error.line, 1);
    assert!(Catalogue::from_po("msgid \"a\"\nmsgstr \"b\n").is_err());

    // The original's own catalogue file reads.
    let fr = po::parse(include_str!("data/fr.po")).expect("fr.po parses");
    assert_eq!(fr.len(), 14);
}

#[test]
fn build_drops_empty_msgstr() {
    let own = "\
msgid \"Settings\"
msgstr \"Paramètres\"

msgid \"Language\"
msgstr \"\"

msgctxt \"forum-card-footer\"
msgid \"New\"
msgstr \"\"
";
    let upstream = include_str!("data/fr.po");
    let table = po::build_table(Some(own), Some(upstream)).expect("builds");
    let entries = po::decode_table(&table).expect("decodes");
    // `own` first; an empty `msgstr` neither counts nor hides `upstream`'s.
    assert_eq!(entries[0], entry(None, "Settings", "Paramètres"));
    assert!(entries.iter().all(|entry| !entry.translation.is_empty()));
    assert_eq!(entries.len(), 13);

    let catalogue = Catalogue::from_table(&table).expect("decodes");
    assert_eq!(catalogue.get(None, "Settings"), Some("Paramètres"));
    assert_eq!(catalogue.get(None, "Language"), Some("Langue"));
    assert_eq!(catalogue.get(Some("forum-card-footer"), "New"), None);
    assert_eq!(
        catalogue.get(Some("navigation-badge"), "New"),
        Some("Nouveau")
    );
    with_catalogue("fr", &FRENCH, || {
        assert!(same(tc("forum-card-footer", "New"), "New"));
    });

    // Either file may be missing.
    let only_upstream = po::build_table(None, Some(upstream)).expect("builds");
    assert_eq!(po::decode_table(&only_upstream).map(|e| e.len()), Some(13));
    let none = po::build_table(None, None).expect("builds");
    assert_eq!(po::decode_table(&none), Some(Vec::new()));
    // A PO error fails the build.
    assert!(po::build_table(Some("msgid \"a\""), None).is_err());

    // A corrupt table is no catalogue, never a panic.
    for cut in 0..table.len() {
        assert_eq!(po::decode_table(&table[..cut]), None, "cut at {cut}");
    }
    let mut extra = table.clone();
    extra.push(0);
    assert_eq!(po::decode_table(&extra), None);
    assert_eq!(po::decode_table(&[255, 255, 255, 255]), None);
}

#[test]
fn vendored_catalogues_name_listed_locales() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
    for layer in ["own", "upstream"] {
        let dir = std::fs::read_dir(root.join(layer)).expect("the layer's directory exists");
        for file in dir {
            let name = file.expect("a directory entry").file_name();
            let name = name.to_str().expect("a UTF-8 file name");
            // own/TODO.pot: the client's own messages to translate (`i18n sync`), no locale.
            if name == ".gitkeep" || name == "TODO.pot" {
                continue;
            }
            let code = name
                .strip_suffix(".po")
                .unwrap_or_else(|| panic!("{layer}/{name}"));
            assert!(
                find_locale(code).is_some(),
                "{layer}/{name}: not a listed locale"
            );
            assert_ne!(code, SOURCE, "{layer}/{name}: the source has no catalogue");
        }
    }
}

#[test]
fn pseudo_wraps_translations_only() {
    let marked = msg!("Settings");
    with_language(PSEUDO, || {
        assert_eq!(language(), PSEUDO);
        assert_eq!(t(marked), "⟦Settings⟧");
        assert_eq!(tc("keyboard-key-name", "Delete"), "⟦Delete⟧");
        assert_eq!(lookup(None, &String::from("Home")), Some("⟦Home⟧"));
        // The same pointer every time.
        assert!(same(t(marked), t(marked)));
        // A marked constant is the source: only what passes through `t` is wrapped.
        assert_eq!(marked, "Settings");
        assert_eq!(format!("{marked}!"), "Settings!");
    });
    assert!(same(t(marked), marked));
}
