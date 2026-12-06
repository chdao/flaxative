//! The seeded malformed-font corpus (member cosmetics plan, Task 28; Review Focus 3), the
//! generator of the server's `corpus.ts` (Task 7) ported: every structural mutation of both
//! fixtures (truncations at every boundary, offsets and lengths of `0xFFFFFFFF`, table counts 0
//! and 65,535, duplicated tags), then seeded random ones (a table removed, a forbidden table
//! added, `numGlyphs` and `fsType` set at random, bytes flipped in the directory or in the tables
//! the rules read) up to 2,000 in all. One arm the server's generator lacks: bytes flipped inside
//! the outline, character map, metrics and layout tables (`glyf`, `loca`, `CFF `, `cmap`, `hmtx`,
//! `hhea`, `head`, `post`, `GPOS`, `GSUB`, `GDEF`, `kern`), which only the client parses
//! (ttf-parser, the shaper and the rasteriser walk them; the server never reads them).
//!
//! `malformed_font_corpus_never_panics_or_overruns`: no panic escapes `validate` (none is even
//! caught, except in the tables only the client parses, where the libraries' own parsers can
//! panic and the guard turns it into a refusal), every call answers within the 2 s budget (none reaches it), the whole run takes
//! under 60 s, and where the server names the reason, the client gives the same one.

#[path = "common/sfnt.rs"]
#[allow(
    dead_code,
    reason = "the rule tests use more of the helpers than the corpus"
)]
mod sfnt;

use std::time::{Duration, Instant};

use flaxative_platform::cosmetic_fonts::{FontRefusal, VALIDATION_BUDGET, validate};
use sfnt::{
    FORBIDDEN_TABLES, HEADER_SIZE, OTF, RECORD_SIZE, REQUIRED_TABLES, Seeded, TTF, family_of,
    fixture, put_u16, put_u32, read_directory, with_extra_table, with_fs_type, with_num_glyphs,
    without_table,
};

/// What `validate` must answer for a mutant.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Expect {
    /// This reason, as the server's validator gives it.
    Refused(FontRefusal),
    /// The server would accept it: the client accepts it too, or refuses it for a rule only
    /// the client has (the face does not load or measure as a usable font).
    Accepted,
    /// Any answer, as long as it is an answer.
    Any,
    /// Any answer, a caught panic (`Panicked`, a refusal) included: the mutant reaches the
    /// font libraries' own parsers, and swash's `read-fonts` 0.41 does panic on some corrupt
    /// simple glyphs (`glyf.rs:244`, a glyph of no points with flag bytes). The panic must
    /// not escape `validate`, and the call must still answer within the budget.
    Survives,
}

struct Mutant {
    label: String,
    bytes: Vec<u8>,
    family: &'static str,
    expect: Expect,
}

fn structural(name: &'static str, base: &[u8]) -> Vec<Mutant> {
    let family = family_of(name);
    let mut mutants = Vec::new();
    let records = read_directory(base);
    let directory_end = HEADER_SIZE + records.len() * RECORD_SIZE;

    // Truncation at every table boundary, every directory record boundary and inside the header.
    let mut cuts = vec![0, 1, 2, 3, 4, 6, 8, 10, 11, directory_end - 1];
    cuts.extend((0..=records.len()).map(|index| HEADER_SIZE + index * RECORD_SIZE));
    for record in &records {
        cuts.push(record.offset);
        cuts.push(record.offset + record.length);
        if record.length > 0 {
            cuts.push(record.offset + record.length - 1);
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    for cut in cuts {
        if cut >= base.len() {
            continue;
        }
        let expect = if cut < 4 {
            Expect::Refused(FontRefusal::BadMagic)
        } else if cut < directory_end
            || records
                .iter()
                .any(|record| record.offset + record.length > cut)
        {
            Expect::Refused(FontRefusal::TableBounds)
        } else {
            Expect::Accepted
        };
        mutants.push(Mutant {
            label: format!("{name} truncated at {cut}"),
            bytes: base[..cut].to_vec(),
            family,
            expect,
        });
    }

    // Offsets and lengths set to 0xFFFFFFFF.
    for (index, record) in records.iter().enumerate() {
        for (field, what) in [(8, "offset"), (12, "length")] {
            let mut bytes = base.to_vec();
            put_u32(
                &mut bytes,
                HEADER_SIZE + index * RECORD_SIZE + field,
                u32::MAX,
            );
            mutants.push(Mutant {
                label: format!("{name} {} {what} = 0xFFFFFFFF", record.tag),
                bytes,
                family,
                expect: Expect::Refused(FontRefusal::TableBounds),
            });
        }
    }

    // Table counts set to 0 and 65,535.
    for count in [0, u16::MAX] {
        let mut bytes = base.to_vec();
        put_u16(&mut bytes, 4, count);
        mutants.push(Mutant {
            label: format!("{name} numTables = {count}"),
            bytes,
            family,
            expect: Expect::Refused(FontRefusal::TableCount),
        });
    }

    // Duplicated tags: record i takes record j's tag.
    for (i, renamed) in records.iter().enumerate() {
        for (j, source) in records.iter().enumerate() {
            if i == j {
                continue;
            }
            let mut bytes = base.to_vec();
            let at = HEADER_SIZE + i * RECORD_SIZE;
            bytes[at..at + 4].copy_from_slice(source.tag.as_bytes());
            mutants.push(Mutant {
                label: format!("{name} {} renamed to {}", renamed.tag, source.tag),
                bytes,
                family,
                expect: Expect::Refused(FontRefusal::TableOverlap),
            });
        }
    }
    mutants
}

/// The tables only the client parses (the server's rules never read them).
const CLIENT_PARSED: [&str; 12] = [
    "glyf", "loca", "CFF ", "cmap", "hmtx", "hhea", "head", "post", "GPOS", "GSUB", "GDEF", "kern",
];

fn random(name: &'static str, base: &[u8], seeded: &mut Seeded, n: usize) -> Mutant {
    let family = family_of(name);
    let records = read_directory(base);
    let directory_end = HEADER_SIZE + records.len() * RECORD_SIZE;
    let outline: &[&str] = if name == TTF {
        &["glyf", "loca"]
    } else {
        &["CFF "]
    };
    let (label, bytes, expect) = match seeded.below(8) {
        0 => {
            let tag = records[seeded.below(records.len())].tag.clone();
            let required =
                REQUIRED_TABLES.contains(&tag.as_str()) || outline.contains(&tag.as_str());
            let expect = if required {
                Expect::Refused(FontRefusal::MissingTable)
            } else {
                Expect::Accepted
            };
            (format!("without {tag}"), without_table(base, &tag), expect)
        }
        1 => {
            let tag = FORBIDDEN_TABLES[seeded.below(FORBIDDEN_TABLES.len())];
            let data = vec![0; seeded.below(64)];
            (
                format!("with {tag}"),
                with_extra_table(base, tag, data),
                Expect::Refused(FontRefusal::ForbiddenTable),
            )
        }
        2 => {
            let glyphs = u16::try_from(seeded.below(65_536)).expect("a u16");
            let expect = if glyphs > 20_000 {
                Expect::Refused(FontRefusal::TooManyGlyphs)
            } else {
                // A count the tables do not match: the server accepts it, the face may not load.
                Expect::Any
            };
            (
                format!("numGlyphs = {glyphs}"),
                with_num_glyphs(base, glyphs),
                expect,
            )
        }
        3 => {
            let fs_type = u16::try_from(seeded.below(65_536)).expect("a u16");
            let expect = if fs_type & 0x0002 != 0 {
                Expect::Refused(FontRefusal::EmbeddingRestricted)
            } else {
                Expect::Accepted
            };
            (
                format!("fsType = {fs_type:#06x}"),
                with_fs_type(base, fs_type),
                expect,
            )
        }
        4 => {
            // Byte flips anywhere in the header and table directory.
            let mut bytes = base.to_vec();
            let flips = 1 + seeded.below(4);
            for _ in 0..flips {
                let at = seeded.below(directory_end);
                bytes[at] ^= u8::try_from(1 + seeded.below(255)).expect("a byte");
            }
            (format!("{flips} directory flips"), bytes, Expect::Any)
        }
        5 => {
            // Byte flips inside a table the rules read fields from.
            let tag = ["maxp", "name", "OS/2"][seeded.below(3)];
            let record = records
                .iter()
                .find(|record| record.tag == tag)
                .expect("the table");
            let mut bytes = base.to_vec();
            let flips = 1 + seeded.below(8);
            for _ in 0..flips {
                let at = record.offset + seeded.below(record.length);
                bytes[at] ^= u8::try_from(1 + seeded.below(255)).expect("a byte");
            }
            (format!("{flips} flips in {tag}"), bytes, Expect::Any)
        }
        _ => {
            // Byte flips inside a table only the client parses: corrupt outlines, `loca`
            // offsets, CFF charstrings, character maps, metrics and layout lookups. Two arms'
            // share, half of it in the outline tables.
            let tags: &[&str] = if seeded.below(2) == 0 {
                outline
            } else {
                &CLIENT_PARSED
            };
            let parsed: Vec<_> = records
                .iter()
                .filter(|record| record.length > 0 && tags.contains(&record.tag.as_str()))
                .collect();
            let record = parsed[seeded.below(parsed.len())];
            let mut bytes = base.to_vec();
            let flips = 1 + seeded.below(16);
            for _ in 0..flips {
                let at = record.offset + seeded.below(record.length);
                bytes[at] ^= u8::try_from(1 + seeded.below(255)).expect("a byte");
            }
            (
                format!("{flips} flips in {}", record.tag),
                bytes,
                Expect::Survives,
            )
        }
    };
    Mutant {
        label: format!("{name} #{n} {label}"),
        bytes,
        family,
        expect,
    }
}

/// `total` mutants of both fixtures: every structural mutation, then seeded random ones.
fn corpus(seed: u32, total: usize) -> Vec<Mutant> {
    let fixtures = [(TTF, fixture(TTF)), (OTF, fixture(OTF))];
    let mut mutants: Vec<Mutant> = fixtures
        .iter()
        .flat_map(|(name, base)| structural(name, base))
        .collect();
    let mut seeded = Seeded::new(seed);
    let mut n = 0;
    while mutants.len() < total {
        let (name, base) = &fixtures[n % fixtures.len()];
        mutants.push(random(name, base, &mut seeded, n));
        n += 1;
    }
    mutants.truncate(total);
    mutants
}

/// The refusals only the client has: the face did not load or measure as a usable font.
fn client_only(refusal: FontRefusal) -> bool {
    matches!(refusal, FontRefusal::Unloadable | FontRefusal::Unusable)
}

#[test]
fn corpus_is_seeded_and_covers_both_fixtures() {
    let first = corpus(0x1422, 2000);
    let second = corpus(0x1422, 2000);
    assert_eq!(first.len(), 2000);
    assert!(
        first
            .iter()
            .zip(&second)
            .all(|(a, b)| a.label == b.label && a.bytes == b.bytes)
    );
    for name in [TTF, OTF] {
        assert!(first.iter().filter(|m| m.label.starts_with(name)).count() > 500);
    }
    assert!(first.iter().any(|m| m.expect == Expect::Accepted));
    // The client-only tables are reached in both fixtures' outline formats.
    for tag in ["glyf", "loca", "CFF ", "cmap", "hmtx", "head"] {
        assert!(
            first
                .iter()
                .any(|m| m.label.ends_with(&format!("flips in {tag}"))),
            "no flips in {tag}"
        );
    }
}

#[test]
fn malformed_font_corpus_never_panics_or_overruns() {
    const RUN_LIMIT: Duration = Duration::from_secs(60);
    let mutants = corpus(0x1422, 2000);
    let started = Instant::now();
    let mut wrong = Vec::new();
    let mut slowest = Duration::ZERO;
    for mutant in &mutants {
        let call = Instant::now();
        // A panic here would fail the test: `validate` must not let one through.
        let result = validate(&mutant.bytes, mutant.family);
        let took = call.elapsed();
        slowest = slowest.max(took);
        assert!(
            took <= VALIDATION_BUDGET + Duration::from_millis(250),
            "{} took {took:?}",
            mutant.label
        );
        let fine = match (mutant.expect, &result) {
            (Expect::Survives, Err(FontRefusal::OverBudget)) => false,
            (Expect::Survives, _) => true,
            (_, Err(FontRefusal::Panicked | FontRefusal::OverBudget)) => false,
            (Expect::Refused(expected), Err(got)) => expected == *got,
            (Expect::Refused(_), Ok(_)) => false,
            (Expect::Accepted, Ok(_)) => true,
            (Expect::Accepted, Err(got)) => client_only(*got),
            (Expect::Any, _) => true,
        };
        if !fine {
            wrong.push(format!(
                "{}: expected {:?}, got {:?}",
                mutant.label,
                mutant.expect,
                result.map(|m| m.family)
            ));
        }
    }
    let total = started.elapsed();
    assert!(
        wrong.is_empty(),
        "{} of {} mutants answered wrongly:\n{}",
        wrong.len(),
        mutants.len(),
        wrong.join("\n")
    );
    assert!(
        total < RUN_LIMIT,
        "the corpus took {total:?} (slowest call {slowest:?})"
    );
}
