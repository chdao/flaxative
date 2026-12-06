//! A badge that records what it was asked, for tests of the runtime.

use std::sync::{Arc, Mutex, PoisonError};

use super::{Badge, BadgeState};

#[derive(Debug, Default)]
struct Recorded {
    states: Vec<BadgeState>,
    reapplied: usize,
}

/// Records every [`Badge::set`] and counts [`Badge::reapply`]. Clones share the record, so a
/// test keeps one and hands the other to the code under test.
#[derive(Clone, Debug, Default)]
pub struct FakeBadge {
    recorded: Arc<Mutex<Recorded>>,
}

impl FakeBadge {
    /// Every state set, in order.
    #[must_use]
    pub fn states(&self) -> Vec<BadgeState> {
        self.lock(|recorded| recorded.states.clone())
    }

    /// The last state set; [`BadgeState::None`] before the first.
    #[must_use]
    pub fn current(&self) -> BadgeState {
        self.lock(|recorded| recorded.states.last().copied().unwrap_or_default())
    }

    /// How many times [`Badge::reapply`] was called.
    #[must_use]
    pub fn reapplied(&self) -> usize {
        self.lock(|recorded| recorded.reapplied)
    }

    fn lock<T>(&self, f: impl FnOnce(&mut Recorded) -> T) -> T {
        let mut recorded = self.recorded.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut recorded)
    }
}

impl Badge for FakeBadge {
    fn set(&self, state: BadgeState) {
        self.lock(|recorded| recorded.states.push(state));
    }

    fn reapply(&self) {
        self.lock(|recorded| recorded.reapplied += 1);
    }
}
