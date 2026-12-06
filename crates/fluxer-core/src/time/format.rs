//! The one time and date formatter (Settings spec §7.4).
//!
//! Every function takes the instant, the zone offset to show it in and the
//! [`TimeSettings`], and writes what the original's `DateFormatting.ts`
//! (`fluxer_app/src/features/user/utils/DateFormatting.ts`) and `@fluxer/date_utils`
//! (`DateFormatting.ts`, `DateFormatPresets.ts`, `DateTimestampStyle.ts`) write in `en-US`:
//! the client has no other locale, so "Auto" is `en-US`'s form (spec §15 D5).
//!
//! - `time_format`: Auto is twelve-hour, except with ISO 8601 dates (`resolveHour12`);
//!   twelve-hour writes `2:30 PM`, twenty-four-hour `14:30` (`en-US`'s `HH:mm`).
//! - `timestamp_format`: Auto keeps each text's own `en-US` form; ISO 8601, day first and
//!   month first replace the numeric date and the date-and-time texts with the presets
//!   (`2026-11-24`, `24/11/2026`, `11/24/2026`, then a space and the time; ISO 8601 writes
//!   the hour with two digits, `02:30 PM`).
//!
//! [`TimeSettings::auto_clock`] is what Auto means at a site. It is twelve-hour, the
//! original's; the sites of this client that wrote twenty-four-hour times before this
//! formatter existed (the message rows, the new-messages bar, embed footers) pass
//! [`Clock::TwentyFourHour`] to keep their text (Settings plan Task 10's PR reports it).
//!
//! An instant that cannot be shown in the offset (server data near year 9999) is written in
//! UTC: server data never panics the client.

use fluxer_proto::{TimeFormat, TimestampFormat, UserSettings};
use time::{Month, OffsetDateTime, UtcOffset, Weekday};

/// A twelve- or twenty-four-hour clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Clock {
    /// `2:30 PM`.
    #[default]
    TwelveHour,
    /// `14:30`.
    TwentyFourHour,
}

/// What the formatter follows: the account's two members, and what Auto means at the site.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TimeSettings {
    /// The account's `time_format`.
    pub time_format: TimeFormat,
    /// The account's `timestamp_format`.
    pub timestamp_format: TimestampFormat,
    /// The clock of [`TimeFormat::Auto`] at this site (see the module docs).
    pub auto_clock: Clock,
}

impl TimeSettings {
    /// The account's choices; the defaults (Auto, Auto) without settings.
    #[must_use]
    pub fn of(settings: Option<&UserSettings>) -> Self {
        settings.map_or_else(Self::default, |settings| Self {
            time_format: settings.time_format(),
            timestamp_format: settings.timestamp_format(),
            auto_clock: Clock::default(),
        })
    }

    /// The same choices, with Auto meaning `clock` at this site.
    #[must_use]
    pub const fn with_auto_clock(self, clock: Clock) -> Self {
        Self {
            auto_clock: clock,
            ..self
        }
    }

    /// Whether times are written on a twelve-hour clock (`resolveHour12`, `en-US`).
    #[must_use]
    pub fn hour12(self) -> bool {
        match self.time_format {
            TimeFormat::TwelveHour => true,
            TimeFormat::TwentyFourHour => false,
            TimeFormat::Auto => {
                self.timestamp_format != TimestampFormat::Iso8601
                    && self.auto_clock == Clock::TwelveHour
            }
        }
    }

    /// The date preset, `None` for Auto (`toDateFormatPreset`).
    fn preset(self) -> Option<TimestampFormat> {
        (self.timestamp_format != TimestampFormat::Auto).then_some(self.timestamp_format)
    }
}

/// The styles of a `<t:…>` timestamp in a message (`DateTimestampStyle.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Style {
    /// `t`: `6:15 PM`.
    ShortTime,
    /// `T`: `6:15:07 PM`.
    LongTime,
    /// `d`: `11/14/2026`.
    ShortDate,
    /// `D`: `November 14, 2026`.
    LongDate,
    /// `f`: `November 14, 2026 at 6:15 PM`.
    ShortDateTime,
    /// `F`: `Saturday, November 14, 2026 at 6:15 PM`.
    LongDateTime,
    /// `s`: `11/14/2026, 6:15 PM`.
    ShortDateShortTime,
    /// `S`: `11/14/2026, 6:15:07 PM`.
    ShortDateMediumTime,
}

/// `at` in `offset`; in UTC when it cannot be shown there.
#[must_use]
pub fn local(at: OffsetDateTime, offset: UtcOffset) -> OffsetDateTime {
    at.checked_to_offset(offset).unwrap_or(at)
}

/// `getFormattedTime`: `2:30 PM`, `14:30`, or the preset's time (`02:30 PM` under ISO 8601).
#[must_use]
pub fn time(at: OffsetDateTime, offset: UtcOffset, settings: TimeSettings) -> String {
    clock(local(at, offset), settings, false)
}

/// `getFormattedShortDate`: `Nov 24, 2026`, or the preset's date.
#[must_use]
pub fn short_date(at: OffsetDateTime, offset: UtcOffset, settings: TimeSettings) -> String {
    let at = local(at, offset);
    match settings.preset() {
        Some(preset) => preset_date(at, preset),
        None => format!("{} {}, {}", month_short(at.month()), at.day(), at.year()),
    }
}

/// `getFormattedDateTime`: `11/24/2026, 2:30 PM`, or the preset's date and time.
#[must_use]
pub fn date_time(at: OffsetDateTime, offset: UtcOffset, settings: TimeSettings) -> String {
    let at = local(at, offset);
    match settings.preset() {
        Some(preset) => preset_date_time(at, preset, settings, false),
        None => format!("{}, {}", numeric_date(at), clock(at, settings, false)),
    }
}

/// `getFormattedCompactDateTime`: `11/24/26, 2:30 PM`, or the preset's date and time.
#[must_use]
pub fn compact_date_time(at: OffsetDateTime, offset: UtcOffset, settings: TimeSettings) -> String {
    let at = local(at, offset);
    match settings.preset() {
        Some(preset) => preset_date_time(at, preset, settings, false),
        None => format!(
            "{}/{}/{:02}, {}",
            u8::from(at.month()),
            at.day(),
            at.year().rem_euclid(100),
            clock(at, settings, false)
        ),
    }
}

/// `getRelativeDateString`: `Today at 2:30 PM`, `Yesterday at 2:30 PM` (days counted in
/// `offset`), else [`date_time`].
#[must_use]
pub fn relative_date(
    at: OffsetDateTime,
    now: OffsetDateTime,
    offset: UtcOffset,
    settings: TimeSettings,
) -> String {
    let (at_local, today) = (local(at, offset).date(), local(now, offset).date());
    if at_local == today {
        format!("Today at {}", time(at, offset, settings))
    } else if today.previous_day() == Some(at_local) {
        format!("Yesterday at {}", time(at, offset, settings))
    } else {
        date_time(at, offset, settings)
    }
}

/// A `<t:…>` timestamp in `style` (`formatTimestampWithStyle`): the presets replace the
/// numeric styles; the long ones keep their words.
#[must_use]
pub fn styled(
    at: OffsetDateTime,
    offset: UtcOffset,
    style: Style,
    settings: TimeSettings,
) -> String {
    let at = local(at, offset);
    if let Some(preset) = settings.preset() {
        match style {
            Style::ShortTime => return clock(at, settings, false),
            Style::LongTime => return clock(at, settings, true),
            Style::ShortDate => return preset_date(at, preset),
            Style::ShortDateShortTime => return preset_date_time(at, preset, settings, false),
            Style::ShortDateMediumTime => return preset_date_time(at, preset, settings, true),
            Style::LongDate | Style::ShortDateTime | Style::LongDateTime => {}
        }
    }
    let long_date = format!("{} {}, {}", month_long(at.month()), at.day(), at.year());
    match style {
        Style::ShortTime => clock(at, settings, false),
        Style::LongTime => clock(at, settings, true),
        Style::ShortDate => numeric_date(at),
        Style::LongDate => long_date,
        Style::ShortDateTime => format!("{long_date} at {}", clock(at, settings, false)),
        Style::LongDateTime => format!(
            "{}, {long_date} at {}",
            weekday_long(at.weekday()),
            clock(at, settings, false)
        ),
        Style::ShortDateShortTime => {
            format!("{}, {}", numeric_date(at), clock(at, settings, false))
        }
        Style::ShortDateMediumTime => {
            format!("{}, {}", numeric_date(at), clock(at, settings, true))
        }
    }
}

/// The day separator's date, `14 November 2026`: this client's own form, which follows no
/// setting (the original's divider writes `getFormattedFullDate`, `Saturday, November 14,
/// 2026`, which follows none either; Settings plan Task 10's PR reports the difference).
#[must_use]
pub fn day_label(at: OffsetDateTime, offset: UtcOffset) -> String {
    let at = local(at, offset);
    format!("{} {} {}", at.day(), month_long(at.month()), at.year())
}

/// `M/D/YYYY`.
fn numeric_date(at: OffsetDateTime) -> String {
    format!("{}/{}/{}", u8::from(at.month()), at.day(), at.year())
}

/// `formatPresetDate`.
fn preset_date(at: OffsetDateTime, preset: TimestampFormat) -> String {
    let (year, month, day) = (at.year(), u8::from(at.month()), at.day());
    match preset {
        TimestampFormat::Iso8601 => format!("{year}-{month:02}-{day:02}"),
        TimestampFormat::DayMonthYear => format!("{day:02}/{month:02}/{year}"),
        TimestampFormat::MonthDayYear | TimestampFormat::Auto => {
            format!("{month:02}/{day:02}/{year}")
        }
    }
}

/// `formatPresetDateTime`: the preset's date, a space, the time.
fn preset_date_time(
    at: OffsetDateTime,
    preset: TimestampFormat,
    settings: TimeSettings,
    seconds: bool,
) -> String {
    format!(
        "{} {}",
        preset_date(at, preset),
        clock(at, settings, seconds)
    )
}

/// The time of day as `Intl` writes it in `en-US`: `h:mm[:ss] AM` on a twelve-hour clock
/// (`hh` under ISO 8601, which asks for a two-digit hour), `HH:mm[:ss]` on a twenty-four-hour
/// one.
fn clock(at: OffsetDateTime, settings: TimeSettings, seconds: bool) -> String {
    let (hour, minute, second) = (at.hour(), at.minute(), at.second());
    let rest = if seconds {
        format!("{minute:02}:{second:02}")
    } else {
        format!("{minute:02}")
    };
    if !settings.hour12() {
        return format!("{hour:02}:{rest}");
    }
    let meridiem = if hour < 12 { "AM" } else { "PM" };
    let hour12 = match hour % 12 {
        0 => 12,
        hour => hour,
    };
    if settings.timestamp_format == TimestampFormat::Iso8601 {
        format!("{hour12:02}:{rest} {meridiem}")
    } else {
        format!("{hour12}:{rest} {meridiem}")
    }
}

const fn month_short(month: Month) -> &'static str {
    match month {
        Month::January => "Jan",
        Month::February => "Feb",
        Month::March => "Mar",
        Month::April => "Apr",
        Month::May => "May",
        Month::June => "Jun",
        Month::July => "Jul",
        Month::August => "Aug",
        Month::September => "Sep",
        Month::October => "Oct",
        Month::November => "Nov",
        Month::December => "Dec",
    }
}

const fn month_long(month: Month) -> &'static str {
    match month {
        Month::January => "January",
        Month::February => "February",
        Month::March => "March",
        Month::April => "April",
        Month::May => "May",
        Month::June => "June",
        Month::July => "July",
        Month::August => "August",
        Month::September => "September",
        Month::October => "October",
        Month::November => "November",
        Month::December => "December",
    }
}

const fn weekday_long(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Monday => "Monday",
        Weekday::Tuesday => "Tuesday",
        Weekday::Wednesday => "Wednesday",
        Weekday::Thursday => "Thursday",
        Weekday::Friday => "Friday",
        Weekday::Saturday => "Saturday",
        Weekday::Sunday => "Sunday",
    }
}

#[cfg(test)]
mod tests {
    use time::macros::{datetime, offset};

    use super::*;

    #[test]
    fn a_shifted_instant_out_of_range_is_written_in_utc() {
        let end = datetime!(9999-12-31 23:30:00 UTC);
        let east = offset!(+2);
        let auto = TimeSettings::default();
        assert_eq!(time(end, east, auto), "11:30 PM");
        assert_eq!(day_label(end, east), "31 December 9999");
        assert_eq!(short_date(end, east, auto), "Dec 31, 9999");
    }

    #[test]
    fn settings_of_no_account_are_the_defaults() {
        assert_eq!(TimeSettings::of(None), TimeSettings::default());
        assert!(TimeSettings::of(None).hour12());
    }

    #[test]
    fn days_are_counted_in_the_offset() {
        // 01:00 UTC is still the evening before, west of UTC.
        let at = datetime!(2026-11-15 01:00:00 UTC);
        let now = datetime!(2026-11-15 03:00:00 UTC);
        let west = offset!(-5);
        let auto = TimeSettings::default();
        assert_eq!(relative_date(at, now, west, auto), "Today at 8:00 PM");
        let next_morning = datetime!(2026-11-15 14:00:00 UTC);
        assert_eq!(
            relative_date(at, next_morning, west, auto),
            "Yesterday at 8:00 PM"
        );
    }
}
