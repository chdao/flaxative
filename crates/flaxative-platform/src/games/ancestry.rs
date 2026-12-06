//! The parent-chain rule (spec §6.1): on Windows, when Steam's registry values are absent, a
//! game is a process whose ancestors reach `steam.exe`. Over a table of
//! `(pid, parent pid, executable file name)` from the process snapshot (no process handle).
//! The walk is bounded: cycles, self-parents and missing parents end it.

use std::collections::{HashMap, HashSet};

/// At most this many parents are followed.
pub const MAX_DEPTH: usize = 64;

/// Whether an ancestor of `pid` (not `pid` itself) has the executable name `name`, compared
/// without ASCII case. A pid not in the table descends from nothing.
#[must_use]
pub fn descends_from(table: &[(u32, u32, String)], pid: u32, name: &str) -> bool {
    let parents: HashMap<u32, (u32, &str)> = table
        .iter()
        .map(|(pid, ppid, exe)| (*pid, (*ppid, exe.as_str())))
        .collect();
    let Some(&(mut current, _)) = parents.get(&pid) else {
        return false;
    };
    let mut seen = HashSet::from([pid]);
    for _ in 0..MAX_DEPTH {
        if !seen.insert(current) {
            return false;
        }
        let Some(&(parent, exe)) = parents.get(&current) else {
            return false;
        };
        if exe.eq_ignore_ascii_case(name) {
            return true;
        }
        current = parent;
    }
    false
}
