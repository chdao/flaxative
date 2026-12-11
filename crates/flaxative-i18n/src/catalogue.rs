//! The translations of one locale, and the embedded ones (spec §5.4).
//!
//! `build.rs` writes one zstd-compressed table per locale that has a PO file
//! (`locales/own/<code>.po` before `locales/upstream/<code>.po`). A table is decompressed on
//! the first lookup in its locale and kept for the life of the process.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::locale::LOCALES;
use crate::po::{self, Entry, PoError};

// `TABLES: &[(&str, &[u8])]`, written by `build.rs`.
include!(concat!(env!("OUT_DIR"), "/catalogues.rs"));

/// The translations of one locale: (context, source) to translation.
#[derive(Debug, Default)]
pub struct Catalogue {
    plain: HashMap<Box<str>, Box<str>>,
    contextual: HashMap<Box<str>, HashMap<Box<str>, Box<str>>>,
}

impl Catalogue {
    /// A catalogue from entries: the first translation of a (context, source) pair wins, and
    /// an entry with an empty translation is dropped.
    pub fn from_entries(entries: impl IntoIterator<Item = Entry>) -> Self {
        let mut catalogue = Catalogue::default();
        for entry in entries {
            if entry.translation.is_empty() {
                continue;
            }
            let map = match entry.context {
                Some(context) => catalogue.contextual.entry(context.into()).or_default(),
                None => &mut catalogue.plain,
            };
            map.entry(entry.source.into())
                .or_insert(entry.translation.into());
        }
        catalogue
    }

    /// A catalogue from the text of a PO file, as `build.rs` reads one.
    pub fn from_po(text: &str) -> Result<Self, PoError> {
        Ok(Self::from_entries(po::parse(text)?))
    }

    /// A catalogue from a table of [`po::encode_table`], or `None` when it is corrupt.
    pub fn from_table(table: &[u8]) -> Option<Self> {
        po::decode_table(table).map(Self::from_entries)
    }

    /// The translation of `source` under `context`, if there is one.
    pub fn get(&self, context: Option<&str>, source: &str) -> Option<&str> {
        let map = match context {
            Some(context) => self.contextual.get(context)?,
            None => &self.plain,
        };
        map.get(source).map(|text| &**text)
    }

    /// The number of translations.
    pub fn len(&self) -> usize {
        self.plain.len() + self.contextual.values().map(HashMap::len).sum::<usize>()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The embedded catalogue of `LOCALES[index]`, loaded on first use; `None` when that locale
/// has none. A table that does not decompress or decode gives an empty catalogue: catalogue
/// data never panics the client.
pub(crate) fn embedded(index: usize) -> Option<&'static Catalogue> {
    static LOADED: [OnceLock<Option<Catalogue>>; LOCALES.len()] =
        [const { OnceLock::new() }; LOCALES.len()];
    let slot = LOADED.get(index)?;
    slot.get_or_init(|| {
        let code = LOCALES[index].code;
        let (_, compressed) = TABLES.iter().find(|(name, _)| *name == code)?;
        let table = zstd::decode_all(*compressed).unwrap_or_default();
        Some(Catalogue::from_table(&table).unwrap_or_default())
    })
    .as_ref()
}
