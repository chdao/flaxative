//! Wire timestamps: RFC 3339 strings, as produced by JavaScript's `Date#toISOString()`.

use std::fmt;
use std::str::FromStr;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::OffsetDateTime;
use time::format_description::FormatItem;
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;

/// `Date#toISOString()` layout: UTC, exactly three fractional digits.
const WIRE_FORMAT: &[FormatItem<'static>] =
    format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z");

const NANOS_PER_MILLI: i128 = 1_000_000;

/// A point in time with millisecond precision, always in UTC.
///
/// Parses any RFC 3339 string (any offset, any fractional precision) and normalises it to UTC
/// milliseconds, which is all the server ever emits; it formats and serializes as
/// `YYYY-MM-DDTHH:MM:SS.mmmZ`.
///
/// The output is therefore not always the input: an offset, a lowercase `t`/`z`, a space
/// instead of `T`, or a fraction that is not exactly three digits all come back in the
/// canonical form, and a `:60` leap second comes back as `:59.999`. Only strings already in
/// `Date#toISOString()` form round-trip byte for byte. A string whose instant is outside
/// years 0000–9999 in UTC is a parse error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(OffsetDateTime);

impl Timestamp {
    /// 1970-01-01T00:00:00.000Z.
    pub const UNIX_EPOCH: Self = Self(OffsetDateTime::UNIX_EPOCH);

    /// Builds a timestamp from milliseconds since the Unix epoch; `None` if the instant is
    /// outside years 0000–9999, the range RFC 3339 can spell.
    #[must_use]
    pub fn from_unix_millis(millis: i64) -> Option<Self> {
        Self::from_unix_nanos(i128::from(millis) * NANOS_PER_MILLI)
    }

    /// `nanos` must be a whole number of milliseconds.
    fn from_unix_nanos(nanos: i128) -> Option<Self> {
        OffsetDateTime::from_unix_timestamp_nanos(nanos)
            .ok()
            .filter(|utc| (0..=9999).contains(&utc.year()))
            .map(Self)
    }

    /// Milliseconds since the Unix epoch.
    #[must_use]
    pub fn unix_millis(&self) -> i64 {
        // Years 0000–9999 are within ±3.2e14 ms: always fits in an i64.
        i64::try_from(self.0.unix_timestamp_nanos().div_euclid(NANOS_PER_MILLI)).unwrap_or(0)
    }

    /// The same instant as a `time` value (UTC, sub-millisecond part zero).
    #[must_use]
    pub const fn as_offset_date_time(&self) -> OffsetDateTime {
        self.0
    }

    /// Converts a `time` value, moving it to UTC and truncating to milliseconds.
    ///
    /// `None` if the instant falls outside years 0000–9999 once moved to UTC: a value whose
    /// local date-time is in range can still be up to a day outside it in UTC
    /// (`9999-12-31T23:59:59-23:59`).
    #[must_use]
    pub fn from_offset_date_time(value: OffsetDateTime) -> Option<Self> {
        let nanos = value.unix_timestamp_nanos();
        // The first representable instant is a whole millisecond, so truncating towards the
        // past cannot take an in-range instant out of range.
        let truncated = nanos - nanos.rem_euclid(NANOS_PER_MILLI);
        Self::from_unix_nanos(truncated)
    }
}

/// An instant outside the range a [`Timestamp`] can hold (years 0000–9999 in UTC).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("timestamp out of range: the instant is outside years 0000-9999 in UTC")]
pub struct TimestampRangeError;

impl TryFrom<OffsetDateTime> for Timestamp {
    type Error = TimestampRangeError;

    fn try_from(value: OffsetDateTime) -> Result<Self, Self::Error> {
        Self::from_offset_date_time(value).ok_or(TimestampRangeError)
    }
}

impl From<Timestamp> for OffsetDateTime {
    fn from(value: Timestamp) -> Self {
        value.0
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = self.0.format(WIRE_FORMAT).map_err(|_| fmt::Error)?;
        f.write_str(&text)
    }
}

/// A string that is not an RFC 3339 timestamp, or one whose instant is outside years
/// 0000–9999 in UTC.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid timestamp {input:?}: expected RFC 3339 within years 0000-9999 UTC")]
pub struct ParseTimestampError {
    input: String,
}

impl FromStr for Timestamp {
    type Err = ParseTimestampError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        OffsetDateTime::parse(s, &Rfc3339)
            .ok()
            .and_then(Self::from_offset_date_time)
            .ok_or_else(|| ParseTimestampError {
                input: s.to_owned(),
            })
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TimestampVisitor;

        impl Visitor<'_> for TimestampVisitor {
            type Value = Timestamp;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an RFC 3339 timestamp string")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Timestamp, E> {
                v.parse()
                    .map_err(|_| E::invalid_value(de::Unexpected::Str(v), &self))
            }
        }

        deserializer.deserialize_str(TimestampVisitor)
    }
}
