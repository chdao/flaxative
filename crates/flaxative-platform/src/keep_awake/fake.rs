//! A [`KeepAwake`] that keeps nothing awake and counts what it is asked: for tests of the
//! runtime.

use std::sync::{Arc, Mutex, PoisonError};

use super::{Inhibition, KeepAwake, KeepAwakeError, Method};

#[derive(Debug, Default)]
struct Counts {
    attempts: usize,
    acquired: usize,
    released: usize,
    most_held: usize,
    refuse: bool,
}

/// Counts the inhibitions acquired and released. Clones share the counts.
#[derive(Clone, Debug, Default)]
pub struct FakeKeepAwake {
    counts: Arc<Mutex<Counts>>,
}

impl FakeKeepAwake {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn with<T>(&self, f: impl FnOnce(&mut Counts) -> T) -> T {
        f(&mut self.counts.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// How many times an inhibition was asked for, refused ones included.
    #[must_use]
    pub fn attempts(&self) -> usize {
        self.with(|counts| counts.attempts)
    }

    /// How many inhibitions were acquired.
    #[must_use]
    pub fn acquired(&self) -> usize {
        self.with(|counts| counts.acquired)
    }

    /// How many inhibitions were released (dropped).
    #[must_use]
    pub fn released(&self) -> usize {
        self.with(|counts| counts.released)
    }

    /// How many inhibitions are held now.
    #[must_use]
    pub fn held(&self) -> usize {
        self.with(|counts| counts.acquired - counts.released)
    }

    /// The most inhibitions ever held at once.
    #[must_use]
    pub fn most_held(&self) -> usize {
        self.with(|counts| counts.most_held)
    }

    /// From now on, [`KeepAwake::acquire`] fails (or succeeds again) as an OS that refuses.
    pub fn refuse(&self, refuse: bool) {
        self.with(|counts| counts.refuse = refuse);
    }
}

impl KeepAwake for FakeKeepAwake {
    fn acquire(&self) -> Result<Box<dyn Inhibition>, KeepAwakeError> {
        self.with(|counts| {
            counts.attempts += 1;
            if counts.refuse {
                return Err(KeepAwakeError::Refused("the fake refuses".to_owned()));
            }
            counts.acquired += 1;
            counts.most_held = counts.most_held.max(counts.acquired - counts.released);
            Ok(())
        })?;
        Ok(Box::new(FakeInhibition {
            owner: self.clone(),
        }))
    }
}

struct FakeInhibition {
    owner: FakeKeepAwake,
}

impl Inhibition for FakeInhibition {
    fn method(&self) -> Method {
        Method::Fake
    }
}

impl Drop for FakeInhibition {
    fn drop(&mut self) {
        self.owner.with(|counts| counts.released += 1);
    }
}
