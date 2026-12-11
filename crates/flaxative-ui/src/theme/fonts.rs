//! The client's fonts, embedded in the binary.
//!
//! "Fluxer Sans" and "Fluxer Mono" are the fork's renamed builds of IBM Plex
//! (`fork:packages/fonts/files/FluxerSans`, `FluxerMono`), converted from WOFF2 to TrueType
//! because iced's text stack (cosmic-text / fontdb) does not read WOFF2. Only the weights the
//! web app's CSS uses are bundled: 400, 500, 600 and 700 for Sans, 400 and 700 for Mono, each
//! with its italic. Licence: `assets/fonts/LICENSE-IBM-PLEX.txt` and `NOTICE.md`.
//!
//! The fork's script builds come too (i18n spec §7.1, D9): "Fluxer Sans Arabic", "Hebrew",
//! "Thai Looped" and "Devanagari" (Plex) and "Fluxer Sans Bengali" (Noto Sans Bengali,
//! `assets/fonts/LICENSE-NOTO-SANS-BENGALI.txt`), weights 400 to 700, upright only, as the
//! fork's `css/script-*.css` declare them. No text names them: they are the first fallback of
//! their script ([`ScriptFallback`], set up by [`install_fallback`]), so a word of Arabic in a
//! "Fluxer Sans" text is drawn in "Fluxer Sans Arabic" and its Latin words stay in "Fluxer
//! Sans", as the web app's `font-family` list does (`css/locale-fallbacks.css`).
//!
//! Japanese, Korean and Chinese are drawn with the Noto Sans CJK collections, version 2.004,
//! unmodified (`assets/fonts/NotoSansCJK-Regular.ttc` and `-Bold.ttc`, licence
//! `assets/fonts/LICENSE-NOTO-SANS-CJK.txt`), so a machine with no CJK font draws them too
//! (#1240). They come first in the fallback of Han, Hiragana, Katakana and Hangul, in the
//! region's face ([`cjk_family`]), and [`install_fallback`] loads them itself
//! ([`load_cjk`]): borrowed from the binary, not copied, with their Medium and SemiBold
//! stand-ins.

use std::borrow::Cow;

use std::sync::{Arc, Once, PoisonError};

use iced::Font;
use iced::advanced::graphics::text::cosmic_text::{self, Fallback, PlatformFallback};
use iced::font::{Style, Weight};
use unicode_script::Script;

/// The UI font, regular weight.
pub const FONT_SANS: Font = Font::with_name("Fluxer Sans");
/// The code font, regular weight.
pub const FONT_MONO: Font = Font::with_name("Fluxer Mono");

/// [`FONT_SANS`] at weight 500.
pub const FONT_SANS_MEDIUM: Font = Font {
    weight: Weight::Medium,
    ..FONT_SANS
};
/// [`FONT_SANS`] at weight 600.
pub const FONT_SANS_SEMIBOLD: Font = Font {
    weight: Weight::Semibold,
    ..FONT_SANS
};
/// [`FONT_SANS`] at weight 700.
pub const FONT_SANS_BOLD: Font = Font {
    weight: Weight::Bold,
    ..FONT_SANS
};
/// [`FONT_SANS`] in italic.
pub const FONT_SANS_ITALIC: Font = Font {
    style: Style::Italic,
    ..FONT_SANS
};
/// [`FONT_MONO`] at weight 700.
pub const FONT_MONO_BOLD: Font = Font {
    weight: Weight::Bold,
    ..FONT_MONO
};

macro_rules! font_files {
    ($($file:literal),+ $(,)?) => {
        [$(include_bytes!(concat!("../../assets/fonts/", $file, ".ttf")).as_slice()),+]
    };
}

/// Every family the client bundles: no member name font may take one of them
/// (`cosmetic_fonts`, `flaxative_platform::cosmetic_fonts::RESERVED_FAMILIES`).
pub const FAMILIES: [&str; 17] = [
    "Fluxer Sans",
    "Fluxer Mono",
    ARABIC,
    HEBREW,
    THAI_LOOPED,
    DEVANAGARI,
    BENGALI,
    CJK_JP,
    CJK_KR,
    CJK_SC,
    CJK_TC,
    CJK_HK,
    "Noto Sans Mono CJK JP",
    "Noto Sans Mono CJK KR",
    "Noto Sans Mono CJK SC",
    "Noto Sans Mono CJK TC",
    "Noto Sans Mono CJK HK",
];

/// The fork's Arabic build of Plex.
const ARABIC: &str = "Fluxer Sans Arabic";
/// The fork's Hebrew build of Plex.
const HEBREW: &str = "Fluxer Sans Hebrew";
/// The fork's Thai build of Plex, the looped style (the one its CSS uses for `th`).
const THAI_LOOPED: &str = "Fluxer Sans Thai Looped";
/// The fork's Devanagari build of Plex (Hindi).
const DEVANAGARI: &str = "Fluxer Sans Devanagari";
/// The fork's build of Noto Sans Bengali.
const BENGALI: &str = "Fluxer Sans Bengali";

/// Noto Sans CJK, the Japanese face.
const CJK_JP: &str = "Noto Sans CJK JP";
/// Noto Sans CJK, the Korean face.
const CJK_KR: &str = "Noto Sans CJK KR";
/// Noto Sans CJK, the Simplified Chinese face.
const CJK_SC: &str = "Noto Sans CJK SC";
/// Noto Sans CJK, the Traditional Chinese (Taiwan) face.
const CJK_TC: &str = "Noto Sans CJK TC";
/// Noto Sans CJK, the Traditional Chinese (Hong Kong) face.
const CJK_HK: &str = "Noto Sans CJK HK";

/// The scripts that have a bundled family ([`script_family`]).
const BUNDLED_SCRIPTS: [Script; 9] = [
    Script::Arabic,
    Script::Hebrew,
    Script::Thai,
    Script::Devanagari,
    Script::Bengali,
    Script::Han,
    Script::Hiragana,
    Script::Katakana,
    Script::Hangul,
];

/// The bundled family that draws `script` first, if any, for the system's `locale`.
fn script_family(script: Script, locale: &str) -> Option<&'static str> {
    match script {
        Script::Arabic => Some(ARABIC),
        Script::Hebrew => Some(HEBREW),
        Script::Thai => Some(THAI_LOOPED),
        Script::Devanagari => Some(DEVANAGARI),
        Script::Bengali => Some(BENGALI),
        Script::Han => Some(cjk_family(locale)),
        Script::Hiragana | Script::Katakana => Some(CJK_JP),
        Script::Hangul => Some(CJK_KR),
        _ => None,
    }
}

/// The Noto Sans CJK face that draws Chinese characters (Han) for `locale` (a BCP 47 tag or a
/// POSIX locale, `ja-JP`, `zh_TW.UTF-8`): the same character has a different shape in each
/// region. Japanese takes the JP face, Korean KR, Chinese of Taiwan or in traditional
/// characters TC, of Hong Kong or Macau HK, and anything else SC, as cosmic-text's Linux list
/// does. cosmic-text asks once per font system with the system's locale (its fallback lists
/// are cached), so this follows the system's language, not the interface's.
#[must_use]
pub fn cjk_family(locale: &str) -> &'static str {
    let mut subtags = locale
        .split(['-', '_', '.', '@'])
        .map(str::to_ascii_lowercase);
    match subtags.next().as_deref() {
        Some("ja") => CJK_JP,
        Some("ko") => CJK_KR,
        Some("zh") => {
            let rest: Vec<String> = subtags.collect();
            let has = |tag: &str| rest.iter().any(|subtag| subtag == tag);
            if has("hans") {
                CJK_SC
            } else if has("hk") || has("mo") {
                CJK_HK
            } else if has("hant") || has("tw") {
                CJK_TC
            } else {
                CJK_SC
            }
        }
        _ => CJK_SC,
    }
}

/// The Noto Sans CJK collections (release `Sans2.004`), Regular and Bold, ten faces each.
static CJK_FILES: [&[u8]; 2] = [
    include_bytes!("../../assets/fonts/NotoSansCJK-Regular.ttc"),
    include_bytes!("../../assets/fonts/NotoSansCJK-Bold.ttc"),
];

/// Every bundled font file.
static FONT_FILES: [&[u8]; 32] = font_files![
    "FluxerSans-Regular",
    "FluxerSans-Italic",
    "FluxerSans-Medium",
    "FluxerSans-MediumItalic",
    "FluxerSans-SemiBold",
    "FluxerSans-SemiBoldItalic",
    "FluxerSans-Bold",
    "FluxerSans-BoldItalic",
    "FluxerMono-Regular",
    "FluxerMono-Italic",
    "FluxerMono-Bold",
    "FluxerMono-BoldItalic",
    "FluxerSansArabic-Regular",
    "FluxerSansArabic-Medium",
    "FluxerSansArabic-SemiBold",
    "FluxerSansArabic-Bold",
    "FluxerSansHebrew-Regular",
    "FluxerSansHebrew-Medium",
    "FluxerSansHebrew-SemiBold",
    "FluxerSansHebrew-Bold",
    "FluxerSansThaiLooped-Regular",
    "FluxerSansThaiLooped-Medium",
    "FluxerSansThaiLooped-SemiBold",
    "FluxerSansThaiLooped-Bold",
    "FluxerSansDevanagari-Regular",
    "FluxerSansDevanagari-Medium",
    "FluxerSansDevanagari-SemiBold",
    "FluxerSansDevanagari-Bold",
    "FluxerSansBengali-Regular",
    "FluxerSansBengali-Medium",
    "FluxerSansBengali-SemiBold",
    "FluxerSansBengali-Bold",
];

/// The bundled font files, to register with iced before the first frame: pass each one to
/// `iced::Application::font`. The data is borrowed from the binary (iced copies each file into
/// its font database: 6 MB). Call [`install_fallback`] as well, so the script fonts are found
/// first; it loads the Noto Sans CJK collections, which this list leaves out.
pub fn load() -> Vec<Cow<'static, [u8]>> {
    FONT_FILES.iter().copied().map(Cow::Borrowed).collect()
}

/// cosmic-text's glyph fallback with the bundled script fonts first: for Arabic, Hebrew, Thai,
/// Devanagari, Bengali, Han, Hiragana, Katakana and Hangul, the bundled family, then the
/// platform's list ([`PlatformFallback`]: "Noto Sans Arabic" on Linux, "Nirmala UI" on
/// Windows, ...). Every other script, the common list and the forbidden list are the
/// platform's.
///
/// cosmic-text asks for a fallback only for a word the text's own font cannot draw, so a
/// text in "Fluxer Sans" keeps it for every Latin word, and a text whose words it covers
/// is laid out exactly as without this (`english_layout_is_unchanged`).
#[derive(Debug)]
pub struct ScriptFallback {
    /// The list of each script that has a bundled family, by [`script_family`].
    lists: Vec<(Script, Vec<&'static str>)>,
}

impl ScriptFallback {
    /// The lists for `locale` (cosmic-text's, from the system).
    pub fn new(locale: &str) -> Self {
        let lists = BUNDLED_SCRIPTS
            .into_iter()
            .filter_map(|script| {
                let family = script_family(script, locale)?;
                let mut list = vec![family];
                list.extend(
                    PlatformFallback
                        .script_fallback(script, locale)
                        .iter()
                        .copied()
                        .filter(|name| *name != family),
                );
                Some((script, list))
            })
            .collect();
        Self { lists }
    }
}

impl Fallback for ScriptFallback {
    fn common_fallback(&self) -> &[&'static str] {
        PlatformFallback.common_fallback()
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        PlatformFallback.forbidden_fallback()
    }

    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
        match self.lists.iter().find(|(own, _)| *own == script) {
            Some((_, list)) => list,
            None => PlatformFallback.script_fallback(script, locale),
        }
    }
}

/// Gives iced's font system the [`ScriptFallback`], once per process. iced makes its font
/// system itself with cosmic-text's [`PlatformFallback`] and no way to pass another, so the
/// system's locale and font database (every face already loaded, ids unchanged) are moved
/// into a new `cosmic_text::FontSystem` that has it, the Noto Sans CJK faces added to the
/// database first ([`load_cjk`]). Call it before the first frame, outside any lock of iced's
/// font system: the application (`run`) and the offscreen renderer
/// (`offscreen::load_fonts`) do.
pub fn install_fallback() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        let mut system = iced::advanced::graphics::text::font_system()
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let raw = system.raw();
        let published = std::mem::replace(
            raw,
            cosmic_text::FontSystem::new_with_locale_and_db(
                String::new(),
                cosmic_text::fontdb::Database::new(),
            ),
        );
        let (locale, mut db) = published.into_locale_and_db();
        load_cjk(&mut db);
        let fallback = ScriptFallback::new(&locale);
        *raw = cosmic_text::FontSystem::new_with_locale_and_db_and_fallback(locale, db, fallback);
    });
}

/// Loads the Noto Sans CJK collections into `db`, borrowed from the binary (iced's
/// `load_font` would copy them: 39.5 MB), and registers each Regular face again at Medium
/// (500) and each Bold face again at SemiBold (600), the same font data under another weight.
///
/// The client draws text at 400, 500, 600 and 700, and cosmic-text takes a script's fallback
/// family only in a face of the text's exact weight; without the stand-ins a Medium or
/// SemiBold Chinese word would skip the region's face and fall to the first face of any
/// family that has the glyphs. The stand-ins pick the nearest weight, as a browser's font
/// matching does (500 takes 400, 600 takes 700).
pub fn load_cjk(db: &mut cosmic_text::fontdb::Database) {
    use cosmic_text::fontdb::{Source, Weight as FaceWeight};
    for file in CJK_FILES {
        for id in db.load_font_source(Source::Binary(Arc::new(file))) {
            let Some(face) = db.face(id) else {
                continue;
            };
            let weight = match face.weight {
                FaceWeight::NORMAL => FaceWeight::MEDIUM,
                FaceWeight::BOLD => FaceWeight::SEMIBOLD,
                _ => continue,
            };
            let mut stand_in = face.clone();
            stand_in.weight = weight;
            db.push_face_info(stand_in);
        }
    }
}

/// `content` (a text of the interface, `Shrink` wide) placed at the start of the line in a
/// `Fill`-wide box, by the interface language's direction (i18n spec §7.2): at the right edge
/// when it is right-to-left (`ar`, `he`), as the web app's `dir="rtl"` places it; in a
/// left-to-right language `content` is returned as it is, so nothing moves.
///
/// Measured first (Task 9): iced's default alignment right-aligns a right-to-left line only
/// inside the text's own measured width and places that at the left of the text's box
/// (`Rectangle::anchor` takes `Default` as `Left`), so in a box wider than the text it sits on
/// the left. And `align_x(Right)` or `align_x(Center)` on a one-line right-to-left text draws
/// nothing in its box: iced_graphics 0.14's `text::align` forgets the relayout to the measured
/// width for such a line, so the glyphs land past the box's right edge. The text is therefore
/// left at iced's default alignment and its container is aligned instead.
pub fn align_start<'a, M: 'a>(content: impl Into<crate::Element<'a, M>>) -> crate::Element<'a, M> {
    match flaxative_i18n::direction() {
        flaxative_i18n::Direction::Rtl => iced::widget::container(content)
            .width(iced::Fill)
            .align_x(iced::alignment::Horizontal::Right)
            .into(),
        flaxative_i18n::Direction::Ltr => content.into(),
    }
}

/// `label` centred in a `Fill`-wide box (i18n plan Task 28): `label.width(Fill).align_x(Center)`
/// in a left-to-right language, exactly as before; in a right-to-left one the text keeps
/// iced's default alignment at its own width and its container is centred instead, since
/// `align_x(Center)` on a one-line right-to-left text draws nothing ([`align_start`]).
pub fn centred<'a, M: 'a>(
    label: iced::widget::Text<'a, crate::theme::Theme>,
) -> crate::Element<'a, M> {
    match flaxative_i18n::direction() {
        flaxative_i18n::Direction::Ltr => label
            .width(iced::Fill)
            .align_x(iced::alignment::Horizontal::Center)
            .into(),
        flaxative_i18n::Direction::Rtl => iced::widget::container(label.width(iced::Shrink))
            .center_x(iced::Fill)
            .into(),
    }
}

/// `label` (a `Shrink`-wide text whose lines are centred in their own width, a tooltip's or a
/// link's) with `align_x(Center)` in a left-to-right language; in a right-to-left one with
/// iced's default alignment, which `align_x(Center)` would make draw nothing ([`centred`]).
pub fn centre_lines(
    label: iced::widget::Text<'_, crate::theme::Theme>,
) -> iced::widget::Text<'_, crate::theme::Theme> {
    match flaxative_i18n::direction() {
        flaxative_i18n::Direction::Ltr => label.align_x(iced::alignment::Horizontal::Center),
        flaxative_i18n::Direction::Rtl => label,
    }
}

/// `label` at the right edge of a `Fill`-wide box (a column of values, a counter): as
/// [`centred`], `align_x(Right)` in a left-to-right language and a right-aligned container
/// around the text in a right-to-left one.
pub fn align_right<'a, M: 'a>(
    label: iced::widget::Text<'a, crate::theme::Theme>,
) -> crate::Element<'a, M> {
    match flaxative_i18n::direction() {
        flaxative_i18n::Direction::Ltr => label
            .width(iced::Fill)
            .align_x(iced::alignment::Horizontal::Right)
            .into(),
        flaxative_i18n::Direction::Rtl => iced::widget::container(label.width(iced::Shrink))
            .align_right(iced::Fill)
            .into(),
    }
}

/// Whether a font the client can use draws every character of `sample`: the bundled ones, or
/// one the system has (i18n spec §7.1). `sample` is shaped in "Fluxer Sans" by iced's font
/// system, its glyph fallback included, and none of its glyphs may be `.notdef`. The Language
/// page asks it for the Japanese, Korean and Chinese languages
/// (`screens::settings::language`); since their fonts are bundled ([`load_cjk`]) it is true
/// for them once [`install_fallback`] ran.
#[must_use]
pub fn draws(sample: &str) -> bool {
    let mut system = iced::advanced::graphics::text::font_system()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let raw = system.raw();
    let attrs = iced::advanced::graphics::text::to_attributes(FONT_SANS);
    let mut buffer = cosmic_text::Buffer::new(raw, cosmic_text::Metrics::new(16.0, 20.0));
    buffer.set_size(raw, Some(10_000.0), None);
    buffer.set_text(raw, sample, &attrs, cosmic_text::Shaping::Advanced, None);
    buffer.shape_until_scroll(raw, false);
    let mut any = false;
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            if glyph.glyph_id == 0 {
                return false;
            }
            any = true;
        }
    }
    any || sample.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn han_takes_the_region_of_the_system_locale() {
        for (locale, family) in [
            ("ja", CJK_JP),
            ("ja-JP", CJK_JP),
            ("ja_JP.UTF-8", CJK_JP),
            ("ko-KR", CJK_KR),
            ("zh-CN", CJK_SC),
            ("zh", CJK_SC),
            ("zh-Hans-HK", CJK_SC),
            ("zh-TW", CJK_TC),
            ("zh_TW.UTF-8", CJK_TC),
            ("zh-Hant", CJK_TC),
            ("zh-HK", CJK_HK),
            ("zh-Hant-HK", CJK_HK),
            ("zh-MO", CJK_HK),
            ("en-US", CJK_SC),
            ("fr-CA", CJK_SC),
            ("", CJK_SC),
        ] {
            assert_eq!(cjk_family(locale), family, "{locale:?}");
        }
    }

    #[test]
    fn kana_and_hangul_take_their_own_face() {
        for locale in ["en-US", "zh-TW", "ko-KR"] {
            assert_eq!(script_family(Script::Hiragana, locale), Some(CJK_JP));
            assert_eq!(script_family(Script::Katakana, locale), Some(CJK_JP));
            assert_eq!(script_family(Script::Hangul, locale), Some(CJK_KR));
        }
    }

    #[test]
    fn every_bundled_script_family_is_reserved() {
        for script in BUNDLED_SCRIPTS {
            for locale in ["en-US", "ja-JP", "ko-KR", "zh-CN", "zh-TW", "zh-HK"] {
                let family = script_family(script, locale).expect("a bundled family");
                assert!(FAMILIES.contains(&family), "{family}");
            }
        }
    }
}
