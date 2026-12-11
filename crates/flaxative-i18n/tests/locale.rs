//! The original's locales and its rules for choosing one (spec §3.2, §3.3).

use flaxative_i18n::{
    Direction, LOCALES, SOURCE, direction, direction_of, find_locale, normalize_locale,
    resolve_locale, with_language,
};

#[test]
fn locales_are_the_original_44_in_order() {
    // `SUPPORTED_LOCALES` of `LocaleUtils.ts:190-236` (fork 92fbde20e).
    let codes: Vec<&str> = LOCALES.iter().map(|locale| locale.code).collect();
    assert_eq!(
        codes,
        [
            "ar", "be", "bg", "bn", "ca", "cs", "da", "de", "el", "en-GB", "en-US", "es-ES",
            "es-419", "fi", "fil", "fr", "he", "hi", "hr", "hu", "id", "it", "ja", "ko", "lt",
            "lv", "nl", "no", "pl", "pt-BR", "pt-PT", "ro", "ru", "sk", "sl", "sq", "sv-SE", "th",
            "tok", "tr", "uk", "vi", "zh-CN", "zh-TW",
        ]
    );
    assert_eq!(SOURCE, "en-US");
    let without_flag: Vec<&str> = LOCALES
        .iter()
        .filter(|locale| locale.flag.is_none())
        .map(|locale| locale.code)
        .collect();
    assert_eq!(without_flag, ["ar", "be", "ca", "es-419", "tok"]);

    let fr = find_locale("fr").expect("fr is listed");
    assert_eq!(
        (fr.english_name, fr.native_name, fr.flag),
        ("French", "Français", Some("🇫🇷"))
    );
    let en_gb = find_locale("en-GB").expect("en-GB is listed");
    assert_eq!(
        (en_gb.english_name, en_gb.native_name),
        ("English", "English")
    );
    let zh_tw = find_locale("zh-TW").expect("zh-TW is listed");
    assert_eq!(
        (zh_tw.english_name, zh_tw.native_name),
        ("Chinese (traditional)", "中文 (繁體)")
    );
    assert_eq!(find_locale("tok").map(|l| l.native_name), Some("toki pona"));
    assert_eq!(find_locale("fr-FR"), None);
}

/// Expected values from the original's `resolveLocale` (`I18n.ts:104-146`, fork 92fbde20e), run
/// on these tags.
const RESOLVED: [(&str, Option<&str>); 60] = [
    ("fr", Some("fr")),
    ("fr-FR", Some("fr")),
    ("fr-CA", Some("fr")),
    ("fr_CA", Some("fr")),
    ("FR-ca", Some("fr")),
    ("en", Some("en-US")),
    ("en-US", Some("en-US")),
    ("en-us", Some("en-US")),
    ("en_US.UTF-8", Some("en-US")),
    ("en-GB", Some("en-GB")),
    ("en-AU", Some("en-US")),
    ("en-IN", Some("en-US")),
    ("es", Some("es-ES")),
    ("es-ES", Some("es-ES")),
    ("es-MX", Some("es-ES")),
    ("es-419", Some("es-419")),
    ("es-AR", Some("es-ES")),
    ("pt", Some("pt-BR")),
    ("pt-BR", Some("pt-BR")),
    ("pt-PT", Some("pt-PT")),
    ("pt-AO", Some("pt-PT")),
    ("pt-MZ", Some("pt-PT")),
    ("pt_br", Some("pt-BR")),
    ("zh", Some("zh-CN")),
    ("zh-CN", Some("zh-CN")),
    ("zh-TW", Some("zh-TW")),
    ("zh-Hant", Some("zh-TW")),
    ("zh-Hans", Some("zh-CN")),
    ("zh-Hant-HK", Some("zh-TW")),
    ("zh-Hans-SG", Some("zh-CN")),
    ("zh-HK", Some("zh-TW")),
    ("zh-MO", Some("zh-TW")),
    ("zh-SG", Some("zh-CN")),
    ("zh_Hant_TW", Some("zh-TW")),
    ("nb", Some("no")),
    ("nb-NO", Some("no")),
    ("nn", Some("no")),
    ("no", Some("no")),
    ("no-NO", Some("no")),
    ("sv", Some("sv-SE")),
    ("sv-SE", Some("sv-SE")),
    ("sv-FI", Some("sv-SE")),
    ("tl", Some("fil")),
    ("fil", Some("fil")),
    ("fil-PH", Some("fil")),
    ("de-AT", Some("de")),
    ("de-CH", Some("de")),
    ("sr-Latn-RS", None),
    ("ja-JP", Some("ja")),
    ("ko_KR", Some("ko")),
    ("ar-EG", Some("ar")),
    ("he-IL", Some("he")),
    ("  it-IT  ", Some("it")),
    ("tok", Some("tok")),
    ("xx", None),
    ("xx-YY", None),
    ("", None),
    ("-", None),
    ("en--US", Some("en-US")),
    ("C", None),
];

#[test]
fn resolve_locale_matches_the_original() {
    for (tag, expected) in RESOLVED {
        assert_eq!(resolve_locale(tag), expected, "resolve_locale({tag:?})");
    }
    // Every listed code resolves to itself.
    for locale in LOCALES {
        assert_eq!(resolve_locale(locale.code), Some(locale.code));
    }
}

#[test]
fn normalize_locale_falls_back_to_english() {
    assert_eq!(normalize_locale(None), "en-US");
    assert_eq!(normalize_locale(Some("")), "en-US");
    assert_eq!(normalize_locale(Some("xx-YY")), "en-US");
    assert_eq!(normalize_locale(Some("fr-CA")), "fr");
    assert_eq!(normalize_locale(Some("pt-AO")), "pt-PT");
}

#[test]
fn direction_of_ar_and_he_is_rtl() {
    for code in ["ar", "he", "fa", "ur", "ar-EG", "HE_il"] {
        assert_eq!(direction_of(code), Direction::Rtl, "{code}");
    }
    for code in ["en-US", "fr", "hi", "th", "zh-TW", "", "-"] {
        assert_eq!(direction_of(code), Direction::Ltr, "{code}");
    }
    let rtl: Vec<&str> = LOCALES
        .iter()
        .filter(|locale| direction_of(locale.code) == Direction::Rtl)
        .map(|locale| locale.code)
        .collect();
    assert_eq!(rtl, ["ar", "he"]);
    with_language("he", || assert_eq!(direction(), Direction::Rtl));
    assert_eq!(direction(), Direction::Ltr);
}
