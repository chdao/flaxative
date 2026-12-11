//! "Detect while typing": the language of a draft, among the languages that have a
//! dictionary (spec §8.2, D13). `whatlang` replaces the original's `franc-min`.

use whatlang::{Detector, Lang};

use crate::table::{LANGUAGES, Language, language_for, package_language};
use crate::words::words;

/// Only the first this many characters of a draft are read (`Spellcheck.ts:105`).
pub const DETECT_MAX_CHARS: usize = 2000;
/// A draft with fewer letters than this is not guessed (`franc`'s `minLength: 3`).
pub const DETECT_MIN_CHARS: usize = 3;

/// The language of `text` among the tags `among` (the languages that have a dictionary),
/// as a tag of the table, or `None` when the draft is too short, no tag of `among` can be
/// detected, or nothing matches. English resolves to `en-US`; see `detect_preferring`.
pub fn detect(text: &str, among: &[&str]) -> Option<&'static str> {
    detect_preferring(text, among, &[])
}

/// `detect`, choosing among the tags of the detected language as the original's
/// `chooseBundledTagForLanguage` does with the system's `preferred` languages: for English,
/// `en-GB` when a preferred language resolves to it, else `en-US`; for another language, the
/// first preferred tag of that language, else the language's own tag.
pub fn detect_preferring(text: &str, among: &[&str], preferred: &[&str]) -> Option<&'static str> {
    let candidates: Vec<&'static Language> =
        among.iter().filter_map(|tag| language_for(tag)).collect();
    let mut allowed: Vec<Lang> = candidates
        .iter()
        .filter_map(|language| whatlang_of(package_language(language.package)))
        .collect();
    allowed.sort_by_key(|lang| lang.code());
    allowed.dedup();
    if allowed.is_empty() {
        return None;
    }
    let sample = sample(text);
    if sample.chars().filter(|c| c.is_alphabetic()).count() < DETECT_MIN_CHARS {
        return None;
    }
    let detected = Detector::with_allowlist(allowed).detect_lang(&sample)?;
    let code = code_of(detected)?;
    choose(code, &candidates, preferred)
}

/// The words of the first `DETECT_MAX_CHARS` characters, so code, links and mentions do not
/// sway the guess.
fn sample(text: &str) -> String {
    let end = text
        .char_indices()
        .nth(DETECT_MAX_CHARS)
        .map_or(text.len(), |(index, _)| index);
    let head = &text[..end];
    let mut out = String::with_capacity(head.len());
    for range in words(head) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&head[range]);
    }
    out
}

fn choose(
    code: &str,
    candidates: &[&'static Language],
    preferred: &[&str],
) -> Option<&'static str> {
    let of_language: Vec<&'static Language> = candidates
        .iter()
        .copied()
        .filter(|language| package_language(language.package) == code)
        .collect();
    for tag in preferred {
        let Some(wanted) = language_for(tag) else {
            continue;
        };
        if package_language(wanted.package) != code
            || (code == "en" && !wanted.tag.eq_ignore_ascii_case("en-GB"))
        {
            continue;
        }
        if let Some(found) = of_language.iter().find(|l| l.package == wanted.package) {
            return Some(found.tag);
        }
    }
    let own = if code == "en" { "en-US" } else { code };
    let fallback = if code == "en" { "en" } else { code };
    of_language
        .iter()
        .find(|l| l.tag.eq_ignore_ascii_case(own))
        .or_else(|| {
            of_language
                .iter()
                .find(|l| l.tag.eq_ignore_ascii_case(fallback))
        })
        .map(|l| canonical(l, own))
        .or_else(|| of_language.first().map(|l| l.tag))
}

/// For English the original answers `en-US` even when only `en` was offered: both are
/// `dictionary-en`.
fn canonical(language: &'static Language, own: &str) -> &'static str {
    LANGUAGES
        .iter()
        .find(|l| l.tag == own && l.package == language.package)
        .map_or(language.tag, |l| l.tag)
}

/// The `whatlang` language of a dictionary's language code. Basque, Faroese, Galician and
/// Icelandic have none: they are checked when selected, never detected.
fn whatlang_of(code: &str) -> Option<Lang> {
    LANGS
        .iter()
        .find(|(c, _)| *c == code)
        .map(|&(_, lang)| lang)
}

fn code_of(lang: Lang) -> Option<&'static str> {
    LANGS
        .iter()
        .find(|(_, l)| *l == lang)
        .map(|&(code, _)| code)
}

const LANGS: [(&str, Lang); 33] = [
    ("be", Lang::Bel),
    ("bg", Lang::Bul),
    ("ca", Lang::Cat),
    ("cs", Lang::Ces),
    ("da", Lang::Dan),
    ("de", Lang::Deu),
    ("el", Lang::Ell),
    ("en", Lang::Eng),
    ("eo", Lang::Epo),
    ("es", Lang::Spa),
    ("et", Lang::Est),
    ("fa", Lang::Pes),
    ("fr", Lang::Fra),
    ("he", Lang::Heb),
    ("hr", Lang::Hrv),
    ("hu", Lang::Hun),
    ("it", Lang::Ita),
    ("ko", Lang::Kor),
    ("lt", Lang::Lit),
    ("lv", Lang::Lav),
    ("nb", Lang::Nob),
    ("nl", Lang::Nld),
    ("pl", Lang::Pol),
    ("pt", Lang::Por),
    ("ro", Lang::Ron),
    ("ru", Lang::Rus),
    ("sk", Lang::Slk),
    ("sl", Lang::Slv),
    ("sr", Lang::Srp),
    ("sv", Lang::Swe),
    ("tr", Lang::Tur),
    ("uk", Lang::Ukr),
    ("vi", Lang::Vie),
];
