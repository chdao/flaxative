//! A capture-program detector that looks at nothing: it answers what
//! [`FakeCaptureAppsControl`] scripts and counts the looks. `--devserver` and the tests use it
//! in place of a back end.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::CaptureAppDetector;
use crate::games::GamesError;

#[derive(Debug, Default)]
struct FakeState {
    /// One-shot answers, played first.
    queued: VecDeque<bool>,
    /// What every look answers once the queue is empty.
    running: bool,
    fail_next: Option<GamesError>,
    panic_next: bool,
    /// Looks asked for (failed and panicked ones included).
    detections: usize,
    /// Detectors made from the control.
    made: usize,
}

fn lock(state: &Mutex<FakeState>) -> MutexGuard<'_, FakeState> {
    // A scripted panic leaves nothing half-written worth refusing.
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A detector that plays its control's script.
#[derive(Debug)]
pub struct FakeCaptureApps {
    state: Arc<Mutex<FakeState>>,
}

/// The test's side of the [`FakeCaptureApps`] it made. Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct FakeCaptureAppsControl {
    state: Arc<Mutex<FakeState>>,
}

impl FakeCaptureAppsControl {
    /// A control whose detectors see no capture program.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A detector that shares this control (counted in [`made`](Self::made)).
    #[must_use]
    pub fn detector(&self) -> FakeCaptureApps {
        lock(&self.state).made += 1;
        FakeCaptureApps {
            state: Arc::clone(&self.state),
        }
    }

    /// What every look answers from now on (after the queued ones).
    pub fn set_running(&self, running: bool) {
        lock(&self.state).running = running;
    }

    /// One look's answer, played before the standing one, in the order queued.
    pub fn queue(&self, running: bool) {
        lock(&self.state).queued.push_back(running);
    }

    /// The next look fails with `error` (once).
    pub fn fail_next(&self, error: GamesError) {
        lock(&self.state).fail_next = Some(error);
    }

    /// The next look panics (once).
    pub fn panic_next(&self) {
        lock(&self.state).panic_next = true;
    }

    /// How many looks the detectors were asked for.
    #[must_use]
    pub fn detections(&self) -> usize {
        lock(&self.state).detections
    }

    /// How many detectors were made.
    #[must_use]
    pub fn made(&self) -> usize {
        lock(&self.state).made
    }
}

impl CaptureAppDetector for FakeCaptureApps {
    fn detect(&mut self) -> Result<bool, GamesError> {
        let mut state = lock(&self.state);
        state.detections += 1;
        if std::mem::take(&mut state.panic_next) {
            drop(state);
            panic!("FakeCaptureApps: a scripted panic");
        }
        if let Some(error) = state.fail_next.take() {
            return Err(error);
        }
        Ok(match state.queued.pop_front() {
            Some(running) => running,
            None => state.running,
        })
    }

    fn backend(&self) -> &'static str {
        "fake"
    }
}
