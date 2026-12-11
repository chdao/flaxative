//! The original's 44 locales and its rules for choosing one (spec §3.2, §3.3).
//!
//! - The list is `SUPPORTED_LOCALES` of `fork:fluxer_app/src/features/user/utils/LocaleUtils.ts`
//!   (lines 190-236), in its order, which is also `AllLocales` of
//!   `fork:packages/constants/src/Locales.ts`.
//! - [`resolve_locale`] is `resolveLocale` of `fork:fluxer_app/src/app/I18n.ts` (lines 104-146).
//! - [`direction_of`] is `getLocaleDirection` of
//!   `fork:fluxer_app/src/features/i18n/utils/LocaleDirection.ts`.

use crate::msg;

/// One language the interface can be shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locale {
    /// The original's code (`fr`, `pt-BR`, `es-419`), also the account's `locale`.
    pub code: &'static str,
    /// Its name in English, a message: display it with [`crate::t`].
    pub english_name: &'static str,
    /// Its name in itself, never translated.
    pub native_name: &'static str,
    /// The flag emoji, or none (the original draws an image for `ar`, and nothing for `be`,
    /// `ca`, `es-419` and `tok`).
    pub flag: Option<&'static str>,
}

const fn locale(
    code: &'static str,
    english_name: &'static str,
    native_name: &'static str,
    flag: Option<&'static str>,
) -> Locale {
    Locale {
        code,
        english_name,
        native_name,
        flag,
    }
}

/// The source language: the text of every message, never looked up.
pub const SOURCE: &str = "en-US";

/// The original's locales, in its order.
pub const LOCALES: [Locale; 44] = [
    locale("ar", msg!("Arabic"), "العربية", None),
    locale("be", msg!("Belarusian"), "Беларуская", None),
    locale("bg", msg!("Bulgarian"), "Български", Some("🇧🇬")),
    locale("bn", msg!("Bangla"), "বাংলা", Some("🇧🇩")),
    locale("ca", msg!("Catalan"), "Català", None),
    locale("cs", msg!("Czech"), "Čeština", Some("🇨🇿")),
    locale("da", msg!("Danish"), "Dansk", Some("🇩🇰")),
    locale("de", msg!("German"), "Deutsch", Some("🇩🇪")),
    locale("el", msg!("Greek"), "Ελληνικά", Some("🇬🇷")),
    locale("en-GB", msg!("English"), "English", Some("🇬🇧")),
    locale("en-US", msg!("English (US)"), "English (US)", Some("🇺🇸")),
    locale(
        "es-ES",
        msg!("Spanish (Spain)"),
        "Español (España)",
        Some("🇪🇸"),
    ),
    locale(
        "es-419",
        msg!("Spanish (Latin America)"),
        "Español (Latinoamérica)",
        None,
    ),
    locale("fi", msg!("Finnish"), "Suomi", Some("🇫🇮")),
    locale("fil", msg!("Filipino"), "Filipino", Some("🇵🇭")),
    locale("fr", msg!("French"), "Français", Some("🇫🇷")),
    locale("he", msg!("Hebrew"), "עברית", Some("🇮🇱")),
    locale("hi", msg!("Hindi"), "हिन्दी", Some("🇮🇳")),
    locale("hr", msg!("Croatian"), "Hrvatski", Some("🇭🇷")),
    locale("hu", msg!("Hungarian"), "Magyar", Some("🇭🇺")),
    locale("id", msg!("Indonesian"), "Bahasa Indonesia", Some("🇮🇩")),
    locale("it", msg!("Italian"), "Italiano", Some("🇮🇹")),
    locale("ja", msg!("Japanese"), "日本語", Some("🇯🇵")),
    locale("ko", msg!("Korean"), "한국어", Some("🇰🇷")),
    locale("lt", msg!("Lithuanian"), "Lietuvių", Some("🇱🇹")),
    locale("lv", msg!("Latvian"), "Latviešu", Some("🇱🇻")),
    locale("nl", msg!("Dutch"), "Nederlands", Some("🇳🇱")),
    locale("no", msg!("Norwegian"), "Norsk", Some("🇳🇴")),
    locale("pl", msg!("Polish"), "Polski", Some("🇵🇱")),
    locale(
        "pt-BR",
        msg!("Portuguese (Brazil)"),
        "Português (Brasil)",
        Some("🇧🇷"),
    ),
    locale(
        "pt-PT",
        msg!("Portuguese (Portugal)"),
        "Português (Portugal)",
        Some("🇵🇹"),
    ),
    locale("ro", msg!("Romanian"), "Română", Some("🇷🇴")),
    locale("ru", msg!("Russian"), "Русский", Some("🇷🇺")),
    locale("sk", msg!("Slovak"), "Slovenčina", Some("🇸🇰")),
    locale("sl", msg!("Slovenian"), "Slovenščina", Some("🇸🇮")),
    locale("sq", msg!("Albanian"), "Shqip", Some("🇦🇱")),
    locale("sv-SE", msg!("Swedish"), "Svenska", Some("🇸🇪")),
    locale("th", msg!("Thai"), "ไทย", Some("🇹🇭")),
    locale("tok", msg!("Toki Pona"), "toki pona", None),
    locale("tr", msg!("Turkish"), "Türkçe", Some("🇹🇷")),
    locale("uk", msg!("Ukrainian"), "Українська", Some("🇺🇦")),
    locale("vi", msg!("Vietnamese"), "Tiếng Việt", Some("🇻🇳")),
    locale(
        "zh-CN",
        msg!("Chinese (simplified)"),
        "中文 (简体)",
        Some("🇨🇳"),
    ),
    locale(
        "zh-TW",
        msg!("Chinese (traditional)"),
        "中文 (繁體)",
        Some("🇹🇼"),
    ),
];

/// The index of [`SOURCE`] in [`LOCALES`].
pub(crate) const SOURCE_INDEX: usize = 10;

const _: () = assert!(str_eq(LOCALES[SOURCE_INDEX].code, SOURCE));

const fn str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The locale with this exact code.
pub fn find_locale(code: &str) -> Option<&'static Locale> {
    LOCALES.iter().find(|locale| locale.code == code)
}

/// The index in [`LOCALES`] of this exact code.
pub(crate) fn index_of(code: &str) -> Option<usize> {
    LOCALES.iter().position(|locale| locale.code == code)
}

/// `LANGUAGE_OVERRIDES` of `I18n.ts`: a bare language's locale where the first listed one is
/// not the original's choice.
const LANGUAGE_OVERRIDES: [(&str, &str); 8] = [
    ("en", "en-US"),
    ("es", "es-ES"),
    ("nb", "no"),
    ("nn", "no"),
    ("pt", "pt-BR"),
    ("sv", "sv-SE"),
    ("tl", "fil"),
    ("zh", "zh-CN"),
];

/// The listed locale a language tag (`fr-CA`, `zh_Hant_HK`, `nb`) stands for, by the original's
/// rules, or `None` when no listed locale has its language:
///
/// 1. the tag itself, its language in lower case and the rest in upper case (`en-us` → `en-US`);
/// 2. `zh-Hant`, `zh-HK`, `zh-MO` → `zh-TW`; `zh-Hans` → `zh-CN`;
/// 3. language and region (a four-letter script skipped) when listed; any `pt` region other
///    than `BR` → `pt-PT`;
/// 4. `en` → `en-US`, `es` → `es-ES`, `nb`/`nn` → `no`, `pt` → `pt-BR`, `sv` → `sv-SE`,
///    `tl` → `fil`, `zh` → `zh-CN`;
/// 5. the first listed locale of that language.
pub fn resolve_locale(tag: &str) -> Option<&'static str> {
    let segments: Vec<&str> = tag
        .trim()
        .split(['-', '_'])
        .filter(|s| !s.is_empty())
        .collect();
    let (first, rest) = segments.split_first()?;
    let language = first.to_lowercase();
    let rest: Vec<String> = rest.iter().map(|segment| segment.to_uppercase()).collect();
    let formatted = std::iter::once(language.clone())
        .chain(rest.iter().cloned())
        .collect::<Vec<_>>()
        .join("-");
    if let Some(locale) = find_locale(&formatted) {
        return Some(locale.code);
    }
    let script_or_region = rest.first().map(String::as_str);
    let region = rest.get(1).map(String::as_str);
    if language == "zh" {
        match script_or_region {
            Some("HANT" | "HK" | "MO") => return Some("zh-TW"),
            Some("HANS") => return Some("zh-CN"),
            _ => {}
        }
    }
    // JavaScript's `length` counts UTF-16 units.
    let region_code = match script_or_region {
        Some(segment) if segment.encode_utf16().count() == 4 => region,
        other => other,
    };
    if let Some(region_code) = region_code {
        if let Some(locale) = find_locale(&format!("{language}-{region_code}")) {
            return Some(locale.code);
        }
        if language == "pt" && region_code != "BR" {
            return Some("pt-PT");
        }
    }
    if let Some((_, code)) = LANGUAGE_OVERRIDES
        .iter()
        .find(|(lang, _)| *lang == language)
    {
        return Some(code);
    }
    LOCALES
        .iter()
        .find(|locale| {
            locale
                .code
                .split('-')
                .next()
                .is_some_and(|lang| lang.to_lowercase() == language)
        })
        .map(|locale| locale.code)
}

/// `normalizeLocale` of `I18n.ts`: [`resolve_locale`], or [`SOURCE`] when there is no tag or
/// it resolves to nothing.
pub fn normalize_locale(tag: Option<&str>) -> &'static str {
    tag.and_then(resolve_locale).unwrap_or(SOURCE)
}

/// Which way a language's text runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Ltr,
    Rtl,
}

/// Right to left for Arabic, Hebrew, Persian and Urdu (by the tag's language, any case), left
/// to right for everything else.
pub fn direction_of(code: &str) -> Direction {
    let language = code.split(['-', '_']).next().unwrap_or("").to_lowercase();
    match language.as_str() {
        "ar" | "he" | "fa" | "ur" => Direction::Rtl,
        _ => Direction::Ltr,
    }
}
