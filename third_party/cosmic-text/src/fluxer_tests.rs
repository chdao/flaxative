// SPDX-License-Identifier: MIT OR Apache-2.0
//! fluxer-native patch (PATCHES.md): tests of the patch, #1363.
//!
//! One line of text holding bidi paragraphs of both directions, split by a paragraph separator
//! that is not a line break to `LineIter` (U+2029, U+001C to U+001E, U+0085), made
//! `ShapeLine::build` assert (`shape.rs:960` as published). Each test below but
//! `one_direction_lines_are_shaped_as_published` panics with the published sources.

use alloc::string::String;
use alloc::vec::Vec;

use crate::{Attrs, AttrsList, Buffer, Edit, Editor, FontSystem, Metrics, ShapeLine, Shaping};

/// The paragraph separators `LineIter` does not split on (bidi class B but `\r` and `\n`).
const SEPARATORS: [char; 5] = ['\u{2029}', '\u{1C}', '\u{1D}', '\u{1E}', '\u{85}'];

/// The fonts the package ships, so the tests need no system font and shape real glyphs.
fn font_system() -> FontSystem {
    let mut db = fontdb::Database::new();
    db.load_font_data(include_bytes!("../fonts/NotoSans-Regular.ttf").to_vec());
    db.load_font_data(include_bytes!("../fonts/NotoSansHebrew.ttf").to_vec());
    db.load_font_data(include_bytes!("../fonts/NotoSansArabic.ttf").to_vec());
    FontSystem::new_with_locale_and_db("en-US".into(), db)
}

fn shape(font_system: &mut FontSystem, line: &str) -> ShapeLine {
    let attrs = AttrsList::new(&Attrs::new());
    ShapeLine::new(font_system, line, &attrs, Shaping::Advanced, 8)
}

/// Every glyph of `text` laid out in one unwrapped buffer, as `(byte start, x)`.
fn glyph_xs(font_system: &mut FontSystem, text: &str) -> Vec<(usize, f32)> {
    let mut buffer = Buffer::new(font_system, Metrics::new(14.0, 20.0));
    buffer.set_size(font_system, None, None);
    buffer.set_text(font_system, text, &Attrs::new(), Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);
    buffer
        .layout_runs()
        .flat_map(|run| run.glyphs.iter().map(|g| (g.start, g.x)))
        .collect()
}

fn x_of(glyphs: &[(usize, f32)], text: &str, c: char) -> f32 {
    let at = text.find(c).expect("char in text");
    glyphs
        .iter()
        .find(|(start, _)| *start == at)
        .map(|(_, x)| *x)
        .unwrap_or_else(|| panic!("no glyph for {c:?} in {text:?}"))
}

#[test]
fn mixed_direction_paragraphs_on_one_line_shape() {
    let mut fs = font_system();
    for sep in SEPARATORS {
        for line in [
            alloc::format!("Ada{sep}עדה"),
            alloc::format!("עדה{sep}Ada"),
            alloc::format!("Ada{sep}عدة{sep}Ada"),
            alloc::format!("{sep}עדה{sep}{sep}Ada{sep}"),
        ] {
            let shaped = shape(&mut fs, &line);
            // The line takes its first paragraph's direction (an empty leading paragraph is
            // left to right, rule P3).
            let first_rtl = line.starts_with(['ע', 'ع']);
            assert_eq!(shaped.rtl, first_rtl, "{line:?}");
            let glyphs: usize = shaped
                .spans
                .iter()
                .flat_map(|s| &s.words)
                .map(|w| w.glyphs.len())
                .sum();
            assert!(glyphs >= 6, "{line:?}: {glyphs} glyphs");
        }
    }
}

#[test]
fn every_path_into_shaping_survives() {
    let mut fs = font_system();
    for sep in SEPARATORS {
        let text = alloc::format!("Ada{sep}עדה\nעדה{sep}Ada");
        // `Buffer::set_text` (iced's plain text, text input and editor).
        let glyphs = glyph_xs(&mut fs, &text);
        assert!(!glyphs.is_empty());
        // `Buffer::set_rich_text` (iced's rich text): split on every paragraph separator.
        let mut buffer = Buffer::new(&mut fs, Metrics::new(14.0, 20.0));
        buffer.set_rich_text(
            &mut fs,
            [(text.as_str(), Attrs::new())],
            &Attrs::new(),
            Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut fs, false);
        assert!(buffer.layout_runs().count() >= 2);
        // `Editor`: typed or pasted text, and wrapping in a narrow box.
        let mut editor = Editor::new(Buffer::new(&mut fs, Metrics::new(14.0, 20.0)));
        editor.with_buffer_mut(|b| b.set_size(&mut fs, Some(40.0), None));
        editor.insert_string("Ada", None);
        editor.insert_string(&alloc::format!("{sep}עדה {sep} Ada"), None);
        editor.shape_as_needed(&mut fs, false);
        editor.with_buffer(|b| assert!(b.layout_runs().count() >= 1));
    }
}

#[test]
fn right_to_left_text_keeps_its_order_inside_a_left_to_right_line() {
    let mut fs = font_system();
    for sep in SEPARATORS {
        // Left-to-right line: Latin on the left, the Hebrew run right to left after it.
        let text = alloc::format!("Ada{sep}עדה");
        let g = glyph_xs(&mut fs, &text);
        assert!(x_of(&g, &text, 'A') < x_of(&g, &text, 'ה'), "{text:?}");
        assert!(x_of(&g, &text, 'ה') < x_of(&g, &text, 'ע'), "{text:?}");
        // Right-to-left line: Hebrew on the right, the Latin run left to right before it.
        let text = alloc::format!("עדה{sep}Ada");
        let g = glyph_xs(&mut fs, &text);
        assert!(x_of(&g, &text, 'A') < x_of(&g, &text, 'a'), "{text:?}");
        assert!(x_of(&g, &text, 'a') < x_of(&g, &text, 'ה'), "{text:?}");
        assert!(x_of(&g, &text, 'ה') < x_of(&g, &text, 'ע'), "{text:?}");
    }
}

/// Lines whose paragraphs share a direction (the only ones 0.15.0 accepted) take the published
/// path unchanged: this compares with a line built from the published `BidiInfo` reading.
#[test]
fn one_direction_lines_are_shaped_as_published() {
    let mut fs = font_system();
    for line in ["Ada\u{2029}Lovelace", "עדה\u{2029}עדה", "Ada 1 עדה\u{85}x"] {
        let bidi = unicode_bidi::BidiInfo::new(line, None);
        let first = bidi.paragraphs[0].level.is_rtl();
        assert!(bidi.paragraphs.iter().all(|p| p.level.is_rtl() == first));
        let shaped = shape(&mut fs, line);
        assert_eq!(shaped.rtl, first);
        let levels: Vec<_> = shaped.spans.iter().map(|s| s.level).collect();
        let mut expected = Vec::new();
        for para in &bidi.paragraphs {
            let levels = ShapeLine::adjust_levels(&unicode_bidi::Paragraph::new(&bidi, para));
            let mut run = levels[para.range.start];
            expected.push(run);
            for &l in &levels[para.range.start + 1..para.range.end] {
                if l != run {
                    expected.push(l);
                    run = l;
                }
            }
        }
        assert_eq!(levels, expected, "{line:?}");
    }
}

/// Every line of up to four characters from an alphabet of strong, weak, neutral, separator
/// and explicit-embedding classes shapes without a panic (directly and through a buffer).
#[test]
fn short_lines_of_every_bidi_class_shape() {
    const ALPHABET: [char; 14] = [
        'a', 'ע', 'ب', '1', '١', ' ', '\u{2029}', '\u{1C}', '\u{85}', '\n', '\u{202B}', '\u{202C}',
        '\u{2067}', '\u{2069}',
    ];
    let mut fs = font_system();
    let n = ALPHABET.len();
    let mut line = String::new();
    for len in 1..=4u32 {
        for mut i in 0..n.pow(len) {
            line.clear();
            for _ in 0..len {
                line.push(ALPHABET[i % n]);
                i /= n;
            }
            let _ = shape(&mut fs, &line);
            if len <= 3 {
                let _ = glyph_xs(&mut fs, &line);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Patch b, #1484: families left out of the last-resort fallback.

/// No fallback list at all: a glyph the text's font lacks can only come from the last-resort
/// step, which tries every face.
struct NoLists;

impl crate::Fallback for NoLists {
    fn common_fallback(&self) -> &[&'static str] {
        &[]
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        &[]
    }

    fn script_fallback(&self, _script: unicode_script::Script, _locale: &str) -> &[&'static str] {
        &[]
    }
}

/// The families of the faces the glyphs of `text` were drawn in, its own family `family`
/// (`None`: no glyph found).
fn drawn_in(font_system: &mut FontSystem, family: &str, text: &str) -> Vec<Option<String>> {
    let attrs = Attrs::new().family(crate::Family::Name(family));
    let mut buffer = Buffer::new(font_system, Metrics::new(14.0, 20.0));
    buffer.set_size(font_system, None, None);
    buffer.set_text(font_system, text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);
    let glyphs: Vec<(fontdb::ID, u16)> = buffer
        .layout_runs()
        .flat_map(|run| run.glyphs.iter().map(|g| (g.font_id, g.glyph_id)))
        .collect();
    glyphs
        .into_iter()
        .map(|(id, glyph)| {
            (glyph != 0)
                .then(|| font_system.db().face(id))
                .flatten()
                .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
        })
        .collect()
}

/// Hebrew text with a Cyrillic letter only Fira Mono has: the last-resort step draws it in
/// Fira Mono until that family is excluded, then nothing does; Fira Mono asked for by name
/// still draws, and so does an excluded face when a run has no other font at all. The
/// exclusion holds for every font system, made before or after it.
#[test]
fn excluded_families_are_left_out_of_the_last_resort_fallback() {
    let fonts = || {
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../fonts/NotoSansHebrew.ttf").to_vec());
        db.load_font_data(include_bytes!("../fonts/FiraMono-Medium.ttf").to_vec());
        FontSystem::new_with_locale_and_db_and_fallback("en-US".into(), db, NoLists)
    };
    let text = "\u{5E9}\u{416}";
    let mut before = fonts();
    let drawn = drawn_in(&mut before, "Noto Sans Hebrew", text);
    assert_eq!(drawn.len(), 2, "{drawn:?}");
    assert_eq!(drawn[0].as_deref(), Some("Noto Sans Hebrew"));
    assert_eq!(drawn[1].as_deref(), Some("Fira Mono"), "the last resort");
    crate::exclude_from_last_resort_fallback("Fira Mono");
    crate::exclude_from_last_resort_fallback("Fira Mono");
    assert_eq!(
        crate::last_resort_excluded()
            .iter()
            .filter(|name| *name == "Fira Mono")
            .count(),
        1,
        "each family once"
    );
    for font_system in [&mut before, &mut fonts()] {
        let drawn = drawn_in(font_system, "Noto Sans Hebrew", text);
        assert_eq!(drawn[0].as_deref(), Some("Noto Sans Hebrew"));
        assert_ne!(
            drawn[1].as_deref(),
            Some("Fira Mono"),
            "an excluded face draws no glyph it was not asked for"
        );
        // Asked for by name, it still draws.
        assert_eq!(
            drawn_in(font_system, "Fira Mono", "\u{416}"),
            [Some(String::from("Fira Mono"))]
        );
    }
    // A run with no font of its own, in a font system holding only an excluded face, gets it
    // rather than none (no "no default font found" panic).
    let mut db = fontdb::Database::new();
    db.load_font_data(include_bytes!("../fonts/FiraMono-Medium.ttf").to_vec());
    let mut only_fira =
        FontSystem::new_with_locale_and_db_and_fallback("en-US".into(), db, NoLists);
    assert_eq!(
        drawn_in(&mut only_fira, "No Such Family", "\u{416}"),
        [Some(String::from("Fira Mono"))]
    );
}
