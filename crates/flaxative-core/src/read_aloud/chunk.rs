//! The generic step and the chunks (read aloud spec §3.6, `TtsSpeechUtils.ts:76-131`), with
//! Charles's first-chunk rule (spec §7.1, §14): the first chunk of each message is at most
//! [`FIRST_CHUNK`] characters, so the natural voice starts within the go/no-go bar. Lengths
//! are in characters (the original counts UTF-16 units; the difference is emoji only).

use std::sync::LazyLock;

use regex::Regex;

/// The natural voice's chunk (`VT:48-49`).
pub const NATURAL_CHUNK: usize = 140;
/// The system voice's chunk (`DEFAULT_CHUNK_LENGTH`).
pub const SYSTEM_CHUNK: usize = 180;
/// The first chunk of a message, at most (Charles, 2026-12-04).
pub const FIRST_CHUNK: usize = 70;
/// The sample's cap (`VT:659-668`).
pub const SAMPLE_CAP: usize = 2000;

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"https?://([^/\s]+)[^\s]*").unwrap_or_else(|_| unreachable!("a valid pattern"))
});

/// `prepareTextForSpeech`: a bare URL becomes its domain, whitespace collapses, and an
/// optional cap applies at a word boundary.
#[must_use]
pub fn generic(text: &str, cap: Option<usize>) -> String {
    let text = URL.replace_all(text, "$1");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match cap {
        None => text,
        Some(0) => String::new(),
        Some(cap) => truncate_at_word(&text, cap),
    }
}

/// `truncateAtWordBoundary`.
fn truncate_at_word(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.to_owned();
    }
    let truncated = &chars[..max];
    match truncated.iter().rposition(|&c| c == ' ') {
        Some(space) if space * 2 > max => truncated[..space].iter().collect(),
        _ => truncated.iter().collect(),
    }
}

/// The last index ≤ `limit` where `needle` (two characters) starts in `chars`.
fn last_index_of(chars: &[char], needle: [char; 2], limit: usize) -> Option<usize> {
    let last = limit.min(chars.len().saturating_sub(2));
    (0..=last)
        .rev()
        .find(|&at| chars.get(at) == Some(&needle[0]) && chars.get(at + 1) == Some(&needle[1]))
}

/// `findChunkBoundary`: punctuation then a space past half the limit, else a space past half,
/// else the limit. `groups` are the punctuation preferred, group by group. The mark must fit
/// in the chunk (the original's `lastIndexOf('. ', limit)` can end a chunk one past it).
fn boundary(chars: &[char], max: usize, groups: &[&[char]]) -> usize {
    let limit = chars.len().min(max);
    for group in groups {
        let best = group
            .iter()
            .filter_map(|&mark| last_index_of(chars, [mark, ' '], limit.saturating_sub(1)))
            .max();
        if let Some(at) = best
            && at * 2 > max
        {
            return at + 1;
        }
    }
    let space = (0..=limit.min(chars.len().saturating_sub(1)))
        .rev()
        .find(|&at| chars[at] == ' ');
    match space {
        Some(at) if at * 2 > max => at,
        _ => limit,
    }
}

const ALL_MARKS: &[char] = &['.', '!', '?', ';', ':', ','];

fn split(text: &str, max: usize, groups: &[&[char]]) -> (String, String) {
    let chars: Vec<char> = text.chars().collect();
    let at = boundary(&chars, max.max(1), groups).max(1);
    let head: String = chars[..at].iter().collect();
    let tail: String = chars[at..].iter().collect();
    (head.trim().to_owned(), tail.trim().to_owned())
}

/// `chunkText`: pieces of at most `limit` characters, none empty.
#[must_use]
pub fn chunks(text: &str, limit: usize) -> Vec<String> {
    let limit = limit.max(1);
    let mut out = Vec::new();
    let mut remaining = text.trim().to_owned();
    while remaining.chars().count() > limit {
        let (head, tail) = split(&remaining, limit, &[ALL_MARKS]);
        if !head.is_empty() {
            out.push(head);
        }
        remaining = tail;
    }
    if !remaining.is_empty() {
        out.push(remaining);
    }
    out
}

/// A message's chunks (Charles's rule): the first at most [`FIRST_CHUNK`] characters, cut at a
/// sentence end, else at `;` `:` `,`, else at a word boundary (each past half of it), else
/// hard; the rest by [`chunks`] at `limit`.
#[must_use]
pub fn chunks_for_message(text: &str, limit: usize) -> Vec<String> {
    let text = text.trim();
    let first_max = FIRST_CHUNK.min(limit.max(1));
    if text.chars().count() <= first_max {
        return if text.is_empty() {
            Vec::new()
        } else {
            vec![text.to_owned()]
        };
    }
    let (head, tail) = split(text, first_max, &[&['.', '!', '?'], &[';', ':', ',']]);
    let mut out = Vec::new();
    if !head.is_empty() {
        out.push(head);
    }
    out.extend(chunks(&tail, limit));
    out
}
