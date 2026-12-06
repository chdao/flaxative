//! Text to Kokoro tokens (read aloud spec §6.2), ported from the fork's
//! `KokoroTtsPhonemes.ts`, itself after kokoro-js (Copyright Xenova, Apache-2.0,
//! <https://github.com/hexgrad/kokoro/tree/main/kokoro.js>): normalise the text, split it at
//! punctuation, phonemise each text piece with eSpeak NG, post-process the phonemes, chunk
//! them to what the model takes, and map them to token ids. Every step but the eSpeak call is
//! pure and matches the fork's output byte for byte (`tests/phonemes.rs`, against
//! `fixtures/kokoro/phonemes.json`).
//!
//! The JavaScript regexes are kept as written, with JavaScript's meaning: `\d` is `[0-9]` and
//! `\b` the ASCII word boundary, a look-around on `[A-Za-z0-9_]` (fancy-regex has no ASCII `\b`).

use std::borrow::Cow;
use std::sync::LazyLock;

use fancy_regex::{Captures, Regex};

use super::vocab;
use crate::espeak::{Espeak, EspeakError};

/// The English accent of a narrator voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accent {
    Us,
    Uk,
}

impl Accent {
    /// The eSpeak NG voice that phonemises it (`KOKORO_ESPEAK_LANGUAGE`).
    #[must_use]
    pub fn espeak_voice(self) -> &'static str {
        match self {
            Self::Us => "en-us",
            Self::Uk => "en",
        }
    }
}

/// A piece of normalised text: words for eSpeak NG, or a run of punctuation kept as it is.
#[derive(Clone, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Punct(String),
}

impl std::fmt::Debug for Piece {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(text) => write!(f, "Text({} chars)", text.chars().count()),
            Self::Punct(text) => write!(f, "Punct({} chars)", text.chars().count()),
        }
    }
}

/// The most phonemes one chunk may hold: the style table has 510 rows.
pub const MAX_PHONEMES: usize = 509;

fn regex(pattern: &str) -> Regex {
    // The patterns are constants of this file; a test compiles every one.
    Regex::new(pattern).unwrap_or_else(|error| panic!("bad built-in pattern {pattern}: {error}"))
}

/// Replaces every match of `re` in `text` with `with(captures)`. A pattern that gives up on
/// hostile input (fancy-regex's backtracking limit) leaves the text as it was.
fn replace(text: &str, re: &Regex, with: impl Fn(&Captures<'_>) -> String) -> String {
    match re.try_replacen(text, 0, |caps: &Captures<'_>| with(caps)) {
        Ok(Cow::Borrowed(_)) => text.to_owned(),
        Ok(Cow::Owned(out)) => out,
        Err(_) => text.to_owned(),
    }
}

fn replace_str(text: &str, re: &Regex, with: &str) -> String {
    replace(text, re, |_| with.to_owned())
}

/// JavaScript's `Number.parseInt` of a string that starts with digits.
fn parse_int(text: &str) -> Option<u64> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// `splitYear`: years and clock times as words are said.
fn split_year(text: &str) -> String {
    if text.contains('.') {
        return text.to_owned();
    }
    if text.contains(':') {
        let mut parts = text.split(':').map(|part| part.parse::<u64>().unwrap_or(0));
        let hours = parts.next().unwrap_or(0);
        let minutes = parts.next().unwrap_or(0);
        if minutes == 0 {
            return format!("{hours} o'clock");
        }
        if minutes < 10 {
            return format!("{hours} oh {minutes}");
        }
        return format!("{hours} {minutes}");
    }
    let first4: String = text.chars().take(4).collect();
    let Some(year) = parse_int(&first4) else {
        return text.to_owned();
    };
    if year < 1100 || year % 1000 < 10 {
        return text.to_owned();
    }
    let left: String = text.chars().take(2).collect();
    let right_text: String = text.chars().skip(2).take(2).collect();
    let right = parse_int(&right_text).unwrap_or(0);
    let suffix = if text.ends_with('s') { "s" } else { "" };
    if (100..=999).contains(&(year % 1000)) {
        if right == 0 {
            return format!("{left} hundred{suffix}");
        }
        if right < 10 {
            return format!("{left} oh {right}{suffix}");
        }
    }
    format!("{left} {right}{suffix}")
}

/// Whether JavaScript's `Number(text)` is a number (digits with at most one dot).
fn is_js_number(text: &str) -> bool {
    let mut dots = 0;
    let mut digits = 0;
    for c in text.chars() {
        match c {
            '.' => dots += 1,
            '0'..='9' => digits += 1,
            _ => return false,
        }
    }
    dots <= 1 && digits > 0
}

/// `flipMoney`: `$3.50` → "3 dollars and 50 cents".
fn flip_money(text: &str) -> String {
    let dollar = text.starts_with('$');
    let unit = if dollar { "dollar" } else { "pound" };
    let amount: String = text.chars().skip(1).collect();
    if !is_js_number(&amount) {
        return format!("{amount} {unit}s");
    }
    if !amount.contains('.') {
        let plural = if amount == "1" { "" } else { "s" };
        return format!("{amount} {unit}{plural}");
    }
    let (whole, fraction) = amount.split_once('.').unwrap_or((&amount, ""));
    let mut padded = fraction.to_owned();
    while padded.chars().count() < 2 {
        padded.push('0');
    }
    let cents = parse_int(&padded).unwrap_or(0);
    let (one, many) = if dollar {
        ("cent", "cents")
    } else {
        ("penny", "pence")
    };
    let cent_unit = if cents == 1 { one } else { many };
    let plural = if whole == "1" { "" } else { "s" };
    format!("{whole} {unit}{plural} and {cents} {cent_unit}")
}

/// `pointNumber`: `3.14` → "3 point 1 4".
fn point_number(text: &str) -> String {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits: Vec<String> = fraction.chars().map(String::from).collect();
    format!("{whole} point {}", digits.join(" "))
}

struct English {
    doctor: Regex,
    mister: Regex,
    miss: Regex,
    mrs: Regex,
    etc: Regex,
    yeah: Regex,
    years: Regex,
    thousands: Regex,
    money: Regex,
    points: Regex,
    ranges: Regex,
    digit_s: Regex,
    possessive: Regex,
    x_s: Regex,
    acronym_space: Regex,
    acronym_dot: Regex,
}

static ENGLISH: LazyLock<English> = LazyLock::new(|| English {
    doctor: regex(r"(?<![A-Za-z0-9_])D[Rr]\.(?= [A-Z])"),
    mister: regex(r"(?<![A-Za-z0-9_])(?:Mr\.|MR\.(?= [A-Z]))"),
    miss: regex(r"(?<![A-Za-z0-9_])(?:Ms\.|MS\.(?= [A-Z]))"),
    mrs: regex(r"(?<![A-Za-z0-9_])(?:Mrs\.|MRS\.(?= [A-Z]))"),
    etc: regex(r"(?i)(?<![A-Za-z0-9_])etc\.(?! [A-Z])"),
    yeah: regex(r"(?i)(?<![A-Za-z0-9_])(y)eah?(?![A-Za-z0-9_])"),
    years: regex(
        r"[0-9]*\.[0-9]+|(?<![A-Za-z0-9_])[0-9]{4}s?(?![A-Za-z0-9_])|(?<!:)(?<![A-Za-z0-9_])(?:[1-9]|1[0-2]):[0-5][0-9](?![A-Za-z0-9_])(?!:)",
    ),
    thousands: regex(r"(?<=[0-9]),(?=[0-9])"),
    money: regex(
        r"(?i)[$£][0-9]+(?:\.[0-9]+)?(?: hundred| thousand| (?:[bm]|tr)illion)*(?![A-Za-z0-9_])|[$£][0-9]+\.[0-9][0-9]?(?![A-Za-z0-9_])",
    ),
    points: regex(r"[0-9]*\.[0-9]+"),
    ranges: regex(r"(?<=[0-9])-(?=[0-9])"),
    digit_s: regex(r"(?<=[0-9])S"),
    possessive: regex(r"(?<=[BCDFGHJ-NP-TV-Z])'?s(?![A-Za-z0-9_])"),
    x_s: regex(r"(?<=X')S(?![A-Za-z0-9_])"),
    acronym_space: regex(r"(?:[A-Za-z]\.){2,} [a-z]"),
    acronym_dot: regex(r"(?i)(?<=[A-Z])\.(?=[A-Z])"),
});

/// `normaliseEnglish`.
fn normalize_english(text: &str) -> String {
    let e = &*ENGLISH;
    let text = replace_str(text, &e.doctor, "Doctor");
    let text = replace_str(&text, &e.mister, "Mister");
    let text = replace_str(&text, &e.miss, "Miss");
    let text = replace_str(&text, &e.mrs, "Mrs");
    let text = replace_str(&text, &e.etc, "etc");
    let text = replace(&text, &e.yeah, |caps| {
        format!("{}e'a", caps.get(1).map_or("", |m| m.as_str()))
    });
    let text = replace(&text, &e.years, |caps| split_year(&caps[0]));
    let text = replace_str(&text, &e.thousands, "");
    let text = replace(&text, &e.money, |caps| flip_money(&caps[0]));
    let text = replace(&text, &e.points, |caps| point_number(&caps[0]));
    let text = replace_str(&text, &e.ranges, " to ");
    let text = replace_str(&text, &e.digit_s, " S");
    let text = replace_str(&text, &e.possessive, "'S");
    let text = replace_str(&text, &e.x_s, "s");
    let text = replace(&text, &e.acronym_space, |caps| caps[0].replace('.', "-"));
    replace_str(&text, &e.acronym_dot, "-")
}

/// `normaliseText` (spec §6.2 step 1): quotes, parentheses kept as `«»`, other whitespace
/// collapsed, then the English rules; trimmed.
#[must_use]
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        out.push(match c {
            '\u{2018}' | '\u{2019}' => '\'',
            '«' | '»' | '“' | '”' => '"',
            '(' => '«',
            ')' => '»',
            // `[^\S \n]`: whitespace other than a space or a newline.
            c if c != ' ' && c != '\n' && is_js_space(c) => ' ',
            c => c,
        });
    }
    let mut collapsed = String::with_capacity(out.len());
    for c in out.chars() {
        if c == ' ' && collapsed.ends_with(' ') {
            continue;
        }
        collapsed.push(c);
    }
    normalize_english(&collapsed)
        .trim_matches(is_js_space)
        .to_owned()
}

/// JavaScript's `\s` (and what `trim` removes).
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// The punctuation that splits the text (`PUNCTUATION`).
const PUNCTUATION: &str = ";:,.!?¡¿—…\"«»“”(){}[]";

fn is_punctuation(c: char) -> bool {
    PUNCTUATION.contains(c)
}

/// `splitOnPunctuation` (step 2): runs of punctuation, with the whitespace around them, kept
/// verbatim between the text pieces.
#[must_use]
pub fn split(text: &str) -> Vec<Piece> {
    // `(\s*[PUNCT]+\s*)+`: a run is whitespace and punctuation containing at least one
    // punctuation mark, starting at the first whitespace before one.
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut pieces = Vec::new();
    let mut cursor = 0; // byte offset of the text not yet emitted
    let mut i = 0;
    while i < chars.len() {
        // Find a run start: whitespace* then punctuation.
        let start = i;
        let mut j = i;
        while j < chars.len() && is_js_space(chars[j].1) {
            j += 1;
        }
        if j < chars.len() && is_punctuation(chars[j].1) {
            // Extend over (ws* punct+ ws*)+ greedily.
            let mut end = j;
            loop {
                let mut k = end;
                while k < chars.len() && is_js_space(chars[k].1) {
                    k += 1;
                }
                let mut p = k;
                while p < chars.len() && is_punctuation(chars[p].1) {
                    p += 1;
                }
                if p > k {
                    end = p;
                    continue;
                }
                end = k;
                break;
            }
            let start_byte = chars[start].0;
            let end_byte = chars.get(end).map_or(text.len(), |(b, _)| *b);
            if cursor < start_byte {
                pieces.push(Piece::Text(text[cursor..start_byte].to_owned()));
            }
            pieces.push(Piece::Punct(text[start_byte..end_byte].to_owned()));
            cursor = end_byte;
            i = end;
        } else {
            i = start + 1;
        }
    }
    if cursor < text.len() {
        pieces.push(Piece::Text(text[cursor..].to_owned()));
    }
    pieces
}

struct Post {
    hundred: Regex,
    z: Regex,
    ninety: Regex,
}

static POST: LazyLock<Post> = LazyLock::new(|| Post {
    hundred: regex(r"(?<=[a-zɹː])(?=hˈʌndɹɪd)"),
    z: regex(r#" z(?=[;:,.!?¡¿—…"«»“” ]|$)"#),
    ninety: regex(r"(?<=nˈaɪn)ti(?!ː)"),
});

/// `postProcessEnglish` (step 4).
#[must_use]
pub fn postprocess(phonemes: &str, accent: Accent) -> String {
    let text = phonemes
        .replace("kəkˈoːɹoʊ", "kˈoʊkəɹoʊ")
        .replace("kəkˈɔːɹəʊ", "kˈəʊkəɹəʊ")
        .replace('ʲ', "j")
        .replace('r', "ɹ")
        .replace('x', "k")
        .replace('ɬ', "l");
    let text = replace_str(&text, &POST.hundred, " ");
    let text = replace_str(&text, &POST.z, "z");
    match accent {
        Accent::Us => replace_str(&text, &POST.ninety, "di"),
        Accent::Uk => text,
    }
}

/// `chunkPhonemes` (step 5): pieces of at most [`MAX_PHONEMES`] symbols, cut at the last space
/// at or before the limit when it is past half of it, else at the limit.
#[must_use]
pub fn chunk_phonemes(phonemes: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut remaining: Vec<char> = phonemes.chars().collect();
    while remaining.len() > MAX_PHONEMES {
        // `lastIndexOf(' ', MAX)`: the last space at an index ≤ MAX.
        let boundary = remaining[..=MAX_PHONEMES]
            .iter()
            .rposition(|&c| c == ' ')
            .filter(|&at| at * 2 >= MAX_PHONEMES)
            .unwrap_or(MAX_PHONEMES);
        let chunk: String = remaining[..boundary].iter().collect();
        chunks.push(chunk.trim_matches(is_js_space).to_owned());
        remaining.drain(..boundary);
    }
    let last: String = remaining.iter().collect();
    let last = last.trim_matches(is_js_space);
    if !last.is_empty() {
        chunks.push(last.to_owned());
    }
    chunks.retain(|chunk| !chunk.is_empty());
    chunks
}

/// `phonemesToTokens` (step 6): token ids with 0 at both ends; unknown symbols are dropped.
#[must_use]
pub fn tokens(phonemes: &str) -> Vec<i64> {
    let mut ids = vec![0];
    ids.extend(phonemes.chars().filter_map(vocab::id));
    ids.push(0);
    ids
}

/// The whole phoneme string of `text` (steps 1–4): `textToPhonemes`.
pub fn phoneme_string(espeak: &Espeak, text: &str, accent: Accent) -> Result<String, EspeakError> {
    let mut out = String::new();
    for piece in split(&normalize(text)) {
        match piece {
            Piece::Punct(punct) => out.push_str(&punct),
            Piece::Text(words) => out.push_str(&espeak.phonemize(accent.espeak_voice(), &words)?),
        }
    }
    let out = out.replace('«', "(").replace('»', ")");
    Ok(postprocess(&out, accent)
        .trim_matches(is_js_space)
        .to_owned())
}

/// `text` as the model's phoneme chunks (steps 1–5).
pub fn phonemize(espeak: &Espeak, text: &str, accent: Accent) -> Result<Vec<String>, EspeakError> {
    Ok(chunk_phonemes(&phoneme_string(espeak, text, accent)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_compiles() {
        let _ = &*ENGLISH;
        let _ = &*POST;
    }
}
