//! Emoji search ranked as the original's `feat/emoji/state/EmojiSearchIndex.ts`, with the
//! query normalised as `normalizeEmojiSearchQuery` (`feat/emoji/state/Emoji.ts`).
//!
//! Results are ordered by match tier, then frecency (higher first), then the unique name in
//! the browser's default collation, then dataset order. The original narrows candidates with
//! a trigram index first; that changes no result (every tier needs the query as a substring
//! of one name or keyword), so a scan over the ~2 000 emoji does the same.

use std::cmp::Ordering;

use crate::data::{Emoji, dataset};

/// How well an emoji matches a query; lower is better.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MatchTier {
    ExactName,
    NameStartsWith,
    /// The query is a whole word of a name (`_` or a capital letter around it, an optional
    /// plural `s` after it).
    NameBoundary,
    NameContains,
    /// A keyword equals or starts with the query.
    KeywordStartsWith,
    KeywordContains,
}

/// Punctuation queries the original maps to names (`PUNCTUATION_QUERY_ALIASES`).
const PUNCTUATION_ALIASES: [(&str, &str); 6] = [
    ("!", "exclamation"),
    ("!!", "bangbang"),
    ("!?", "interrobang"),
    ("?", "question"),
    ("+1", "thumbsup"),
    ("-1", "thumbsdown"),
];

/// Trims, drops surrounding colons, turns spaces into `_`, maps punctuation aliases and
/// lowercases: the form [`match_tier`] expects.
pub fn normalize_query(query: &str) -> String {
    let trimmed = query
        .trim()
        .trim_start_matches(':')
        .trim_end_matches(':')
        .replace(' ', "_");
    let aliased = PUNCTUATION_ALIASES
        .iter()
        .find(|(from, _)| *from == trimmed)
        .map_or(trimmed.as_str(), |(_, to)| to);
    aliased.to_lowercase()
}

fn is_boundary(c: Option<char>) -> bool {
    match c {
        None | Some('_') => true,
        Some(c) => c.is_ascii_uppercase(),
    }
}

/// `hasBoundaryMatch`: the query occurs in `lower` with a boundary before and after it (or a
/// plural `s` and then a boundary). Boundaries are read from `name` in its own case.
fn has_boundary_match(name: &str, lower: &str, query: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let lower: Vec<char> = lower.chars().collect();
    let query: Vec<char> = query.chars().collect();
    if query.is_empty() || query.len() > lower.len() {
        return false;
    }
    // Lowercasing can change the length of exotic names; then read boundaries in lowercase.
    let cased = if name.len() == lower.len() {
        &name
    } else {
        &lower
    };
    let at = |i: usize| cased.get(i).copied();
    for start in 0..=lower.len() - query.len() {
        if lower[start..start + query.len()] != query[..] {
            continue;
        }
        let before = if start == 0 { None } else { at(start - 1) };
        if !is_boundary(before) {
            continue;
        }
        let end = start + query.len();
        if is_boundary(at(end)) {
            return true;
        }
        if lower.get(end) == Some(&'s') && is_boundary(at(end + 1)) {
            return true;
        }
    }
    false
}

/// The tier at which an emoji with these names and keywords matches an already
/// [normalised](normalize_query) query, or `None`. Usable for custom emoji too.
pub fn match_tier(names: &[&str], keywords: &[&str], query: &str) -> Option<MatchTier> {
    let lower_names: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    if lower_names.iter().any(|n| n == query) {
        return Some(MatchTier::ExactName);
    }
    if lower_names.iter().any(|n| n.starts_with(query)) {
        return Some(MatchTier::NameStartsWith);
    }
    if names
        .iter()
        .zip(&lower_names)
        .any(|(name, lower)| has_boundary_match(name, lower, query))
    {
        return Some(MatchTier::NameBoundary);
    }
    if lower_names.iter().any(|n| n.contains(query)) {
        return Some(MatchTier::NameContains);
    }
    let mut keyword_contains = false;
    for keyword in keywords {
        let lower = keyword.to_lowercase();
        if lower.starts_with(query) {
            return Some(MatchTier::KeywordStartsWith);
        }
        keyword_contains |= lower.contains(query);
    }
    keyword_contains.then_some(MatchTier::KeywordContains)
}

/// Primary collation weight of a character, approximating the ICU root collation that
/// `String#localeCompare` uses: punctuation, then digits, then letters case- and
/// accent-insensitively.
fn primary_weight(c: char) -> (u8, u32) {
    const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    if let Some(i) = PUNCTUATION.find(c) {
        return (0, i as u32);
    }
    if c.is_ascii_digit() {
        return (1, c as u32);
    }
    let base = match c {
        'à'..='å' | 'À'..='Å' => 'a',
        'ç' | 'Ç' => 'c',
        'è'..='ë' | 'È'..='Ë' => 'e',
        'ì'..='ï' | 'Ì'..='Ï' => 'i',
        'ñ' | 'Ñ' => 'n',
        'ò'..='ö' | 'Ò'..='Ö' => 'o',
        'ù'..='ü' | 'Ù'..='Ü' => 'u',
        c => c.to_lowercase().next().unwrap_or(c),
    };
    if base.is_alphabetic() {
        (2, base as u32)
    } else {
        (3, c as u32)
    }
}

/// Orders two names as the original's `localeCompare` does for emoji names (a close
/// approximation of ICU's root collation: see [`primary_weight`]).
pub fn compare_names(a: &str, b: &str) -> Ordering {
    let primary = |s: &str| s.chars().map(primary_weight).collect::<Vec<_>>();
    primary(a).cmp(&primary(b)).then_with(|| {
        // Secondary/tertiary: unaccented before accented, lowercase before uppercase.
        let rank = |c: char| (!c.is_ascii(), c.is_uppercase(), c);
        a.chars().map(rank).cmp(b.chars().map(rank))
    })
}

/// Searches the Unicode emoji. `limit` 0 means no limit, as in the original. An empty
/// query returns every emoji in dataset order.
pub fn search(query: &str, limit: usize) -> Vec<&'static Emoji> {
    search_with(query, limit, |_| 0.0)
}

/// [`search`] with a frecency score per emoji (e.g. from [`crate::Frecency::score`]), which
/// orders results within a tier.
pub fn search_with(
    query: &str,
    limit: usize,
    frecency: impl Fn(&Emoji) -> f64,
) -> Vec<&'static Emoji> {
    let all = dataset().all();
    let query = normalize_query(query);
    let cap = if limit == 0 { usize::MAX } else { limit };
    if query.is_empty() {
        return all.iter().take(cap).collect();
    }
    let mut results: Vec<(MatchTier, f64, usize)> = Vec::new();
    for (order, emoji) in all.iter().enumerate() {
        let names: Vec<&str> = emoji.names.iter().map(String::as_str).collect();
        let keywords: Vec<&str> = emoji.keywords.iter().map(String::as_str).collect();
        if let Some(tier) = match_tier(&names, &keywords, &query) {
            results.push((tier, frecency(emoji), order));
        }
    }
    results.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| compare_names(all[a.2].name(), all[b.2].name()))
            .then_with(|| a.2.cmp(&b.2))
    });
    results
        .into_iter()
        .take(cap)
        .map(|(_, _, order)| &all[order])
        .collect()
}
