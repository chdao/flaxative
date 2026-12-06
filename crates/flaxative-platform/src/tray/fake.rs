//! A [`Tray`] for tests: it records what it was asked and emits the events a test gives it.
//! Clones share their state, so a test keeps one and hands the other to the runtime.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flaxative_core::shell::TrayModel;

use super::{Tray, TrayError, TrayEvent, TraySink};

/// The fake tray.
#[derive(Clone)]
pub struct FakeTray {
    state: Arc<Mutex<State>>,
    sink: TraySink,
}

#[derive(Default)]
struct State {
    models: Vec<TrayModel>,
    removals: usize,
    shown: bool,
    failing: bool,
}

impl std::fmt::Debug for FakeTray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.state();
        f.debug_struct("FakeTray")
            .field("models", &state.models.len())
            .field("removals", &state.removals)
            .field("shown", &state.shown)
            .finish_non_exhaustive()
    }
}

impl FakeTray {
    /// A fake that delivers [`FakeTray::emit`]'s events to `sink`.
    #[must_use]
    pub fn new(sink: TraySink) -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            sink,
        }
    }

    /// Every model `set` accepted, in order.
    #[must_use]
    pub fn models(&self) -> Vec<TrayModel> {
        self.state().models.clone()
    }

    /// The last model `set` accepted.
    #[must_use]
    pub fn last(&self) -> Option<TrayModel> {
        self.state().models.last().cloned()
    }

    /// How often `remove` was called.
    #[must_use]
    pub fn removals(&self) -> usize {
        self.state().removals
    }

    /// An icon is shown: a model was set after the last `remove`.
    #[must_use]
    pub fn shown(&self) -> bool {
        self.state().shown
    }

    /// While on, `set` fails with [`TrayError::Failed`] and records nothing.
    pub fn set_failing(&self, failing: bool) {
        self.state().failing = failing;
    }

    /// Delivers `event` to the sink, as a back end's thread would.
    pub fn emit(&self, event: TrayEvent) {
        (self.sink)(event);
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Tray for FakeTray {
    fn set(&mut self, model: &TrayModel) -> Result<(), TrayError> {
        let mut state = self.state();
        if state.failing {
            return Err(TrayError::Failed("the fake was told to fail".to_owned()));
        }
        state.models.push(model.clone());
        state.shown = true;
        Ok(())
    }

    fn remove(&mut self) {
        let mut state = self.state();
        state.removals += 1;
        state.shown = false;
    }
}
