//! `cosmetic_fonts::validate` (member cosmetics plan, Task 28; spec §5.3, §6.1): the two fixture
//! fonts pass, and each font rule of the plan's Global Constraints refuses a mutation of them
//! with its reason, as the server's validator does (Task 7). The malformed corpus is in
//! `cosmetic_fonts_corpus.rs`.

#[path = "common/sfnt.rs"]
#[allow(
    dead_code,
    reason = "the corpus uses more of the helpers than these tests"
)]
mod sfnt;

use flaxative_platform::cosmetic_fonts::{FontMetrics, FontRefusal, validate, validate_any_family};
use sfnt::{
    FORBIDDEN_TABLES, OTF, OTF_FAMILY, REQUIRED_TABLES, TTF, TTF_FAMILY, Table, build_name_table,
    edit_tables, filler_tables, fixture, put_u16, put_u32, win_name, with_extra_table, with_family,
    with_fs_type, with_num_glyphs, with_table_patched, with_table_replaced, without_table,
};

fn both() -> [(&'static str, Vec<u8>, &'static str); 2] {
    [
        (TTF, fixture(TTF), TTF_FAMILY),
        (OTF, fixture(OTF), OTF_FAMILY),
    ]
}

#[track_caller]
fn refused(bytes: &[u8], family: &str, expected: FontRefusal) {
    assert_eq!(validate(bytes, family).map(|m| m.family), Err(expected));
}

#[track_caller]
fn accepted(bytes: &[u8], family: &str) -> FontMetrics {
    validate(bytes, family).unwrap_or_else(|refusal| panic!("refused: {refusal}"))
}

#[test]
fn accepts_both_fixture_fonts() {
    for (name, bytes, family) in both() {
        let metrics = accepted(&bytes, family);
        assert_eq!(metrics.family, family, "{name}");
        // Noto Sans: "W" advances 930 units of 1000, the x-height is 536.
        assert!(
            (metrics.w_advance_16px - 14.88).abs() < 0.05,
            "{name}: {metrics:?}"
        );
        assert!(
            (metrics.x_height_ratio - 0.536).abs() < 0.001,
            "{name}: {metrics:?}"
        );
        // The loader's check, which knows no payload, finds the same family.
        assert_eq!(
            validate_any_family(&bytes).map(|m| m.family).as_deref(),
            Ok(family),
            "{name}"
        );
    }
}

#[test]
fn only_static_truetype_and_cff_are_accepted() {
    for (_, bytes, family) in both() {
        // WOFF, WOFF2, a collection, Apple's `true`, nothing at all.
        for magic in [*b"wOFF", *b"wOF2", *b"ttcf", *b"true", [0; 4]] {
            let mut mutant = bytes.clone();
            mutant[..4].copy_from_slice(&magic);
            refused(&mutant, family, FontRefusal::BadMagic);
        }
        refused(&bytes[..3], family, FontRefusal::BadMagic);
        refused(&[], family, FontRefusal::BadMagic);
    }
}

#[test]
fn over_1_mib_is_refused() {
    for (_, bytes, family) in both() {
        let padding = 1_048_576 - bytes.len() - 16;
        let at_cap = with_extra_table(&bytes, "zpad", vec![0; padding]);
        assert_eq!(at_cap.len(), 1_048_576);
        accepted(&at_cap, family);
        let over = with_extra_table(&bytes, "zpad", vec![0; padding + 4]);
        refused(&over, family, FontRefusal::TooLarge);
    }
}

#[test]
fn table_count_is_6_to_48() {
    for (_, bytes, family) in both() {
        let count = sfnt::read_directory(&bytes).len();
        let at_most = edit_tables(&bytes, |mut tables| {
            tables.extend(filler_tables(48 - count));
            tables
        });
        accepted(&at_most, family);
        let too_many = edit_tables(&bytes, |mut tables| {
            tables.extend(filler_tables(49 - count));
            tables
        });
        refused(&too_many, family, FontRefusal::TableCount);
        for field in [0, 5, 65_535] {
            let mut mutant = bytes.clone();
            put_u16(&mut mutant, 4, field);
            refused(&mutant, family, FontRefusal::TableCount);
        }
    }
}

#[test]
fn every_table_lies_inside_the_file() {
    for (_, bytes, family) in both() {
        let records = sfnt::read_directory(&bytes);
        for index in 0..records.len() {
            for field in [8, 12] {
                let mut mutant = bytes.clone();
                put_u32(
                    &mut mutant,
                    sfnt::HEADER_SIZE + index * 16 + field,
                    u32::MAX,
                );
                refused(&mutant, family, FontRefusal::TableBounds);
            }
        }
        // Cut inside the directory, and inside the last table.
        refused(
            &bytes[..sfnt::HEADER_SIZE + 8],
            family,
            FontRefusal::TableBounds,
        );
        let last = records
            .iter()
            .map(|r| r.offset + r.length)
            .max()
            .expect("tables");
        refused(&bytes[..last - 1], family, FontRefusal::TableBounds);
    }
}

#[test]
fn tables_do_not_overlap_or_repeat() {
    for (_, bytes, family) in both() {
        let records = sfnt::read_directory(&bytes);
        // The second table starts inside the first.
        let mut mutant = bytes.clone();
        let (first, second) = (&records[0], 1);
        put_u32(
            &mut mutant,
            sfnt::HEADER_SIZE + second * 16 + 8,
            u32::try_from(first.offset).expect("an offset"),
        );
        refused(&mutant, family, FontRefusal::TableOverlap);
        // A table starting inside the directory.
        let mut mutant = bytes.clone();
        put_u32(&mut mutant, sfnt::HEADER_SIZE + 8, 4);
        refused(&mutant, family, FontRefusal::TableOverlap);
        // The same tag twice.
        let mut mutant = bytes.clone();
        let tag = records[1].tag.clone();
        mutant[sfnt::HEADER_SIZE..sfnt::HEADER_SIZE + 4].copy_from_slice(tag.as_bytes());
        refused(&mutant, family, FontRefusal::TableOverlap);
    }
}

#[test]
fn required_tables_must_be_present() {
    for (name, bytes, family) in both() {
        let outline: &[&str] = if name == TTF {
            &["glyf", "loca"]
        } else {
            &["CFF "]
        };
        for tag in REQUIRED_TABLES.iter().chain(outline) {
            refused(
                &without_table(&bytes, tag),
                family,
                FontRefusal::MissingTable,
            );
        }
    }
    // Each outline kind needs its own tables: a TrueType header over CFF outlines is refused.
    let mut cff_as_truetype = fixture(OTF);
    put_u32(&mut cff_as_truetype, 0, 0x0001_0000);
    refused(&cff_as_truetype, OTF_FAMILY, FontRefusal::MissingTable);
}

#[test]
fn forbidden_tables_must_be_absent() {
    for (_, bytes, family) in both() {
        for tag in FORBIDDEN_TABLES {
            refused(
                &with_extra_table(&bytes, tag, vec![0; 16]),
                family,
                FontRefusal::ForbiddenTable,
            );
        }
    }
}

#[test]
fn at_most_20000_glyphs() {
    for (_, bytes, family) in both() {
        refused(
            &with_num_glyphs(&bytes, 20_001),
            family,
            FontRefusal::TooManyGlyphs,
        );
        refused(
            &with_num_glyphs(&bytes, u16::MAX),
            family,
            FontRefusal::TooManyGlyphs,
        );
        // 20,000 passes this rule (the tables do not hold that many glyphs, so a later
        // check may still refuse it, but not for the count).
        assert_ne!(
            validate(&with_num_glyphs(&bytes, 20_000), family).err(),
            Some(FontRefusal::TooManyGlyphs)
        );
    }
}

#[test]
fn restricted_licence_embedding_is_refused() {
    for (_, bytes, family) in both() {
        for fs_type in [0x0002, 0x0002 | 0x0100, 0xffff] {
            refused(
                &with_fs_type(&bytes, fs_type),
                family,
                FontRefusal::EmbeddingRestricted,
            );
        }
        // Preview & print, editable, no subsetting: all fine.
        for fs_type in [0x0004, 0x0008, 0x0100, 0x0200] {
            accepted(&with_fs_type(&bytes, fs_type), family);
        }
    }
}

#[test]
fn family_must_be_printable_and_at_most_64_characters() {
    for (_, bytes, _) in both() {
        let longest = "N".repeat(64);
        accepted(&with_family(&bytes, &longest), &longest);
        for family in [
            "N".repeat(65),
            " Padded".to_owned(),
            "Padded ".to_owned(),
            "Bidi\u{202e}Override".to_owned(),
            "Zero\u{200b}Width".to_owned(),
            "Line\u{2028}Break".to_owned(),
            "Control\u{7}".to_owned(),
            "Private\u{e000}".to_owned(),
        ] {
            refused(
                &with_family(&bytes, &family),
                &family,
                FontRefusal::BadFamily,
            );
        }
        // No family name at all (a PostScript name only).
        let unnamed = with_table_replaced(
            &bytes,
            "name",
            build_name_table(vec![win_name(2, "Regular")], true),
        );
        refused(&unnamed, "Regular", FontRefusal::BadFamily);
    }
}

#[test]
fn bundled_families_are_reserved() {
    for (_, bytes, _) in both() {
        for family in ["Fluxer Sans", "Fluxer Mono", "fluxer sans", "FLUXER  MONO"] {
            refused(
                &with_family(&bytes, family),
                family,
                FontRefusal::ReservedFamily,
            );
        }
        // A second, localised family record counts too.
        let sneaky = with_table_replaced(
            &bytes,
            "name",
            build_name_table(
                vec![
                    win_name(1, "Innocent"),
                    sfnt::NameRecord {
                        language: 0x40c,
                        ..win_name(1, "Fluxer Sans")
                    },
                ],
                true,
            ),
        );
        refused(&sneaky, "Innocent", FontRefusal::ReservedFamily);
    }
}

#[test]
fn a_postscript_name_is_required() {
    for (_, bytes, _) in both() {
        let nameless = with_table_replaced(
            &bytes,
            "name",
            build_name_table(vec![win_name(1, "Some Family")], false),
        );
        refused(&nameless, "Some Family", FontRefusal::MissingPostscriptName);
    }
}

#[test]
fn family_must_match_the_payload() {
    let ttf = fixture(TTF);
    let otf = fixture(OTF);
    // Another font's family, another case, the CFF fixture's name id 1 (id 16 wins).
    refused(&ttf, OTF_FAMILY, FontRefusal::FamilyMismatch);
    refused(&ttf, "noto sans", FontRefusal::FamilyMismatch);
    refused(&ttf, "", FontRefusal::FamilyMismatch);
    refused(&otf, "Noto Sans CFF Text", FontRefusal::FamilyMismatch);
    refused(&otf, TTF_FAMILY, FontRefusal::FamilyMismatch);
    let renamed = with_family(&ttf, "Lexend Deca");
    assert_eq!(accepted(&renamed, "Lexend Deca").family, "Lexend Deca");
    refused(&renamed, TTF_FAMILY, FontRefusal::FamilyMismatch);
}

/// The glyph index of "W" and the font's `numberOfHMetrics`.
fn w_metrics_index(bytes: &[u8]) -> (usize, usize) {
    let face = ttf_parser::Face::parse(bytes, 0).expect("a fixture");
    let w = usize::from(face.glyph_index('W').expect("a W").0);
    let (_, tables) = sfnt::read_tables(bytes);
    let hhea = tables
        .iter()
        .find(|table: &&Table| table.tag == "hhea")
        .expect("hhea");
    (w, usize::from(sfnt::u16_at(&hhea.data, 34)))
}

fn with_w_advance(bytes: &[u8], advance: u16) -> Vec<u8> {
    let (w, metrics) = w_metrics_index(bytes);
    assert!(w < metrics, "W has its own advance");
    with_table_patched(bytes, "hmtx", |data| put_u16(data, w * 4, advance))
}

fn with_x_height(bytes: &[u8], height: u16) -> Vec<u8> {
    // `OS/2.sxHeight`, version 2 and later (both fixtures are 3 or 4).
    with_table_patched(bytes, "OS/2", |data| put_u16(data, 86, height))
}

#[test]
fn unusable_when_w_is_narrower_than_6px_or_x_height_under_30_percent() {
    for (name, bytes, family) in both() {
        // 1000 units to the em: 6 px at 16 px is 375 units.
        refused(&with_w_advance(&bytes, 360), family, FontRefusal::Unusable);
        refused(&with_w_advance(&bytes, 0), family, FontRefusal::Unusable);
        let narrow_ok = accepted(&with_w_advance(&bytes, 380), family);
        assert!(
            (narrow_ok.w_advance_16px - 6.08).abs() < 0.05,
            "{name}: {narrow_ok:?}"
        );
        refused(&with_x_height(&bytes, 290), family, FontRefusal::Unusable);
        let short_ok = accepted(&with_x_height(&bytes, 310), family);
        assert!(
            (short_ok.x_height_ratio - 0.31).abs() < 0.001,
            "{name}: {short_ok:?}"
        );
    }
}
