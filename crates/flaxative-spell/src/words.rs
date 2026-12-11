//! What counts as a word to check (spec §8.5).
//!
//! A word is a run of letters (with their combining marks), where an apostrophe (`'`, `’`) or a
//! zero-width joiner between two letters stays inside the word (`don't`, Persian's ZWNJ).
//! Skipped, never returned:
//! - code: inline spans (`` `x` ``, closed by the same number of backticks) and fences
//!   (```` ``` ````, to the closing fence or the end of the text);
//! - URLs (`http://`, `https://`, to the next whitespace);
//! - mentions and references: `@name`, `#channel`, `<@123>`, `<@!123>`, `<@&123>`, `<#123>`,
//!   `</command:123>`, `<t:123:R>`;
//! - emoji: shortcodes (`:smile:`) and custom emoji (`<:name:123>`, `<a:name:123>`);
//! - a word with a digit or an underscore (`mp3`, `snake_case`);
//! - text in scripts written without spaces between words (Chinese, Japanese, Thai, Lao,
//!   Khmer, Myanmar, Tibetan), which no dictionary of the table checks.
//!
//! The word under the cursor while it is being typed is the caller's to skip.

use std::ops::Range;

/// The words of `text` to check, as byte ranges on character boundaries, in order.
pub fn words(text: &str) -> Vec<Range<usize>> {
    let skipped = skipped_spans(text);
    let mut skipped = skipped.iter().peekable();
    let mut out = Vec::new();
    for token in tokens(text) {
        while skipped.next_if(|span| span.end <= token.start).is_some() {}
        if skipped.peek().is_some_and(|span| span.start < token.end) {
            continue;
        }
        if is_checkable(&text[token.clone()]) {
            out.push(token);
        }
    }
    out
}

/// Runs of word characters, with a joiner kept only between two word characters.
fn tokens(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut end = 0;
    let mut pending_joiner = false;
    for (index, c) in text.char_indices() {
        if is_word_char(c) {
            if start.is_none() {
                start = Some(index);
            }
            pending_joiner = false;
            end = index + c.len_utf8();
        } else if is_joiner(c) && start.is_some() && !pending_joiner {
            pending_joiner = true;
        } else if let Some(begin) = start.take() {
            out.push(begin..end);
            pending_joiner = false;
        }
    }
    if let Some(begin) = start {
        out.push(begin..end);
    }
    out
}

fn is_checkable(word: &str) -> bool {
    word.chars().any(char::is_alphabetic)
        && !word
            .chars()
            .any(|c| c.is_numeric() || c == '_' || is_unspaced_script(c))
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || is_combining_mark(c)
}

fn is_joiner(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '\u{200C}' | '\u{200D}')
}

/// The combining marks of the scripts the dictionaries cover (Latin, Greek, Cyrillic,
/// Hebrew, Arabic and Persian, Devanagari), which `char::is_alphanumeric` leaves out.
fn is_combining_mark(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{0483}'..='\u{0489}'
        | '\u{0591}'..='\u{05BD}'
        | '\u{05BF}'
        | '\u{05C1}'..='\u{05C2}'
        | '\u{05C4}'..='\u{05C5}'
        | '\u{05C7}'
        | '\u{0610}'..='\u{061A}'
        | '\u{064B}'..='\u{065F}'
        | '\u{0670}'
        | '\u{06D6}'..='\u{06DC}'
        | '\u{06DF}'..='\u{06E4}'
        | '\u{06E7}'..='\u{06E8}'
        | '\u{06EA}'..='\u{06ED}'
        | '\u{0900}'..='\u{0903}'
        | '\u{093A}'..='\u{094F}'
        | '\u{0951}'..='\u{0957}'
        | '\u{0962}'..='\u{0963}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{FE20}'..='\u{FE2F}')
}

/// Scripts written without spaces between words.
fn is_unspaced_script(c: char) -> bool {
    matches!(c,
        '\u{0E00}'..='\u{0EFF}'     // Thai, Lao
        | '\u{0F00}'..='\u{0FFF}'   // Tibetan
        | '\u{1000}'..='\u{109F}'   // Myanmar
        | '\u{1780}'..='\u{17FF}'   // Khmer
        | '\u{3040}'..='\u{30FF}'   // Hiragana, Katakana
        | '\u{31F0}'..='\u{31FF}'
        | '\u{3400}'..='\u{4DBF}'   // CJK
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FF66}'..='\u{FF9F}'
        | '\u{20000}'..='\u{3FFFF}')
}

/// The byte ranges that hold no words to check, sorted and merged.
fn skipped_spans(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let rest = &text[index..];
        let span = match bytes[index] {
            b'`' => code_span(text, index),
            b'<' => angle_reference(text, index),
            b'@' | b'#' if !preceded_by_word(text, index) => mention(text, index),
            b':' => shortcode(text, index),
            b'h' | b'H' if starts_url(rest) && !preceded_by_word(text, index) => {
                Some(index..until_whitespace(text, index))
            }
            _ => None,
        };
        match span {
            Some(span) if span.end > index => {
                index = span.end;
                spans.push(span);
            }
            _ => index += rest.chars().next().map_or(1, char::len_utf8),
        }
    }
    spans
}

fn preceded_by_word(text: &str, index: usize) -> bool {
    text[..index].chars().next_back().is_some_and(is_word_char)
}

fn starts_url(rest: &str) -> bool {
    let prefix = |p: &str| {
        rest.get(..p.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(p))
    };
    prefix("https://") || prefix("http://")
}

fn until_whitespace(text: &str, from: usize) -> usize {
    text[from..]
        .find(char::is_whitespace)
        .map_or(text.len(), |offset| from + offset)
}

/// `` `code` `` or a fence: a run of backticks closed by a run of the same length. An
/// unclosed fence (three or more) runs to the end; an unclosed single backtick is text.
fn code_span(text: &str, start: usize) -> Option<Range<usize>> {
    let ticks = text[start..].bytes().take_while(|&b| b == b'`').count();
    let body = start + ticks;
    let mut search = body;
    while let Some(offset) = text[search..].find('`') {
        let at = search + offset;
        let run = text[at..].bytes().take_while(|&b| b == b'`').count();
        if run == ticks {
            return Some(start..at + run);
        }
        search = at + run;
    }
    if ticks >= 3 {
        Some(start..text.len())
    } else {
        Some(start..body)
    }
}

/// `<@123>`, `<@!123>`, `<@&123>`, `<#123>`, `<:name:123>`, `<a:name:123>`, `<t:123:R>`,
/// `</command:123>` or `<https://…>`: closed by `>` with no whitespace inside.
fn angle_reference(text: &str, start: usize) -> Option<Range<usize>> {
    let inner = &text[start + 1..];
    let opens = inner.starts_with(['@', '#', ':', '/'])
        || inner.starts_with("a:")
        || inner.starts_with("t:")
        || starts_url(inner);
    if !opens {
        return None;
    }
    let close = inner.find(|c: char| c == '>' || c.is_whitespace())?;
    inner[close..]
        .starts_with('>')
        .then_some(start..start + 1 + close + 1)
}

/// `@name` or `#channel`: the sign and the name after it (letters, digits, `_`, `.`, `-`).
fn mention(text: &str, start: usize) -> Option<Range<usize>> {
    let name_len: usize = text[start + 1..]
        .chars()
        .take_while(|&c| is_word_char(c) || matches!(c, '.' | '-'))
        .map(char::len_utf8)
        .sum();
    (name_len > 0).then_some(start..start + 1 + name_len)
}

/// `:name:` with a name of ASCII letters, digits, `_`, `+` or `-`.
fn shortcode(text: &str, start: usize) -> Option<Range<usize>> {
    let name_len = text[start + 1..]
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-'))
        .count();
    let close = start + 1 + name_len;
    (name_len > 0 && text.as_bytes().get(close) == Some(&b':')).then_some(start..close + 1)
}
