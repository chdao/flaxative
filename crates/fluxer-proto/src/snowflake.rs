//! Snowflake ids: 64-bit integers that travel as decimal strings.

use std::fmt;
use std::str::FromStr;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::timestamp::Timestamp;

/// Milliseconds between the Unix epoch and the Fluxer epoch (2015-01-01T00:00:00Z).
pub const FLUXER_EPOCH: u64 = 1_420_070_400_000;

/// Number of low bits (worker + sequence) below the millisecond counter.
const TIMESTAMP_SHIFT: u32 = 22;

/// A Fluxer id.
///
/// On the wire it is a decimal string (JavaScript cannot hold 64-bit integers); a bare JSON
/// integer is accepted on input for tolerance. It always serializes as a string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Snowflake(pub u64);

impl Snowflake {
    /// Creation time in milliseconds since the Unix epoch.
    #[must_use]
    pub const fn timestamp_millis(&self) -> u64 {
        // The shifted value has at most 42 bits, so adding the epoch cannot overflow.
        (self.0 >> TIMESTAMP_SHIFT) + FLUXER_EPOCH
    }

    /// Creation time encoded in the id.
    #[must_use]
    pub fn timestamp(&self) -> Timestamp {
        // At most 2^42 ms after 2015 (year 2154): always in range for both conversions; the
        // fallbacks only exist so this can never panic.
        i64::try_from(self.timestamp_millis())
            .ok()
            .and_then(Timestamp::from_unix_millis)
            .unwrap_or(Timestamp::UNIX_EPOCH)
    }
}

impl From<u64> for Snowflake {
    fn from(value: u64) -> Self {
        Self(value)
    }
}

impl From<Snowflake> for u64 {
    fn from(value: Snowflake) -> Self {
        value.0
    }
}

impl fmt::Display for Snowflake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// A string that is not an unsigned 64-bit decimal integer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid snowflake {input:?}: expected an unsigned 64-bit decimal integer")]
pub struct ParseSnowflakeError {
    input: String,
}

impl FromStr for Snowflake {
    type Err = ParseSnowflakeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_decimal_u64(s)
            .map(Self)
            .ok_or_else(|| ParseSnowflakeError {
                input: s.to_owned(),
            })
    }
}

/// Strict decimal parse: digits only (no sign, no whitespace), must fit in `u64`.
pub(crate) fn parse_decimal_u64(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

impl Serialize for Snowflake {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Snowflake {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_any(DecimalU64Visitor("a snowflake as a decimal string"))
            .map(Self)
    }
}

/// Reads a `u64` from a decimal string, tolerating a bare non-negative JSON integer.
pub(crate) struct DecimalU64Visitor(pub(crate) &'static str);

impl Visitor<'_> for DecimalU64Visitor {
    type Value = u64;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<u64, E> {
        parse_decimal_u64(v).ok_or_else(|| E::invalid_value(de::Unexpected::Str(v), &self))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<u64, E> {
        Ok(v)
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<u64, E> {
        u64::try_from(v).map_err(|_| E::invalid_value(de::Unexpected::Signed(v), &self))
    }
}
