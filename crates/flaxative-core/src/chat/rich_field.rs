//! A rich text field (Bio editor spec §3.3, §5.2, §5.3, §8.1): text as the user sees it, with
//! the spans that stand for something else on the wire, outside any channel's composer.
//!
//! - [`hydrate`] fills a field from wire text, as the original's `convertMarkdownToSegments`
//!   (`fork:fluxer_app/src/features/messaging/utils/MarkdownToSegmentUtils.ts:10-86`):
//!   `<@id>` becomes `@tag` when the user is known, `<#id>` `#name` when the channel is known
//!   and named, `<:name:id>` / `<a:name:id>` `:current name:` when the emoji is known. Anything
//!   else stays as written, role mentions included (a bio does not render them), and nothing
//!   inside inline code or a code fence is touched. A token whose name the way back would not
//!   see as a span (inside markup or a link the display text forms, or under a typed
//!   `:shortcode:`) stays as written too, so that filling never damages a token.
//! - [`RichField::edited`] and [`RichField::insert`] keep the spans over their names: spans
//!   an edit cuts into are dropped (their text stays as typed), the others move.
//! - [`RichField::wire`] is [`content::convert_raw`]: the spans' wire forms, typed
//!   `:name:` emoji converted by the rules, untrimmed.
//!
//! The span upkeep (`replace`, `adjust_spans`, `clamp_boundary`) is the composer's, moved
//! here; the composer imports it. No text reaches `Debug`: a field prints its lengths.

use std::fmt;
use std::ops::Range;

use fluxer_proto::Snowflake;

use super::composer::{MentionKind, MentionSpan};
use super::content::{self, ConvertRules, protected_len};
use super::port::EmojiRef;

/// Text as shown, its cursor and its spans.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RichField {
    /// The text as shown, with mentions and custom emoji by name.
    pub text: String,
    /// The cursor, a byte offset into `text` on a character boundary.
    pub cursor: usize,
    /// What the spans of `text` stand for, in text order, disjoint.
    pub mentions: Vec<MentionSpan>,
}

impl fmt::Debug for RichField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RichField({} bytes, {} spans)",
            self.text.len(),
            self.mentions.len()
        )
    }
}

impl RichField {
    /// The text box now shows `text` with the cursor at byte `cursor`: the spans follow the
    /// change, the cursor is clamped to a character boundary.
    pub fn edited(&mut self, text: &str, cursor: usize) {
        if self.text != text {
            adjust_spans(&mut self.mentions, &self.text, text);
            text.clone_into(&mut self.text);
        }
        self.cursor = clamp_boundary(&self.text, cursor);
    }

    /// Replaces `range` (clamped to character boundaries) with `insert`, recording a span
    /// over it when `kind` is given; the cursor goes after it.
    pub fn insert(&mut self, range: Range<usize>, insert: &str, kind: Option<MentionKind>) {
        let start = clamp_boundary(&self.text, range.start);
        replace(&mut self.text, &mut self.mentions, range, insert, kind);
        self.cursor = start + insert.len();
    }

    /// The wire form of the text ([`content::convert_raw`]).
    #[must_use]
    pub fn wire(&self, rules: &ConvertRules) -> String {
        content::convert_raw(&self.text, &self.mentions, rules)
    }

    /// The byte ranges of the spans, in text order.
    #[must_use]
    pub fn spans(&self) -> Vec<Range<usize>> {
        self.mentions
            .iter()
            .map(|span| span.start..span.end)
            .collect()
    }
}

/// What [`hydrate`] knows of the ids a wire text names.
pub struct Names<'a> {
    /// A known user's tag, without `@` (`selectors::profile::user_tag`).
    pub user: &'a dyn Fn(Snowflake) -> Option<String>,
    /// A known channel's name, without `#`; `None` for an unknown or unnamed channel.
    pub channel: &'a dyn Fn(Snowflake) -> Option<String>,
    /// A known custom emoji's current name and whether it is animated, in any guild the
    /// user is in, usable or not. The field shows the current name; the span keeps the
    /// wire's own name and form, so that the token goes back unchanged (the original's
    /// segments remember their `actualText`).
    pub emoji: &'a dyn Fn(Snowflake) -> Option<(String, bool)>,
}

/// A field filled from `wire` (spec §5.2), the cursor at the end. Never panics, whatever the
/// text.
#[must_use]
pub fn hydrate(wire: &str, names: &Names<'_>) -> RichField {
    // Tokens kept as written because the display text would hide them from the way back;
    // the set only grows, so this ends after at most one pass per token.
    let mut literal: Vec<usize> = Vec::new();
    loop {
        let (field, origins) = fill(wire, names, &literal);
        let hidden = hidden_spans(&field.text, &field.mentions);
        if hidden.is_empty() {
            return field;
        }
        literal.extend(hidden.into_iter().map(|index| origins[index]));
    }
}

/// One filling pass: the field and, for each span, the byte offset of its token in `wire`.
fn fill(wire: &str, names: &Names<'_>, literal: &[usize]) -> (RichField, Vec<usize>) {
    let mut text = String::with_capacity(wire.len());
    let mut mentions = Vec::new();
    let mut origins = Vec::new();
    let mut i = 0;
    while i < wire.len() {
        let rest = &wire[i..];
        if rest.starts_with('<')
            && !literal.contains(&i)
            && let Some((len, shown, kind)) = token(rest, names)
        {
            let start = text.len();
            text.push_str(&shown);
            mentions.push(MentionSpan {
                start,
                end: text.len(),
                kind,
            });
            origins.push(i);
            i += len;
            continue;
        }
        if let Some(len) = protected_len(wire, i) {
            text.push_str(&rest[..len]);
            i += len;
            continue;
        }
        let Some(c) = rest.chars().next() else {
            break;
        };
        text.push(c);
        i += c.len_utf8();
    }
    let cursor = text.len();
    (
        RichField {
            text,
            cursor,
            mentions,
        },
        origins,
    )
}

/// A known token at the start of `rest` (which starts with `<`): its length, its text as
/// shown and its span's kind.
fn token(rest: &str, names: &Names<'_>) -> Option<(usize, String, MentionKind)> {
    let close = rest.find('>')?;
    let inner = &rest[1..close];
    let len = close + 1;
    if inner.starts_with("@&") {
        // Role mentions stay as written (spec §5.2).
        return None;
    }
    if let Some(id) = inner.strip_prefix('@') {
        let id = parse_id(id)?;
        let tag = (names.user)(id)?;
        return Some((len, format!("@{tag}"), MentionKind::User(id)));
    }
    if let Some(id) = inner.strip_prefix('#') {
        let id = parse_id(id)?;
        let name = (names.channel)(id)?;
        return Some((
            len,
            format!("#{}", crate::channel_name::plain(&name)),
            MentionKind::Channel(id),
        ));
    }
    let (animated, emoji) = match inner.strip_prefix("a:") {
        Some(emoji) => (true, emoji),
        None => (false, inner.strip_prefix(':')?),
    };
    let (name, id) = emoji.split_once(':')?;
    if name.is_empty() {
        return None;
    }
    let id = parse_id(id)?;
    let (current, _) = (names.emoji)(id)?;
    Some((
        len,
        format!(":{current}:"),
        MentionKind::Emoji(EmojiRef::Custom {
            id,
            name: name.to_owned(),
            animated,
        }),
    ))
}

/// An id as the original's pattern takes it (`[a-zA-Z0-9]+`), as long as it is a number
/// that fits.
fn parse_id(id: &str) -> Option<Snowflake> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    id.parse::<u64>().ok().map(Snowflake)
}

/// The indices of the spans that [`content::convert_raw`] would not reach at their start:
/// covered by a protected run (markup, a link or code the display text forms) or, whatever
/// the rules, by a typed `:shortcode:` that starts before them.
fn hidden_spans(text: &str, spans: &[MentionSpan]) -> Vec<usize> {
    let mut reached = vec![false; spans.len()];
    let mut under_shortcode = vec![false; spans.len()];
    let mut i = 0;
    while i < text.len() {
        if let Some(len) = protected_len(text, i) {
            i += len;
            continue;
        }
        if let Some(index) = spans.iter().position(|span| span.start == i) {
            reached[index] = true;
            i = spans[index].end;
            continue;
        }
        if let Some(len) = shortcode_len(text, i) {
            for (index, span) in spans.iter().enumerate() {
                if span.start > i && span.start < i + len {
                    under_shortcode[index] = true;
                }
            }
        }
        let Some(c) = text[i..].chars().next() else {
            break;
        };
        i += c.len_utf8();
    }
    (0..spans.len())
        .filter(|&index| !reached[index] || under_shortcode[index])
        .collect()
}

/// The length of what looks like a typed `:name:` (or `:name::skin-tone-N:`) at byte `i`,
/// whether or not it names an emoji (the shape `content`'s conversion tries).
fn shortcode_len(text: &str, i: usize) -> Option<usize> {
    let rest = text[i..].strip_prefix(':')?;
    let name_len = rest.find(':')?;
    let name = &rest[..name_len];
    if name.chars().count() < 2
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '~' | '.' | '-'))
    {
        return None;
    }
    let len = 1 + name_len + 1;
    let after = &rest[name_len + 1..];
    let tone = ":skin-tone-N:".len();
    Some(if after.starts_with(":skin-tone-") && after.len() >= tone {
        len + tone
    } else {
        len
    })
}

/// The largest character boundary of `text` at or before `at`.
pub(crate) fn clamp_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Replaces `range` of `text` with `insert`, moving the spans after it and dropping those it
/// cuts into; `kind` records a span over the inserted text (none over an empty one).
///
/// The spans follow the known range, not a guess from the texts: [`adjust_spans`] would take
/// an inserted `:wave:` beside a `:wave:` span for the old one and keep it where the new one
/// goes (Bio editor plan, Task 1).
pub(crate) fn replace(
    text: &mut String,
    mentions: &mut Vec<MentionSpan>,
    range: Range<usize>,
    insert: &str,
    kind: Option<MentionKind>,
) {
    let start = clamp_boundary(text, range.start);
    let end = clamp_boundary(text, range.end.max(start));
    let mut new = String::with_capacity(text.len() + insert.len());
    new.push_str(&text[..start]);
    new.push_str(insert);
    new.push_str(&text[end..]);
    let delta = new.len().cast_signed() - text.len().cast_signed();
    mentions.retain_mut(|span| {
        if span.end <= start {
            true
        } else if span.start >= end {
            span.start = span.start.saturating_add_signed(delta);
            span.end = span.end.saturating_add_signed(delta);
            true
        } else {
            false
        }
    });
    *text = new;
    if let Some(kind) = kind.filter(|_| !insert.is_empty()) {
        let at = mentions
            .iter()
            .position(|span| span.start > start)
            .unwrap_or(mentions.len());
        mentions.insert(
            at,
            MentionSpan {
                start,
                end: start + insert.len(),
                kind,
            },
        );
    }
}

/// Moves the spans of `old` to where they are in `new`: the one changed region is found from
/// the common prefix and suffix; spans before it stay, spans after it move, spans it touches
/// are dropped (the pill was edited).
pub(crate) fn adjust_spans(mentions: &mut Vec<MentionSpan>, old: &str, new: &str) {
    if mentions.is_empty() {
        return;
    }
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let max_suffix = old.len().min(new.len()) - prefix;
    let suffix: usize = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .scan(0, |total, len| {
            *total += len;
            (*total <= max_suffix).then_some(len)
        })
        .sum();
    let old_end = old.len() - suffix;
    let delta = new.len().cast_signed() - old.len().cast_signed();
    mentions.retain_mut(|span| {
        if span.end <= prefix {
            true
        } else if span.start >= old_end {
            span.start = span.start.saturating_add_signed(delta);
            span.end = span.end.saturating_add_signed(delta);
            true
        } else {
            false
        }
    });
}
