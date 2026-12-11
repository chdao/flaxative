//! The `spellcheck` block (101) of the synced preferences (`fluxer_proto::prefs::spellcheck`;
//! i18n Task 5, #1240, spec §3.6, §8.4) against `fixtures/prefs/spellcheck_*.bin`, snapshots
//! encoded by hand from `preferences.proto` and checked with `protoc --decode` (see
//! `fixtures/prefs/README.md`).
//!
//! The rules under test (plan Review Focus 5): decoding and encoding again gives the same
//! bytes; `engine` (5), which the original's desktop app owns, and members this client does
//! not know are never rewritten; changing one member leaves every other member and every other
//! top-level field exactly as it was.

use std::path::PathBuf;

use fluxer_proto::prefs::{SpellcheckPrefs, SyncedPreferences, wire};

const FIXTURES: [&str; 3] = [
    "spellcheck_full",
    "spellcheck_engine_only",
    "spellcheck_unknown_members",
];

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/prefs")
        .join(format!("{name}.bin"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn decode(raw: &[u8]) -> SyncedPreferences {
    SyncedPreferences::from_bytes(raw.to_vec()).expect("snapshot decodes")
}

/// A message's fields as `(field number, whole occurrence)`, in wire order.
fn chunks(raw: &[u8]) -> Vec<(u32, Vec<u8>)> {
    wire::fields(raw)
        .expect("well-formed message")
        .into_iter()
        .map(|field| (field.number, field.bytes.to_vec()))
        .collect()
}

/// The payload of top-level field 101, empty when absent.
fn block(raw: &[u8]) -> Vec<u8> {
    wire::fields(raw)
        .expect("well-formed snapshot")
        .into_iter()
        .find(|field| field.number == 101)
        .map(|field| match field.value {
            wire::WireValue::Len(payload) => payload.to_vec(),
            other => panic!("field 101 is not length-delimited: {other:?}"),
        })
        .unwrap_or_default()
}

/// The occurrences of member `number` in a block.
fn member(block: &[u8], number: u32) -> Vec<Vec<u8>> {
    chunks(block)
        .into_iter()
        .filter(|(n, _)| *n == number)
        .map(|(_, bytes)| bytes)
        .collect()
}

/// The fields of `raw` other than `number`.
fn without(raw: &[u8], number: u32) -> Vec<(u32, Vec<u8>)> {
    chunks(raw)
        .into_iter()
        .filter(|(n, _)| *n != number)
        .collect()
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| (*word).to_owned()).collect()
}

#[test]
fn spellcheck_block_round_trips() {
    for name in FIXTURES {
        let raw = fixture(name);
        let prefs = decode(&raw);
        assert_eq!(prefs.to_bytes(), raw, "{name}: encode(decode(x)) != x");
        // Writing back the values just read changes nothing either.
        let mut same = prefs.clone();
        same.set_spellcheck(&prefs.spellcheck());
        assert_eq!(same.to_bytes(), raw, "{name}: set(get()) moved bytes");
        // Nor does it survive only once: base64 and back.
        let again = SyncedPreferences::decode(&prefs.encode()).expect("decodes");
        assert_eq!(again.to_bytes(), raw, "{name}");
    }
}

#[test]
fn fixtures_read_as_protoc_decodes_them() {
    assert_eq!(
        decode(&fixture("spellcheck_full")).spellcheck(),
        SpellcheckPrefs {
            enabled: false,
            auto_detect: false,
            languages: words(&["en-US", "fr-CA"]),
            personal_dictionary: words(&["Flaxative", "Hampus"]),
        }
    );
    // `engine` alone: every owned member absent, so the defaults.
    assert_eq!(
        decode(&fixture("spellcheck_engine_only")).spellcheck(),
        SpellcheckPrefs::default()
    );
    assert_eq!(
        decode(&fixture("spellcheck_unknown_members")).spellcheck(),
        SpellcheckPrefs {
            enabled: true,
            auto_detect: true,
            languages: words(&["de"]),
            personal_dictionary: words(&["Fluxer"]),
        }
    );
}

#[test]
fn engine_is_never_written() {
    for name in FIXTURES {
        let raw = fixture(name);
        let engine = member(&block(&raw), 5);
        assert_eq!(engine.len(), 1, "{name} has an engine");
        let mut prefs = decode(&raw);
        let before = prefs.spellcheck();
        let changed = SpellcheckPrefs {
            enabled: !before.enabled,
            auto_detect: !before.auto_detect,
            languages: words(&["pt-BR", "ja"]),
            personal_dictionary: words(&["Flaxative", "Fluxer", "Hampus", "spellbook"]),
        };
        prefs.set_spellcheck(&changed);
        let written = prefs.to_bytes();
        // Every member was rewritten...
        let reread = decode(&written);
        assert_eq!(reread.spellcheck(), changed, "{name}");
        // ...and `engine` is the very same bytes, once.
        assert_eq!(member(&block(&written), 5), engine, "{name}");
        // Every other top-level field is untouched, in place.
        assert_eq!(without(&written, 101), without(&raw, 101), "{name}");
        // Back to the values read: the owned members are written explicitly, `engine` still
        // the same.
        let mut back = reread.clone();
        back.set_spellcheck(&before);
        let back_bytes = back.to_bytes();
        assert_eq!(decode(&back_bytes).spellcheck(), before, "{name}");
        assert_eq!(member(&block(&back_bytes), 5), engine, "{name}");
    }
}

#[test]
fn unknown_members_survive() {
    let raw = fixture("spellcheck_unknown_members");
    let original = block(&raw);
    let unknown: Vec<(u32, Vec<u8>)> = chunks(&original)
        .into_iter()
        .filter(|(n, _)| ![1, 2, 3, 4].contains(n))
        .collect();
    assert_eq!(
        unknown.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        vec![9, 17, 5],
        "the fixture carries members 9 and 17, which the schema does not define, and engine"
    );
    let mut prefs = decode(&raw);
    let mut value = prefs.spellcheck();
    value.personal_dictionary.push("Flaxative".to_owned());
    value.enabled = false;
    prefs.set_spellcheck(&value);
    let written = prefs.to_bytes();
    let rewritten = block(&written);
    // Each unknown member is kept, byte for byte and in order.
    let kept: Vec<(u32, Vec<u8>)> = chunks(&rewritten)
        .into_iter()
        .filter(|(n, _)| ![1, 2, 3, 4].contains(n))
        .collect();
    assert_eq!(kept, unknown);
    // The changed members are written where they were; the unchanged ones are as they were.
    let order: Vec<u32> = chunks(&rewritten).iter().map(|(n, _)| *n).collect();
    assert_eq!(order, vec![1, 2, 9, 3, 3, 17, 4, 5]);
    assert_eq!(member(&rewritten, 2), member(&original, 2));
    assert_eq!(member(&rewritten, 4), member(&original, 4));
    // The top-level unknown field 999 too.
    assert_eq!(without(&written, 101), without(&raw, 101));
    assert_eq!(decode(&written).spellcheck(), value);
}

#[test]
fn defaults_without_the_block() {
    // No snapshot, and a snapshot without block 101.
    let empty = SyncedPreferences::decode("").expect("empty");
    assert_eq!(empty.spellcheck(), SpellcheckPrefs::default());
    assert_eq!(
        SpellcheckPrefs::default(),
        SpellcheckPrefs {
            enabled: true,
            auto_detect: true,
            languages: Vec::new(),
            personal_dictionary: Vec::new(),
        }
    );
    let raw = fixture("spellcheck_full");
    let mut stripped = Vec::new();
    for (number, bytes) in chunks(&raw) {
        if number != 101 {
            stripped.extend_from_slice(&bytes);
        }
    }
    let prefs = decode(&stripped);
    assert_eq!(prefs.spellcheck(), SpellcheckPrefs::default());
    // Setting the defaults writes nothing.
    let mut same = prefs.clone();
    same.set_spellcheck(&SpellcheckPrefs::default());
    assert_eq!(same.to_bytes(), stripped);
    // A change creates the block with that member only, before the first higher field
    // (102, `search_engines`).
    let mut added = prefs;
    added.set_spellcheck(&SpellcheckPrefs {
        personal_dictionary: words(&["Flaxative"]),
        ..SpellcheckPrefs::default()
    });
    let written = added.to_bytes();
    assert_eq!(block(&written), member(&block(&raw), 3)[0]);
    let order: Vec<u32> = chunks(&written).iter().map(|(n, _)| *n).collect();
    assert_eq!(order, vec![23, 82, 101, 102, 999]);
    // Turning it off is written explicitly, as `false`.
    let mut off = decode(&stripped);
    off.set_spellcheck(&SpellcheckPrefs {
        enabled: false,
        ..SpellcheckPrefs::default()
    });
    assert_eq!(block(&off.to_bytes()), vec![0x08, 0x00]);
}

#[test]
fn a_malformed_block_is_an_error_not_a_panic() {
    // Field 101 holding a truncated varint: the snapshot is refused, as a malformed
    // accessibility block is.
    let raw = vec![0xaa, 0x06, 0x02, 0x08, 0x80];
    assert!(SyncedPreferences::from_bytes(raw).is_err());
    // A member with a wire type the schema does not give it is kept, not read.
    let odd = vec![
        0xaa, 0x06, 0x03, 0x0a, 0x01, b'x', 0xaa, 0x06, 0x02, 0x10, 0x01,
    ];
    let prefs = decode(&odd);
    assert_eq!(prefs.to_bytes(), odd);
}
