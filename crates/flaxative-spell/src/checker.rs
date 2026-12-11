//! Checking a text against the loaded dictionaries, the personal words and the built-ins.

use std::collections::HashSet;
use std::ops::Range;

use crate::dictionary::Dictionary;
use crate::words::words;

/// Words always accepted: the original's (`Spellcheck.ts:108`) and the client's name.
pub const BUILT_IN_WORDS: [&str; 5] = ["Fluxer", "fluxer", "Hampus", "Flaxative", "flaxative"];

/// At most this many suggestions, gathered across the dictionaries, as the original
/// (`Spellcheck.ts:939-957`). The composer's menu shows the first six.
pub const MAX_SUGGESTIONS: usize = 12;

/// The dictionaries of the languages being checked and the personal dictionary. A word is
/// correct when any dictionary accepts it, or it is a personal or built-in word.
#[derive(Clone, Debug, Default)]
pub struct Checker {
    dictionaries: Vec<Dictionary>,
    added: Vec<String>,
}

impl Checker {
    /// A checker over `dictionaries`, accepting the `personal` words too.
    pub fn new<I, S>(dictionaries: Vec<Dictionary>, personal: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut added: Vec<String> = BUILT_IN_WORDS.iter().map(|&w| w.to_owned()).collect();
        for word in personal {
            let word = word.as_ref().trim();
            if !word.is_empty() && !added.iter().any(|known| known == word) {
                added.push(word.to_owned());
            }
        }
        Self {
            dictionaries,
            added,
        }
    }

    /// Whether any dictionary is loaded. Without one nothing is misspelled.
    pub fn has_dictionaries(&self) -> bool {
        !self.dictionaries.is_empty()
    }

    /// Whether `word` is correct. A personal or built-in word is also accepted capitalised
    /// and in capitals, as Hunspell accepts a word added to it.
    pub fn is_correct(&self, word: &str) -> bool {
        if self.added.iter().any(|added| matches_added(word, added)) {
            return true;
        }
        let typographic = word
            .contains('\u{2019}')
            .then(|| word.replace('\u{2019}', "'"));
        self.dictionaries.iter().any(|dictionary| {
            dictionary.check(word)
                || typographic
                    .as_deref()
                    .is_some_and(|word| dictionary.check(word))
        })
    }

    /// The byte ranges of the misspelled words of `text` (`words`), in order. Empty when no
    /// dictionary is loaded.
    pub fn misspelled(&self, text: &str) -> Vec<Range<usize>> {
        if !self.has_dictionaries() {
            return Vec::new();
        }
        words(text)
            .into_iter()
            .filter(|range| !self.is_correct(&text[range.clone()]))
            .collect()
    }

    /// Corrections for `word`, each dictionary's in its order, without duplicates, at most
    /// `MAX_SUGGESTIONS`.
    pub fn suggest(&self, word: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut buffer = Vec::new();
        for dictionary in &self.dictionaries {
            buffer.clear();
            dictionary.suggest(word, &mut buffer);
            for suggestion in buffer.drain(..) {
                if seen.insert(suggestion.clone()) {
                    out.push(suggestion);
                }
            }
            if out.len() >= MAX_SUGGESTIONS {
                break;
            }
        }
        out.truncate(MAX_SUGGESTIONS);
        out
    }
}

/// `word` is `added`, its capitalised form or its form in capitals.
fn matches_added(word: &str, added: &str) -> bool {
    if word == added || word == added.to_uppercase() {
        return true;
    }
    let mut chars = added.chars();
    chars.next().is_some_and(|first| {
        let capitalised: String = first.to_uppercase().chain(chars).collect();
        word == capitalised
    })
}
