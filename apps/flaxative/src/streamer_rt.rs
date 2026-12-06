//! The streamer runtime (Settings spec §11; plan Task 21): one thread between the store and
//! streaming privacy's capture-program detector (`flaxative_platform::streamer`).
//!
//! The store says what it wants with `Effect::Streamer` ([`StreamerRuntime::execute`]):
//! `Watch(true)` ("Turn on automatically when OBS or XSplit is detected" turned on, or loaded
//! on) starts the thread, which makes the detector and looks at once, then every
//! [`SCAN_EVERY`] (15 s, never sooner); `Watch(false)` ends it and drops the detector. The
//! thread is never started at launch and never while that switch is off: nothing is made or
//! read while it is off.
//!
//! **What is sent.** `StreamerEvent::Detected` when the answer changes (the first look's
//! included); `StreamerEvent::Unavailable` when no detector can be made (the forbid switch
//! `FLUXER_GAMES_FORBID`, a sandbox, no back end), after a panic, or after
//! [`MAX_ERRORS`] failed looks in a row; nothing restarts until the switch is turned off and
//! on.
//!
//! **Logs.** No process, executable, path, process id or window title is logged at any level:
//! the log has the back end, whether a capture program runs, and error kinds. A panic's
//! message is never repeated.

use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use flaxative_core::CoreEvent;
use flaxative_core::games::Reason;
use flaxative_core::settings::streamer::{StreamerCommand, StreamerEvent};
use flaxative_platform::games::Unavailable;
use flaxative_platform::streamer::{CaptureAppDetector, SCAN_EVERY, system_detector};

/// How many looks in a row may fail before detection stops (`Unavailable(Failed)`).
pub const MAX_ERRORS: u32 = 3;
/// How long switching detection off, or the shutdown, waits for the thread to end.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(1);

/// Where the runtime's events go: the store's queue.
pub type StreamerSink = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// Makes a detector, or says why none can be made. Called on the thread, once per
/// `Watch(true)`.
pub type DetectorFactory =
    Box<dyn FnMut() -> Result<Box<dyn CaptureAppDetector>, Unavailable> + Send>;

/// Where the detector comes from.
pub enum StreamerSource {
    /// The system's back end (`flaxative_platform::streamer::system_detector`).
    System,
    /// Made by the caller: the fake of `--devserver` and the tests.
    Custom(DetectorFactory),
}

impl StreamerSource {
    /// The system's back end, or the fake with `--devserver` (it sees no capture program).
    #[must_use]
    pub fn default_for(devserver: bool) -> Self {
        #[cfg(feature = "devserver")]
        if devserver {
            return Self::fake().0;
        }
        #[cfg(not(feature = "devserver"))]
        let _ = devserver;
        Self::System
    }

    /// The fake detector: it looks at nothing; the control scripts it.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn fake() -> (
        Self,
        flaxative_platform::streamer::fake::FakeCaptureAppsControl,
    ) {
        let control = flaxative_platform::streamer::fake::FakeCaptureAppsControl::new();
        let factory = {
            let control = control.clone();
            move || Ok(Box::new(control.detector()) as Box<dyn CaptureAppDetector>)
        };
        (Self::Custom(Box::new(factory)), control)
    }

    fn make(&mut self) -> Result<Box<dyn CaptureAppDetector>, Unavailable> {
        match self {
            Self::System => system_detector(),
            Self::Custom(factory) => factory(),
        }
    }
}

/// What the thread is sent.
enum Msg {
    Stop,
    /// Look now (unit tests only: the client looks every [`SCAN_EVERY`]).
    #[cfg(test)]
    Look,
    /// Answer once everything sent before is handled (unit tests).
    #[cfg(test)]
    Sync(Sender<()>),
}

/// Lets one thread report until it is closed.
#[derive(Clone)]
struct Gate {
    open: Arc<Mutex<bool>>,
    sink: StreamerSink,
}

impl Gate {
    fn send(&self, event: StreamerEvent) {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if *open {
            (self.sink)(CoreEvent::Streamer(event));
        }
    }

    fn close(&self) {
        *self.open.lock().unwrap_or_else(PoisonError::into_inner) = false;
    }
}

struct Running {
    tx: Sender<Msg>,
    handle: JoinHandle<()>,
    gate: Gate,
    /// Closed when the thread ends.
    done: Receiver<()>,
}

/// The streamer runtime: the store's side of the detector thread.
pub struct StreamerRuntime {
    source: Arc<Mutex<StreamerSource>>,
    sink: StreamerSink,
    running: Option<Running>,
    /// Shut down: nothing starts any more.
    shut: bool,
}

impl StreamerRuntime {
    /// Ready to start its thread when the store first asks; starts nothing, reads nothing.
    #[must_use]
    pub fn new(source: StreamerSource, sink: StreamerSink) -> Self {
        Self {
            source: Arc::new(Mutex::new(source)),
            sink,
            running: None,
            shut: false,
        }
    }

    /// Executes the store's command.
    pub fn execute(&mut self, command: StreamerCommand) {
        match command {
            StreamerCommand::Watch(true) => self.watch(),
            StreamerCommand::Watch(false) => self.stop(),
        }
    }

    /// Whether the thread runs.
    #[must_use]
    pub const fn is_started(&self) -> bool {
        self.running.is_some()
    }

    /// Ends the thread, waiting at most 1 s. Nothing starts afterwards.
    pub fn shutdown(&mut self) {
        self.shut = true;
        self.stop();
    }

    fn watch(&mut self) {
        if self.shut || self.running.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel::<()>();
        let gate = Gate {
            open: Arc::new(Mutex::new(true)),
            sink: Arc::clone(&self.sink),
        };
        let source = Arc::clone(&self.source);
        let worker_gate = gate.clone();
        let spawned = thread::Builder::new()
            .name("fluxer-streamer".to_owned())
            .spawn(move || {
                run(&source, &worker_gate, &rx);
                drop(done_tx);
            });
        match spawned {
            Ok(handle) => {
                tracing::debug!("streamer: detection started");
                self.running = Some(Running {
                    tx,
                    handle,
                    gate,
                    done,
                });
            }
            Err(error) => {
                tracing::warn!(%error, "streamer: the thread could not start");
                (self.sink)(CoreEvent::Streamer(StreamerEvent::Unavailable(
                    Reason::Failed,
                )));
            }
        }
    }

    fn stop(&mut self) {
        let Some(running) = self.running.take() else {
            return;
        };
        // Nothing of this thread reaches the store from now on.
        running.gate.close();
        let _ = running.tx.send(Msg::Stop);
        match running.done.recv_timeout(SHUTDOWN_LIMIT) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                let _ = running.handle.join();
                tracing::debug!("streamer: detection stopped");
            }
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!("streamer: the thread did not end in time; not waiting for it");
            }
        }
    }

    #[cfg(test)]
    fn send(&self, msg: Msg) {
        if let Some(running) = &self.running {
            let _ = running.tx.send(msg);
        }
    }

    #[cfg(test)]
    fn sync(&self) {
        let (reply, answer) = mpsc::channel();
        self.send(Msg::Sync(reply));
        let _ = answer.recv_timeout(Duration::from_secs(10));
    }
}

impl Drop for StreamerRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Runs `f`, turning a panic into `None`. The panic's message is not looked at.
fn guarded<T>(f: impl FnOnce() -> T) -> Option<T> {
    panic::catch_unwind(AssertUnwindSafe(f)).ok()
}

/// The thread: make the detector, look at once, then every [`SCAN_EVERY`] until stopped.
fn run(source: &Mutex<StreamerSource>, gate: &Gate, rx: &Receiver<Msg>) {
    let made = guarded(|| source.lock().unwrap_or_else(PoisonError::into_inner).make());
    let mut detector = match made {
        Some(Ok(detector)) => detector,
        Some(Err(reason)) => {
            tracing::info!(?reason, "streamer: detection not available");
            gate.send(StreamerEvent::Unavailable(reason.reason()));
            return;
        }
        None => {
            tracing::warn!("streamer: the detector could not be made");
            gate.send(StreamerEvent::Unavailable(Reason::Failed));
            return;
        }
    };
    tracing::info!(backend = detector.backend(), "streamer: detection on");
    let mut last: Option<bool> = None;
    let mut errors = 0_u32;
    loop {
        match guarded(|| detector.detect()) {
            None => {
                tracing::warn!("streamer: detection stopped after an internal error");
                gate.send(StreamerEvent::Unavailable(Reason::Failed));
                return;
            }
            Some(Err(error)) => {
                errors += 1;
                tracing::warn!(%error, errors, "streamer: a look failed");
                if errors >= MAX_ERRORS {
                    gate.send(StreamerEvent::Unavailable(Reason::Failed));
                    return;
                }
            }
            Some(Ok(running)) => {
                errors = 0;
                if last != Some(running) {
                    tracing::debug!(running, "streamer: capture program");
                    last = Some(running);
                    gate.send(StreamerEvent::Detected(running));
                }
            }
        }
        if !wait(rx, Instant::now() + SCAN_EVERY) {
            return;
        }
    }
}

/// Waits until `next` (or a stop): `true` to look again, `false` to end.
// Outside the unit tests the only message is `Stop`, so the loop never loops there.
#[cfg_attr(not(test), allow(clippy::never_loop))]
fn wait(rx: &Receiver<Msg>, next: Instant) -> bool {
    loop {
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Err(RecvTimeoutError::Timeout) => return true,
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return false,
            #[cfg(test)]
            Ok(Msg::Look) => return true,
            #[cfg(test)]
            Ok(Msg::Sync(reply)) => {
                let _ = reply.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use flaxative_platform::games::GamesError;
    use flaxative_platform::streamer::fake::FakeCaptureAppsControl;

    use super::*;

    fn recorder() -> (StreamerSink, Arc<Mutex<Vec<StreamerEvent>>>) {
        let events: Arc<Mutex<Vec<StreamerEvent>>> = Arc::default();
        let sink: StreamerSink = {
            let events = Arc::clone(&events);
            Arc::new(move |event| {
                if let CoreEvent::Streamer(event) = event {
                    events
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(event);
                }
            })
        };
        (sink, events)
    }

    fn fake() -> (StreamerSource, FakeCaptureAppsControl) {
        let control = FakeCaptureAppsControl::new();
        let factory = {
            let control = control.clone();
            move || Ok(Box::new(control.detector()) as Box<dyn CaptureAppDetector>)
        };
        (StreamerSource::Custom(Box::new(factory)), control)
    }

    fn taken(events: &Mutex<Vec<StreamerEvent>>) -> Vec<StreamerEvent> {
        std::mem::take(&mut *events.lock().unwrap_or_else(PoisonError::into_inner))
    }

    #[test]
    fn detector_reads_nothing_while_auto_enable_is_off() {
        let (source, control) = fake();
        let (sink, events) = recorder();
        let mut runtime = StreamerRuntime::new(source, sink);
        assert!(!runtime.is_started());
        runtime.execute(StreamerCommand::Watch(false));
        assert!(!runtime.is_started());
        assert_eq!(control.made(), 0, "no detector is made");
        assert_eq!(control.detections(), 0, "nothing is read");
        assert!(taken(&events).is_empty());

        // On: made and asked at once.
        runtime.execute(StreamerCommand::Watch(true));
        runtime.sync();
        assert_eq!(control.made(), 1);
        assert_eq!(control.detections(), 1);
        assert_eq!(taken(&events), vec![StreamerEvent::Detected(false)]);

        // Off: the thread ends, and nothing more is read.
        runtime.execute(StreamerCommand::Watch(false));
        assert!(!runtime.is_started());
        thread::sleep(Duration::from_millis(50));
        assert_eq!(control.detections(), 1);
    }

    #[test]
    fn looks_at_most_every_15_seconds_and_reports_changes_only() {
        let (source, control) = fake();
        let (sink, events) = recorder();
        let mut runtime = StreamerRuntime::new(source, sink);
        runtime.execute(StreamerCommand::Watch(true));
        runtime.sync();
        thread::sleep(Duration::from_millis(200));
        runtime.sync();
        assert_eq!(control.detections(), 1, "no second look before 15 s");
        assert_eq!(SCAN_EVERY, Duration::from_secs(15));

        control.set_running(true);
        runtime.send(Msg::Look);
        runtime.sync();
        runtime.send(Msg::Look);
        runtime.sync();
        assert_eq!(control.detections(), 3);
        assert_eq!(
            taken(&events),
            vec![
                StreamerEvent::Detected(false),
                StreamerEvent::Detected(true)
            ],
            "the same answer twice is reported once"
        );
        runtime.shutdown();
        runtime.execute(StreamerCommand::Watch(true));
        assert!(!runtime.is_started(), "nothing starts after the shutdown");
    }

    #[test]
    fn unavailable_and_failures_are_reported() {
        let (sink, events) = recorder();
        let mut runtime = StreamerRuntime::new(
            StreamerSource::Custom(Box::new(|| Err(Unavailable::Forbidden))),
            sink,
        );
        runtime.execute(StreamerCommand::Watch(true));
        runtime.sync();
        runtime.execute(StreamerCommand::Watch(false));
        assert_eq!(
            taken(&events),
            vec![StreamerEvent::Unavailable(Reason::Forbidden)]
        );

        // A panic stops detection.
        let (source, control) = fake();
        let (sink, events) = recorder();
        let mut runtime = StreamerRuntime::new(source, sink);
        control.panic_next();
        runtime.execute(StreamerCommand::Watch(true));
        runtime.sync();
        runtime.execute(StreamerCommand::Watch(false));
        assert_eq!(
            taken(&events),
            vec![StreamerEvent::Unavailable(Reason::Failed)]
        );

        // Failed looks in a row.
        let (source, control) = fake();
        let (sink, events) = recorder();
        let mut runtime = StreamerRuntime::new(source, sink);
        control.fail_next(GamesError::Backend("made up"));
        runtime.execute(StreamerCommand::Watch(true));
        runtime.sync();
        assert!(taken(&events).is_empty(), "one failed look is skipped");
        for _ in 1..MAX_ERRORS {
            control.fail_next(GamesError::Backend("made up"));
            runtime.send(Msg::Look);
            runtime.sync();
        }
        runtime.execute(StreamerCommand::Watch(false));
        assert_eq!(
            taken(&events),
            vec![StreamerEvent::Unavailable(Reason::Failed)]
        );
    }

    #[test]
    fn forbid_switch_is_honoured_before_any_read() {
        // The system's source, under the forbid switch every agent and CI command sets. Without
        // it this test does nothing rather than look at this machine's processes.
        if !flaxative_platform::games::forbidden() {
            eprintln!("FLUXER_GAMES_FORBID is not set: skipped (it never scans for real)");
            return;
        }
        let (sink, events) = recorder();
        let mut runtime = StreamerRuntime::new(StreamerSource::System, sink);
        runtime.execute(StreamerCommand::Watch(true));
        runtime.sync();
        runtime.execute(StreamerCommand::Watch(false));
        assert_eq!(
            taken(&events),
            vec![StreamerEvent::Unavailable(Reason::Forbidden)]
        );
    }
}
