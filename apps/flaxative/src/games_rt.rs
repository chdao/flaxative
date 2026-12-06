//! The games runtime (Game activity spec §6, §9.4, §13; plan Task 11): one thread between the
//! store and the game detector (`flaxative_platform::games::GameDetector`).
//!
//! The store says what it wants with `Effect::Games` ([`GamesRuntime::execute`]):
//!
//! - `Watch(true)` ("Detect the games I run" turned on, or loaded on) starts the thread, which
//!   makes the detector, reports `GamesEvent::Availability` (ready, or why not) and scans at
//!   once, then every [`SCAN_IDLE_MS`] while no game runs and every [`SCAN_PLAYING_MS`]
//!   while one does. The thread is never started at launch and never while
//!   detection is off: nothing is scanned, listed or kept while it is off (spec §9.2).
//! - `Watch(false)` ends the thread and drops the detector; nothing it saw is kept.
//! - `SetAdded` hands the user's added games to the detector (kept here meanwhile, so that a
//!   detector made later gets them first).
//! - `ListCandidates` asks the detector once for the "Add a game" candidates and answers with
//!   `GamesEvent::Candidates`; they are not kept. While no detector runs the answer is empty.
//!
//! **What is sent.** A scan is reported as `GamesEvent::Scan` only when its result differs
//! from the last one reported, or when that one has not yet been reported as many times in a
//! row as the store's tracker needs to count a game in or out
//! (`flaxative_core::games::tracker::{SCANS_IN, MISSES_OUT}`, both 1 since #1549). So a game
//! that starts is reported once and then not again while it runs on unchanged, and the
//! store's tracker comes to the same games as if it had seen every scan
//! (`tests/games_runtime.rs` checks that). While nothing changes, the store hears nothing.
//!
//! **Timing** (spec §6.0, #1549). The thread blocks on its channel between scans and wakes
//! only for the next scan or a command; there is no other timer. The next scan is due
//! [`SCAN_IDLE_MS`] (5 s) after the last one while its result had no game, and
//! [`SCAN_PLAYING_MS`] (10 s) after it while it had one: a start shows within 5 s, a stop
//! within 10 s, and a game being played is looked at half as often. A late wake scans once;
//! a failed scan keeps the period it had. The detector's [`needs_polling`](flaxative_platform::games::GamesCapabilities)
//! is only logged: the trait has no change signal to wait on, and a scan of a back end that
//! learns of changes another way (Windows' registry event) is cheap when nothing changed.
//!
//! **Faults.** Making the detector, each scan and each candidates list run under
//! `catch_unwind`. A panic, or [`MAX_SCAN_ERRORS`] failed scans in a row, drop the detector and
//! report `Unavailable(Failed)`; nothing restarts until detection is switched off and on (a new
//! `Watch(true)` after a `Watch(false)`). One failed scan is skipped.
//!
//! **The source.** [`DetectorSource::System`] is `flaxative_platform::games::system_games`:
//! with `--no-games` or the forbid switch (`FLUXER_GAMES_FORBID`, set by `cargo xtask ci`) the
//! reason is known from the command line and the environment alone, reported at once when the
//! runtime starts, and no thread ever starts. `--devserver` and the tests use the fake
//! ([`DetectorSource::fake`], [`DetectorSource::Custom`]).
//!
//! **Logs (spec §9.4).** No game, executable, path, process id or app id is logged at any
//! level: the log has the back end, counts per source kind, timings and error kinds. The
//! detector's types print counts only in their `Debug`, and a panic's message is never
//! repeated here.

use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flaxative_core::CoreEvent;
use flaxative_core::games::tracker::{MISSES_OUT, SCANS_IN};
use flaxative_core::games::{
    GamesAvailability, GamesCommand, GamesEvent, Reason, SeenGame, Source,
};
use flaxative_platform::games::{
    AddedExe, GameDetector, GamesOptions, Unavailable, forbidden, system_games,
};

/// How long after a scan that saw no game the next one runs, in milliseconds (spec §6.0): a
/// game that starts shows within this.
pub const SCAN_IDLE_MS: u64 = 5_000;
/// How long after a scan that saw a game the next one runs, in milliseconds (spec §6.0): a
/// game that stops goes within this.
pub const SCAN_PLAYING_MS: u64 = 10_000;
/// How many scans in a row may fail before detection stops (`Unavailable(Failed)`).
pub const MAX_SCAN_ERRORS: u32 = 3;
/// How long switching detection off, or the shutdown, waits for the thread to end.
pub const SHUTDOWN_LIMIT: Duration = Duration::from_secs(1);
/// How long [`GamesRuntime::sync`] waits for the thread.
const SYNC_LIMIT: Duration = Duration::from_secs(10);
/// How many times in a row one result is reported: enough for the store's tracker to count a
/// game in, and to count it out.
const CONFIRMATIONS: u8 = if SCANS_IN > MISSES_OUT {
    SCANS_IN
} else {
    MISSES_OUT
};

/// Where the runtime's events go: the store's queue.
pub type GamesSink = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// Makes a detector, or says why none can be made. Called on the games thread, once per
/// `Watch(true)`.
pub type DetectorFactory = Box<dyn FnMut() -> Result<Box<dyn GameDetector>, Unavailable> + Send>;

/// Where the detector comes from.
pub enum DetectorSource {
    /// The system's back end (`flaxative_platform::games::system_games`) with the command line's
    /// options.
    System(GamesOptions),
    /// Made by the caller: the fake of `--devserver` and the tests.
    Custom(DetectorFactory),
}

impl DetectorSource {
    /// The system's back end; `no_games` is `--no-games`.
    #[must_use]
    pub const fn system(no_games: bool) -> Self {
        Self::System(GamesOptions { disabled: no_games })
    }

    /// The fake detector (`--devserver`): it looks at nothing and sees no game; the control
    /// scripts it.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn fake() -> (Self, flaxative_platform::games::fake::FakeGamesControl) {
        let control = flaxative_platform::games::fake::FakeGamesControl::new();
        let factory = {
            let control = control.clone();
            move || Ok(Box::new(control.detector()) as Box<dyn GameDetector>)
        };
        (Self::Custom(Box::new(factory)), control)
    }

    /// Why no detector can be made, known from the environment and the command line alone:
    /// the forbid switch, then `--no-games`. Opens nothing. `None` for a caller's detectors.
    #[must_use]
    pub fn precheck(&self) -> Option<Unavailable> {
        match self {
            Self::System(_) if forbidden() => Some(Unavailable::Forbidden),
            Self::System(options) if options.disabled => Some(Unavailable::Off),
            Self::System(_) | Self::Custom(_) => None,
        }
    }

    fn make(&mut self) -> Result<Box<dyn GameDetector>, Unavailable> {
        match self {
            Self::System(options) => system_games(options),
            Self::Custom(factory) => factory(),
        }
    }
}

/// The `--debug-info` line (spec §9.4): whether detection is on, off or not available, the
/// back end, and the server's capability (not known without a connection). `detect` is the
/// settings' "Detect the games I run"; a detector is made only when it is on and nothing
/// refuses it, and it is not asked to scan.
#[must_use]
pub fn debug_line(detect: bool, options: &GamesOptions) -> String {
    let mut source = DetectorSource::System(*options);
    let state = match source.precheck() {
        Some(reason) => format!(
            "unavailable: {}",
            reason.reason().sentence().trim_end_matches('.')
        ),
        None if !detect => "off".to_owned(),
        None => match source.make() {
            Ok(detector) => {
                let capabilities = detector.capabilities();
                let how = if capabilities.needs_polling {
                    "every 5 s, 10 s while a game runs"
                } else {
                    "on change"
                };
                format!("on (back end {}, scans {how})", capabilities.backend)
            }
            Err(reason) => format!(
                "unavailable: {}",
                reason.reason().sentence().trim_end_matches('.')
            ),
        },
    };
    format!("{state}; server capability: known once connected")
}

/// The games runtime's time, in Unix milliseconds (`GamesEvent::Scan`'s `at_ms`).
pub trait GamesClock: Send + Sync {
    fn now_ms(&self) -> u64;

    /// Whether the thread waits for the next scan by itself. A fake clock says no: the test
    /// moves it and wakes the thread ([`GamesRuntime::tick`]).
    fn waits(&self) -> bool {
        true
    }
}

/// The system's clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemGamesClock;

impl GamesClock for SystemGamesClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            })
    }
}

/// A test's way to the games thread of a whole client (`Runtime::with_games_clock`): tells
/// it the fake clock moved and waits for it, as [`GamesRuntime::tick`] and
/// [`GamesRuntime::sync`] do. Clones share it; it does nothing while no thread runs.
#[derive(Clone, Default)]
pub struct GamesWaker(Arc<Mutex<Option<Sender<Msg>>>>);

impl std::fmt::Debug for GamesWaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GamesWaker")
            .field("started", &self.is_started())
            .finish()
    }
}

impl GamesWaker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the games thread runs.
    #[must_use]
    pub fn is_started(&self) -> bool {
        self.sender().is_some()
    }

    /// Tells the thread the clock moved (see [`GamesRuntime::tick`]).
    pub fn tick(&self) {
        if let Some(tx) = self.sender() {
            let _ = tx.send(Msg::Tick);
        }
    }

    /// Waits (at most 10 s) until the thread has handled everything sent before (see
    /// [`GamesRuntime::sync`]).
    pub fn sync(&self) {
        if let Some(tx) = self.sender() {
            let (reply, answer) = mpsc::channel();
            if tx.send(Msg::Sync(reply)).is_ok() {
                let _ = answer.recv_timeout(SYNC_LIMIT);
            }
        }
    }

    fn sender(&self) -> Option<Sender<Msg>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, tx: Option<Sender<Msg>>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = tx;
    }
}

/// What the games runtime works with.
pub struct GamesServices {
    /// `None`: no detector here; switching detection on reports `Unavailable(Unsupported)`.
    pub source: Option<DetectorSource>,
    pub clock: Arc<dyn GamesClock>,
    pub sink: GamesSink,
}

/// What the thread is sent.
enum Msg {
    Added(Vec<AddedExe>),
    ListCandidates,
    /// The clock moved (a fake clock); look again.
    Tick,
    /// Answer once everything sent before is handled.
    Sync(Sender<()>),
    Stop,
}

/// Lets one thread report until it is closed: after [`Gate::close`] returns, nothing more of
/// that thread reaches the store (a scan finishing as detection is switched off is dropped).
#[derive(Clone)]
struct Gate {
    open: Arc<Mutex<bool>>,
    sink: GamesSink,
}

impl Gate {
    fn new(sink: GamesSink) -> Self {
        Self {
            open: Arc::new(Mutex::new(true)),
            sink,
        }
    }

    fn send(&self, event: GamesEvent) {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if *open {
            (self.sink)(CoreEvent::Games(event));
        }
    }

    fn close(&self) {
        *self.open.lock().unwrap_or_else(PoisonError::into_inner) = false;
    }
}

/// The thread, while it runs.
struct Running {
    tx: Sender<Msg>,
    handle: JoinHandle<()>,
    gate: Gate,
    /// Closed when the thread ends.
    done: Receiver<()>,
}

/// The games runtime: the store's side of the games thread.
pub struct GamesRuntime {
    /// Shared with the thread, which makes its detector from it; `None`: no detector here.
    source: Option<Arc<Mutex<DetectorSource>>>,
    clock: Arc<dyn GamesClock>,
    sink: GamesSink,
    /// Why no detector can be made (the command line, the environment), known at start.
    refused: Option<Unavailable>,
    /// The user's added games, for the next detector.
    added: Vec<AddedExe>,
    running: Option<Running>,
    /// Shut down: nothing starts any more.
    shut: bool,
    /// A test's way to the thread ([`GamesRuntime::attach`]).
    waker: Option<GamesWaker>,
}

impl GamesRuntime {
    /// Ready to start its thread when detection is first wanted. When the source refuses
    /// already (`--no-games`, the forbid switch), reports why now; no thread ever starts.
    #[must_use]
    pub fn start(services: GamesServices) -> Self {
        let refused = services.source.as_ref().and_then(DetectorSource::precheck);
        if let Some(reason) = refused {
            tracing::info!(?reason, "games: detection not available");
            (services.sink)(availability(GamesAvailability::Unavailable(
                reason.reason(),
            )));
        }
        Self {
            source: services.source.map(|source| Arc::new(Mutex::new(source))),
            clock: services.clock,
            sink: services.sink,
            refused,
            added: Vec::new(),
            running: None,
            shut: false,
            waker: None,
        }
    }

    /// Lets `waker` reach the thread whenever it runs (tests of the whole client, whose games
    /// clock moves only when they say).
    pub fn attach(&mut self, waker: GamesWaker) {
        waker.set(self.running.as_ref().map(|running| running.tx.clone()));
        self.waker = Some(waker);
    }

    /// Executes the store's command.
    pub fn execute(&mut self, command: GamesCommand) {
        match command {
            GamesCommand::Watch(true) => self.watch(),
            GamesCommand::Watch(false) => self.stop(),
            GamesCommand::SetAdded(added) => {
                tracing::debug!(added = added.len(), "games: added games");
                self.added = added.iter().map(AddedExe::from).collect::<Vec<_>>();
                self.send(Msg::Added(self.added.clone()));
            }
            GamesCommand::ListCandidates => {
                if self.running.is_some() {
                    self.send(Msg::ListCandidates);
                } else {
                    (self.sink)(CoreEvent::Games(GamesEvent::Candidates(Vec::new())));
                }
            }
        }
    }

    /// Ends the thread, waiting at most [`SHUTDOWN_LIMIT`]. Nothing starts afterwards.
    pub fn shutdown(&mut self) {
        self.shut = true;
        self.stop();
    }

    /// Whether the thread runs.
    #[must_use]
    pub const fn is_started(&self) -> bool {
        self.running.is_some()
    }

    /// Tells the thread the clock moved: with a fake clock (one that does not wait), it then
    /// scans when the next scan is due. For tests; the client's clock waits by itself.
    pub fn tick(&self) {
        self.send(Msg::Tick);
    }

    /// Waits (at most 10 s) until the thread has handled everything sent before. For tests.
    pub fn sync(&self) {
        if let Some(running) = &self.running {
            let (reply, answer) = mpsc::channel();
            if running.tx.send(Msg::Sync(reply)).is_ok() {
                let _ = answer.recv_timeout(SYNC_LIMIT);
            }
        }
    }

    fn send(&self, msg: Msg) {
        if let Some(running) = &self.running {
            let _ = running.tx.send(msg);
        }
    }

    fn watch(&mut self) {
        if self.shut || self.running.is_some() {
            return;
        }
        if let Some(reason) = self.refused {
            (self.sink)(availability(GamesAvailability::Unavailable(
                reason.reason(),
            )));
            return;
        }
        let Some(source) = &self.source else {
            tracing::info!("games: no detector in this client");
            (self.sink)(availability(GamesAvailability::Unavailable(
                Reason::Unsupported,
            )));
            return;
        };
        let (tx, rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel::<()>();
        let gate = Gate::new(Arc::clone(&self.sink));
        let worker = Worker {
            source: Arc::clone(source),
            clock: Arc::clone(&self.clock),
            gate: gate.clone(),
            added: self.added.clone(),
            detector: None,
            next_scan_ms: 0,
            playing: false,
            last_sent: None,
            sent_times: 0,
            errors: 0,
        };
        let spawned = thread::Builder::new()
            .name("fluxer-games".to_owned())
            .spawn(move || {
                worker.run(&rx);
                drop(done_tx);
            });
        match spawned {
            Ok(handle) => {
                tracing::debug!("games: thread started");
                if let Some(waker) = &self.waker {
                    waker.set(Some(tx.clone()));
                }
                self.running = Some(Running {
                    tx,
                    handle,
                    gate,
                    done,
                });
            }
            Err(error) => {
                tracing::warn!(%error, "games: the thread could not start");
                (self.sink)(availability(GamesAvailability::Unavailable(Reason::Failed)));
            }
        }
    }

    fn stop(&mut self) {
        let Some(running) = self.running.take() else {
            return;
        };
        if let Some(waker) = &self.waker {
            waker.set(None);
        }
        // Nothing of this thread reaches the store from now on.
        running.gate.close();
        let _ = running.tx.send(Msg::Stop);
        match running.done.recv_timeout(SHUTDOWN_LIMIT) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                let _ = running.handle.join();
                tracing::debug!("games: thread stopped");
            }
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!("games: the thread did not end in time; not waiting for it");
            }
        }
    }
}

impl Drop for GamesRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn availability(availability: GamesAvailability) -> CoreEvent {
    CoreEvent::Games(GamesEvent::Availability(availability))
}

/// Runs `f`, turning a panic into `None`. The panic's message is not looked at: it could
/// name a game.
fn guarded<T>(f: impl FnOnce() -> T) -> Option<T> {
    panic::catch_unwind(AssertUnwindSafe(f)).ok()
}

/// The games thread.
struct Worker {
    source: Arc<Mutex<DetectorSource>>,
    clock: Arc<dyn GamesClock>,
    gate: Gate,
    added: Vec<AddedExe>,
    /// `None`: none could be made, or it failed.
    detector: Option<Box<dyn GameDetector>>,
    next_scan_ms: u64,
    /// Whether the last scan that succeeded saw a game: the next one is then
    /// [`SCAN_PLAYING_MS`] away, else [`SCAN_IDLE_MS`].
    playing: bool,
    /// The last result reported, and how many times in a row.
    last_sent: Option<Vec<SeenGame>>,
    sent_times: u8,
    /// Failed scans in a row.
    errors: u32,
}

impl Worker {
    fn run(mut self, rx: &Receiver<Msg>) {
        self.open();
        loop {
            if self.detector.is_some() {
                let now = self.clock.now_ms();
                if now >= self.next_scan_ms {
                    self.scan(now);
                    let period = if self.playing {
                        SCAN_PLAYING_MS
                    } else {
                        SCAN_IDLE_MS
                    };
                    self.next_scan_ms = now.saturating_add(period);
                }
            }
            let received = if self.detector.is_some() && self.clock.waits() {
                let wait = self.next_scan_ms.saturating_sub(self.clock.now_ms());
                rx.recv_timeout(Duration::from_millis(wait))
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match received {
                Ok(Msg::Added(added)) => {
                    self.added = added;
                    if let Some(detector) = self.detector.as_mut() {
                        let added = &self.added;
                        if guarded(|| detector.set_added(added)).is_none() {
                            self.fail();
                        }
                    }
                }
                Ok(Msg::ListCandidates) => self.candidates(),
                Ok(Msg::Tick) | Err(RecvTimeoutError::Timeout) => {}
                Ok(Msg::Sync(reply)) => {
                    let _ = reply.send(());
                }
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Makes the detector and reports whether one is ready.
    fn open(&mut self) {
        let source = Arc::clone(&self.source);
        let made = guarded(|| source.lock().unwrap_or_else(PoisonError::into_inner).make());
        match made {
            Some(Ok(mut detector)) => {
                let added = &self.added;
                if guarded(|| detector.set_added(added)).is_none() {
                    self.fail();
                    return;
                }
                let capabilities = detector.capabilities();
                tracing::info!(
                    backend = capabilities.backend,
                    needs_polling = capabilities.needs_polling,
                    added = self.added.len(),
                    "games: detection on"
                );
                self.detector = Some(detector);
                self.next_scan_ms = self.clock.now_ms();
                self.gate
                    .send(GamesEvent::Availability(GamesAvailability::Ready));
            }
            Some(Err(reason)) => {
                tracing::info!(?reason, "games: detection not available");
                self.gate
                    .send(GamesEvent::Availability(GamesAvailability::Unavailable(
                        reason.reason(),
                    )));
            }
            None => self.fail(),
        }
    }

    fn scan(&mut self, now_ms: u64) {
        let Some(detector) = self.detector.as_mut() else {
            return;
        };
        let started = std::time::Instant::now();
        let Some(scanned) = guarded(|| detector.scan()) else {
            self.fail();
            return;
        };
        let games = match scanned {
            Ok(games) => games,
            Err(error) => {
                self.errors += 1;
                tracing::warn!(%error, errors = self.errors, "games: a scan failed");
                if self.errors >= MAX_SCAN_ERRORS {
                    self.fail();
                }
                return;
            }
        };
        self.errors = 0;
        self.playing = !games.is_empty();
        let games: Vec<SeenGame> = games
            .into_iter()
            .map(flaxative_platform::games::SeenGame::into_core)
            .collect();
        let same = self.last_sent.as_ref() == Some(&games);
        if same && self.sent_times >= CONFIRMATIONS {
            tracing::trace!(elapsed = ?started.elapsed(), "games: scan unchanged");
            return;
        }
        self.sent_times = if same { self.sent_times + 1 } else { 1 };
        let count = |source: Source| games.iter().filter(|game| game.source == source).count();
        tracing::debug!(
            steam = count(Source::Steam),
            added = count(Source::Added),
            changed = !same,
            elapsed = ?started.elapsed(),
            "games: scan"
        );
        self.last_sent = Some(games.clone());
        self.gate.send(GamesEvent::Scan {
            at_ms: now_ms,
            games,
        });
    }

    fn candidates(&mut self) {
        let listed = match self.detector.as_mut() {
            Some(detector) => match guarded(|| detector.candidates()) {
                Some(Ok(candidates)) => candidates,
                Some(Err(error)) => {
                    tracing::warn!(%error, "games: the candidates could not be listed");
                    Vec::new()
                }
                None => {
                    self.fail();
                    Vec::new()
                }
            },
            None => Vec::new(),
        };
        tracing::debug!(candidates = listed.len(), "games: candidates listed");
        self.gate.send(GamesEvent::Candidates(
            listed
                .into_iter()
                .map(flaxative_platform::games::Candidate::into_core)
                .collect(),
        ));
    }

    /// Drops the detector and reports the failure; nothing restarts until the switch is
    /// turned off and on.
    fn fail(&mut self) {
        self.detector = None;
        self.last_sent = None;
        tracing::warn!("games: detection stopped after an internal error");
        self.gate
            .send(GamesEvent::Availability(GamesAvailability::Unavailable(
                Reason::Failed,
            )));
    }
}
