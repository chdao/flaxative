//! The number formatter of `#` and `{n, number}` (spec §5.3): plain digits until the core
//! installs ICU's (i18n Task 7). Its own test binary, because the formatter is process-wide.

use flaxative_i18n::{Catalogue, msg, set_number_formatter, tf, with_catalogue};

const FILES: &str = msg!("{count, plural, one {# file} other {# files}}");

/// A formatter that groups thousands with the locale's separator, as a stand-in for ICU's.
fn grouped(locale: &str, n: f64) -> String {
    let separator = if locale == "fr" { "\u{202f}" } else { "," };
    #[allow(clippy::cast_possible_truncation)]
    let digits = (n as i64).to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(separator);
        }
        out.push(c);
    }
    out
}

#[test]
fn hash_and_number_use_the_installed_formatter() {
    // The default: plain digits.
    assert_eq!(tf!(FILES, count = 12_345), "12345 files");
    set_number_formatter(grouped);
    assert_eq!(tf!(FILES, count = 12_345), "12,345 files");
    assert_eq!(tf!("{n, number}", n = 1_000_000), "1,000,000");
    // A plain `{n}` is not formatted, as in the original.
    assert_eq!(tf!("{n}", n = 12_345), "12345");
    // The formatter is given the language's code.
    let french: &'static Catalogue = Box::leak(Box::new(Catalogue::default()));
    with_catalogue("fr", french, || {
        assert_eq!(tf!(FILES, count = 12_345), "12\u{202f}345 files");
    });
}
