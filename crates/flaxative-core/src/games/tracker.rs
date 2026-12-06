//! The tracker (Game activity spec §6.0): from the detector's scans to the games the store
//! counts as running.
//!
//! A game is **in** on the first scan that sees it and **out** on the first scan that misses
//! it (`SCANS_IN` and `MISSES_OUT` are 1, issue #1549): the runtime scans every 5 s while no
//! game runs and every 10 s while one does, so a start shows within 5 s and a stop within
//! 10 s. A launcher that relaunches the game between two scans is a stop and a new start (its
//! start time moves); that is the accepted price of the speed. A game's start is fixed when
//! it goes in: the process start the detector gave, else the time of the first scan that saw
//! it; it does not move afterwards, so the frame does not change while the game runs (spec
//! §5.2). Its processes follow the last scan (quick share looks for their window and sound,
//! spec §10). The counts stay constants, so the rule can be made stricter again in one place.
//!
//! Nothing here reads a clock (the scans carry their time) and nothing names a game in its
//! `Debug`.

use super::Running;
use super::ports::SeenGame;

/// How many consecutive scans must see a game before it counts as running.
pub const SCANS_IN: u8 = 1;
/// How many consecutive scans must miss a running game before it ends.
pub const MISSES_OUT: u8 = 1;

/// The games seen by the recent scans, in the order first seen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tracker {
    entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    /// As the last scan that saw it gave it.
    game: SeenGame,
    /// The time of the first scan of this sighting.
    first_seen_ms: u64,
    /// Consecutive scans that saw it, up to [`SCANS_IN`].
    seen: u8,
    /// Consecutive scans that missed it since it was last seen.
    misses: u8,
    /// Since when it counts as running, once it is in.
    since_ms: Option<u64>,
}

impl Tracker {
    /// Takes one scan, made at `at_ms` (Unix milliseconds). Two entries of `games` with the
    /// same key are one game (the first wins).
    pub fn scan(&mut self, at_ms: u64, games: &[SeenGame]) {
        let mut present = vec![false; self.entries.len()];
        for game in games {
            match self
                .entries
                .iter()
                .position(|entry| entry.game.key == game.key)
            {
                Some(index) if present[index] => {}
                Some(index) => {
                    present[index] = true;
                    let entry = &mut self.entries[index];
                    entry.game = game.clone();
                    entry.misses = 0;
                    entry.seen = entry.seen.saturating_add(1).min(SCANS_IN);
                }
                None => {
                    present.push(true);
                    self.entries.push(Entry {
                        game: game.clone(),
                        first_seen_ms: at_ms,
                        seen: 1,
                        misses: 0,
                        since_ms: None,
                    });
                }
            }
        }
        let mut index = 0;
        self.entries.retain_mut(|entry| {
            let seen_now = present[index];
            index += 1;
            if !seen_now {
                if entry.since_ms.is_none() {
                    // Not in yet: the count starts over.
                    return false;
                }
                entry.misses = entry.misses.saturating_add(1);
                return entry.misses < MISSES_OUT;
            }
            if entry.since_ms.is_none() && entry.seen >= SCANS_IN {
                entry.since_ms = Some(entry.game.started_ms.unwrap_or(entry.first_seen_ms));
            }
            true
        });
    }

    /// The games that count as running, in the order first seen.
    #[must_use]
    pub fn running(&self) -> Vec<Running> {
        self.entries
            .iter()
            .filter_map(|entry| {
                entry.since_ms.map(|since_ms| Running {
                    game: entry.game.clone(),
                    since_ms,
                })
            })
            .collect()
    }

    /// Forgets everything (detection turned off).
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
