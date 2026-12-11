//! Formats by locale (i18n spec §6, §3.4; plan Task 7): numbers, lists and sorting as the
//! regional format writes them, with ICU4X's compiled data (pure data and code, no I/O).
//! Dates and times are [`crate::time::format`]'s, which comes here for every locale but
//! `en-US`.
//!
//! The locale is a [`FormatLocale`]: the account's `regional_format` resolved against the
//! interface language and the system's locale ([`crate::language::formatting_locale`]). A tag
//! ICU does not know formats as `en-US`, as the original's `Intl` fallback does.
//!
//! The numbers of messages (`#` and `{n, number}` of `flaxative_i18n::tf!`) are written by the
//! formatter [`install`] gives `flaxative_i18n`: by the interface language (the only locale it
//! is told), and as plain digits in `en-US` (`1000`), so that English does not move (spec §10).

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt;
use std::sync::Once;

use fixed_decimal::Decimal;
use icu_collator::options::{CollatorOptions, Strength};
use icu_collator::{Collator, CollatorBorrowed};
use icu_datetime::fieldsets::{T, YMD};
use icu_datetime::input::{Date, DateTime, Time};
use icu_datetime::options::YearStyle;
use icu_datetime::preferences::HourCycle;
use icu_datetime::{DateTimeFormatter, DateTimeFormatterPreferences, NoCalendarFormatter};
use icu_decimal::DecimalFormatter;
use icu_list::ListFormatter;
use icu_list::options::ListFormatterOptions;
use icu_locale_core::subtags::{Language, Region, Script, Variants, language, region};
use icu_locale_core::{LanguageIdentifier, Locale};
use time::OffsetDateTime;

use crate::app::App;

/// The locale numbers, lists, dates and times are written in: a language, and the script and
/// region when the tag has them (variants and extensions are set aside). Small and `Copy`,
/// so that [`TimeSettings`](crate::time::TimeSettings) stays `Copy`. The default is `en-US`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FormatLocale {
    language: Language,
    script: Option<Script>,
    region: Option<Region>,
}

impl FormatLocale {
    /// `en-US`: the client's own pinned forms (spec §6).
    pub const EN_US: Self = Self {
        language: language!("en"),
        script: None,
        region: Some(region!("US")),
    };

    /// `tag` as a locale ICU knows (a POSIX locale's `_`, encoding and modifier mended, as
    /// [`crate::language::formatting_tag`] does); `None` for what is not a well-formed tag or
    /// names a language ICU has no data for.
    #[must_use]
    pub fn parse(tag: &str) -> Option<Self> {
        let tag = crate::language::well_formed_tag(tag)?;
        let id: LanguageIdentifier = tag.parse().ok()?;
        let locale = Self {
            language: id.language,
            script: id.script,
            region: id.region,
        };
        known(locale).then_some(locale)
    }

    /// [`FormatLocale::parse`], `en-US` for what it refuses.
    #[must_use]
    pub fn from_tag(tag: &str) -> Self {
        Self::parse(tag).unwrap_or(Self::EN_US)
    }

    /// The account's formatting locale ([`crate::language::formatting_locale`]). Also
    /// [`install`]s the formatter of messages' numbers.
    #[must_use]
    pub fn of(app: &App) -> Self {
        install();
        Self::from_tag(&crate::language::formatting_locale(app))
    }

    /// Whether this is `en-US`, whose dates and times keep the client's pinned code path.
    #[must_use]
    pub fn is_en_us(self) -> bool {
        self == Self::EN_US
    }

    fn icu(self) -> Locale {
        Locale::from(LanguageIdentifier {
            language: self.language,
            script: self.script,
            region: self.region,
            variants: Variants::new(),
        })
    }
}

impl Default for FormatLocale {
    fn default() -> Self {
        Self::EN_US
    }
}

impl fmt::Display for FormatLocale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.language.as_str())?;
        if let Some(script) = self.script {
            write!(f, "-{}", script.as_str())?;
        }
        if let Some(region) = self.region {
            write!(f, "-{}", region.as_str())?;
        }
        Ok(())
    }
}

impl fmt::Debug for FormatLocale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FormatLocale({self})")
    }
}

/// The kinds of list (`Intl.ListFormat`'s `type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListKind {
    /// "a, b, and c".
    And,
    /// "a, b, or c".
    Or,
    /// "a, b, c": units, measures.
    Unit,
}

/// Installs, once for the process, the formatter of the numbers of messages
/// ([`flaxative_i18n::set_number_formatter`]): ICU's by the interface language, plain digits
/// in `en-US` and in the pseudo-locale. Called on the first use of a format; the runtime may
/// call it at start.
pub fn install() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| flaxative_i18n::set_number_formatter(message_number));
}

/// The formatter [`install`] gives `flaxative_i18n`. `language` is the interface language.
fn message_number(language: &str, n: f64) -> String {
    match FormatLocale::parse(language) {
        Some(locale) if !locale.is_en_us() => number(n, &locale),
        _ => plain_number(n),
    }
}

/// `n` with the locale's digits, grouping and decimal mark (`Intl.NumberFormat`): `1,234.56`,
/// `1 234,56` (`fr`), `1.234,56` (`de`), `12,34,567` (`en-IN`). Up to three decimals, as
/// `Intl.NumberFormat` writes by default; a number that is not finite as Rust writes it.
#[must_use]
pub fn number(n: f64, locale: &FormatLocale) -> String {
    install();
    let rounded = (n * 1000.0).round() / 1000.0;
    let Some(decimal) = rounded
        .is_finite()
        .then(|| Decimal::try_from_str(&plain_number(rounded)).ok())
        .flatten()
    else {
        return plain_number(n);
    };
    match DecimalFormatter::try_new(locale.icu().into(), Default::default()) {
        Ok(formatter) => formatter.format(&decimal).to_string(),
        Err(_) => plain_number(n),
    }
}

/// `items` joined as a list of `kind` in the locale (`Intl.ListFormat`, long style):
/// "a, b, and c" (`en-US`), "a, b et c" (`fr`), "a、b、c" (`ja`).
#[must_use]
pub fn list<S: AsRef<str>>(items: &[S], kind: ListKind, locale: &FormatLocale) -> String {
    install();
    let prefs = locale.icu().into();
    let options = ListFormatterOptions::default();
    let formatter = match kind {
        ListKind::And => ListFormatter::try_new_and(prefs, options),
        ListKind::Or => ListFormatter::try_new_or(prefs, options),
        ListKind::Unit => ListFormatter::try_new_unit(prefs, options),
    };
    match formatter {
        Ok(formatter) => formatter
            .format(items.iter().map(AsRef::as_ref))
            .to_string(),
        Err(_) => items
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// `a` and `b` in the locale's order at base strength (`Intl.Collator(locale, {sensitivity:
/// 'base'})`): accents and case set aside, then the texts themselves break ties, so that the
/// order is total and stable.
#[must_use]
pub fn compare(a: &str, b: &str, locale: &FormatLocale) -> Ordering {
    install();
    let primary = COLLATORS.with(|collators| {
        let mut collators = collators.borrow_mut();
        let collator = collators.entry(*locale).or_insert_with(|| {
            let mut options = CollatorOptions::default();
            options.strength = Some(Strength::Primary);
            Collator::try_new(locale.icu().into(), options).ok()
        });
        collator.as_ref().map(|collator| collator.compare(a, b))
    });
    primary.unwrap_or(Ordering::Equal).then_with(|| a.cmp(b))
}

thread_local! {
    /// One collator per locale: sorting compares many pairs.
    static COLLATORS: RefCell<HashMap<FormatLocale, Option<CollatorBorrowed<'static>>>> =
        RefCell::new(HashMap::new());
    /// Whether ICU knows a locale ([`known`]).
    static KNOWN: RefCell<HashMap<FormatLocale, bool>> = RefCell::new(HashMap::new());
}

/// Whether ICU has data for the locale's language: its long date is not the root locale's
/// (`2026 M11 24`, months by number), which is what any language without data falls back to.
fn known(locale: FormatLocale) -> bool {
    if locale.is_en_us() {
        return true;
    }
    KNOWN.with(|known| {
        *known.borrow_mut().entry(locale).or_insert_with(|| {
            let probe = |prefs: DateTimeFormatterPreferences| {
                let date = Date::try_new_iso(2026, 11, 24).ok()?;
                let formatter = DateTimeFormatter::try_new(prefs, YMD::long()).ok()?;
                Some(formatter.format(&date).to_string())
            };
            let root = probe(DateTimeFormatterPreferences::default());
            let own = probe(locale.icu().into());
            own.is_some() && own != root
        })
    })
}

/// The date and time forms [`crate::time::format`] asks ICU for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DateForm {
    /// `T::hm`: `14:30`.
    Time,
    /// `T::hms`: `14:30:00`.
    TimeSeconds,
    /// `YMD::medium`: `24 nov. 2026`.
    MediumDate,
    /// `YMD::short`, the year in full: `24/11/2026`.
    NumericDate,
    /// `YMD::long`: `24 novembre 2026`.
    LongDate,
    /// `YMD::short` and `T::hm`, the year as the locale writes it short: `24/11/2026 14:30`.
    CompactDateTime,
    /// `YMD::short` (year in full) and `T::hm`: `24/11/2026 14:30`.
    NumericDateTime,
    /// `YMD::short` (year in full) and `T::hms`.
    NumericDateTimeSeconds,
    /// `YMD::long` and `T::hm`: `24 novembre 2026 à 14:30`.
    LongDateTime,
    /// `YMDE::long` and `T::hm`: `mardi 24 novembre 2026 à 14:30`.
    WeekdayDateTime,
}

/// `at`'s wall clock (already in the zone to show) in `form`, in `locale`, on the clock
/// `hour_cycle` (`None`: the locale's own). `None` when ICU cannot write it; the caller then
/// writes the `en-US` form.
pub(crate) fn date_time(
    at: OffsetDateTime,
    form: DateForm,
    hour_cycle: Option<HourCycle>,
    locale: FormatLocale,
) -> Option<String> {
    install();
    let date = Date::try_new_iso(at.year(), u8::from(at.month()), at.day()).ok()?;
    let time = Time::try_new(at.hour(), at.minute(), at.second(), 0).ok()?;
    let input = DateTime { date, time };
    let mut prefs = DateTimeFormatterPreferences::from(&locale.icu());
    prefs.hour_cycle = hour_cycle;
    let full = YearStyle::Full;
    let text = match form {
        DateForm::Time => NoCalendarFormatter::try_new(prefs, T::hm())
            .ok()?
            .format(&time)
            .to_string(),
        DateForm::TimeSeconds => NoCalendarFormatter::try_new(prefs, T::hms())
            .ok()?
            .format(&time)
            .to_string(),
        DateForm::MediumDate => DateTimeFormatter::try_new(prefs, YMD::medium())
            .ok()?
            .format(&date)
            .to_string(),
        DateForm::NumericDate => {
            DateTimeFormatter::try_new(prefs, YMD::short().with_year_style(full))
                .ok()?
                .format(&date)
                .to_string()
        }
        DateForm::LongDate => DateTimeFormatter::try_new(prefs, YMD::long())
            .ok()?
            .format(&date)
            .to_string(),
        DateForm::CompactDateTime => DateTimeFormatter::try_new(prefs, YMD::short().with_time_hm())
            .ok()?
            .format(&input)
            .to_string(),
        DateForm::NumericDateTime => {
            DateTimeFormatter::try_new(prefs, YMD::short().with_year_style(full).with_time_hm())
                .ok()?
                .format(&input)
                .to_string()
        }
        DateForm::NumericDateTimeSeconds => {
            DateTimeFormatter::try_new(prefs, YMD::short().with_year_style(full).with_time_hms())
                .ok()?
                .format(&input)
                .to_string()
        }
        DateForm::LongDateTime => DateTimeFormatter::try_new(prefs, YMD::long().with_time_hm())
            .ok()?
            .format(&input)
            .to_string(),
        DateForm::WeekdayDateTime => {
            DateTimeFormatter::try_new(prefs, icu_datetime::fieldsets::YMDE::long().with_time_hm())
                .ok()?
                .format(&input)
                .to_string()
        }
    };
    Some(text)
}

/// `1000`, `2.5`: what messages wrote before the formats by locale (`flaxative_i18n`'s own
/// default).
fn plain_number(n: f64) -> String {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15 {
        // Exact: an integer below 2^53.
        #[allow(clippy::cast_possible_truncation)]
        let integer = n as i64;
        integer.to_string()
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales_parse_and_print() {
        assert_eq!(FormatLocale::from_tag("en-US"), FormatLocale::EN_US);
        assert_eq!(FormatLocale::from_tag("fr_CA.UTF-8").to_string(), "fr-CA");
        assert_eq!(
            FormatLocale::from_tag("zh-Hant-TW").to_string(),
            "zh-Hant-TW"
        );
        assert_eq!(FormatLocale::from_tag("es-419").to_string(), "es-419");
        assert_eq!(FormatLocale::parse("xx-YY"), None);
        assert_eq!(FormatLocale::parse("x-pseudo"), None);
        assert_eq!(FormatLocale::default(), FormatLocale::EN_US);
    }

    #[test]
    fn messages_keep_plain_digits_in_english() {
        assert_eq!(message_number("en-US", 1234.0), "1234");
        assert_eq!(message_number("x-pseudo", 2.5), "2.5");
        assert_eq!(message_number("de", 1234.5), "1.234,5");
    }

    #[test]
    fn numbers_that_are_not_finite_are_written_plainly() {
        assert_eq!(number(f64::NAN, &FormatLocale::EN_US), "NaN");
        assert_eq!(number(f64::INFINITY, &FormatLocale::EN_US), "inf");
    }
}
