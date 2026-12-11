//! The script fonts and right-to-left text (i18n plan Task 9, spec §7): the fork's Arabic,
//! Hebrew, Thai Looped, Devanagari and Bengali builds are bundled and come first in the glyph
//! fallback of their script (`theme::fonts::ScriptFallback`), Latin words of a mixed text stay
//! in "Fluxer Sans", a right-to-left interface text can start at the right edge of its box
//! (`theme::fonts::align_start`), and English is drawn exactly as before. Japanese, Korean
//! and Chinese are drawn with the bundled Noto Sans CJK on a machine that has no CJK font of
//! its own (#1240).
//!
//! The tests share iced's one font system, and `english_layout_is_unchanged` swaps it for a
//! while, so every test holds [`FONT_SYSTEM`] throughout.

use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use flaxative_core::{App, CoreConfig, SettingsTab, UserAction};
use flaxative_i18n::Catalogue;
use flaxative_i18n::po::Entry;
use flaxative_ui::offscreen::Offscreen;
use flaxative_ui::theme::fonts::{self, FONT_SANS, ScriptFallback};
use flaxative_ui::{Element, Local, UiMessage, view};
use iced::advanced::graphics::text::cosmic_text::{
    Buffer, Fallback, FontSystem, Metrics, Shaping, fontdb,
};
use iced::widget::text::Alignment;
use iced::widget::{container, text};
use iced::{Fill, Length};
use image::RgbaImage;
use unicode_script::Script;
use url::Url;

mod common;

/// Held by every test of this file: one swaps iced's font system.
static FONT_SYSTEM: Mutex<()> = Mutex::new(());

/// The bundled fonts loaded and the script fallback installed, as the application has them;
/// the guard keeps the other tests of this file out.
fn setup() -> MutexGuard<'static, ()> {
    let guard = FONT_SYSTEM.lock().unwrap_or_else(PoisonError::into_inner);
    flaxative_ui::testing::load_fonts();
    guard
}

/// The bundled script families, by the script's sample.
const SAMPLES: [(&str, &str); 5] = [
    ("Fluxer Sans Arabic", "مرحبا بكم في الإعدادات الجديدة"),
    ("Fluxer Sans Hebrew", "ברוכים הבאים להגדרות החדשות"),
    ("Fluxer Sans Thai Looped", "ยินดีต้อนรับสู่การตั้งค่าใหม่"),
    ("Fluxer Sans Devanagari", "नई सेटिंग्स में आपका स्वागत है"),
    ("Fluxer Sans Bengali", "নতুন সেটিংসে আপনাকে স্বাগতম"),
];

/// One shaped glyph: the text it draws, its glyph id (0 is `.notdef`), its face's family and
/// weight, and whether the face is one the client bundles (loaded from memory, not a file).
struct Shaped {
    text: String,
    glyph: u16,
    family: String,
    weight: u16,
    bundled: bool,
}

/// `content` shaped in "Fluxer Sans" at weight `weight` by iced's font system, as a text
/// widget shapes it.
fn shape(content: &str, weight: iced::font::Weight) -> Vec<Shaped> {
    let mut system = iced::advanced::graphics::text::font_system()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let raw = system.raw();
    let font = iced::Font {
        weight,
        ..FONT_SANS
    };
    let attrs = iced::advanced::graphics::text::to_attributes(font);
    let mut buffer = Buffer::new(raw, Metrics::new(16.0, 20.0));
    buffer.set_size(raw, Some(10_000.0), None);
    buffer.set_text(raw, content, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(raw, false);
    let mut shaped = Vec::new();
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            let face = raw.db().face(glyph.font_id);
            shaped.push(Shaped {
                text: run.text[glyph.start..glyph.end].to_owned(),
                glyph: glyph.glyph_id,
                family: face
                    .map(|face| face.families[0].0.clone())
                    .unwrap_or_default(),
                weight: face.map_or(0, |face| face.weight.0),
                bundled: face.is_some_and(|face| bundled(&face.source)),
            });
        }
    }
    shaped
}

#[test]
fn arabic_hebrew_thai_hindi_bengali_have_no_missing_glyphs() {
    let _guard = setup();
    for weight in [
        iced::font::Weight::Normal,
        iced::font::Weight::Medium,
        iced::font::Weight::Semibold,
        iced::font::Weight::Bold,
    ] {
        for (family, sample) in SAMPLES {
            let shaped = shape(sample, weight);
            assert!(!shaped.is_empty(), "{family}: nothing shaped");
            for glyph in &shaped {
                assert_ne!(
                    glyph.glyph, 0,
                    "{family} {weight:?}: {:?} is drawn as .notdef",
                    glyph.text
                );
                if glyph.text.trim().is_empty() {
                    continue;
                }
                assert_eq!(
                    glyph.family, family,
                    "{weight:?}: {:?} of {sample:?} is not drawn in the bundled font",
                    glyph.text
                );
            }
        }
    }
}

#[test]
fn latin_keeps_fluxer_sans_in_mixed_text() {
    let _guard = setup();
    for (family, sample) in SAMPLES {
        let mixed = format!("Ada {sample} Lovelace 2026");
        let shaped = shape(&mixed, iced::font::Weight::Normal);
        for glyph in &shaped {
            if glyph.text.trim().is_empty() {
                continue;
            }
            let latin = glyph
                .text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c.is_ascii_punctuation());
            let wanted = if latin { "Fluxer Sans" } else { family };
            assert_eq!(glyph.family, wanted, "{:?} of {mixed:?}", glyph.text);
            assert_ne!(glyph.glyph, 0, "{:?} of {mixed:?}", glyph.text);
        }
    }
}

/// The interface text of [`an_rtl_text_aligns_to_the_right_edge_of_its_box`].
const SETTINGS: &str = "User Settings";

/// An Arabic catalogue made here (the vendored ones come with the sweep, Task 28).
static ARABIC: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_entries([Entry {
        context: None,
        source: SETTINGS.to_owned(),
        translation: "إعدادات المستخدم".to_owned(),
    }])
});

/// The box of the alignment test, and its padding.
const BOX: (u32, u32) = (400, 40);
const PADDING: f32 = 10.0;

/// [`SETTINGS`] in the interface language in a padded box of [`BOX`]: `Fill` wide and aligned
/// as `align` says, or placed by [`fonts::align_start`].
fn label(align: Option<Alignment>) -> Element<'static, UiMessage> {
    let content = flaxative_i18n::t(SETTINGS);
    let inner = match align {
        Some(align) => text(content).width(Fill).align_x(align).into(),
        None => fonts::align_start(text(content)),
    };
    container(inner)
        .padding(PADDING)
        .width(Length::Fixed(BOX.0 as f32))
        .into()
}

/// The first and last columns where `image` differs from its top-left pixel (the
/// background): where the text's ink is, if any.
fn ink_columns(image: &RgbaImage) -> Option<(u32, u32)> {
    let background = *image.get_pixel(0, 0);
    let differs = |x: u32| {
        (0..image.height()).any(|y| {
            let pixel = image.get_pixel(x, y);
            pixel
                .0
                .iter()
                .zip(background.0)
                .any(|(a, b)| a.abs_diff(b) > 40)
        })
    };
    let first = (0..image.width()).find(|&x| differs(x))?;
    let last = (0..image.width()).rev().find(|&x| differs(x))?;
    Some((first, last))
}

#[test]
fn an_rtl_text_aligns_to_the_right_edge_of_its_box() {
    let _guard = setup();
    let inner_right = BOX.0 as f32 - PADDING;
    let render = |align| Offscreen::tiny_skia().render(label(align), BOX);

    let (by_default, right, start) = flaxative_i18n::with_catalogue("ar", &ARABIC, || {
        (
            render(Some(Alignment::Default)),
            render(Some(Alignment::Right)),
            render(None),
        )
    });

    // Measured first (spec §7.2): iced's default places the right-to-left line at the left
    // of a `Fill`-wide box...
    let (first, _) = ink_columns(&by_default).expect("the Arabic text is drawn");
    assert!(
        (first as f32) < PADDING + 4.0,
        "iced's default placed the Arabic text at {first}, not at the left"
    );
    // ...and `align_x(Right)` draws it past the box (iced_graphics 0.14's `text::align`), so
    // `align_start` aligns the container, not the text. When this fails, iced draws it now:
    // `align_start` may then set the text's alignment instead.
    assert_eq!(
        ink_columns(&right),
        None,
        "iced now draws a right-aligned Arabic line"
    );

    let (first, last) = ink_columns(&start).expect("the Arabic text is drawn");
    assert!(
        (last as f32) > inner_right - 4.0 && (last as f32) <= inner_right + 1.0,
        "the Arabic text ends at {last}, not at the box's right edge ({inner_right})"
    );
    assert!(
        (first as f32) > BOX.0 as f32 / 2.0,
        "the Arabic text starts at {first}: it is not right-aligned"
    );

    // English: `align_start` hands the text back as it is.
    let english = flaxative_i18n::with_language("en-US", || render(None));
    let english_default =
        flaxative_i18n::with_language("en-US", || render(Some(Alignment::Default)));
    assert_eq!(english, english_default, "English moved");
}

/// `fonts::centred` and `fonts::align_right` draw a right-to-left line where they say
/// (i18n plan Task 28), where the text's own `align_x(Center | Right)` draws nothing; in
/// English they draw exactly what the text's alignment draws.
#[test]
fn centred_and_right_aligned_rtl_text_is_drawn() {
    let _guard = setup();
    let inner_right = BOX.0 as f32 - PADDING;
    let boxed = |inner: Element<'static, UiMessage>| -> Element<'static, UiMessage> {
        container(inner)
            .padding(PADDING)
            .width(Length::Fixed(BOX.0 as f32))
            .into()
    };
    let render = |helper: fn(
        iced::widget::Text<'static, flaxative_ui::theme::Theme>,
    ) -> Element<'static, UiMessage>| {
        Offscreen::tiny_skia().render(boxed(helper(text(flaxative_i18n::t(SETTINGS)))), BOX)
    };
    let (centred, right, own_centre) = flaxative_i18n::with_catalogue("ar", &ARABIC, || {
        (
            render(fonts::centred),
            render(fonts::align_right),
            Offscreen::tiny_skia().render(
                boxed(
                    text(flaxative_i18n::t(SETTINGS))
                        .width(Fill)
                        .align_x(Alignment::Center)
                        .into(),
                ),
                BOX,
            ),
        )
    });
    assert_eq!(
        ink_columns(&own_centre),
        None,
        "iced now draws a centred Arabic line: `fonts::centred` may set the alignment"
    );
    let (first, last) = ink_columns(&centred).expect("the centred Arabic text is drawn");
    let middle = (first + last) as f32 / 2.0;
    assert!(
        (middle - BOX.0 as f32 / 2.0).abs() < 4.0,
        "the centred Arabic text spans {first}..{last}, not the middle"
    );
    let (_, last) = ink_columns(&right).expect("the right-aligned Arabic text is drawn");
    assert!(
        (last as f32) > inner_right - 4.0 && (last as f32) <= inner_right + 1.0,
        "the right-aligned Arabic text ends at {last}, not at {inner_right}"
    );
    // English: the helpers are the text's own alignment.
    flaxative_i18n::with_language("en-US", || {
        let own = |align| {
            Offscreen::tiny_skia()
                .render(boxed(text(SETTINGS).width(Fill).align_x(align).into()), BOX)
        };
        assert_eq!(
            render(fonts::centred),
            own(Alignment::Center),
            "English moved"
        );
        assert_eq!(
            render(fonts::align_right),
            own(Alignment::Right),
            "English moved"
        );
    });
}

/// Three existing scenes (`login`, `main-general`, `settings-appearance`), built as the
/// screenshot suite builds them.
fn scenes() -> Vec<(&'static str, App)> {
    let login = App::new(CoreConfig::new(
        Url::parse("https://instance.example/").expect("instance URL"),
    ));
    let history = vec![
        common::message(
            1_554_249_000_000_000_001,
            common::ADA,
            "2026-11-11T13:50:00Z",
            "I am looking at the gateway reconnect now: `compress=none` after a failed **zstd** frame.",
        ),
        common::message(
            1_554_249_000_000_000_002,
            common::BOB,
            "2026-11-11T13:51:30Z",
            "Shout if you need a second pair of eyes. Ünïcödé, “quotes” — and 12:30 → 13:00 ✓",
        ),
    ];
    let main = common::app_with_history(history.clone());
    let mut settings = common::app_with_history(history);
    common::user(
        &mut settings,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    vec![
        ("login", login),
        ("main-general", main),
        ("settings-appearance", settings),
    ]
}

/// Every scene of [`scenes`] drawn by the software renderer.
fn draw_scenes() -> Vec<(&'static str, RgbaImage)> {
    let mut offscreen = Offscreen::tiny_skia();
    scenes()
        .into_iter()
        .map(|(name, app)| {
            let mut local = Local::default();
            local.login.sync(&app);
            local.account.messages.now_unix = 1_794_405_900;
            local.account.messages.sync(&app);
            local.account.threads.sync(&app, &local.account.messages);
            (name, offscreen.render(view(&app, &local), (1280, 720)))
        })
        .collect()
}

/// Whether a face of `source` is one the client loaded from its binary, not a system file.
fn bundled(source: &fontdb::Source) -> bool {
    matches!(source, fontdb::Source::Binary(_))
}

/// Sentences of the four CJK interface languages, with the system locale that picks their
/// region and the Noto Sans CJK face that must draw them.
const CJK_SAMPLES: [(&str, &str, &str); 4] = [
    ("ja-JP", "Noto Sans CJK JP", "新しい設定へようこそ"),
    (
        "ko-KR",
        "Noto Sans CJK KR",
        "새로운 설정에 오신 것을 환영합니다",
    ),
    ("zh-CN", "Noto Sans CJK SC", "欢迎使用新的设置"),
    ("zh-TW", "Noto Sans CJK TC", "歡迎使用新的設定"),
];

/// The languages' own names, as Settings → Language shows them in any interface language.
const CJK_NAMES: [&str; 4] = ["日本語", "한국어", "中文(简体)", "中文(繁體)"];

/// Runs `f` with iced's font system made of the bundled faces alone, as on a machine without
/// any font of its own, and the script fallback for the system locale `locale`; puts the
/// application's font system back afterwards.
fn without_system_fonts<T>(locale: &str, f: impl FnOnce() -> T) -> T {
    let (old_locale, db) = swap_font_system("", fontdb::Database::new(), None);
    let mut only_bundled = db.clone();
    let system: Vec<fontdb::ID> = only_bundled
        .faces()
        .filter(|face| !bundled(&face.source))
        .map(|face| face.id)
        .collect();
    for id in system {
        only_bundled.remove_face(id);
    }
    let _ = swap_font_system(locale, only_bundled, Some(ScriptFallback::new(locale)));
    let out = f();
    let _ = swap_font_system(&old_locale, db, Some(ScriptFallback::new(&old_locale)));
    out
}

/// Whether `text` is in a script the CJK faces draw (not spaces, Latin or punctuation).
fn is_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            Script::from(c),
            Script::Han | Script::Hiragana | Script::Katakana | Script::Hangul
        )
    })
}

#[test]
fn japanese_korean_and_chinese_are_drawn_without_system_fonts() {
    let _guard = setup();
    for (locale, family, sample) in CJK_SAMPLES {
        without_system_fonts(locale, || {
            for (weight, number) in [
                (iced::font::Weight::Normal, 400),
                (iced::font::Weight::Medium, 500),
                (iced::font::Weight::Semibold, 600),
                (iced::font::Weight::Bold, 700),
            ] {
                let shaped = shape(sample, weight);
                assert!(!shaped.is_empty(), "{locale}: nothing shaped");
                for glyph in &shaped {
                    assert_ne!(
                        glyph.glyph, 0,
                        "{locale} {weight:?}: {:?} is drawn as .notdef",
                        glyph.text
                    );
                    if glyph.text.trim().is_empty() {
                        continue;
                    }
                    assert_eq!(
                        glyph.family, family,
                        "{locale} {weight:?}: {:?} of {sample:?} is not drawn in the region's face",
                        glyph.text
                    );
                    assert!(glyph.bundled, "{locale}: {:?} not bundled", glyph.text);
                    // Medium and SemiBold take the stand-ins of Regular and Bold
                    // (`fonts::load_cjk`), not the fallback's last resort.
                    assert_eq!(
                        glyph.weight, number,
                        "{locale} {weight:?}: {:?} is drawn at another weight",
                        glyph.text
                    );
                }
            }
        });
    }
}

#[test]
fn language_names_are_drawn_in_an_english_system() {
    let _guard = setup();
    without_system_fonts("en-US", || {
        for weight in [iced::font::Weight::Normal, iced::font::Weight::Bold] {
            for name in CJK_NAMES {
                assert!(fonts::draws(name), "{name} is not drawn");
                for glyph in shape(name, weight) {
                    assert_ne!(glyph.glyph, 0, "{name}: {:?} is .notdef", glyph.text);
                    if is_cjk(&glyph.text) {
                        assert!(
                            glyph.family.starts_with("Noto Sans CJK") && glyph.bundled,
                            "{name}: {:?} is drawn in {}",
                            glyph.text,
                            glyph.family
                        );
                    } else if !glyph.text.trim().is_empty() {
                        assert_eq!(glyph.family, "Fluxer Sans", "{name}: {:?}", glyph.text);
                    }
                }
            }
        }
    });
}

#[test]
fn cjk_scripts_try_the_bundled_face_first() {
    for (locale, han) in [
        ("en-US", "Noto Sans CJK SC"),
        ("ja-JP", "Noto Sans CJK JP"),
        ("ko-KR", "Noto Sans CJK KR"),
        ("zh-TW", "Noto Sans CJK TC"),
    ] {
        let fallback = ScriptFallback::new(locale);
        assert_eq!(fallback.script_fallback(Script::Han, locale)[0], han);
        assert_eq!(
            fallback.script_fallback(Script::Hiragana, locale)[0],
            "Noto Sans CJK JP"
        );
        assert_eq!(
            fallback.script_fallback(Script::Katakana, locale)[0],
            "Noto Sans CJK JP"
        );
        assert_eq!(
            fallback.script_fallback(Script::Hangul, locale)[0],
            "Noto Sans CJK KR"
        );
        for script in [
            Script::Han,
            Script::Hiragana,
            Script::Katakana,
            Script::Hangul,
        ] {
            let list = fallback.script_fallback(script, locale);
            let mut unique = list.to_vec();
            unique.dedup();
            assert_eq!(unique.len(), list.len(), "{script:?}: {list:?}");
        }
    }
}

/// Replaces iced's font system with one made of `db` and `fallback` (or cosmic-text's
/// platform fallback).
fn swap_font_system(
    locale: &str,
    db: fontdb::Database,
    fallback: Option<ScriptFallback>,
) -> (String, fontdb::Database) {
    let mut system = iced::advanced::graphics::text::font_system()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let raw = system.raw();
    let new = match fallback {
        Some(fallback) => {
            FontSystem::new_with_locale_and_db_and_fallback(locale.to_owned(), db, fallback)
        }
        None => FontSystem::new_with_locale_and_db(locale.to_owned(), db),
    };
    std::mem::replace(raw, new).into_locale_and_db()
}

#[test]
fn english_layout_is_unchanged() {
    let _guard = setup();
    // The font system as the application has it now: every bundled face, the script
    // fallback. Before Task 9 it had neither the script faces (nor, before #1240, the CJK
    // ones) nor the fallback.
    let (locale, db) = swap_font_system("", fontdb::Database::new(), None::<ScriptFallback>);
    let mut before = db.clone();
    let script_faces: Vec<fontdb::ID> = before
        .faces()
        .filter(|face| {
            bundled(&face.source)
                && face
                    .families
                    .iter()
                    .any(|(name, _)| fonts::FAMILIES[2..].contains(&name.as_str()))
        })
        .map(|face| face.id)
        .collect();
    assert_eq!(
        script_faces.len(),
        20 + 40,
        "the five script families, four weights each; the ten CJK faces at Regular and Bold \
         and their Medium and SemiBold stand-ins"
    );
    for id in script_faces {
        before.remove_face(id);
    }

    let _ = swap_font_system(&locale, before, None);
    let old = draw_scenes();
    let _ = swap_font_system(&locale, db, Some(ScriptFallback::new(&locale)));
    let new = draw_scenes();

    for ((name, old), (_, new)) in old.iter().zip(&new) {
        let differing = old
            .pixels()
            .zip(new.pixels())
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(differing, 0, "{name}: {differing} pixels moved");
    }
}
