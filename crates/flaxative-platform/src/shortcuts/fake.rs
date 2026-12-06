//! A scripted [`ShortcutBackend`] for tests (spec §13): it reads no device. Each start sends
//! `Status(Started(kind))` and then its script; [`FakeControl`] sends more while it runs,
//! makes the next start fail, and tells what the runtime asked of it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flaxative_core::shell::{BackendKind, BackendStatus, KeyCombo, ShortcutAction};

use super::{BackendError, BackendOutput, ShortcutBackend, ShortcutSink};

/// What the fake and its control share.
#[derive(Debug, Default)]
struct FakeState {
    /// The sink while running.
    sink: Option<ShortcutSink>,
    bindings: Vec<(ShortcutAction, KeyCombo)>,
    capturing: bool,
    starts: usize,
    fail_next_start: Option<BackendError>,
}

fn lock(state: &Mutex<FakeState>) -> MutexGuard<'_, FakeState> {
    // A test that panicked while holding it leaves nothing half-written worth refusing.
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A back end that sends what it is told to. Its `Debug` prints no key.
#[derive(Debug)]
pub struct FakeBackend {
    kind: BackendKind,
    script: Vec<BackendOutput>,
    state: Arc<Mutex<FakeState>>,
}

/// The test's side of a [`FakeBackend`]. Cheap to clone.
#[derive(Clone, Debug)]
pub struct FakeControl {
    state: Arc<Mutex<FakeState>>,
}

impl FakeBackend {
    /// A fake of `kind` with no script.
    #[must_use]
    pub fn new(kind: BackendKind) -> (Self, FakeControl) {
        Self::scripted(kind, Vec::new())
    }

    /// A fake of `kind` that sends `script` after each start.
    #[must_use]
    pub fn scripted(kind: BackendKind, script: Vec<BackendOutput>) -> (Self, FakeControl) {
        let state = Arc::new(Mutex::new(FakeState::default()));
        let control = FakeControl {
            state: Arc::clone(&state),
        };
        (
            Self {
                kind,
                script,
                state,
            },
            control,
        )
    }
}

impl ShortcutBackend for FakeBackend {
    fn kind(&self) -> BackendKind {
        self.kind
    }

    fn start(&mut self, sink: ShortcutSink) -> Result<(), BackendError> {
        {
            let mut state = lock(&self.state);
            if let Some(error) = state.fail_next_start.take() {
                return Err(error);
            }
            state.sink = Some(sink.clone());
            state.starts += 1;
        }
        sink.send(BackendOutput::Status(BackendStatus::Started(self.kind)));
        for output in &self.script {
            sink.send(output.clone());
        }
        Ok(())
    }

    fn set_bindings(&mut self, bindings: &[(ShortcutAction, KeyCombo)]) {
        lock(&self.state).bindings = bindings.to_vec();
    }

    fn capture(&mut self, on: bool) {
        lock(&self.state).capturing = on;
    }

    fn stop(&mut self) {
        let sink = {
            let mut state = lock(&self.state);
            state.capturing = false;
            state.sink.take()
        };
        if let Some(sink) = sink {
            sink.send(BackendOutput::Status(BackendStatus::Stopped));
        }
    }
}

impl FakeControl {
    /// Sends `output` as the back end would; `false` (and nothing sent) while it is not
    /// running.
    pub fn emit(&self, output: BackendOutput) -> bool {
        let sink = lock(&self.state).sink.clone();
        match sink {
            Some(sink) => {
                sink.send(output);
                true
            }
            None => false,
        }
    }

    /// Makes the next [`start`](ShortcutBackend::start) fail with `error`.
    pub fn fail_next_start(&self, error: BackendError) {
        lock(&self.state).fail_next_start = Some(error);
    }

    /// The bindings last set.
    #[must_use]
    pub fn bindings(&self) -> Vec<(ShortcutAction, KeyCombo)> {
        lock(&self.state).bindings.clone()
    }

    /// Whether the recorder's capture is on.
    #[must_use]
    pub fn capturing(&self) -> bool {
        lock(&self.state).capturing
    }

    /// Whether the back end runs (started and not stopped since).
    #[must_use]
    pub fn running(&self) -> bool {
        lock(&self.state).sink.is_some()
    }

    /// How many starts succeeded.
    #[must_use]
    pub fn starts(&self) -> usize {
        lock(&self.state).starts
    }
}
