//! The fork's inline-Markdown highlighting for Markdown code blocks, ported from
//! `fork:fluxer_app/src/features/code_highlighting/utils/MarkdownInlineHighlight.ts`: strong,
//! emphasis, strikethrough, code spans, link text and URLs, found with CommonMark's
//! delimiter-stack algorithm, and nested the way the original nests its tags.
//!
//! The original walks UTF-16 code units; this walks bytes. Every character the algorithm
//! looks for is ASCII, so positions agree; wherever the original steps over "any character",
//! this steps over one whole `char`. `\p{P}`/`\p{S}` (punctuation for the flanking rules) is
//! approximated as "not a letter, number, whitespace or control character", which differs
//! from the original only for combining marks.

use std::collections::HashMap;

use super::TokenClass;

/// `MAX_INLINE_DEPTH`: inline tags nest at most this deep.
const MAX_INLINE_DEPTH: usize = 8;
/// `MAX_LINK_DEPTH`: links inside link text are looked at this deep.
const MAX_LINK_DEPTH: usize = 3;
/// `MAX_LINK_DESTINATION_LENGTH`.
const MAX_LINK_DESTINATION_LENGTH: usize = 2048;
/// `MAX_LINK_DESTINATION_PARENTHESES`.
const MAX_LINK_DESTINATION_PARENTHESES: usize = 32;

/// One inline tag over `start..end` of the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct InlineSpan {
    pub start: usize,
    pub end: usize,
    pub class: TokenClass,
}

/// `STRONG_TAG` … `URL_TAG` of the original.
const STRONG: TokenClass = TokenClass::TextStrong;
const EMPHASIS: TokenClass = TokenClass::TextEmphasis;
const STRIKETHROUGH: TokenClass = TokenClass::TextStrikethrough;
/// `CODE_TAG` is `a-co`, the constant class.
const CODE: TokenClass = TokenClass::Constant;
const LINK_TEXT: TokenClass = TokenClass::TextReference;
const URL: TokenClass = TokenClass::TextUri;

/// The inline tags the original adds to a Markdown block, in the order and nesting it
/// writes them: sorted by start, an enclosing tag before the tags inside it, tags that would
/// cross their parent's end or nest deeper than [`MAX_INLINE_DEPTH`] dropped
/// (`addMarkdownInlineHighlights`).
pub(super) fn inline_spans(source: &str) -> Vec<InlineSpan> {
    let spans = find_markdown_inline_spans(source);
    let mut accepted = Vec::with_capacity(spans.len());
    let mut active: Vec<InlineSpan> = Vec::new();
    for span in spans {
        while active.last().is_some_and(|top| top.end <= span.start) {
            active.pop();
        }
        let fits = active.last().is_none_or(|parent| span.end <= parent.end);
        if span.end > span.start && active.len() < MAX_INLINE_DEPTH && fits {
            active.push(span);
            accepted.push(span);
        }
    }
    accepted
}

/// A run of source the inline rules apply to: a paragraph, a heading, a table cell.
#[derive(Debug, Clone, Copy)]
struct Segment {
    start: usize,
    end: usize,
}

/// `findMarkdownInlineSpans`.
fn find_markdown_inline_spans(source: &str) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut atoms = InlineAtoms::default();
    for segment in find_segments(source) {
        scan_atoms(source, segment.start, segment.end, &mut atoms);
        collect_inline_spans(source, segment.start, segment.end, &atoms, 0, &mut spans);
    }
    spans.retain(|span| span.end > span.start);
    spans.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    spans
}

// ---------------------------------------------------------------------------------------
// Character helpers
// ---------------------------------------------------------------------------------------

fn byte(source: &str, at: usize) -> Option<u8> {
    source.as_bytes().get(at).copied()
}

/// The character starting at `at` (a char boundary), if any.
fn char_at(source: &str, at: usize) -> Option<char> {
    source.get(at..).and_then(|rest| rest.chars().next())
}

/// The character ending at `at` (a char boundary), if any.
fn char_before(source: &str, at: usize) -> Option<char> {
    source.get(..at).and_then(|head| head.chars().next_back())
}

/// The byte length of the character at `at`; 1 past the end or inside a character, so a
/// scan always moves.
fn char_len(source: &str, at: usize) -> usize {
    char_at(source, at).map_or(1, char::len_utf8)
}

/// The largest char boundary at or below `at`.
fn floor_boundary(source: &str, at: usize) -> usize {
    let mut at = at.min(source.len());
    while !source.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// `WHITESPACE_RE` (`\s`).
fn is_whitespace(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// `PUNCTUATION_RE` (`[\p{P}\p{S}]`), see the module docs.
fn is_punctuation(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_punctuation()
    } else {
        !(c.is_alphanumeric() || c.is_whitespace() || c.is_control())
    }
}

/// `WORD_RE` (`[\p{L}\p{N}]`).
fn is_word(c: char) -> bool {
    c.is_alphanumeric()
}

/// `ESCAPABLE_RE`: ASCII punctuation.
fn is_escapable(b: Option<u8>) -> bool {
    b.is_some_and(|b| b.is_ascii_punctuation())
}

// ---------------------------------------------------------------------------------------
// Block structure (`findSegments`)
// ---------------------------------------------------------------------------------------

/// `FENCE_OPEN_RE`: `^[ \t]*(?:>[ \t]*)*(`{3,}|~{3,})(.*)$` as (fence char, run length,
/// the rest of the line).
fn fence_open(line: &str) -> Option<(u8, usize, &str)> {
    let bytes = line.as_bytes();
    let mut at = 0;
    while matches!(bytes.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    while bytes.get(at) == Some(&b'>') {
        at += 1;
        while matches!(bytes.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
    }
    let fence = *bytes.get(at).filter(|b| matches!(b, b'`' | b'~'))?;
    let run = bytes[at..].iter().take_while(|b| **b == fence).count();
    if run < 3 {
        return None;
    }
    let rest = &line[at + run..];
    // `.` does not match line terminators.
    if rest.contains(['\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    Some((fence, run, rest))
}

/// Leading spaces and tabs.
fn indent(line: &str) -> usize {
    line.bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count()
}

/// After `^[ \t]*`: `\d{1,9}[.)]`, as the length matched.
fn ordered_marker(rest: &[u8]) -> Option<usize> {
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    ((1..=9).contains(&digits) && matches!(rest.get(digits), Some(b'.' | b')')))
        .then_some(digits + 1)
}

/// `SEGMENT_START_RE`: `^[ \t]*(?:>|#{1,6}(?:[ \t]|$)|[-*+][ \t]|\d{1,9}[.)][ \t])`.
fn starts_segment(line: &str) -> bool {
    let rest = &line.as_bytes()[indent(line)..];
    let space_or_end = |b: Option<&u8>| matches!(b, None | Some(b' ' | b'\t'));
    match rest.first() {
        Some(b'>') => true,
        Some(b'#') => {
            let run = rest.iter().take_while(|b| **b == b'#').count();
            run <= 6 && space_or_end(rest.get(run))
        }
        Some(b'-' | b'*' | b'+') => matches!(rest.get(1), Some(b' ' | b'\t')),
        _ => ordered_marker(rest).is_some_and(|len| matches!(rest.get(len), Some(b' ' | b'\t'))),
    }
}

/// `HEADING_RE`: `^ {0,3}#{1,6}(?:[ \t]|$)`.
fn is_heading(line: &str) -> bool {
    let bytes = line.as_bytes();
    let spaces = bytes.iter().take_while(|b| **b == b' ').count();
    if spaces > 3 {
        return false;
    }
    let run = bytes[spaces..].iter().take_while(|b| **b == b'#').count();
    (1..=6).contains(&run) && matches!(bytes.get(spaces + run), None | Some(b' ' | b'\t'))
}

/// `LIST_ITEM_RE`: `^[ \t]*(?:[-*+]|\d{1,9}[.)])(?:[ \t]|$)`.
fn is_list_item(line: &str) -> bool {
    let rest = &line.as_bytes()[indent(line)..];
    let marker = match rest.first() {
        Some(b'-' | b'*' | b'+') => Some(1),
        _ => ordered_marker(rest),
    };
    marker.is_some_and(|len| matches!(rest.get(len), None | Some(b' ' | b'\t')))
}

/// `INDENTED_CODE_RE`: `^(?: {4}| {0,3}\t)`.
fn is_indented_code(line: &str) -> bool {
    let bytes = line.as_bytes();
    let spaces = bytes.iter().take_while(|b| **b == b' ').count();
    spaces >= 4 || (spaces <= 3 && bytes.get(spaces) == Some(&b'\t'))
}

/// `TABLE_ROW_RE`: `^[ \t]*\|`.
fn is_table_row(line: &str) -> bool {
    line.as_bytes().get(indent(line)) == Some(&b'|')
}

/// `pushTableCells`: one segment per cell of a table row.
fn push_table_cells(source: &str, line_start: usize, line_end: usize, segments: &mut Vec<Segment>) {
    let bytes = source.as_bytes();
    let mut cell_start = line_start;
    for cursor in line_start..=line_end {
        if cursor < line_end
            && (bytes[cursor] != b'|' || (cursor > 0 && bytes[cursor - 1] == b'\\'))
        {
            continue;
        }
        if cursor > cell_start {
            segments.push(Segment {
                start: cell_start,
                end: cursor,
            });
        }
        cell_start = cursor + 1;
    }
}

/// `findSegments`: the runs of the source that hold inline content, skipping fenced and
/// indented code.
fn find_segments(source: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut segment: Option<Segment> = None;
    let mut fence: Option<(u8, usize)> = None;
    let mut indented_code = false;
    let mut in_list = false;
    let flush = |segment: &mut Option<Segment>, segments: &mut Vec<Segment>| {
        if let Some(open) = segment.take() {
            segments.push(open);
        }
    };
    let mut line_start = 0;
    loop {
        let newline = source[line_start..].find('\n').map(|at| line_start + at);
        let line_end = newline.unwrap_or(source.len());
        let content_end = if line_end > line_start && byte(source, line_end - 1) == Some(b'\r') {
            line_end - 1
        } else {
            line_end
        };
        let line = &source[line_start..content_end];
        let blank = line.trim().is_empty();
        let fence_match = fence_open(line);
        if let Some((fence_char, fence_len)) = fence {
            if let Some((c, run, rest)) = fence_match
                && c == fence_char
                && run >= fence_len
                && rest.trim().is_empty()
            {
                fence = None;
            }
        } else if indented_code && (blank || is_indented_code(line)) {
            flush(&mut segment, &mut segments);
        } else if blank {
            indented_code = false;
            flush(&mut segment, &mut segments);
        } else {
            indented_code = false;
            if is_list_item(line) {
                in_list = true;
            } else if !line.chars().next().is_some_and(is_whitespace) {
                in_list = false;
            }
            if segment.is_none() && !in_list && is_indented_code(line) {
                indented_code = true;
            } else if let Some((c, run, rest)) = fence_match
                && (c != b'`' || !rest.contains('`'))
            {
                flush(&mut segment, &mut segments);
                fence = Some((c, run));
            } else if is_table_row(line) {
                flush(&mut segment, &mut segments);
                push_table_cells(source, line_start, content_end, &mut segments);
            } else {
                if starts_segment(line) {
                    flush(&mut segment, &mut segments);
                }
                let open = segment.get_or_insert(Segment {
                    start: line_start,
                    end: content_end,
                });
                open.end = content_end;
                if is_heading(line) {
                    flush(&mut segment, &mut segments);
                }
            }
        }
        match newline {
            Some(at) => line_start = at + 1,
            None => break,
        }
    }
    flush(&mut segment, &mut segments);
    segments
}

// ---------------------------------------------------------------------------------------
// Inline atoms (`scanAtoms`)
// ---------------------------------------------------------------------------------------

/// Code spans and autolinks bind tighter than links and emphasis, so they and the bracket
/// pairs are resolved once per segment.
#[derive(Default)]
struct InlineAtoms {
    code_ends: HashMap<usize, usize>,
    autolink_ends: HashMap<usize, usize>,
    bracket_ends: HashMap<usize, usize>,
}

/// `countRun`: how many copies of the byte at `start` follow, up to `end`.
fn count_run(source: &str, start: usize, end: usize) -> usize {
    let bytes = source.as_bytes();
    let first = bytes[start];
    1 + bytes[start + 1..end.max(start + 1)]
        .iter()
        .take_while(|b| **b == first)
        .count()
}

/// `AUTOLINK_RE` at `start` (`<[a-z][a-z0-9+.-]{1,31}:[^\s<>]*>`, case-insensitive), as the
/// byte length matched, capped at `end - start`.
fn autolink_len(source: &str, start: usize, end: usize) -> usize {
    let bytes = source.as_bytes();
    if bytes.get(start) != Some(&b'<') || !bytes.get(start + 1).is_some_and(u8::is_ascii_alphabetic)
    {
        return 0;
    }
    let scheme = bytes[start + 2..]
        .iter()
        .take(32)
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
        .count();
    // Backtracking cannot help: the scheme is followed by `:`, which the class excludes.
    if !(1..=31).contains(&scheme) || bytes.get(start + 2 + scheme) != Some(&b':') {
        return 0;
    }
    let body_start = start + 3 + scheme;
    let body: usize = source[body_start..]
        .chars()
        .take_while(|c| !is_whitespace(*c) && *c != '<' && *c != '>')
        .map(char::len_utf8)
        .sum();
    if bytes.get(body_start + body) != Some(&b'>') {
        return 0;
    }
    (body_start + body + 1 - start).min(end - start)
}

/// `BARE_URL_RE` at `start` (`https?:\/\/[^\s<>]+`, case-insensitive), capped at
/// `end - start`.
fn bare_url_len(source: &str, start: usize, end: usize) -> usize {
    let rest = &source.as_bytes()[start..];
    let prefix = if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"https://") {
        8
    } else if rest.len() >= 7 && rest[..7].eq_ignore_ascii_case(b"http://") {
        7
    } else {
        return 0;
    };
    let body: usize = source[start + prefix..]
        .chars()
        .take_while(|c| !is_whitespace(*c) && *c != '<' && *c != '>')
        .map(char::len_utf8)
        .sum();
    if body == 0 {
        return 0;
    }
    (prefix + body).min(end - start)
}

/// `scanAtoms`.
fn scan_atoms(source: &str, start: usize, end: usize, atoms: &mut InlineAtoms) {
    let bytes = source.as_bytes();
    let mut backtick_runs: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut cursor = start;
    while cursor < end {
        if bytes[cursor] != b'`' {
            cursor += 1;
            continue;
        }
        let length = count_run(source, cursor, end);
        backtick_runs.entry(length).or_default().push(cursor);
        cursor += length;
    }
    let mut open_brackets: Vec<usize> = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let b = bytes[cursor];
        if b == b'\\' && cursor + 1 < end && is_escapable(byte(source, cursor + 1)) {
            cursor += 2;
        } else if b == b'`' {
            let length = count_run(source, cursor, end);
            let closing = backtick_runs.get(&length).and_then(|positions| {
                let index = positions.partition_point(|at| *at < cursor + length);
                positions.get(index).copied()
            });
            match closing {
                Some(closing) => {
                    atoms.code_ends.insert(cursor, closing + length);
                    cursor = closing + length;
                }
                None => cursor += length,
            }
        } else if b == b'<' {
            let length = autolink_len(source, cursor, end);
            if length > 0 && byte(source, cursor + length - 1) == Some(b'>') {
                atoms.autolink_ends.insert(cursor, cursor + length);
                cursor += length;
            } else {
                cursor += 1;
            }
        } else {
            if b == b'[' {
                open_brackets.push(cursor);
            } else if b == b']'
                && let Some(open) = open_brackets.pop()
            {
                atoms.bracket_ends.insert(open, cursor);
            }
            cursor += char_len(source, cursor);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Links (`findLinkDestination`, `trimBareUrl`)
// ---------------------------------------------------------------------------------------

/// Where a link's destination is: `(url_start, url_end, close)`.
fn find_link_destination(
    source: &str,
    open: usize,
    end: usize,
    atoms: &InlineAtoms,
) -> Option<(usize, usize, usize)> {
    let bytes = source.as_bytes();
    let limit = floor_boundary(source, end.min(open + MAX_LINK_DESTINATION_LENGTH));
    let mut cursor = open + 1;
    while cursor < limit && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    let url_start = cursor;
    if byte(source, cursor) == Some(b'<') {
        while cursor < limit && !matches!(bytes[cursor], b'>' | b'\n') {
            cursor += 1;
        }
        if cursor >= limit || bytes[cursor] != b'>' {
            return None;
        }
        cursor += 1;
    } else {
        let mut depth = 0usize;
        while cursor < limit {
            if atoms.code_ends.contains_key(&cursor) {
                return None;
            }
            let c = char_at(source, cursor)?;
            if c == '\\' {
                cursor += 1 + char_len(source, cursor + 1);
                continue;
            }
            if is_whitespace(c) {
                break;
            }
            if c == '(' {
                depth += 1;
                if depth > MAX_LINK_DESTINATION_PARENTHESES {
                    return None;
                }
            } else if c == ')' {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            cursor += c.len_utf8();
        }
    }
    let url_end = cursor.min(limit);
    let skip_whitespace = |cursor: &mut usize| {
        while *cursor < limit && char_at(source, *cursor).is_some_and(is_whitespace) {
            *cursor += char_len(source, *cursor);
        }
    };
    skip_whitespace(&mut cursor);
    let quote = byte(source, cursor);
    if cursor > url_end && matches!(quote, Some(b'"' | b'\'')) {
        cursor += 1;
        while cursor < limit && byte(source, cursor) != quote {
            cursor += char_len(source, cursor);
        }
        cursor += 1;
        skip_whitespace(&mut cursor);
    }
    if cursor >= limit || byte(source, cursor) != Some(b')') {
        return None;
    }
    Some((url_start, url_end, cursor))
}

/// `trimBareUrl`: trailing punctuation and unbalanced `)` are not part of a bare URL.
fn trim_bare_url(source: &str, start: usize, length: usize) -> usize {
    let url = &source[start..start + length];
    let mut unclosed: i64 = 0;
    for b in url.bytes() {
        match b {
            b'(' => unclosed += 1,
            b')' => unclosed -= 1,
            _ => {}
        }
    }
    let mut trimmed = url;
    while let Some(last) = trimmed.chars().next_back() {
        if last == ')' && unclosed < 0 {
            unclosed += 1;
        } else if !matches!(
            last,
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '*' | '_' | '~'
        ) {
            break;
        }
        trimmed = &trimmed[..trimmed.len() - last.len_utf8()];
    }
    trimmed.len()
}

// ---------------------------------------------------------------------------------------
// Emphasis (`makeDelimiter`, `matchDelimiters`)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Delimiter {
    char: u8,
    position: usize,
    count: usize,
    original_count: usize,
    can_open: bool,
    can_close: bool,
    previous: Option<usize>,
    next: Option<usize>,
}

fn make_delimiter(
    source: &str,
    position: usize,
    count: usize,
    start: usize,
    end: usize,
) -> Delimiter {
    let char = source.as_bytes()[position];
    let before = if position > start {
        char_before(source, position).unwrap_or(' ')
    } else {
        ' '
    };
    let after = if position + count < end {
        char_at(source, position + count).unwrap_or(' ')
    } else {
        ' '
    };
    let before_whitespace = is_whitespace(before);
    let after_whitespace = is_whitespace(after);
    let before_punctuation = is_punctuation(before);
    let after_punctuation = is_punctuation(after);
    let left_flanking =
        !after_whitespace && (!after_punctuation || before_whitespace || before_punctuation);
    let right_flanking =
        !before_whitespace && (!before_punctuation || after_whitespace || after_punctuation);
    let underscore = char == b'_';
    Delimiter {
        char,
        position,
        count,
        original_count: count,
        can_open: left_flanking && (!underscore || !right_flanking || before_punctuation),
        can_close: right_flanking && (!underscore || !left_flanking || after_punctuation),
        previous: None,
        next: None,
    }
}

fn delimiters_pair(opener: &Delimiter, closer: &Delimiter) -> bool {
    if opener.char != closer.char || !opener.can_open {
        return false;
    }
    let sum = opener.original_count + closer.original_count;
    let either_both_ways = opener.can_close || closer.can_open;
    !(either_both_ways
        && sum.is_multiple_of(3)
        && (!opener.original_count.is_multiple_of(3) || !closer.original_count.is_multiple_of(3)))
}

fn emphasis_class(char: u8, used: usize) -> TokenClass {
    if char == b'~' {
        STRIKETHROUGH
    } else if used == 2 {
        STRONG
    } else {
        EMPHASIS
    }
}

fn unlink(delimiters: &mut [Delimiter], index: usize) {
    let (previous, next) = (delimiters[index].previous, delimiters[index].next);
    if let Some(previous) = previous {
        delimiters[previous].next = next;
    }
    if let Some(next) = next {
        delimiters[next].previous = previous;
    }
}

/// CommonMark's delimiter-stack algorithm; `bottoms` records, per kind of closer, how far
/// back a search already failed, so unmatched closers do not rescan the whole list.
fn match_delimiters(delimiters: &mut [Delimiter], spans: &mut Vec<InlineSpan>) {
    let count = delimiters.len();
    for (index, delimiter) in delimiters.iter_mut().enumerate() {
        delimiter.previous = index.checked_sub(1);
        delimiter.next = (index + 1 < count).then_some(index + 1);
    }
    // The list index is the original's `order`.
    let mut bottoms: HashMap<(u8, bool, usize), Option<usize>> = HashMap::new();
    let mut closer = (count > 0).then_some(0);
    while let Some(c) = closer {
        if !delimiters[c].can_close {
            closer = delimiters[c].next;
            continue;
        }
        let key = (
            delimiters[c].char,
            delimiters[c].can_open,
            delimiters[c].original_count % 3,
        );
        let bottom = bottoms.get(&key).copied().flatten();
        let above_bottom = |o: usize| bottom.is_none_or(|bottom| o > bottom);
        let mut opener = delimiters[c].previous;
        while let Some(o) = opener {
            if !above_bottom(o) || delimiters_pair(&delimiters[o], &delimiters[c]) {
                break;
            }
            opener = delimiters[o].previous;
        }
        let Some(o) = opener.filter(|o| above_bottom(*o)) else {
            bottoms.insert(key, delimiters[c].previous);
            let next = delimiters[c].next;
            if !delimiters[c].can_open {
                unlink(delimiters, c);
            }
            closer = next;
            continue;
        };
        let used = if delimiters[o].count >= 2 && delimiters[c].count >= 2 {
            2
        } else {
            1
        };
        spans.push(InlineSpan {
            start: delimiters[o].position + delimiters[o].count - used,
            end: delimiters[c].position + used,
            class: emphasis_class(delimiters[c].char, used),
        });
        delimiters[o].count -= used;
        delimiters[c].count -= used;
        delimiters[c].position += used;
        delimiters[o].next = Some(c);
        delimiters[c].previous = Some(o);
        if delimiters[o].count == 0 {
            unlink(delimiters, o);
        }
        if delimiters[c].count == 0 {
            let next = delimiters[c].next;
            unlink(delimiters, c);
            closer = next;
        }
    }
}

// ---------------------------------------------------------------------------------------
// One segment (`collectInlineSpans`)
// ---------------------------------------------------------------------------------------

fn collect_inline_spans(
    source: &str,
    start: usize,
    end: usize,
    atoms: &InlineAtoms,
    link_depth: usize,
    spans: &mut Vec<InlineSpan>,
) {
    let bytes = source.as_bytes();
    let mut delimiters: Vec<Delimiter> = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let b = bytes[cursor];
        if b == b'\\' && cursor + 1 < end && is_escapable(byte(source, cursor + 1)) {
            cursor += 2;
            continue;
        }
        if b == b'`' {
            match atoms.code_ends.get(&cursor) {
                Some(&code_end) if code_end <= end => {
                    spans.push(InlineSpan {
                        start: cursor,
                        end: code_end,
                        class: CODE,
                    });
                    cursor = code_end;
                }
                _ => cursor += count_run(source, cursor, end),
            }
            continue;
        }
        if b == b'<'
            && let Some(&autolink_end) = atoms.autolink_ends.get(&cursor)
            && autolink_end <= end
        {
            spans.push(InlineSpan {
                start: cursor,
                end: autolink_end,
                class: URL,
            });
            cursor = autolink_end;
            continue;
        }
        if b == b'['
            && let Some(&text_end) = atoms.bracket_ends.get(&cursor)
            && text_end + 1 < end
            && bytes[text_end + 1] == b'('
            && let Some((url_start, url_end, close)) =
                find_link_destination(source, text_end + 1, end, atoms)
        {
            if text_end > cursor + 1 {
                spans.push(InlineSpan {
                    start: cursor + 1,
                    end: text_end,
                    class: LINK_TEXT,
                });
                if link_depth < MAX_LINK_DEPTH {
                    collect_inline_spans(
                        source,
                        cursor + 1,
                        text_end,
                        atoms,
                        link_depth + 1,
                        spans,
                    );
                }
            }
            if url_end > url_start {
                spans.push(InlineSpan {
                    start: url_start,
                    end: url_end,
                    class: URL,
                });
            }
            cursor = close + 1;
            continue;
        }
        if matches!(b, b'h' | b'H')
            && (cursor == start || !char_before(source, cursor).is_some_and(is_word))
        {
            let length = trim_bare_url(source, cursor, bare_url_len(source, cursor, end));
            if length > 0 {
                spans.push(InlineSpan {
                    start: cursor,
                    end: cursor + length,
                    class: URL,
                });
                cursor += length;
                continue;
            }
        }
        if matches!(b, b'*' | b'_' | b'~') {
            let run = count_run(source, cursor, end);
            if b != b'~' || run == 2 {
                delimiters.push(make_delimiter(source, cursor, run, start, end));
            }
            cursor += run;
            continue;
        }
        cursor += char_len(source, cursor);
    }
    match_delimiters(&mut delimiters, spans);
}
