//! When a process started, from `/proc` without a handle (spec §6.0): the boot time
//! (`btime` of `/proc/stat`) plus the start time in clock ticks (field 22 of
//! `/proc/<pid>/stat`). So on Linux the time played survives a restart of the client.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Clock ticks per second of `stat`'s start time (`USER_HZ`, 100 on every architecture Linux
/// user space sees).
pub const USER_HZ: u64 = 100;

/// The boot time, in seconds since the epoch, from the text of `/proc/stat`.
#[must_use]
pub fn boot_time(proc_stat: &str) -> Option<u64> {
    proc_stat.lines().find_map(|line| {
        let rest = line.strip_prefix("btime")?;
        rest.starts_with(char::is_whitespace)
            .then(|| rest.trim().parse().ok())
            .flatten()
    })
}

/// The start time in clock ticks since boot, from a `/proc/<pid>/stat` line. The command
/// name in parentheses may hold anything, so fields are counted after the last `)`.
#[must_use]
pub fn start_ticks(stat: &str) -> Option<u64> {
    let after = stat.get(stat.rfind(')')? + 1..)?;
    // Field 22 overall; after the name, field 3 (the state) is the first.
    after.split_whitespace().nth(19)?.parse().ok()
}

/// The moment a process started: `boot_time` seconds plus `ticks` clock ticks. `None` when
/// it does not fit.
#[must_use]
pub fn started(boot_time: u64, ticks: u64) -> Option<SystemTime> {
    let ms = boot_time
        .checked_mul(1000)?
        .checked_add((ticks / USER_HZ).checked_mul(1000)?)?
        .checked_add(ticks % USER_HZ * (1000 / USER_HZ))?;
    UNIX_EPOCH.checked_add(Duration::from_millis(ms))
}
