//! The spellcheck engine (i18n spec §8.2): Hunspell dictionaries read by `spellbook`, what
//! counts as a word, the language of a draft, and the original's table of 39 dictionaries.
//! No I/O: the caller reads the files (the dictionary store of `flaxative-platform`) and runs
//! everything here off the UI thread.

mod checker;
mod detect;
mod dictionary;
mod table;
mod words;

pub use checker::{BUILT_IN_WORDS, Checker, MAX_SUGGESTIONS};
pub use detect::{DETECT_MAX_CHARS, DETECT_MIN_CHARS, detect, detect_preferring};
pub use dictionary::{Dictionary, MAX_DROPPED_LINES, ParseError, english};
pub use table::{
    FileSpec, LANGUAGES, Language, PACKAGES, Package, language_for, package_for, package_named,
};
pub use words::words;

/// The package bundled with the client, `dictionary-en` (en-US).
pub const BUNDLED_PACKAGE: &str = "dictionary-en";

/// The bundled package's `index.aff`, byte for byte as `PACKAGES` describes it.
pub const BUNDLED_AFF: &str = dictionary::ENGLISH_AFF;
/// The bundled package's `index.dic`, byte for byte as `PACKAGES` describes it.
pub const BUNDLED_DIC: &str = dictionary::ENGLISH_DIC;
