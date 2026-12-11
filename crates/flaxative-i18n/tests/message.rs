//! Messages with arguments (spec §5.3, §7.2): ICU MessageFormat, plural rules by language,
//! numbered tags, bidi isolates, and English shown whenever a translation is unusable.

use std::sync::LazyLock;

use flaxative_i18n::po::Entry;
use flaxative_i18n::{
    Arg, Catalogue, MessageError, Part, format, format_ctx, msg, t_rich, tf, validate,
    with_catalogue, with_language,
};
use proptest::prelude::*;

fn catalogue(text: &str) -> Catalogue {
    Catalogue::from_po(text).expect("the test catalogue parses")
}

// Entries copied from the original's catalogues (`tests/data/messages/*.po`).
static FRENCH: LazyLock<Catalogue> =
    LazyLock::new(|| catalogue(include_str!("data/messages/fr.po")));
static RUSSIAN: LazyLock<Catalogue> =
    LazyLock::new(|| catalogue(include_str!("data/messages/ru.po")));
static ARABIC: LazyLock<Catalogue> =
    LazyLock::new(|| catalogue(include_str!("data/messages/ar.po")));
static JAPANESE: LazyLock<Catalogue> =
    LazyLock::new(|| catalogue(include_str!("data/messages/ja.po")));
static HEBREW: LazyLock<Catalogue> =
    LazyLock::new(|| catalogue(include_str!("data/messages/he.po")));

/// A catalogue made by a test (not the original's), leaked for `with_catalogue`.
fn made(entries: &[(&str, &str)]) -> &'static Catalogue {
    Box::leak(Box::new(Catalogue::from_entries(entries.iter().map(
        |(source, translation)| Entry {
            context: None,
            source: (*source).to_owned(),
            translation: (*translation).to_owned(),
        },
    ))))
}

const MEMBERS: &str = msg!("{0, plural, one {# member} other {# members}}");
const FILES: &str = msg!("{count, plural, one {# file} other {# files}}");
const PARTICIPANTS: &str =
    msg!("{count, plural, =0 {∞ No limit} one {# participant} other {# participants}}");
const DAYS: &str = msg!(ctx: "short-relative-time", "{count, plural, one {#d} other {#d}}");
const TYPING: &str = msg!("<0>Kenji</0>, <1>Amara</1> and <2>Mateo</2> are typing...");
const OPERATOR_TERMS: &str = msg!("By paying, you agree to the <0>{OPERATOR_PASS_NAME} terms</0>.");
const DELETED: &str = msg!("{actor} deleted {count, plural, one {# message} other {# messages}}");
const COMMUNITIES: &str =
    msg!("{categoryLabel}, {count, plural, one {# community} other {# communities}}");
const ICON_CHANGED: &str = msg!("{username} changed the channel icon.");

#[test]
fn plain_arguments() {
    assert_eq!(tf!("Hello, {name}!", name = "Ada"), "Hello, Ada!");
    let name = String::from("Grace");
    assert_eq!(tf!("Hello, {name}!", name = name), "Hello, Grace!");
    assert_eq!(tf!("{a} and {b}", a = "x", b = 3), "x and 3");
    // Positional arguments, as the original names an expression it could not name.
    assert_eq!(tf!("{0} of {1}", 0 = 2, 1 = 5u64), "2 of 5");
    // An integer is written plainly, a float as the original writes a JavaScript number.
    assert_eq!(tf!("{n}", n = 1_234_567), "1234567");
    assert_eq!(tf!("{n}", n = 2.5), "2.5");
    assert_eq!(tf!("{n}", n = 3.0), "3");
    assert_eq!(tf!("{n}", n = -4i32), "-4");
    // Whitespace inside the braces, an argument used twice, a message with none.
    assert_eq!(tf!("{ who } met { who }", who = "Bo"), "Bo met Bo");
    assert_eq!(tf!("No arguments"), "No arguments");
    // A missing argument shows its placeholder; an unused one is ignored.
    assert_eq!(tf!("Hi {name}", other = 1), "Hi {name}");
    // Explicit arguments.
    assert_eq!(
        format("{a}{b}", &[("a", Arg::Text("x")), ("b", Arg::Int(1))]),
        "x1"
    );
    // A message marked with a context, in English.
    assert_eq!(tf!(ctx: "short-relative-time", DAYS, count = 4), "4d");
}

#[test]
fn plural_english_one_other() {
    assert_eq!(tf!(MEMBERS, 0 = 1), "1 member");
    assert_eq!(tf!(MEMBERS, 0 = 0), "0 members");
    assert_eq!(tf!(MEMBERS, 0 = 2), "2 members");
    assert_eq!(tf!(MEMBERS, 0 = 1.5), "1.5 members");
    assert_eq!(tf!(MEMBERS, 0 = 1.0), "1 member");
    assert_eq!(
        tf!(DELETED, actor = "Ada", count = 1),
        "Ada deleted 1 message"
    );
    assert_eq!(
        tf!(DELETED, actor = "Ada", count = 21),
        "Ada deleted 21 messages"
    );
    // A plural given text that is a number reads it as one; other text takes `other`.
    assert_eq!(tf!(MEMBERS, 0 = "1"), "1 member");
    assert_eq!(tf!(FILES, count = "some"), " files");
    // With no value at all, `other`.
    assert_eq!(tf!(FILES), " files");
}

#[test]
fn plural_french_many() {
    with_catalogue("fr", &FRENCH, || {
        // French counts 0 and 1 as `one`.
        assert_eq!(tf!(MEMBERS, 0 = 0), "0 membre");
        assert_eq!(tf!(MEMBERS, 0 = 1), "1 membre");
        assert_eq!(tf!(MEMBERS, 0 = 2), "2 membres");
        assert_eq!(tf!(MEMBERS, 0 = 1.5), "1.5 membre");
        // The original's translation has no `many` branch: a million takes `other`.
        assert_eq!(tf!(MEMBERS, 0 = 1_000_000), "1000000 membres");
        // Its translation of the context's message has one (the same text, no-break space).
        assert_eq!(
            tf!(ctx: "short-relative-time", DAYS, count = 1_000_000),
            "1000000\u{a0}j"
        );
        assert_eq!(
            format_ctx("short-relative-time", DAYS, &[("count", Arg::Int(3))]),
            "3\u{a0}j"
        );
    });
    // A translation made here, with every branch different, shows which one French picks.
    let made = made(&[(
        FILES,
        "{count, plural, one {un:#} many {beaucoup:#} other {autre:#}}",
    )]);
    with_catalogue("fr", made, || {
        assert_eq!(tf!(FILES, count = 1), "un:1");
        assert_eq!(tf!(FILES, count = 0), "un:0");
        assert_eq!(tf!(FILES, count = 2), "autre:2");
        assert_eq!(tf!(FILES, count = 1_000_000), "beaucoup:1000000");
        assert_eq!(tf!(FILES, count = 2_000_000), "beaucoup:2000000");
        assert_eq!(tf!(FILES, count = 1_000_001), "autre:1000001");
    });
    // English has no `many`: the same translation in English rules takes `other`.
    with_catalogue("en-GB", made, || {
        assert_eq!(tf!(FILES, count = 0), "autre:0");
        assert_eq!(tf!(FILES, count = 1_000_000), "autre:1000000");
    });
}

#[test]
fn plural_russian_few_many() {
    with_catalogue("ru", &RUSSIAN, || {
        assert_eq!(tf!(FILES, count = 1), "1 файл");
        assert_eq!(tf!(FILES, count = 21), "21 файл");
        assert_eq!(tf!(FILES, count = 2), "2 файла");
        assert_eq!(tf!(FILES, count = 24), "24 файла");
        assert_eq!(tf!(FILES, count = 5), "5 файлов");
        assert_eq!(tf!(FILES, count = 11), "11 файлов");
        assert_eq!(tf!(FILES, count = 0), "0 файлов");
        // A fraction is `other`.
        assert_eq!(tf!(FILES, count = 1.5), "1.5 файла");
        assert_eq!(tf!(MEMBERS, 0 = 3), "3 участника");
        assert_eq!(tf!(MEMBERS, 0 = 100), "100 участников");
    });
}

#[test]
fn plural_arabic_six_categories() {
    with_catalogue("ar", &ARABIC, || {
        assert_eq!(tf!(MEMBERS, 0 = 0), "0 عضو");
        assert_eq!(tf!(MEMBERS, 0 = 1), "عضو واحد");
        assert_eq!(tf!(MEMBERS, 0 = 2), "عضوان");
        assert_eq!(tf!(MEMBERS, 0 = 3), "3 أعضاء");
        assert_eq!(tf!(MEMBERS, 0 = 10), "10 أعضاء");
        assert_eq!(tf!(MEMBERS, 0 = 11), "11 عضوًا");
        assert_eq!(tf!(MEMBERS, 0 = 99), "99 عضوًا");
        assert_eq!(tf!(MEMBERS, 0 = 100), "100 عضو");
        assert_eq!(tf!(MEMBERS, 0 = 102), "102 عضو");
    });
}

#[test]
fn plural_japanese_other_only() {
    with_catalogue("ja", &JAPANESE, || {
        // The translation has only `other`, which Japanese always picks.
        assert_eq!(
            tf!(COMMUNITIES, categoryLabel = "Games", count = 1),
            "Games、1件のコミュニティ"
        );
        assert_eq!(
            tf!(COMMUNITIES, categoryLabel = "Games", count = 7),
            "Games、7件のコミュニティ"
        );
    });
    let made = made(&[(FILES, "{count, plural, one {one:#} other {other:#}}")]);
    with_catalogue("ja", made, || {
        assert_eq!(tf!(FILES, count = 1), "other:1");
        assert_eq!(tf!(FILES, count = 0), "other:0");
    });
}

#[test]
fn exact_match_wins() {
    assert_eq!(tf!(PARTICIPANTS, count = 0), "∞ No limit");
    assert_eq!(tf!(PARTICIPANTS, count = 1), "1 participant");
    assert_eq!(tf!(PARTICIPANTS, count = 0.0), "∞ No limit");
    assert_eq!(tf!(PARTICIPANTS, count = 2), "2 participants");
    with_catalogue("fr", &FRENCH, || {
        assert_eq!(tf!(PARTICIPANTS, count = 0), "∞ Aucune limite");
        assert_eq!(tf!(PARTICIPANTS, count = 1), "1 participant");
    });
    // `=1` before `one`, whichever comes first in the text, and a source with `=1` and no
    // `one` (the original has one).
    const PASSES: &str =
        msg!("{count, plural, =1 {Bought {date}} other {# passes, bought {date}}}");
    assert_eq!(tf!(PASSES, count = 1, date = "today"), "Bought today");
    assert_eq!(
        tf!(PASSES, count = 3, date = "today"),
        "3 passes, bought today"
    );
    assert_eq!(
        tf!("{n, plural, one {one} =1 {exact} other {other}}", n = 1),
        "exact"
    );
}

#[test]
fn hash_is_the_number() {
    assert_eq!(tf!("{n, plural, other {[#]}}", n = 42), "[42]");
    assert_eq!(tf!("{n, plural, other {# and #}}", n = 7), "7 and 7");
    assert_eq!(tf!("{n, plural, other {#}}", n = 2.25), "2.25");
    assert_eq!(tf!("{n, plural, other {#}}", n = -3), "-3");
    // No grouping by default: the client's numbers do not change (spec §5.3).
    assert_eq!(tf!("{n, plural, other {#}}", n = 12_345), "12345");
    // `#` outside a plural is text; inside a select inside a plural it is the plural's number.
    assert_eq!(tf!("#{n}", n = 1), "#1");
    assert_eq!(
        tf!(
            "{n, plural, other {{kind, select, a {# A} other {# B}}}}",
            n = 5,
            kind = "a"
        ),
        "5 A"
    );
    // A nested plural's `#` is its own number.
    assert_eq!(
        tf!(
            "{a, plural, other {# x {b, plural, other {# y}}}}",
            a = 1,
            b = 2
        ),
        "1 x 2 y"
    );
    // `{n, number}` is the number formatted the same way.
    assert_eq!(
        tf!("{n, number} of {total, number}", n = 3, total = 10),
        "3 of 10"
    );
}

#[test]
fn select_falls_back_to_other() {
    const REPLIED: &str = msg!("{who, select, her {She} him {He} other {They}} replied");
    assert_eq!(tf!(REPLIED, who = "her"), "She replied");
    assert_eq!(tf!(REPLIED, who = "him"), "He replied");
    assert_eq!(tf!(REPLIED, who = "them"), "They replied");
    assert_eq!(tf!(REPLIED, who = 3), "They replied");
    assert_eq!(tf!(REPLIED), "They replied");
}

#[test]
fn apostrophes_quote_as_icu() {
    // An apostrophe before anything but a brace (or `#` in a plural) is itself.
    assert_eq!(
        tf!("Don't touch {x}'s things", x = "Bo"),
        "Don't touch Bo's things"
    );
    assert_eq!(tf!("'tis {x}", x = 1), "'tis 1");
    // Two apostrophes are one.
    assert_eq!(tf!("It''s {x}", x = 1), "It's 1");
    // Quoted braces are text.
    assert_eq!(tf!("'{name}' is {name}", name = "x"), "{name} is x");
    assert_eq!(tf!("a '{' b '}' c"), "a { b } c");
    assert_eq!(tf!("'{it''s}'"), "{it's}");
    // `#` quoted in a plural branch; outside one it needs no quoting.
    assert_eq!(tf!("{n, plural, other {'#'#}}", n = 3), "#3");
    assert_eq!(tf!("{n, plural, other {You''re #}}", n = 3), "You're 3");
    assert_eq!(tf!("'#{n}", n = 3), "'#3");
    // A quote left open runs to the end.
    assert_eq!(tf!("x '{y} z"), "x {y} z");
    // An apostrophe before a tag does not quote it (`L'<0>…</0>`, as the original's
    // translations write).
    assert_eq!(
        t_rich("L'<0>rules</0>", &[]),
        vec![
            Part::Text("L'".into()),
            Part::Tag(0, vec![Part::Text("rules".into())])
        ]
    );
}

#[test]
fn tags_nest_and_keep_order() {
    let text = |s: &str| Part::Text(s.to_owned());
    assert_eq!(
        t_rich(TYPING, &[]),
        vec![
            Part::Tag(0, vec![text("Kenji")]),
            text(", "),
            Part::Tag(1, vec![text("Amara")]),
            text(" and "),
            Part::Tag(2, vec![text("Mateo")]),
            text(" are typing..."),
        ]
    );
    with_catalogue("fr", &FRENCH, || {
        assert_eq!(
            t_rich(TYPING, &[]),
            vec![
                Part::Tag(0, vec![text("Kenji")]),
                text(", "),
                Part::Tag(1, vec![text("Amara")]),
                text(" et "),
                Part::Tag(2, vec![text("Mateo")]),
                text(" sont en train d'écrire..."),
            ]
        );
    });
    // Nested tags with arguments inside; a translation that reorders them keeps its order.
    const READ: &str = msg!("Read <0>the <1>{name}</1> rules</0> and <2>reply</2>.");
    let args = [("name", Arg::Text("server"))];
    assert_eq!(
        t_rich(READ, &args),
        vec![
            text("Read "),
            Part::Tag(
                0,
                vec![
                    text("the "),
                    Part::Tag(1, vec![text("server")]),
                    text(" rules")
                ]
            ),
            text(" and "),
            Part::Tag(2, vec![text("reply")]),
            text("."),
        ]
    );
    let made = made(&[(
        READ,
        "<2>Répondez</2> après <0>les règles <1>{name}</1></0>.",
    )]);
    with_catalogue("fr", made, || {
        assert_eq!(
            t_rich(READ, &args),
            vec![
                Part::Tag(2, vec![text("Répondez")]),
                text(" après "),
                Part::Tag(
                    0,
                    vec![text("les règles "), Part::Tag(1, vec![text("server")])]
                ),
                text("."),
            ]
        );
        // `format` keeps the text of the tags and drops the tags.
        assert_eq!(format(READ, &args), "Répondez après les règles server.");
    });
    // Self-closing tags stand for a component with nothing inside.
    assert_eq!(
        t_rich("<0/> added <1/> to the group.", &[]),
        vec![
            Part::Tag(0, vec![]),
            text(" added "),
            Part::Tag(1, vec![]),
            text(" to the group."),
        ]
    );
    // Tags inside a plural branch; `<` that is not a tag is text.
    assert_eq!(
        t_rich(
            "{n, plural, one {<0>#</0> item} other {<0>#</0> items}} < 3",
            &[("n", Arg::Int(2))]
        ),
        vec![Part::Tag(0, vec![text("2")]), text(" items < 3"),]
    );
    assert_eq!(tf!("a <b> <0 c"), "a <b> <0 c");
}

#[test]
fn text_arguments_are_isolated() {
    // A left-to-right name in a left-to-right language is inserted as is.
    assert_eq!(
        tf!(ICON_CHANGED, username = "Ada"),
        "Ada changed the channel icon."
    );
    // A right-to-left name is isolated even in English, so it does not reorder the sentence.
    assert_eq!(
        tf!(ICON_CHANGED, username = "דנה"),
        "\u{2068}דנה\u{2069} changed the channel icon."
    );
    // Bidi controls in a name are removed inside the isolate, as the original's `isolateBidi`.
    assert_eq!(
        tf!(ICON_CHANGED, username = "a\u{202e}b"),
        "\u{2068}ab\u{2069} changed the channel icon."
    );
    // In a right-to-left language every text argument is isolated; numbers are not.
    with_catalogue("he", &HEBREW, || {
        assert_eq!(
            tf!(ICON_CHANGED, username = "Ada"),
            "\u{2068}Ada\u{2069} שינה/שינתה את אייקון הערוץ."
        );
    });
    with_catalogue("ar", &ARABIC, || {
        assert_eq!(
            tf!("{a} is typing...", a = "Bo"),
            "\u{2068}Bo\u{2069} يكتب..."
        );
        assert_eq!(tf!(MEMBERS, 0 = 3), "3 أعضاء");
        assert_eq!(tf!("{n}", n = 3), "3");
    });
    // In a right-to-left language without a catalogue, the same.
    with_language("ar", || {
        assert_eq!(tf!("{a}!", a = "Bo"), "\u{2068}Bo\u{2069}!");
    });
}

#[test]
fn bad_translation_falls_back_to_english() {
    // The original's French translation quotes the brace after `l'`, so its tag never
    // closes: English is shown.
    with_catalogue("fr", &FRENCH, || {
        assert_eq!(
            tf!(OPERATOR_TERMS, OPERATOR_PASS_NAME = "Operator Pass"),
            "By paying, you agree to the Operator Pass terms."
        );
        // The good translations of the same catalogue are used.
        assert_eq!(
            tf!(DELETED, actor = "Ada", count = 2),
            "Ada a supprimé 2\u{a0}messages"
        );
    });
    const SOURCE: &str =
        msg!("{name} sent {count, plural, one {# file} other {# files}} <0>now</0>");
    let english = tf!(SOURCE, name = "Ada", count = 2);
    assert_eq!(english, "Ada sent 2 files now");
    for broken in [
        // An argument the source does not have.
        "{nom} a envoyé {count, plural, one {# fichier} other {# fichiers}} <0>maintenant</0>",
        // A brace left open.
        "{name} a envoyé {count, plural, one {# fichier} other {# fichiers} <0>maintenant</0>",
        // A tag left open.
        "{name} a envoyé {count, plural, one {# fichier} other {# fichiers}} <0>maintenant",
        // A tag that is not the source's.
        "{name} a envoyé {count, plural, one {# fichier} other {# fichiers}} <1>maintenant</1>",
        // An argument left out.
        "Quelqu'un a envoyé {count, plural, one {# fichier} other {# fichiers}} <0>maintenant</0>",
        // A plural without `other`, an unknown category, an unknown type.
        "{name} a envoyé {count, plural, one {# fichier}} <0>maintenant</0>",
        "{name} a envoyé {count, plural, une {#} other {#}} <0>maintenant</0>",
        "{name} a envoyé {count, ordinal, other {#}} <0>maintenant</0>",
        // A stray closing brace.
        "{name}} {count} <0>x</0>",
    ] {
        let catalogue = made(&[(SOURCE, broken)]);
        with_catalogue("fr", catalogue, || {
            assert_eq!(tf!(SOURCE, name = "Ada", count = 2), english, "{broken}");
            let rich = t_rich(
                SOURCE,
                &[("name", Arg::Text("Ada")), ("count", Arg::Int(2))],
            );
            assert_eq!(rich.len(), 2, "{broken}");
        });
    }
    // A good translation of the same source is used.
    let good = made(&[(
        SOURCE,
        "{name} a envoyé {count, plural, one {# fichier} other {# fichiers}} <0>maintenant</0>",
    )]);
    with_catalogue("fr", good, || {
        assert_eq!(
            tf!(SOURCE, name = "Ada", count = 2),
            "Ada a envoyé 2 fichiers maintenant"
        );
    });
    // A source that does not parse is shown as it is written.
    assert_eq!(tf!("{broken", x = 1), "{broken");
    assert_eq!(tf!("a } b"), "a } b");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Whatever a catalogue holds, rendering never panics, and a translation `validate`
    /// refuses shows English.
    #[test]
    fn any_translation_renders_without_panic(
        translation in prop_oneof![
            any::<String>(),
            "[{}<>/#'0-9a-z ,=]{0,40}",
            "\\{(n|count|name)(, (plural|select|number)(, (one|other|=1|few) \\{[#a-z' <>/0-9{}]{0,12}\\}){0,3})?\\}",
        ]
    ) {
        const SOURCE: &str =
            msg!("{name} has {count, plural, one {# <0>item</0>} other {# <0>items</0>}}");
        let args = [("name", Arg::Text("Ada")), ("count", Arg::Int(3)), ("n", Arg::Int(1))];
        let english = format(SOURCE, &args);
        let valid = validate(SOURCE, &translation, "fr").is_ok();
        let catalogue = made(&[(SOURCE, translation.as_str())]);
        let shown = with_catalogue("fr", catalogue, || {
            let _ = t_rich(SOURCE, &args);
            format(SOURCE, &args)
        });
        if !valid {
            prop_assert_eq!(shown, english);
        }
    }
}

#[test]
fn validate_rejects_missing_argument_and_extra_tag() {
    const SOURCE: &str = "Hi {name}, <0>open</0> {count, plural, one {# file} other {# files}}";
    assert_eq!(
        validate(
            SOURCE,
            "Salut {name}, <0>ouvrez</0> {count, plural, one {# fichier} other {# fichiers}}",
            "fr"
        ),
        Ok(())
    );
    // Arguments in another order, and a plural with fewer branches than the language has
    // (it takes `other`, as in the original).
    assert_eq!(
        validate(SOURCE, "{count, plural, other {#}} <0>x</0> {name}", "ru"),
        Ok(())
    );
    assert_eq!(
        validate(
            SOURCE,
            "Salut, <0>ouvrez</0> {count, plural, other {#}}",
            "fr"
        ),
        Err(MessageError::MissingArgument("name".into()))
    );
    assert_eq!(
        validate(SOURCE, "Salut {nom}, {name} <0>o</0> {count}", "fr"),
        Err(MessageError::UnknownArgument("nom".into()))
    );
    assert_eq!(
        validate(SOURCE, "Salut {name}, <0>o</0> <1>x</1> {count}", "fr"),
        Err(MessageError::ExtraTag(1))
    );
    assert_eq!(
        validate(SOURCE, "Salut {name}, ouvrez {count}", "fr"),
        Err(MessageError::MissingTag(0))
    );
    assert!(matches!(
        validate(SOURCE, "Salut {name, <0>o</0> {count}", "fr"),
        Err(MessageError::Syntax { .. })
    ));
    assert!(matches!(
        validate(SOURCE, "Salut {name} <0>o</1> {count}", "fr"),
        Err(MessageError::Syntax { .. })
    ));
    // A source that does not parse fails too.
    assert!(matches!(
        validate("{x", "{x}", "fr"),
        Err(MessageError::Syntax { .. })
    ));
    // The error says what is wrong.
    assert_eq!(
        MessageError::UnknownArgument("nom".into()).to_string(),
        "names `{nom}`, which the source does not have"
    );
}

#[test]
fn every_plural_message_of_the_original_parses() {
    let messages: Vec<&str> = include_str!("../../../fixtures/i18n/plural_msgids.txt")
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .collect();
    assert_eq!(messages.len(), 186);
    for message in messages {
        assert_eq!(validate(message, message, "en-US"), Ok(()), "{message}");
        assert!(message.contains("plural"));
    }
}

#[test]
fn english_output_equals_format_macro() {
    let name = "Ada";
    let other = String::from("Grace");
    let count = 3;
    let one = 1;
    let total = 12_345u64;
    let ratio = 0.75;
    let pairs: [(String, String); 20] = [
        (
            tf!("Welcome back, {name}!", name = name),
            format!("Welcome back, {name}!"),
        ),
        (
            tf!("{a} and {b} are typing...", a = name, b = other),
            format!("{name} and {other} are typing..."),
        ),
        (
            tf!("{count} new messages", count = count),
            format!("{count} new messages"),
        ),
        (
            tf!("Page {0} of {1}", 0 = one, 1 = count),
            format!("Page {one} of {count}"),
        ),
        (
            tf!("{total} members", total = total),
            format!("{total} members"),
        ),
        (
            tf!("{ratio}x speed", ratio = ratio),
            format!("{ratio}x speed"),
        ),
        (tf!(FILES, count = count), format!("{count} files")),
        (tf!(FILES, count = one), format!("{one} file")),
        (tf!(MEMBERS, 0 = total), format!("{total} members")),
        (
            tf!(DELETED, actor = name, count = one),
            format!("{name} deleted {one} message"),
        ),
        (
            tf!(DELETED, actor = other, count = count),
            format!("{other} deleted {count} messages"),
        ),
        (
            tf!(
                "Found {resultCount, plural, one {# result} other {# results}} in {categoryCount, plural, one {# category} other {# categories}}",
                resultCount = count,
                categoryCount = one
            ),
            format!("Found {count} results in {one} category"),
        ),
        (
            tf!(PARTICIPANTS, count = count),
            format!("{count} participants"),
        ),
        (
            tf!(ICON_CHANGED, username = other),
            format!("{other} changed the channel icon."),
        ),
        (
            tf!("{name}'s profile", name = name),
            format!("{name}'s profile"),
        ),
        (
            tf!("Don't show {name} again", name = name),
            format!("Don't show {name} again"),
        ),
        (
            tf!(
                "Deleted {count, plural, one {# day} other {# days}} ago",
                count = 0
            ),
            "Deleted 0 days ago".to_owned(),
        ),
        (
            tf!("100% of {name}", name = "😀 emoji"),
            "100% of 😀 emoji".to_owned(),
        ),
        (
            tf!(COMMUNITIES, categoryLabel = "Music", count = one),
            "Music, 1 community".to_owned(),
        ),
        (
            tf!(OPERATOR_TERMS, OPERATOR_PASS_NAME = "Operator Pass"),
            "By paying, you agree to the Operator Pass terms.".to_owned(),
        ),
    ];
    for (ours, expected) in pairs {
        assert_eq!(ours, expected);
    }
}
