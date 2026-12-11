//! One Hunspell dictionary (`index.aff` and `index.dic`), parsed by `spellbook`.

use std::borrow::Cow;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock};

/// How many malformed `.dic` lines `Dictionary::parse` drops before it gives up. The
/// original's dictionaries need at most three (`tools/spell/measure.md`).
pub const MAX_DROPPED_LINES: usize = 32;

pub(crate) const ENGLISH_AFF: &str = include_str!("../assets/en/index.aff");
pub(crate) const ENGLISH_DIC: &str = include_str!("../assets/en/index.dic");

/// One `.aff`/`.dic` pair, parsed. Cloning shares the parsed data.
#[derive(Clone)]
pub struct Dictionary {
    inner: Arc<spellbook::Dictionary>,
    dropped_lines: usize,
}

/// Why a dictionary could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ParseError {}

impl fmt::Debug for Dictionary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dictionary")
            .field("dropped_lines", &self.dropped_lines)
            .finish_non_exhaustive()
    }
}

impl Dictionary {
    /// Parses a pair. A `.dic` line whose flags `spellbook` refuses (Hunspell skips them; the
    /// original's Danish and Galician dictionaries have such lines) is dropped and the parse
    /// retried, up to `MAX_DROPPED_LINES` times. Any other fault is an error, never a panic.
    /// Takes hundreds of milliseconds for a large dictionary: never on the UI thread.
    pub fn parse(aff: &str, dic: &str) -> Result<Self, ParseError> {
        let mut dic = Cow::Borrowed(dic);
        let mut dropped_lines = 0;
        loop {
            let parsed = catch_unwind(AssertUnwindSafe(|| spellbook::Dictionary::new(aff, &dic)));
            let error = match parsed {
                Ok(Ok(inner)) => {
                    return Ok(Self {
                        inner: Arc::new(inner),
                        dropped_lines,
                    });
                }
                Ok(Err(error)) => error,
                Err(_) => {
                    return Err(ParseError {
                        message: "the dictionary could not be read".to_owned(),
                    });
                }
            };
            let line = match (&error.source, error.line_number) {
                (spellbook::ParseDictionaryErrorSource::Dic, Some(line))
                    if dropped_lines < MAX_DROPPED_LINES =>
                {
                    line
                }
                _ => {
                    return Err(ParseError {
                        message: error.to_string(),
                    });
                }
            };
            match blank_line(&dic, line) {
                Some(blanked) => {
                    dic = Cow::Owned(blanked);
                    dropped_lines += 1;
                }
                None => {
                    return Err(ParseError {
                        message: error.to_string(),
                    });
                }
            }
        }
    }

    /// Whether the dictionary accepts `word` as it is written.
    pub fn check(&self, word: &str) -> bool {
        self.inner.check(word)
    }

    /// The dictionary's suggestions for `word`, best first, appended to `out`.
    pub fn suggest(&self, word: &str, out: &mut Vec<String>) {
        self.inner.suggest(word, out);
    }

    /// How many malformed `.dic` lines the parse dropped.
    pub fn dropped_lines(&self) -> usize {
        self.dropped_lines
    }
}

/// `dic` with its line `line` (1-based) emptied, or `None` when that line is the word count
/// (line 1) or past the end.
fn blank_line(dic: &str, line: usize) -> Option<String> {
    if line < 2 {
        return None;
    }
    let mut start = 0;
    for _ in 1..line {
        start += dic.get(start..)?.find('\n')? + 1;
    }
    let rest = dic.get(start..)?;
    let end = start + rest.find(['\r', '\n']).unwrap_or(rest.len());
    let mut out = String::with_capacity(dic.len());
    out.push_str(&dic[..start]);
    out.push_str(&dic[end..]);
    Some(out)
}

/// The bundled `dictionary-en` 4.0.0 (en-US), parsed on first use and kept for the life of
/// the process. Its files are pinned to the table's SHA-256 by `bundled_english_matches_the_table_hash`.
pub fn english() -> &'static Dictionary {
    static ENGLISH: OnceLock<Dictionary> = OnceLock::new();
    // The bundled files are fixed at build time and parsed by the crate's tests.
    ENGLISH.get_or_init(|| {
        Dictionary::parse(ENGLISH_AFF, ENGLISH_DIC).expect("the bundled English dictionary parses")
    })
}

#[cfg(test)]
mod tests {
    use super::blank_line;

    #[test]
    fn blank_line_empties_one_line_and_keeps_the_rest() {
        assert_eq!(
            blank_line("3\na\nb/X\nc\n", 3).as_deref(),
            Some("3\na\n\nc\n")
        );
        assert_eq!(
            blank_line("2\na\r\nb\r\n", 2).as_deref(),
            Some("2\n\r\nb\r\n")
        );
        assert_eq!(blank_line("1\na", 2).as_deref(), Some("1\n"));
        assert_eq!(blank_line("1\na\n", 1), None);
        assert_eq!(blank_line("1\na\n", 9), None);
    }
}
