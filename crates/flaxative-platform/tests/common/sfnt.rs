//! Test-only sfnt helpers for the font validation tests (`cosmetic_fonts.rs`,
//! `cosmetic_fonts_corpus.rs`), a port of the server's `corpus.ts` helpers (member cosmetics
//! Task 7): every malformed font the tests use is made here from the two fixtures in
//! `tests/fonts/`, never checked in. [`read_sfnt`] trusts its input: it is only ever given the
//! fixtures or fonts [`write_sfnt`] built.

use std::path::PathBuf;

/// The TrueType fixture (`glyf` + `loca`) and its family (name id 1).
pub const TTF: &str = "valid.ttf";
pub const TTF_FAMILY: &str = "Noto Sans";
/// The CFF fixture (`OTTO`) and its family (name id 16; id 1 is `Noto Sans CFF Text`).
pub const OTF: &str = "valid.otf";
pub const OTF_FAMILY: &str = "Noto Sans CFF";

pub const HEADER_SIZE: usize = 12;
pub const RECORD_SIZE: usize = 16;

pub const REQUIRED_TABLES: [&str; 8] = [
    "cmap", "head", "hhea", "hmtx", "maxp", "name", "post", "OS/2",
];

pub const FORBIDDEN_TABLES: [&str; 20] = [
    "fvar", "gvar", "avar", "HVAR", "VVAR", "MVAR", "CFF2", "STAT", "COLR", "CPAL", "SVG ", "sbix",
    "CBDT", "CBLC", "EBDT", "EBLC", "Silf", "Glat", "Gloc", "Feat",
];

/// The bytes of the fixture `name` ([`TTF`] or [`OTF`]).
pub fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fonts")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The family `validate` must be given for the fixture `name`.
pub fn family_of(name: &str) -> &'static str {
    if name == TTF { TTF_FAMILY } else { OTF_FAMILY }
}

pub fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

pub fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

pub fn put_u16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

pub fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
}

#[derive(Debug, Clone)]
pub struct Record {
    pub tag: String,
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug, Clone)]
pub struct Table {
    pub tag: String,
    pub data: Vec<u8>,
}

pub fn read_directory(bytes: &[u8]) -> Vec<Record> {
    let count = usize::from(u16_at(bytes, 4));
    (0..count)
        .map(|index| {
            let at = HEADER_SIZE + index * RECORD_SIZE;
            Record {
                tag: String::from_utf8_lossy(&bytes[at..at + 4]).into_owned(),
                offset: u32_at(bytes, at + 8) as usize,
                length: u32_at(bytes, at + 12) as usize,
            }
        })
        .collect()
}

pub fn read_tables(bytes: &[u8]) -> (u32, Vec<Table>) {
    let tables = read_directory(bytes)
        .into_iter()
        .map(|record| Table {
            tag: record.tag,
            data: bytes[record.offset..record.offset + record.length].to_vec(),
        })
        .collect();
    (u32_at(bytes, 0), tables)
}

/// Lays the tables out after the directory, each 4-byte aligned, in the order given.
pub fn write_sfnt(version: u32, tables: &[Table]) -> Vec<u8> {
    let count = tables.len();
    let directory_end = HEADER_SIZE + count * RECORD_SIZE;
    let mut offsets = Vec::with_capacity(count);
    let mut size = directory_end;
    for table in tables {
        offsets.push(size);
        size += (table.data.len() + 3) & !3;
    }
    let mut out = vec![0_u8; size];
    put_u32(&mut out, 0, version);
    let count16 = u16::try_from(count).expect("a table count");
    put_u16(&mut out, 4, count16);
    let mut selector = 0_u32;
    while 2_usize.pow(selector + 1) <= count {
        selector += 1;
    }
    let range = 2_usize.pow(selector) * RECORD_SIZE;
    put_u16(&mut out, 6, (range & 0xffff) as u16);
    put_u16(&mut out, 8, selector as u16);
    put_u16(
        &mut out,
        10,
        ((count * RECORD_SIZE).wrapping_sub(range) & 0xffff) as u16,
    );
    for (index, table) in tables.iter().enumerate() {
        let at = HEADER_SIZE + index * RECORD_SIZE;
        let mut tag = [b' '; 4];
        for (slot, byte) in tag.iter_mut().zip(table.tag.bytes()) {
            *slot = byte;
        }
        out[at..at + 4].copy_from_slice(&tag);
        put_u32(&mut out, at + 8, offsets[index] as u32);
        put_u32(&mut out, at + 12, table.data.len() as u32);
        out[offsets[index]..offsets[index] + table.data.len()].copy_from_slice(&table.data);
    }
    out
}

/// Rebuilds `bytes` with its table list changed by `edit`.
pub fn edit_tables(bytes: &[u8], edit: impl FnOnce(Vec<Table>) -> Vec<Table>) -> Vec<u8> {
    let (version, tables) = read_tables(bytes);
    write_sfnt(version, &edit(tables))
}

pub fn without_table(bytes: &[u8], tag: &str) -> Vec<u8> {
    edit_tables(bytes, |tables| {
        tables
            .into_iter()
            .filter(|table| table.tag != tag)
            .collect()
    })
}

pub fn with_extra_table(bytes: &[u8], tag: &str, data: Vec<u8>) -> Vec<u8> {
    edit_tables(bytes, |mut tables| {
        tables.push(Table {
            tag: tag.to_owned(),
            data,
        });
        tables
    })
}

pub fn with_table_replaced(bytes: &[u8], tag: &str, data: Vec<u8>) -> Vec<u8> {
    edit_tables(bytes, |tables| {
        tables
            .into_iter()
            .map(|table| {
                if table.tag == tag {
                    Table {
                        tag: table.tag,
                        data: data.clone(),
                    }
                } else {
                    table
                }
            })
            .collect()
    })
}

/// Copies the table `tag`, lets `patch` change the copy, and rebuilds the font.
pub fn with_table_patched(bytes: &[u8], tag: &str, patch: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut patch = Some(patch);
    edit_tables(bytes, |tables| {
        tables
            .into_iter()
            .map(|mut table| {
                if table.tag == tag
                    && let Some(patch) = patch.take()
                {
                    patch(&mut table.data);
                }
                table
            })
            .collect()
    })
}

pub fn with_num_glyphs(bytes: &[u8], glyphs: u16) -> Vec<u8> {
    with_table_patched(bytes, "maxp", |data| put_u16(data, 4, glyphs))
}

pub fn with_fs_type(bytes: &[u8], fs_type: u16) -> Vec<u8> {
    with_table_patched(bytes, "OS/2", |data| put_u16(data, 8, fs_type))
}

/// `count` filler tables with unused tags, so a font reaches a given table count.
pub fn filler_tables(count: usize) -> Vec<Table> {
    (0..count)
        .map(|index| Table {
            tag: format!("z{index:03}"),
            data: vec![0; 4],
        })
        .collect()
}

pub struct NameRecord {
    pub platform: u16,
    pub encoding: u16,
    pub language: u16,
    pub name_id: u16,
    pub value: String,
}

/// A Windows English (US) name record.
pub fn win_name(name_id: u16, value: &str) -> NameRecord {
    NameRecord {
        platform: 3,
        encoding: 1,
        language: 0x409,
        name_id,
        value: value.to_owned(),
    }
}

/// The PostScript name [`build_name_table`] puts first when the records name none.
pub const TEST_POSTSCRIPT_NAME: &str = "TestFont-Regular";

/// A format-0 `name` table. Platforms 0 and 3 are UTF-16BE; platform 1 is single-byte. Unless
/// the records carry a name id 6 or `postscript_name` is false, a Windows PostScript name record
/// goes first (fontdb does not load a face without one).
pub fn build_name_table(input: Vec<NameRecord>, postscript_name: bool) -> Vec<u8> {
    let mut records = input;
    if postscript_name && !records.iter().any(|record| record.name_id == 6) {
        records.insert(0, win_name(6, TEST_POSTSCRIPT_NAME));
    }
    let strings: Vec<Vec<u8>> = records
        .iter()
        .map(|record| {
            if record.platform == 1 {
                record.value.chars().map(|c| c as u8).collect()
            } else {
                record
                    .value
                    .encode_utf16()
                    .flat_map(u16::to_be_bytes)
                    .collect()
            }
        })
        .collect();
    let string_offset = 6 + records.len() * 12;
    let mut out = vec![0_u8; string_offset];
    put_u16(&mut out, 2, records.len() as u16);
    put_u16(&mut out, 4, string_offset as u16);
    let mut cursor = 0_usize;
    for (index, (record, string)) in records.iter().zip(&strings).enumerate() {
        let at = 6 + index * 12;
        put_u16(&mut out, at, record.platform);
        put_u16(&mut out, at + 2, record.encoding);
        put_u16(&mut out, at + 4, record.language);
        put_u16(&mut out, at + 6, record.name_id);
        put_u16(&mut out, at + 8, string.len() as u16);
        put_u16(&mut out, at + 10, cursor as u16);
        cursor += string.len();
    }
    for string in strings {
        out.extend(string);
    }
    out
}

/// `bytes` with a `name` table whose only family is `family` (name id 1).
pub fn with_family(bytes: &[u8], family: &str) -> Vec<u8> {
    with_table_replaced(
        bytes,
        "name",
        build_name_table(vec![win_name(1, family), win_name(2, "Regular")], true),
    )
}

/// mulberry32, as the server's corpus: small, seeded, good enough for picking mutations.
pub struct Seeded(u32);

impl Seeded {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }

    /// A number in `[0, 1)`.
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }

    /// A whole number in `[0, below)`.
    pub fn below(&mut self, below: usize) -> usize {
        (self.next() * below as f64) as usize
    }
}
