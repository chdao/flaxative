//! Gettext PO files as the original's Lingui catalogues write them, and the table `build.rs`
//! embeds (spec §5.4).
//!
//! This file is also compiled into `build.rs` (`#[path]`), so it uses `std` only.
//!
//! - [`parse`] reads a PO file: `msgctxt`, `msgid`, `msgstr`, strings continued on the next
//!   lines, the C escapes gettext writes, comments. The header (`msgid ""`) is skipped, and so
//!   are `#, fuzzy` entries and plural-form entries (`msgid_plural`), which Lingui's ICU
//!   catalogues do not use.
//! - [`merge`] layers catalogues: the first layer that has a non-empty translation of a
//!   (context, source) pair wins; an empty `msgstr` is no translation.
//! - [`encode_table`] and [`decode_table`] are the plain (uncompressed) table of (context,
//!   source, translation) that `build.rs` compresses and the crate reads back.

use std::collections::HashSet;
use std::fmt;

/// One message of a catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// `msgctxt`, which tells apart messages that read the same in English.
    pub context: Option<String>,
    /// `msgid`: the English source.
    pub source: String,
    /// `msgstr`: the translation, empty when there is none.
    pub translation: String,
}

/// A PO file that does not parse, with the line (1-based) where it stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for PoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for PoError {}

/// The keyword whose string is being read (continuation lines append to it).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Context,
    Source,
    Plural,
    Translation,
}

/// The entry being read.
#[derive(Default)]
struct Pending {
    context: Option<String>,
    source: Option<String>,
    translation: Option<String>,
    plural: bool,
    fuzzy: bool,
    /// Line of its first keyword, for errors.
    line: usize,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.context.is_none() && self.source.is_none() && self.translation.is_none()
    }
}

/// Reads a PO file. Entries come out in file order, the header and skipped entries left out.
pub fn parse(text: &str) -> Result<Vec<Entry>, PoError> {
    let mut entries = Vec::new();
    let mut pending = Pending::default();
    let mut field: Option<Field> = None;
    let mut fuzzy_next = false;
    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let line = raw.trim();
        if line.is_empty() {
            field = None;
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            // A comment ends the strings of the entry before it.
            field = None;
            if let Some(flags) = comment.strip_prefix(',')
                && flags.split(',').any(|flag| flag.trim() == "fuzzy")
            {
                fuzzy_next = true;
            }
            continue;
        }
        if line.starts_with('"') {
            let Some(current) = field else {
                return Err(error(number, "a string outside an entry"));
            };
            let value = unquote(line, number)?;
            append(&mut pending, current, &value);
            continue;
        }
        let (keyword, rest) = line
            .split_once(|c: char| c.is_whitespace())
            .ok_or_else(|| error(number, "a keyword without a string"))?;
        let value = unquote(rest.trim(), number)?;
        let next = match keyword {
            "msgctxt" => Field::Context,
            "msgid" => Field::Source,
            "msgid_plural" => Field::Plural,
            "msgstr" => Field::Translation,
            other if other.starts_with("msgstr[") && other.ends_with(']') => Field::Plural,
            other => return Err(error(number, &format!("unknown keyword `{other}`"))),
        };
        // `msgctxt`, or a `msgid` not preceded by its `msgctxt`, starts a new entry.
        let starts_entry = match next {
            Field::Context => true,
            Field::Source => pending.source.is_some() || pending.translation.is_some(),
            _ => false,
        };
        if starts_entry && !pending.is_empty() {
            finish(&mut pending, &mut entries)?;
        }
        if pending.is_empty() {
            pending.line = number;
            pending.fuzzy = fuzzy_next;
            fuzzy_next = false;
        }
        match next {
            Field::Context => pending.context = Some(String::new()),
            Field::Source => {
                if pending.source.is_some() {
                    return Err(error(number, "a second `msgid` in one entry"));
                }
                pending.source = Some(String::new());
            }
            Field::Translation => {
                if pending.source.is_none() {
                    return Err(error(number, "`msgstr` before `msgid`"));
                }
                if pending.translation.is_some() {
                    return Err(error(number, "a second `msgstr` in one entry"));
                }
                pending.translation = Some(String::new());
            }
            Field::Plural => {
                if pending.source.is_none() {
                    return Err(error(number, "a plural form before `msgid`"));
                }
                pending.plural = true;
            }
        }
        append(&mut pending, next, &value);
        field = Some(next);
    }
    if !pending.is_empty() {
        finish(&mut pending, &mut entries)?;
    }
    Ok(entries)
}

/// Layers catalogues, the first one first: a (context, source) pair takes the translation of
/// the first layer that has a non-empty one. Entries without a translation are dropped.
pub fn merge(layers: &[&[Entry]]) -> Vec<Entry> {
    let mut seen: HashSet<(Option<&str>, &str)> = HashSet::new();
    let mut merged = Vec::new();
    for layer in layers {
        for entry in *layer {
            if entry.translation.is_empty() {
                continue;
            }
            if seen.insert((entry.context.as_deref(), entry.source.as_str())) {
                merged.push(entry.clone());
            }
        }
    }
    merged
}

/// `own` then `upstream` (either may be missing), parsed and merged: the table of one locale
/// before compression. `build.rs` does the same, after dropping the translations that do not
/// match their source (`crate::validate`).
pub fn build_table(own: Option<&str>, upstream: Option<&str>) -> Result<Vec<u8>, PoError> {
    let own = own.map(parse).transpose()?.unwrap_or_default();
    let upstream = upstream.map(parse).transpose()?.unwrap_or_default();
    Ok(encode_table(&merge(&[&own, &upstream])))
}

/// The table: a little-endian `u32` count, then per entry a context flag byte (1 when there
/// is a context, then its string), the source and the translation, each string a
/// little-endian `u32` length and its UTF-8 bytes.
pub fn encode_table(entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    push_len(&mut out, entries.len());
    for entry in entries {
        match &entry.context {
            Some(context) => {
                out.push(1);
                push_str(&mut out, context);
            }
            None => out.push(0),
        }
        push_str(&mut out, &entry.source);
        push_str(&mut out, &entry.translation);
    }
    out
}

/// Reads a table [`encode_table`] wrote. `None` when it is cut short, has bytes left over or
/// holds text that is not UTF-8: the caller then has no catalogue, never a panic.
pub fn decode_table(bytes: &[u8]) -> Option<Vec<Entry>> {
    let mut reader = Reader { bytes, at: 0 };
    let count = reader.len()?;
    // Each entry takes at least nine bytes; a count beyond that is a corrupt table.
    if count > bytes.len() / 9 {
        return None;
    }
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let context = match reader.byte()? {
            0 => None,
            1 => Some(reader.string()?),
            _ => return None,
        };
        let source = reader.string()?;
        let translation = reader.string()?;
        entries.push(Entry {
            context,
            source,
            translation,
        });
    }
    (reader.at == bytes.len()).then_some(entries)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn len(&mut self) -> Option<usize> {
        let raw: [u8; 4] = self.take(4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(raw)).ok()
    }

    fn string(&mut self) -> Option<String> {
        let n = self.len()?;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
}

fn push_len(out: &mut Vec<u8>, n: usize) {
    let n = u32::try_from(n).expect("a catalogue string or count above 4 GiB");
    out.extend_from_slice(&n.to_le_bytes());
}

fn push_str(out: &mut Vec<u8>, s: &str) {
    push_len(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

fn append(pending: &mut Pending, field: Field, value: &str) {
    let target = match field {
        Field::Context => pending.context.as_mut(),
        Field::Source => pending.source.as_mut(),
        Field::Translation => pending.translation.as_mut(),
        Field::Plural => None,
    };
    if let Some(target) = target {
        target.push_str(value);
    }
}

fn finish(pending: &mut Pending, entries: &mut Vec<Entry>) -> Result<(), PoError> {
    let done = std::mem::take(pending);
    let Some(source) = done.source else {
        return Err(error(done.line, "an entry without `msgid`"));
    };
    if done.plural || done.fuzzy {
        return Ok(());
    }
    let Some(translation) = done.translation else {
        return Err(error(done.line, "an entry without `msgstr`"));
    };
    // The header.
    if source.is_empty() && done.context.is_none() {
        return Ok(());
    }
    entries.push(Entry {
        context: done.context,
        source,
        translation,
    });
    Ok(())
}

/// The value of a quoted PO string, its escapes resolved.
fn unquote(quoted: &str, line: usize) -> Result<String, PoError> {
    let inner = quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .ok_or_else(|| error(line, "a string not in double quotes"))?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let escaped = chars
                    .next()
                    .ok_or_else(|| error(line, "a string ending in a backslash"))?;
                out.push(match escaped {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    'a' => '\u{7}',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'v' => '\u{b}',
                    '\\' => '\\',
                    '"' => '"',
                    '\'' => '\'',
                    '?' => '?',
                    other => return Err(error(line, &format!("unknown escape `\\{other}`"))),
                });
            }
            '"' => return Err(error(line, "an unescaped double quote inside a string")),
            other => out.push(other),
        }
    }
    Ok(out)
}

fn error(line: usize, message: &str) -> PoError {
    PoError {
        line,
        message: message.to_owned(),
    }
}
