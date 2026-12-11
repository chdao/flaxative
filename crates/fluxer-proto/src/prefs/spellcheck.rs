//! `SyncedPreferences.spellcheck` (top-level field 101): the `SpellcheckSettings` message of
//! `packages/schema/proto/fluxer/user/preferences/v1/preferences.proto` (fork at 92fbde20e,
//! `:40`, `:61-67`). Same treatment as the accessibility and privacy blocks: the owned members
//! are rewritten in place, every other member copied byte for byte. `encode(decode(x)) == x`.
//!
//! | # | member | proto type | wire type | owned |
//! |---|---|---|---|---|
//! | 1 | `enabled` | `optional bool` | `VARINT` | yes |
//! | 2 | `languages` | `repeated string` | `LEN` | yes |
//! | 3 | `personal_dictionary` | `repeated string` | `LEN` | yes |
//! | 4 | `auto_detect` | `optional bool` | `VARINT` | yes |
//! | 5 | `engine` | `optional string` | `LEN` | no: never written |
//!
//! Reading follows the original's `applyMessage`
//! (`fluxer_app/src/features/messaging/state/Spellcheck.ts:73-79`): an absent `enabled` or
//! `auto_detect` keeps the default, on (`:20-22`). The original's normalisation of the lists
//! (`normalizeLanguages`, `normalizePersonal`, `:36-51`) is a rule, not wire format; it belongs
//! to `flaxative-core`, so the lists are read here as they are on the wire.
//!
//! Writing: the original writes `enabled` and `auto_detect` whenever it writes the block
//! (`toMessage`, `:66-72`); here a member is written, explicitly, only when its value changes,
//! so setting the values that were read leaves the snapshot's bytes alone. `engine` belongs to
//! the original's desktop app (which engine runs Hunspell), and this client never writes it.

use super::PrefsError;
use super::accessibility::{optional_bool, splice};
use super::wire::{self, WireValue, put_len_field};

/// The members owned, in field-number order.
const OWNED: [u32; 4] = [1, 2, 3, 4];

/// `enabled` and `autoDetect` when the member is absent (`Spellcheck.ts:20-22`).
const ON_BY_DEFAULT: bool = true;

/// The account's spellcheck preferences, as the client uses them: absent members read as the
/// original's defaults. [`SyncedPreferences::spellcheck`](super::SyncedPreferences::spellcheck)
/// reads it, [`SyncedPreferences::set_spellcheck`](super::SyncedPreferences::set_spellcheck)
/// writes it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellcheckPrefs {
    /// `enabled = 1`: "Enable spellcheck", default on.
    pub enabled: bool,
    /// `auto_detect = 4`: "Detect while typing", default on.
    pub auto_detect: bool,
    /// `languages = 2`: the dictionaries picked by hand (language tags), in order.
    pub languages: Vec<String>,
    /// `personal_dictionary = 3`: words accepted in every language, in order.
    pub personal_dictionary: Vec<String>,
}

impl Default for SpellcheckPrefs {
    fn default() -> Self {
        Self {
            enabled: ON_BY_DEFAULT,
            auto_detect: ON_BY_DEFAULT,
            languages: Vec::new(),
            personal_dictionary: Vec::new(),
        }
    }
}

/// The block as decoded: the owned members as on the wire, plus the block's bytes.
///
/// `Default` is the absent block.
#[derive(Clone, Debug, Default)]
pub(crate) struct SpellcheckBlock {
    /// `enabled = 1`; `None` is "not on the wire".
    enabled: Option<bool>,
    /// `languages = 2`.
    languages: Vec<String>,
    /// `personal_dictionary = 3`.
    personal_dictionary: Vec<String>,
    /// `auto_detect = 4`; `None` is "not on the wire".
    auto_detect: Option<bool>,
    /// The block as decoded (every occurrence of field 101, concatenated).
    raw: Vec<u8>,
    /// The encoding of each [`OWNED`] member as decoded.
    decoded: [Vec<u8>; 4],
}

/// Equal when the owned members are; the members this client does not own are not compared
/// (the snapshot's own equality compares its bytes).
impl PartialEq for SpellcheckBlock {
    fn eq(&self, other: &Self) -> bool {
        self.encodings() == other.encodings()
    }
}

impl Eq for SpellcheckBlock {}

impl SpellcheckBlock {
    /// Reads the block from the payload of every occurrence of top-level field 101,
    /// concatenated. A member with a wire type the schema does not give it is not read, and
    /// is kept.
    pub(crate) fn from_bytes(raw: Vec<u8>) -> Result<Self, PrefsError> {
        let mut block = Self::default();
        for field in wire::fields(&raw)? {
            match (field.number, field.value) {
                (1, WireValue::Varint(v)) => block.enabled = Some(v != 0),
                (2, WireValue::Len(bytes)) => block.languages.push(string(bytes)),
                (3, WireValue::Len(bytes)) => block.personal_dictionary.push(string(bytes)),
                (4, WireValue::Varint(v)) => block.auto_detect = Some(v != 0),
                _ => {}
            }
        }
        block.decoded = block.encodings();
        block.raw = raw;
        Ok(block)
    }

    /// The values, defaults filled in.
    pub(crate) fn value(&self) -> SpellcheckPrefs {
        SpellcheckPrefs {
            enabled: self.enabled.unwrap_or(ON_BY_DEFAULT),
            auto_detect: self.auto_detect.unwrap_or(ON_BY_DEFAULT),
            languages: self.languages.clone(),
            personal_dictionary: self.personal_dictionary.clone(),
        }
    }

    /// Takes the members of `value` that differ from what the block holds; a changed `enabled`
    /// or `auto_detect` is written explicitly, as the original writes it.
    pub(crate) fn set(&mut self, value: &SpellcheckPrefs) {
        if value.enabled != self.enabled.unwrap_or(ON_BY_DEFAULT) {
            self.enabled = Some(value.enabled);
        }
        if value.auto_detect != self.auto_detect.unwrap_or(ON_BY_DEFAULT) {
            self.auto_detect = Some(value.auto_detect);
        }
        if value.languages != self.languages {
            self.languages.clone_from(&value.languages);
        }
        if value.personal_dictionary != self.personal_dictionary {
            self.personal_dictionary
                .clone_from(&value.personal_dictionary);
        }
    }

    /// The block's bytes (the payload of top-level field 101), unchanged members copied in
    /// place, `engine` and unknown members always.
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        splice(&self.raw, &OWNED, &self.decoded, &self.encodings())
    }

    fn encodings(&self) -> [Vec<u8>; 4] {
        [
            optional_bool(1, self.enabled),
            strings(2, &self.languages),
            strings(3, &self.personal_dictionary),
            optional_bool(4, self.auto_detect),
        ]
    }
}

/// A `repeated string`: one `LEN` field per entry, empty strings included.
fn strings(number: u32, values: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for value in values {
        put_len_field(&mut out, number, value.as_bytes());
    }
    out
}

/// A `string`; bytes that are not UTF-8 are replaced, never a panic (the block is then
/// rewritten only if a member changes).
fn string(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
