//! Times and dates as the user reads them (Settings spec §7.4): one formatter for every
//! site, [`format`], following the account's `time_format` and `timestamp_format`.
//!
//! The store has no clock: every function takes the instant, the zone offset and the
//! settings (and, where a text says "Today", the current instant) as arguments.

use flaxative_i18n::{msg, t, tf};

pub mod format;

pub use format::{Clock, Style, TimeSettings};

/// "in 40 seconds": a wait rounded up to the second; under 5 s "in a few seconds", up to
/// 90 s in seconds, up to 90 minutes in minutes rounded up, beyond in hours rounded up (the
/// server's windows are minutes; an hour-long wait reads better as "in 2 hours" than as
/// "in 120 minutes"). Never "1 minute" or "1 hour": the smallest of each is 2.
#[must_use]
pub fn try_again_in(wait: std::time::Duration) -> String {
    let seconds = wait
        .as_secs()
        .saturating_add(u64::from(wait.subsec_nanos() > 0));
    if seconds < 5 {
        t(msg!("in a few seconds")).to_owned()
    } else if seconds <= 90 {
        tf!(
            "{seconds, plural, one {in # second} other {in # seconds}}",
            seconds = seconds
        )
    } else if seconds.div_ceil(60) <= 90 {
        tf!(
            "{minutes, plural, one {in # minute} other {in # minutes}}",
            minutes = seconds.div_ceil(60)
        )
    } else {
        tf!(
            "{hours, plural, one {in # hour} other {in # hours}}",
            hours = seconds.div_ceil(3_600)
        )
    }
}

/// A 429 that named its wait, as every surface says it: "You're doing that too often. Try
/// again in 5 minutes." ([`try_again_in`]).
#[must_use]
pub fn too_often_text(wait: std::time::Duration) -> String {
    tf!(
        "You're doing that too often. Try again {when}.",
        when = try_again_in(wait)
    )
}
