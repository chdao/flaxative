//! A detector that looks at nothing (spec §13, §14): it plays the scans
//! [`FakeGamesControl`] scripts and counts the calls. `--devserver`, the games runtime's
//! tests and the acceptance test use it in place of a back end.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{AddedExe, Candidate, GameDetector, GamesCapabilities, GamesError, SeenGame};

/// What the fakes of one control and the control share.
#[derive(Debug)]
struct FakeState {
    /// One-shot scans, played first.
    queued: VecDeque<Vec<SeenGame>>,
    /// What every scan returns once the queue is empty.
    games: Vec<SeenGame>,
    candidates: Vec<Candidate>,
    added: Vec<AddedExe>,
    capabilities: GamesCapabilities,
    fail_next: Option<GamesError>,
    panic_next: bool,
    scans: usize,
    candidate_calls: usize,
}

fn lock(state: &Mutex<FakeState>) -> MutexGuard<'_, FakeState> {
    // A scripted panic leaves nothing half-written worth refusing.
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A detector that plays its control's script.
#[derive(Debug)]
pub struct FakeGames {
    state: Arc<Mutex<FakeState>>,
}

/// The test's side of the [`FakeGames`] it made. Cheap to clone.
#[derive(Clone, Debug)]
pub struct FakeGamesControl {
    state: Arc<Mutex<FakeState>>,
}

impl Default for FakeGamesControl {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeGamesControl {
    /// A control whose detectors see no game, need polling, and have no candidates.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(FakeState {
                queued: VecDeque::new(),
                games: Vec::new(),
                candidates: Vec::new(),
                added: Vec::new(),
                capabilities: GamesCapabilities {
                    backend: "fake",
                    needs_polling: true,
                },
                fail_next: None,
                panic_next: false,
                scans: 0,
                candidate_calls: 0,
            })),
        }
    }

    /// A detector that shares this control.
    #[must_use]
    pub fn detector(&self) -> FakeGames {
        FakeGames {
            state: Arc::clone(&self.state),
        }
    }

    /// What every scan returns from now on (after the queued ones).
    pub fn set_games(&self, games: Vec<SeenGame>) {
        lock(&self.state).games = games;
    }

    /// One scan's result, played before the standing list, in the order queued.
    pub fn queue_scan(&self, games: Vec<SeenGame>) {
        lock(&self.state).queued.push_back(games);
    }

    /// The next scan fails with `error` (once).
    pub fn fail_next_scan(&self, error: GamesError) {
        lock(&self.state).fail_next = Some(error);
    }

    /// The next scan panics (once), for the runtime's containment test.
    pub fn panic_next_scan(&self) {
        lock(&self.state).panic_next = true;
    }

    /// What `candidates` returns.
    pub fn set_candidates(&self, candidates: Vec<Candidate>) {
        lock(&self.state).candidates = candidates;
    }

    /// What `capabilities` returns.
    pub fn set_capabilities(&self, capabilities: GamesCapabilities) {
        lock(&self.state).capabilities = capabilities;
    }

    /// How many scans the detectors were asked for (failed and panicked ones included).
    #[must_use]
    pub fn scans(&self) -> usize {
        lock(&self.state).scans
    }

    /// How many times the candidates were asked for.
    #[must_use]
    pub fn candidate_calls(&self) -> usize {
        lock(&self.state).candidate_calls
    }

    /// The added games last given to a detector.
    #[must_use]
    pub fn added(&self) -> Vec<AddedExe> {
        lock(&self.state).added.clone()
    }
}

impl GameDetector for FakeGames {
    fn scan(&mut self) -> Result<Vec<SeenGame>, GamesError> {
        let mut state = lock(&self.state);
        state.scans += 1;
        if std::mem::take(&mut state.panic_next) {
            drop(state);
            panic!("FakeGames: a scripted panic");
        }
        if let Some(error) = state.fail_next.take() {
            return Err(error);
        }
        Ok(match state.queued.pop_front() {
            Some(games) => games,
            None => state.games.clone(),
        })
    }

    fn candidates(&mut self) -> Result<Vec<Candidate>, GamesError> {
        let mut state = lock(&self.state);
        state.candidate_calls += 1;
        Ok(state.candidates.clone())
    }

    fn set_added(&mut self, added: &[AddedExe]) {
        lock(&self.state).added = added.to_vec();
    }

    fn capabilities(&self) -> GamesCapabilities {
        lock(&self.state).capabilities
    }
}
