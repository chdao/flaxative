//! What the Language page's two pickers show (i18n spec §5.6, §3.5; `LanguageTab.tsx`):
//! "Interface language" ([`language_options`]) and "Regional format" ([`regional_options`]).
//!
//! Names are in the current language ([`flaxative_i18n::t`]); what is chosen is stored as a
//! code, never as a name. Each option has a search text ([`crate::language::search_text`]),
//! which [`crate::language::search_matches`] compares with what the user typed.

use std::cmp::Ordering;

use flaxative_i18n::{LOCALES, msg, t};
use fluxer_proto::{RegionalFormat, UserSettings};
use time::UtcOffset;

use crate::App;
use crate::format::{self as by_locale, FormatLocale};
use crate::language::{REGIONAL_TAGS, resolve_regional_format, search_text};
use crate::selectors::settings_pages::FORMAT_SAMPLE;
use crate::time::TimeSettings;
use crate::time::format;

/// "Same as language" (`LanguageTab.tsx:63`).
pub const SAME_AS_LANGUAGE: &str = msg!("Same as language");
/// "System format" (`LanguageTab.tsx:69`).
pub const SYSTEM_FORMAT: &str = msg!("System format");

/// One option of "Interface language".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageOption {
    /// The code (`fr`, `pt-BR`): what [`LanguageAction::Choose`](crate::language::LanguageAction::Choose) takes.
    pub code: &'static str,
    /// The language's name in the current language.
    pub name: &'static str,
    /// Its name in itself, never translated.
    pub native_name: &'static str,
    /// The flag emoji, or none (`ar`, `be`, `ca`, `es-419`, `tok`).
    pub flag: Option<&'static str>,
    /// Native name, name and code, folded ([`search_text`]).
    pub search: String,
}

/// The 44 languages, sorted by code as the original sorts them (`getSortedLocales`:
/// `a.code.localeCompare(b.code)`).
#[must_use]
pub fn language_options(_app: &App) -> Vec<LanguageOption> {
    let mut options: Vec<LanguageOption> = LOCALES
        .iter()
        .map(|locale| {
            let name = t(locale.english_name);
            LanguageOption {
                code: locale.code,
                name,
                native_name: locale.native_name,
                flag: locale.flag,
                search: search_text(&format!("{} {name} {}", locale.native_name, locale.code)),
            }
        })
        .collect();
    options.sort_by(|a, b| collate(a.code, b.code));
    options
}

/// One option of "Regional format".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionalOption {
    /// What is written to the account's `regional_format`.
    pub value: RegionalFormat,
    /// "Same as language", "System format", or the tag's name in the current language.
    pub name: String,
    /// The sample line: a date and time and a number, as the option would write them.
    pub sample: String,
    /// The name (and the tag, or the system's locale), folded ([`search_text`]).
    pub search: String,
}

/// The account's `regional_format` as shown: the picker's value.
#[must_use]
pub fn regional_format(app: &App) -> RegionalFormat {
    app.user_settings
        .queue
        .settings()
        .map(UserSettings::regional_format)
        .unwrap_or_default()
}

/// "Same as language", "System format", then the 72 tags sorted by their name in the current
/// language (`RegionalFormatSelector`); a tag the account holds that is not among them is
/// listed with them, under its own tag.
#[must_use]
pub fn regional_options(app: &App) -> Vec<RegionalOption> {
    let language = flaxative_i18n::language();
    let system = app.machine.system_locale.as_deref();
    let mut regions: Vec<RegionalOption> = REGIONAL_TAGS
        .iter()
        .map(|regional| (regional.tag.to_owned(), t(regional.english_name).to_owned()))
        .chain(extra_tag(app).map(|tag| (tag.clone(), tag)))
        .map(|(tag, name)| {
            let value = RegionalFormat::Tag(tag);
            RegionalOption {
                sample: sample(&resolve_regional_format(&value, language, system)),
                search: search_text(&format!("{name} {}", regional_text(&value))),
                value,
                name,
            }
        })
        .collect();
    regions.sort_by(|a, b| collate(&a.name, &b.name));
    let same = t(SAME_AS_LANGUAGE);
    let system_name = t(SYSTEM_FORMAT);
    let mut options = vec![
        RegionalOption {
            value: RegionalFormat::SameAsLanguage,
            name: same.to_owned(),
            sample: sample(&resolve_regional_format(
                &RegionalFormat::SameAsLanguage,
                language,
                system,
            )),
            search: search_text(same),
        },
        RegionalOption {
            value: RegionalFormat::System,
            name: system_name.to_owned(),
            sample: sample(&resolve_regional_format(
                &RegionalFormat::System,
                language,
                system,
            )),
            search: search_text(&format!("{system_name} {}", system.unwrap_or(""))),
        },
    ];
    options.extend(regions);
    options
}

/// The tag of a [`RegionalFormat::Tag`], else nothing.
fn regional_text(value: &RegionalFormat) -> &str {
    match value {
        RegionalFormat::Tag(tag) => tag,
        _ => "",
    }
}

/// The account's tag when it is not one of the 72 (`[...RegionalFormatLocales, regionalFormat]`).
fn extra_tag(app: &App) -> Option<String> {
    match regional_format(app) {
        RegionalFormat::Tag(tag) if !REGIONAL_TAGS.iter().any(|known| known.tag == tag) => {
            Some(tag)
        }
        _ => None,
    }
}

/// `getRegionalFormatSample`: `11/24/2026, 2:30 PM · 1,234.56` for 24 November 2026, 14:30,
/// in `locale`, the resolved formatting locale (`24/11/2026 14:30 · 1 234,56` in `fr-FR`).
fn sample(locale: &str) -> String {
    let locale = FormatLocale::from_tag(locale);
    let settings = TimeSettings::default().with_locale(locale);
    let date = format::date_time(FORMAT_SAMPLE, UtcOffset::UTC, settings);
    format!("{date} · {}", by_locale::number(1234.56, &locale))
}

/// The pickers' order: `Intl.Collator` at base sensitivity in the interface language for the
/// names, `localeCompare` for the codes ([`by_locale::compare`]); the original texts break
/// ties.
fn collate(a: &str, b: &str) -> Ordering {
    by_locale::compare(a, b, &FormatLocale::from_tag(flaxative_i18n::language()))
}
