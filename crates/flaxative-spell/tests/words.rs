//! What counts as a word.

use flaxative_spell::words;
use proptest::prelude::*;

fn found(text: &str) -> Vec<&str> {
    words(text).into_iter().map(|range| &text[range]).collect()
}

#[test]
fn words_skips_code_urls_mentions_and_emoji() {
    assert_eq!(
        found("Hello, wrold! It's l'homme."),
        ["Hello", "wrold", "It's", "l'homme"]
    );
    assert_eq!(found("don’t 'quoted' end'"), ["don’t", "quoted", "end"]);
    assert_eq!(found("see `inlne cdoe` here"), ["see", "here"]);
    assert_eq!(found("a ``x ` y`` b"), ["a", "b"]);
    assert_eq!(found("a ```\nfn mian() {}\n``` b"), ["a", "b"]);
    assert_eq!(found("a ```rust\nunclosed fnece"), ["a"]);
    assert_eq!(found("lone ` backtick"), ["lone", "backtick"]);
    assert_eq!(
        found("go to https://exmaple.com/pathh?q=wrod now"),
        ["go", "to", "now"]
    );
    assert_eq!(found("<https://exmaple.com> ok"), ["ok"]);
    assert_eq!(found("hi @someoen and #genral"), ["hi", "and"]);
    assert_eq!(
        found("mail a@b and C# lang"),
        ["mail", "a", "b", "and", "C", "lang"]
    );
    assert_eq!(
        found("<@123> <@!456> <@&789> <#42> </ban:7> <t:1700000000:R> yo"),
        ["yo"]
    );
    assert_eq!(found(":smiel: <:blobcta:123> <a:dnace:456> ok"), ["ok"]);
    assert_eq!(found("Note: this is it"), ["Note", "this", "is", "it"]);
    assert_eq!(found("mp3 h264 snake_case x2 abc"), ["abc"]);
    assert_eq!(
        found("emoji 😀 between🎉words"),
        ["emoji", "between", "words"]
    );
    assert_eq!(found("日本語 ไทย mixed"), ["mixed"]);
    assert_eq!(
        found("Привет мир γειά σου שָׁלוֹם"),
        ["Привет", "мир", "γειά", "σου", "שָׁלוֹם"]
    );
    assert_eq!(
        found("می‌خواهم"),
        ["می‌خواهم"],
        "a ZWNJ stays inside a Persian word"
    );
    assert_eq!(
        found("e\u{301}te\u{301}"),
        ["e\u{301}te\u{301}"],
        "combining accents"
    );
    assert_eq!(found("well-known e.g."), ["well", "known", "e", "g"]);
    assert!(found("").is_empty());
}

proptest! {
    #[test]
    fn words_are_byte_ranges_on_char_boundaries(text in "\\PC{0,200}|[a-z `@#:<>/\\n'’]{0,200}") {
        let ranges = words(&text);
        let mut last_end = 0;
        for range in ranges {
            prop_assert!(range.start < range.end);
            prop_assert!(range.start >= last_end, "ordered and disjoint");
            prop_assert!(text.is_char_boundary(range.start));
            prop_assert!(text.is_char_boundary(range.end));
            prop_assert!(range.end <= text.len());
            last_end = range.end;
        }
    }
}
