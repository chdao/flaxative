//! Formats by locale (i18n spec §6, §3.4; plan Task 7): dates and times, numbers, lists and
//! sorting follow the formatting locale; `en-US` keeps the client's pinned forms; the
//! account's time and date formats override the locale; server data never panics.
//!
//! No test sets the process's language: a test that needs another one runs under
//! `flaxative_i18n::with_language` or `with_catalogue`, on its own thread.

use std::cmp::Ordering;
use std::sync::LazyLock;

use flaxative_core::format::{self, FormatLocale, ListKind};
use flaxative_core::selectors::language_page::regional_options;
use flaxative_core::selectors::settings_pages;
use flaxative_core::time::format::{
    compact_date_time, date_time, day_label, day_label_in, relative_date, short_date, styled, time,
};
use flaxative_core::time::{Clock, Style, TimeSettings};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, LocalSettings, PersistResult, UserAction,
};
use flaxative_i18n::{Catalogue, with_catalogue, with_language};
use fluxer_proto::{
    GatewayEvent, LoginResponse, ReadyPayload, RegionalFormat, TimeFormat, TimestampFormat,
    WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use time::macros::{datetime, offset};
use time::{Duration, OffsetDateTime, UtcOffset};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// 24 November 2026, 14:30:07 UTC: a Tuesday.
const AT: OffsetDateTime = datetime!(2026-11-24 14:30:07 UTC);

/// The original's French for the relative day (`fr/messages.po`).
static FRENCH: LazyLock<Catalogue> = LazyLock::new(|| {
    Catalogue::from_po(concat!(
        "msgid \"\"\nmsgstr \"\"\n\n",
        "msgid \"Today at {timeString}\"\nmsgstr \"Aujourd'hui à {timeString}\"\n\n",
        "msgid \"Yesterday at {timeString}\"\nmsgstr \"Hier à {timeString}\"\n",
    ))
    .expect("the test catalogue parses")
});

fn locale(tag: &str) -> FormatLocale {
    FormatLocale::parse(tag).unwrap_or_else(|| panic!("ICU knows {tag}"))
}

fn in_locale(tag: &str) -> TimeSettings {
    TimeSettings::default().with_locale(locale(tag))
}

/// Narrow and plain no-break spaces as plain spaces: ICU writes `2:30\u{202f}PM` and
/// `1\u{202f}234`; the tests compare words, not the kind of space.
fn spaces(text: &str) -> String {
    text.replace(['\u{202f}', '\u{a0}'], " ")
}

// --- en-US is pinned --------------------------------------------------------------------------

/// Every text form of the formatter for `at`, by name.
fn every_form(at: OffsetDateTime, settings: TimeSettings) -> Vec<(&'static str, String)> {
    let utc = UtcOffset::UTC;
    let mut forms = vec![
        ("time", time(at, utc, settings)),
        ("short_date", short_date(at, utc, settings)),
        ("date_time", date_time(at, utc, settings)),
        ("compact_date_time", compact_date_time(at, utc, settings)),
        ("day_label_in", day_label_in(at, utc, settings)),
    ];
    for (name, style) in [
        ("styled t", Style::ShortTime),
        ("styled T", Style::LongTime),
        ("styled d", Style::ShortDate),
        ("styled D", Style::LongDate),
        ("styled f", Style::ShortDateTime),
        ("styled F", Style::LongDateTime),
        ("styled s", Style::ShortDateShortTime),
        ("styled S", Style::ShortDateMediumTime),
    ] {
        forms.push((name, styled(at, utc, style, settings)));
    }
    forms
}

/// The 40 instants of the table: midnight, noon and the hours around them, the ends of
/// months and years, single and double digits, far years.
fn instants() -> Vec<OffsetDateTime> {
    let mut instants = vec![
        datetime!(2026-01-01 00:00:00 UTC),
        datetime!(2026-01-01 00:59:59 UTC),
        datetime!(2026-01-09 09:05:03 UTC),
        datetime!(2026-02-28 11:59:59 UTC),
        datetime!(2026-03-01 12:00:00 UTC),
        datetime!(2026-06-15 12:30:45 UTC),
        datetime!(2026-07-04 13:00:00 UTC),
        datetime!(2026-10-10 10:10:10 UTC),
        datetime!(2026-11-24 14:30:07 UTC),
        datetime!(2026-12-31 23:59:59 UTC),
        datetime!(2000-02-29 06:07:08 UTC),
        datetime!(1999-12-31 23:00:00 UTC),
        datetime!(1970-01-01 00:00:00 UTC),
        datetime!(2038-01-19 03:14:07 UTC),
        datetime!(9999-12-31 23:59:59 UTC),
        datetime!(0001-01-01 00:00:00 UTC),
    ];
    let mut at = datetime!(2026-04-05 01:02:03 UTC);
    while instants.len() < 40 {
        instants.push(at);
        at += Duration::hours(37) + Duration::minutes(13) + Duration::seconds(29);
    }
    instants
}

#[test]
fn en_us_path_is_pinned() {
    let pinned = TimeSettings::default();
    assert_eq!(pinned.locale, FormatLocale::EN_US);
    // The pinned path: what the client wrote before the formats by locale.
    assert_eq!(time(AT, UtcOffset::UTC, pinned), "2:30 PM");
    assert_eq!(short_date(AT, UtcOffset::UTC, pinned), "Nov 24, 2026");
    assert_eq!(date_time(AT, UtcOffset::UTC, pinned), "11/24/2026, 2:30 PM");
    assert_eq!(
        day_label_in(AT, UtcOffset::UTC, pinned),
        day_label(AT, UtcOffset::UTC)
    );

    // ICU's `en-US` (the same data under another spelling of the tag), compared form by form
    // over the table. The differences are listed, not fixed (spec §6).
    let icu = in_locale("en-Latn-US");
    assert!(!icu.locale.is_en_us());
    let instants = instants();
    assert_eq!(instants.len(), 40);
    let mut compared = 0;
    let mut differences = Vec::new();
    for clock in [TimeFormat::Auto, TimeFormat::TwentyFourHour] {
        for at in &instants {
            let settings = |base: TimeSettings| TimeSettings {
                time_format: clock,
                ..base
            };
            let ours = every_form(*at, settings(pinned));
            let theirs = every_form(*at, settings(icu));
            for ((name, ours), (_, theirs)) in ours.iter().zip(&theirs) {
                compared += 1;
                if ours != theirs {
                    differences.push(format!("{clock:?} {name}: pinned {ours:?}, ICU {theirs:?}"));
                }
            }
        }
    }
    assert_eq!(compared, 2 * 40 * 13);
    // The forms that differ, once each (the report lists them).
    let mut seen = std::collections::BTreeSet::new();
    for difference in &differences {
        let form = difference.split(':').next().unwrap_or_default().to_owned();
        if seen.insert(form) {
            eprintln!("en-US difference: {difference}");
        }
    }
    eprintln!(
        "en-US: {} of {compared} texts differ between the pinned path and ICU",
        differences.len()
    );
}

// --- Dates and times by locale -----------------------------------------------------------------

#[test]
fn french_today_at() {
    let fr = in_locale("fr");
    let now = AT + Duration::hours(2);
    with_catalogue("fr", &FRENCH, || {
        assert_eq!(
            relative_date(AT, now, UtcOffset::UTC, fr),
            "Aujourd'hui à 14:30"
        );
        assert_eq!(
            relative_date(AT, now + Duration::days(1), UtcOffset::UTC, fr),
            "Hier à 14:30"
        );
        assert_eq!(
            relative_date(AT, now + Duration::days(3), UtcOffset::UTC, fr),
            "24/11/2026 14:30"
        );
    });
    // The words are the interface language's, the time the locale's: English words around a
    // French time, and French words around an `en-US` time.
    assert_eq!(relative_date(AT, now, UtcOffset::UTC, fr), "Today at 14:30");
    with_catalogue("fr", &FRENCH, || {
        assert_eq!(
            relative_date(AT, now, UtcOffset::UTC, TimeSettings::default()),
            "Aujourd'hui à 2:30 PM"
        );
    });
}

#[test]
fn german_date_is_day_month_year() {
    let de = in_locale("de-DE");
    let utc = UtcOffset::UTC;
    assert_eq!(short_date(AT, utc, de), "24.11.2026");
    assert_eq!(date_time(AT, utc, de), "24.11.2026, 14:30");
    assert_eq!(compact_date_time(AT, utc, de), "24.11.26, 14:30");
    assert_eq!(time(AT, utc, de), "14:30");
    assert_eq!(styled(AT, utc, Style::LongDate, de), "24. November 2026");
    assert_eq!(
        styled(AT, utc, Style::LongDateTime, de),
        "Dienstag, 24. November 2026 um 14:30"
    );
    assert_eq!(styled(AT, utc, Style::LongTime, de), "14:30:07");
    assert_eq!(day_label_in(AT, utc, de), "24. November 2026");
    // The zone is applied before the locale's form.
    assert_eq!(time(AT, offset!(+2), de), "16:30");
}

#[test]
fn japanese_date() {
    let ja = in_locale("ja-JP");
    let utc = UtcOffset::UTC;
    assert_eq!(short_date(AT, utc, ja), "2026/11/24");
    assert_eq!(styled(AT, utc, Style::LongDate, ja), "2026年11月24日");
    assert_eq!(
        styled(AT, utc, Style::LongDateTime, ja),
        "2026年11月24日火曜日 14:30"
    );
    assert_eq!(date_time(AT, utc, ja), "2026/11/24 14:30");
    assert_eq!(day_label_in(AT, utc, ja), "2026年11月24日");
}

#[test]
fn time_format_setting_overrides_the_locale() {
    let utc = UtcOffset::UTC;
    let with = |tag: &str, time_format| TimeSettings {
        time_format,
        ..in_locale(tag)
    };
    // German prefers twenty-four hours; "12-hour" wins.
    assert_eq!(
        spaces(&time(AT, utc, with("de-DE", TimeFormat::TwelveHour))),
        "2:30 PM"
    );
    assert_eq!(time(AT, utc, with("de-DE", TimeFormat::Auto)), "14:30");
    // British English prefers twenty-four hours, Indian English twelve.
    assert_eq!(time(AT, utc, with("en-GB", TimeFormat::Auto)), "14:30");
    assert_eq!(
        spaces(&time(AT, utc, with("en-IN", TimeFormat::Auto))),
        "2:30 PM"
    );
    assert_eq!(
        time(AT, utc, with("en-IN", TimeFormat::TwentyFourHour)),
        "14:30"
    );
    // Auto follows the locale, not the site's `en-US` clock.
    let site = with("en-IN", TimeFormat::Auto).with_auto_clock(Clock::TwentyFourHour);
    assert_eq!(spaces(&time(AT, utc, site)), "2:30 PM");
    // The texts with a time inside follow it too.
    assert_eq!(
        spaces(&date_time(AT, utc, with("de-DE", TimeFormat::TwelveHour))),
        "24.11.2026, 2:30 PM"
    );
}

#[test]
fn timestamp_format_setting_overrides_the_locale() {
    let utc = UtcOffset::UTC;
    let with = |tag: &str, timestamp_format| TimeSettings {
        timestamp_format,
        ..in_locale(tag)
    };
    // ISO 8601 in German: the preset's date, a twenty-four-hour time.
    let iso = with("de-DE", TimestampFormat::Iso8601);
    assert_eq!(short_date(AT, utc, iso), "2026-11-24");
    assert_eq!(date_time(AT, utc, iso), "2026-11-24 14:30");
    assert_eq!(styled(AT, utc, Style::ShortDate, iso), "2026-11-24");
    assert_eq!(
        styled(AT, utc, Style::ShortDateMediumTime, iso),
        "2026-11-24 14:30:07"
    );
    // The long styles keep the locale's words.
    assert_eq!(styled(AT, utc, Style::LongDate, iso), "24. November 2026");
    // Month first in French, on French's own clock.
    let month_first = with("fr-FR", TimestampFormat::MonthDayYear);
    assert_eq!(date_time(AT, utc, month_first), "11/24/2026 14:30");
    assert_eq!(compact_date_time(AT, utc, month_first), "11/24/2026 14:30");
    // Day first in Japanese.
    let day_first = with("ja-JP", TimestampFormat::DayMonthYear);
    assert_eq!(short_date(AT, utc, day_first), "24/11/2026");
}

// --- Numbers, lists, sorting -------------------------------------------------------------------

#[test]
fn number_grouping_fr_de_en_in() {
    let n = 1_234_567.891;
    assert_eq!(spaces(&format::number(n, &locale("fr"))), "1 234 567,891");
    assert_eq!(format::number(n, &locale("de")), "1.234.567,891");
    assert_eq!(format::number(n, &FormatLocale::EN_US), "1,234,567.891");
    assert_eq!(format::number(n, &locale("en-IN")), "12,34,567.891");
    assert_eq!(format::number(1234.56, &FormatLocale::EN_US), "1,234.56");
    assert_eq!(format::number(-3.0, &locale("de")), "-3");
    // Three decimals at most, as `Intl.NumberFormat` writes by default.
    assert_eq!(format::number(0.123_456, &FormatLocale::EN_US), "0.123");
}

#[test]
fn list_and_or_in_fr_es_ja() {
    let items = ["un", "deux", "trois"];
    assert_eq!(
        format::list(&items, ListKind::And, &locale("fr")),
        "un, deux et trois"
    );
    assert_eq!(
        format::list(&items, ListKind::Or, &locale("fr")),
        "un, deux ou trois"
    );
    assert_eq!(
        format::list(&items, ListKind::And, &locale("es")),
        "un, deux y trois"
    );
    assert_eq!(
        format::list(&items, ListKind::Or, &locale("es")),
        "un, deux o trois"
    );
    assert_eq!(
        format::list(&items, ListKind::And, &locale("ja")),
        "un、deux、trois"
    );
    assert_eq!(
        format::list(&items, ListKind::Or, &locale("ja")),
        "un、deux、またはtrois"
    );
    assert_eq!(
        format::list(&items, ListKind::And, &FormatLocale::EN_US),
        "un, deux, and trois"
    );
    assert_eq!(
        format::list(&["a", "b"], ListKind::Or, &FormatLocale::EN_US),
        "a or b"
    );
    assert_eq!(
        format::list(&["seul"], ListKind::And, &locale("fr")),
        "seul"
    );
    let none: [&str; 0] = [];
    assert_eq!(format::list(&none, ListKind::And, &locale("fr")), "");
}

#[test]
fn sorting_follows_the_locale() {
    let en = FormatLocale::EN_US;
    // Base strength: accents and case set aside, the texts break ties.
    assert_eq!(format::compare("été", "ete", &en), Ordering::Greater);
    assert_eq!(format::compare("Zebra", "apple", &en), Ordering::Greater);
    assert_eq!(format::compare("a", "a", &en), Ordering::Equal);
    // Swedish sorts `ö` after `z`, German with `o`.
    assert_eq!(
        format::compare("öl", "zebra", &locale("sv")),
        Ordering::Greater
    );
    assert_eq!(
        format::compare("öl", "zebra", &locale("de")),
        Ordering::Less
    );
}

#[test]
fn an_unknown_tag_formats_as_en_us() {
    assert_eq!(FormatLocale::parse("xx-YY"), None);
    assert_eq!(FormatLocale::from_tag("xx-YY"), FormatLocale::EN_US);
    assert_eq!(FormatLocale::from_tag("not a tag"), FormatLocale::EN_US);
    assert_eq!(FormatLocale::from_tag(""), FormatLocale::EN_US);

    // Through the store: an account whose regional format names no locale ICU knows.
    let app = signed_in(json!({"regional_format": "xx-YY"}));
    let settings = settings_pages::time_settings(&app);
    assert_eq!(settings.locale, FormatLocale::EN_US);
    assert_eq!(time(AT, UtcOffset::UTC, settings), "2:30 PM");
}

#[test]
fn the_account_regional_format_reaches_the_formatter() {
    let app = signed_in(json!({"regional_format": "de-DE"}));
    let settings = settings_pages::time_settings(&app);
    assert_eq!(settings.locale, locale("de-DE"));
    assert_eq!(date_time(AT, UtcOffset::UTC, settings), "24.11.2026, 14:30");
    // "Same as language" follows the interface language.
    let app = signed_in(json!({}));
    with_language("fr", || {
        let settings = settings_pages::time_settings(&app);
        assert_eq!(settings.locale, locale("fr"));
    });
    assert!(settings_pages::time_settings(&app).locale.is_en_us());
}

#[test]
fn regional_samples_follow_their_locale() {
    let app = signed_in(json!({}));
    let options = regional_options(&app);
    let sample = |value: RegionalFormat| {
        options
            .iter()
            .find(|option| option.value == value)
            .map(|option| spaces(&option.sample))
            .expect("listed")
    };
    assert_eq!(
        sample(RegionalFormat::SameAsLanguage),
        "11/24/2026, 2:30 PM · 1,234.56"
    );
    assert_eq!(
        sample(RegionalFormat::Tag("de-DE".to_owned())),
        "24.11.2026, 14:30 · 1.234,56"
    );
    assert_eq!(
        sample(RegionalFormat::Tag("fr-FR".to_owned())),
        "24/11/2026 14:30 · 1 234,56"
    );
    assert_eq!(
        sample(RegionalFormat::Tag("en-US".to_owned())),
        "11/24/2026, 2:30 PM · 1,234.56"
    );
}

#[test]
fn server_data_near_year_9999_never_panics() {
    let ends = [
        datetime!(9999-12-31 23:59:59 UTC),
        OffsetDateTime::new_utc(time::Date::MAX, time::Time::MIDNIGHT),
        OffsetDateTime::new_utc(time::Date::MIN, time::Time::MIDNIGHT),
        datetime!(0000-01-01 00:00:00 UTC),
    ];
    for tag in [
        "fr", "de-DE", "ja-JP", "ar-SA", "th-TH", "he-IL", "fa-IR", "hi-IN",
    ] {
        let settings = in_locale(tag);
        for at in ends {
            for offset in [offset!(+14), offset!(-12), UtcOffset::UTC] {
                for (_, text) in every_form(at, settings) {
                    assert!(!text.is_empty(), "{tag} writes something");
                }
                let _ = relative_date(at, at, offset, settings);
                let _ = time(at, offset, settings);
                let _ = day_label_in(at, offset, settings);
            }
        }
    }
    // The last instant shifted east is written in UTC, as in `en-US`.
    let end = datetime!(9999-12-31 23:30:00 UTC);
    assert_eq!(time(end, offset!(+2), in_locale("de-DE")), "23:30");
}

// --- A store ------------------------------------------------------------------------------------

fn ready_with(user_settings: Value) -> ReadyPayload {
    let mut frame: Value = serde_json::from_str(READY).expect("ready fixture");
    for (key, value) in user_settings.as_object().expect("an object") {
        frame["d"]["user_settings"][key] = value.clone();
    }
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// Logged in, then `READY` with these members of the account's settings changed.
fn signed_in(user_settings: Value) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(
        ready_with(user_settings),
    ))));
    app
}
