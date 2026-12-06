//! The games runtime (Game activity plan Task 11, #1118; spec §6, §9.4, §13): one thread
//! between the store and the game detector, driven here with the fake detector
//! (`flaxative_platform::games::fake`) and a fake clock. No test makes a real detector, lists a
//! process or reads a Steam folder.
//!
//! Every step waits for the thread to have handled what it was sent
//! ([`GamesRuntime::sync`]); the fake clock never moves by itself, and the thread is told when
//! it moved ([`GamesRuntime::tick`]). The games are made up ("Example Quest", app id 4242420).

use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use flaxative::games_rt::{
    DetectorSource, GamesClock, GamesRuntime, GamesServices, SCAN_IDLE_MS, SCAN_PLAYING_MS,
};
use flaxative_core::CoreEvent;
use flaxative_core::games::tracker::Tracker;
use flaxative_core::games::{
    self as core, AddedGame, GameKey, GamesAvailability, GamesCommand, GamesEvent, Reason, Source,
};
use flaxative_platform::games::fake::FakeGamesControl;
use flaxative_platform::games::{
    AddedExe, Candidate, GameDetector, GamesError, GamesOptions, SeenGame, Unavailable,
    system_games_with,
};

/// The made-up Steam game.
const QUEST: &str = "Example Quest";
const QUEST_APP: u32 = 4_242_420;
/// The made-up added game, and its executable.
const ADDED: &str = "Example Quest Deluxe";
const ADDED_EXE: &str = "examplequestdeluxe.exe";
/// A made-up candidate's executable.
const CANDIDATE_EXE: &str = "examplelauncher.exe";
/// A made-up process id.
const PID: u32 = 31_337;

/// A clock that moves only when the test says.
#[derive(Default)]
struct FakeClock(AtomicU64);

impl GamesClock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    fn waits(&self) -> bool {
        false
    }
}

fn quest(pids: Vec<u32>) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(QUEST_APP),
        name: QUEST.to_owned(),
        source: Source::Steam,
        pids,
        started: None,
    }
}

fn added_game() -> SeenGame {
    SeenGame {
        key: GameKey::Exe(ADDED_EXE.to_owned()),
        name: ADDED.to_owned(),
        source: Source::Added,
        pids: vec![PID + 1],
        started: None,
    }
}

struct Rig {
    runtime: GamesRuntime,
    control: FakeGamesControl,
    clock: Arc<FakeClock>,
    /// What the runtime reported; it reports nothing but `CoreEvent::Games`.
    events: Arc<Mutex<Vec<GamesEvent>>>,
}

/// A runtime over `source`, at time 0, recording what it reports.
fn rig_with(source: Option<DetectorSource>, control: FakeGamesControl) -> Rig {
    let clock = Arc::new(FakeClock::default());
    let events: Arc<Mutex<Vec<GamesEvent>>> = Arc::default();
    let sink = {
        let events = Arc::clone(&events);
        Arc::new(move |event| match event {
            CoreEvent::Games(event) => events.lock().unwrap().push(event),
            _ => panic!("the games runtime reported another kind of event"),
        })
    };
    let runtime = GamesRuntime::start(GamesServices {
        source,
        clock: Arc::clone(&clock) as Arc<dyn GamesClock>,
        sink,
    });
    Rig {
        runtime,
        control,
        clock,
        events,
    }
}

/// A runtime over the fake detector.
fn rig() -> Rig {
    let control = FakeGamesControl::new();
    let factory = {
        let control = control.clone();
        move || Ok(Box::new(control.detector()) as Box<dyn GameDetector>)
    };
    rig_with(Some(DetectorSource::Custom(Box::new(factory))), control)
}

impl Rig {
    fn execute(&mut self, command: GamesCommand) {
        self.runtime.execute(command);
        self.runtime.sync();
    }

    /// Moves the clock to `ms` and lets the thread look.
    fn at(&self, ms: u64) {
        self.clock.0.store(ms, Ordering::SeqCst);
        self.runtime.tick();
        self.runtime.sync();
    }

    /// The events reported since the last call.
    fn take(&self) -> Vec<GamesEvent> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    /// The scans reported since the last call (other events dropped).
    fn scans(&self) -> Vec<(u64, Vec<core::SeenGame>)> {
        self.take()
            .into_iter()
            .filter_map(|event| match event {
                GamesEvent::Scan { at_ms, games } => Some((at_ms, games)),
                _ => None,
            })
            .collect()
    }
}

fn availability(events: &[GamesEvent]) -> Vec<GamesAvailability> {
    events
        .iter()
        .filter_map(|event| match event {
            GamesEvent::Availability(availability) => Some(*availability),
            _ => None,
        })
        .collect()
}

#[test]
fn nothing_starts_while_off() {
    let mut rig = rig();
    rig.at(SCAN_PLAYING_MS * 4);
    // Commands that only matter while detection is on start nothing either.
    rig.execute(GamesCommand::SetAdded(vec![
        AddedGame::new(ADDED_EXE, ADDED).expect("added game"),
    ]));
    rig.execute(GamesCommand::Watch(false));
    rig.at(SCAN_PLAYING_MS * 8);
    assert!(!rig.runtime.is_started());
    assert_eq!(rig.control.scans(), 0);
    assert_eq!(rig.control.candidate_calls(), 0);
    assert_eq!(rig.take(), Vec::new());
}

#[test]
fn scans_every_5s_idle_and_every_10s_while_playing() {
    let mut rig = rig();
    rig.execute(GamesCommand::Watch(true));
    assert!(rig.runtime.is_started());
    // At once when switched on.
    assert_eq!(rig.control.scans(), 1);
    let events = rig.take();
    assert_eq!(availability(&events), vec![GamesAvailability::Ready]);
    assert!(events.iter().any(|event| matches!(
        event,
        GamesEvent::Scan { at_ms: 0, games } if games.is_empty()
    )));
    // No game: every 5 s.
    rig.at(SCAN_IDLE_MS - 1);
    assert_eq!(rig.control.scans(), 1, "not before 5 s");
    rig.at(SCAN_IDLE_MS);
    assert_eq!(rig.control.scans(), 2);
    // A game starts: the next scan sees it and reports it at once (one scan in).
    rig.control.set_games(vec![quest(vec![PID])]);
    rig.at(SCAN_IDLE_MS * 2 - 1);
    assert_eq!(rig.control.scans(), 2);
    rig.at(SCAN_IDLE_MS * 2);
    assert_eq!(rig.control.scans(), 3);
    let seen = SCAN_IDLE_MS * 2;
    assert_eq!(
        rig.scans(),
        vec![(seen, vec![quest(vec![PID]).into_core()])]
    );
    // While it runs: every 10 s.
    rig.at(seen + SCAN_IDLE_MS);
    assert_eq!(
        rig.control.scans(),
        3,
        "not 5 s after a scan that saw a game"
    );
    rig.at(seen + SCAN_PLAYING_MS - 1);
    assert_eq!(rig.control.scans(), 3);
    rig.at(seen + SCAN_PLAYING_MS);
    assert_eq!(rig.control.scans(), 4);
    // It stops: the next scan misses it and reports it gone (one miss out); back to 5 s.
    rig.control.set_games(Vec::new());
    let missed = seen + SCAN_PLAYING_MS * 2;
    rig.at(missed);
    assert_eq!(rig.control.scans(), 5);
    assert_eq!(rig.scans(), vec![(missed, Vec::new())]);
    rig.at(missed + SCAN_IDLE_MS - 1);
    assert_eq!(rig.control.scans(), 5);
    rig.at(missed + SCAN_IDLE_MS);
    assert_eq!(rig.control.scans(), 6);
    // A late wake scans once, not once per missed period.
    let late = missed + SCAN_IDLE_MS * 10;
    rig.at(late);
    assert_eq!(rig.control.scans(), 7);
    rig.at(late + SCAN_IDLE_MS - 1);
    assert_eq!(rig.control.scans(), 7);
}

#[test]
fn a_failed_scan_keeps_the_period() {
    let mut rig = rig();
    rig.control.set_games(vec![quest(vec![PID])]);
    rig.execute(GamesCommand::Watch(true));
    assert_eq!(rig.control.scans(), 1);
    rig.control
        .fail_next_scan(GamesError::Io(io::ErrorKind::PermissionDenied));
    rig.at(SCAN_PLAYING_MS);
    assert_eq!(rig.control.scans(), 2);
    // Still playing: the next scan is 10 s after the failed one, not 5.
    rig.at(SCAN_PLAYING_MS + SCAN_IDLE_MS);
    assert_eq!(rig.control.scans(), 2);
    rig.at(SCAN_PLAYING_MS * 2);
    assert_eq!(rig.control.scans(), 3);
}

#[test]
fn stops_when_switched_off() {
    let mut rig = rig();
    rig.execute(GamesCommand::Watch(true));
    assert_eq!(rig.control.scans(), 1);
    rig.execute(GamesCommand::Watch(false));
    assert!(!rig.runtime.is_started());
    rig.take();
    for step in 1..=8 {
        rig.at(SCAN_PLAYING_MS * step);
    }
    assert_eq!(rig.control.scans(), 1);
    assert_eq!(rig.take(), Vec::new(), "nothing reported once off");
    // On again: a new detector, ready, scanning at once.
    rig.execute(GamesCommand::Watch(true));
    assert!(rig.runtime.is_started());
    assert_eq!(rig.control.scans(), 2);
    assert_eq!(availability(&rig.take()), vec![GamesAvailability::Ready]);
    // A second `Watch(true)` while on starts nothing more.
    rig.execute(GamesCommand::Watch(true));
    assert_eq!(rig.control.scans(), 2);
}

/// Feeds the tracker with what the detector saw (`all`) and with what was sent (`sent`).
struct Compare {
    all: Tracker,
    sent: Tracker,
    reported: Vec<usize>,
}

impl Compare {
    /// One period at `at`: the detector sees `standing`.
    fn step(&mut self, rig: &Rig, at: u64, standing: &[SeenGame]) {
        rig.control.set_games(standing.to_vec());
        if at > 0 {
            rig.at(at);
        }
        let scans = rig.scans();
        let games: Vec<core::SeenGame> =
            standing.iter().cloned().map(SeenGame::into_core).collect();
        self.all.scan(at, &games);
        for (at_ms, games) in &scans {
            assert_eq!(*at_ms, at);
            self.sent.scan(*at_ms, games);
        }
        self.reported.push(scans.len());
        assert_eq!(self.sent.running(), self.all.running(), "at {at} ms");
    }
}

#[test]
fn unchanged_scans_send_nothing() {
    let mut rig = rig();
    let mut compare = Compare {
        all: Tracker::default(),
        sent: Tracker::default(),
        reported: Vec::new(),
    };
    rig.control.set_games(vec![quest(vec![PID])]);
    rig.execute(GamesCommand::Watch(true));
    // In: seen once, sent once; then nothing while it runs on unchanged. (Steps 10 s apart:
    // one scan each, whatever the period.)
    for period in 0..5 {
        compare.step(&rig, SCAN_PLAYING_MS * period, &[quest(vec![PID])]);
    }
    assert_eq!(compare.sent.running().len(), 1);
    // A changed result (a new process of the game) is sent once.
    for period in 5..9 {
        compare.step(&rig, SCAN_PLAYING_MS * period, &[quest(vec![PID, PID + 2])]);
    }
    // Out: missed once, sent once; then nothing.
    for period in 9..13 {
        compare.step(&rig, SCAN_PLAYING_MS * period, &[]);
    }
    assert!(compare.sent.running().is_empty());
    assert_eq!(
        compare.reported,
        vec![1, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]
    );
    assert_eq!(rig.control.scans(), 13);
}

#[test]
fn candidates_answered_once_and_not_kept() {
    let mut rig = rig();
    rig.control.set_candidates(vec![Candidate {
        exe: CANDIDATE_EXE.to_owned(),
        started: None,
    }]);
    rig.execute(GamesCommand::Watch(true));
    rig.take();
    rig.execute(GamesCommand::ListCandidates);
    assert_eq!(rig.control.candidate_calls(), 1);
    let candidates: Vec<_> = rig
        .take()
        .into_iter()
        .filter_map(|event| match event {
            GamesEvent::Candidates(candidates) => Some(candidates),
            _ => None,
        })
        .collect();
    assert_eq!(
        candidates,
        vec![vec![core::Candidate {
            exe: CANDIDATE_EXE.to_owned(),
            started_ms: None,
        }]]
    );
    // Not asked again by the scans, and not answered from a copy: a second dialog asks anew.
    rig.at(SCAN_PLAYING_MS);
    rig.at(SCAN_PLAYING_MS * 2);
    assert_eq!(rig.control.candidate_calls(), 1);
    rig.control.set_candidates(Vec::new());
    rig.execute(GamesCommand::ListCandidates);
    assert_eq!(rig.control.candidate_calls(), 2);
    assert!(rig.take().iter().any(|event| matches!(
        event,
        GamesEvent::Candidates(candidates) if candidates.is_empty()
    )));
}

#[test]
fn candidates_while_off_are_an_empty_answer() {
    let mut rig = rig();
    rig.execute(GamesCommand::ListCandidates);
    assert!(!rig.runtime.is_started());
    assert_eq!(rig.control.candidate_calls(), 0);
    assert_eq!(rig.take(), vec![GamesEvent::Candidates(Vec::new())]);
}

#[test]
fn added_games_are_forwarded() {
    let mut rig = rig();
    let deluxe = AddedGame::new(ADDED_EXE, ADDED).expect("added game");
    // The store sends the list before `Watch(true)`: the new detector gets it.
    rig.execute(GamesCommand::SetAdded(vec![deluxe.clone()]));
    rig.execute(GamesCommand::Watch(true));
    assert_eq!(rig.control.added(), vec![AddedExe::from(&deluxe)]);
    // A change while on reaches the detector.
    rig.execute(GamesCommand::SetAdded(Vec::new()));
    assert_eq!(rig.control.added(), Vec::new());
}

#[test]
fn detector_panic_is_contained_and_reported() {
    let mut rig = rig();
    rig.execute(GamesCommand::Watch(true));
    rig.take();
    rig.control.panic_next_scan();
    rig.at(SCAN_PLAYING_MS);
    assert_eq!(rig.control.scans(), 2);
    assert_eq!(
        availability(&rig.take()),
        vec![GamesAvailability::Unavailable(Reason::Failed)]
    );
    // Not restarted: no scan, no candidates from the failed detector.
    rig.at(SCAN_PLAYING_MS * 2);
    rig.at(SCAN_PLAYING_MS * 3);
    assert_eq!(rig.control.scans(), 2);
    rig.execute(GamesCommand::ListCandidates);
    assert_eq!(rig.control.candidate_calls(), 0);
    assert_eq!(rig.take(), vec![GamesEvent::Candidates(Vec::new())]);
    // Until the switch is turned off and on.
    rig.execute(GamesCommand::Watch(false));
    rig.execute(GamesCommand::Watch(true));
    assert_eq!(rig.control.scans(), 3);
    assert_eq!(availability(&rig.take()), vec![GamesAvailability::Ready]);
}

#[test]
fn a_panicking_factory_is_contained_and_reported() {
    let control = FakeGamesControl::new();
    let factory =
        || -> Result<Box<dyn GameDetector>, Unavailable> { panic!("the factory was told to fail") };
    let mut rig = rig_with(Some(DetectorSource::Custom(Box::new(factory))), control);
    rig.execute(GamesCommand::Watch(true));
    assert_eq!(
        availability(&rig.take()),
        vec![GamesAvailability::Unavailable(Reason::Failed)]
    );
}

#[test]
fn scan_errors_are_skipped_then_reported() {
    let mut rig = rig();
    rig.control.set_games(vec![quest(vec![PID])]);
    rig.execute(GamesCommand::Watch(true));
    rig.take();
    // One failed scan is skipped: nothing reported for it, the next one counts.
    rig.control
        .fail_next_scan(GamesError::Io(io::ErrorKind::PermissionDenied));
    rig.at(SCAN_PLAYING_MS);
    assert_eq!(rig.take(), Vec::new());
    rig.at(SCAN_PLAYING_MS * 2);
    assert_eq!(rig.control.scans(), 3);
    assert_eq!(rig.scans(), Vec::new(), "unchanged since the last report");
    // Three in a row stop detection.
    for period in 3..6 {
        rig.control.fail_next_scan(GamesError::Backend("scripted"));
        rig.at(SCAN_PLAYING_MS * period);
    }
    assert_eq!(
        availability(&rig.take()),
        vec![GamesAvailability::Unavailable(Reason::Failed)]
    );
    rig.at(SCAN_PLAYING_MS * 6);
    assert_eq!(rig.control.scans(), 6);
}

#[test]
fn forbidden_reports_unavailable() {
    // The platform's switch, as the system's source meets it: nothing is opened.
    let factory = || {
        system_games_with(&GamesOptions::default(), true, |_| {
            panic!("a back end was opened while forbidden")
        })
    };
    let mut rig = rig_with(
        Some(DetectorSource::Custom(Box::new(factory))),
        FakeGamesControl::new(),
    );
    rig.execute(GamesCommand::Watch(true));
    assert_eq!(
        availability(&rig.take()),
        vec![GamesAvailability::Unavailable(Reason::Forbidden)]
    );
    rig.at(SCAN_PLAYING_MS);
    assert_eq!(rig.scans(), Vec::new());
}

#[test]
fn no_games_and_the_forbid_switch_report_at_once_and_start_nothing() {
    // `--no-games`: known from the command line (or the forbid switch, which comes first):
    // reported at launch, before detection is ever on; no thread, no back end.
    let mut rig = rig_with(Some(DetectorSource::system(true)), FakeGamesControl::new());
    let reported = availability(&rig.take());
    assert!(
        reported == vec![GamesAvailability::Unavailable(Reason::Off)]
            || reported == vec![GamesAvailability::Unavailable(Reason::Forbidden)],
        "{reported:?}"
    );
    rig.execute(GamesCommand::Watch(true));
    assert!(!rig.runtime.is_started());
    assert_eq!(availability(&rig.take()), reported);
    // Under `cargo xtask ci` the system's source is refused before anything is opened.
    if flaxative_platform::games::forbidden() {
        assert_eq!(
            DetectorSource::system(false).precheck(),
            Some(Unavailable::Forbidden)
        );
    }
}

#[test]
fn no_detector_reports_unsupported() {
    let mut rig = rig_with(None, FakeGamesControl::new());
    assert_eq!(rig.take(), Vec::new());
    rig.execute(GamesCommand::Watch(true));
    assert!(!rig.runtime.is_started());
    assert_eq!(
        availability(&rig.take()),
        vec![GamesAvailability::Unavailable(Reason::Unsupported)]
    );
}

#[test]
fn shutdown_ends_the_thread_and_nothing_starts_after() {
    let mut rig = rig();
    rig.execute(GamesCommand::Watch(true));
    rig.runtime.shutdown();
    assert!(!rig.runtime.is_started());
    rig.take();
    rig.execute(GamesCommand::Watch(true));
    rig.at(SCAN_PLAYING_MS);
    assert!(!rig.runtime.is_started());
    assert_eq!(rig.control.scans(), 1);
    assert_eq!(rig.take(), Vec::new());
}

/// Everything the process logs, at every level, from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("trace")
            .with_writer(writer)
            .with_ansi(false)
            .without_time()
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn no_game_named_in_the_log() {
    let logs = logs();
    let mut rig = rig();
    rig.control.set_candidates(vec![Candidate {
        exe: CANDIDATE_EXE.to_owned(),
        started: None,
    }]);
    // A whole run: added games, two games in and out, candidates, an error, a panic, off.
    rig.execute(GamesCommand::SetAdded(vec![
        AddedGame::new(ADDED_EXE, ADDED).expect("added game"),
    ]));
    rig.execute(GamesCommand::Watch(true));
    rig.control.set_games(vec![quest(vec![PID]), added_game()]);
    for period in 1..4 {
        rig.at(SCAN_PLAYING_MS * period);
    }
    rig.execute(GamesCommand::ListCandidates);
    rig.control
        .fail_next_scan(GamesError::Io(io::ErrorKind::NotFound));
    rig.at(SCAN_PLAYING_MS * 4);
    rig.control.set_games(Vec::new());
    rig.at(SCAN_PLAYING_MS * 5);
    rig.at(SCAN_PLAYING_MS * 6);
    rig.control.panic_next_scan();
    rig.at(SCAN_PLAYING_MS * 7);
    rig.execute(GamesCommand::Watch(false));
    rig.runtime.shutdown();
    let text = String::from_utf8_lossy(&logs.lock().unwrap()).into_owned();
    assert!(text.contains("games"), "the run logged nothing: {text}");
    for secret in [
        QUEST,
        ADDED,
        ADDED_EXE,
        CANDIDATE_EXE,
        "examplequest",
        "4242420",
        "31337",
        "31338",
    ] {
        assert!(!text.contains(secret), "{secret:?} in the log:\n{text}");
    }
}

/// The whole client routes `Effect::Games` to the runtime (`Runtime::with_games`): switching
/// "Detect the games I run" on starts the fake detector, whose scan reaches the store;
/// switching it off stops it. Against the devserver's `activity` scenario.
#[cfg(feature = "devserver")]
mod through_the_client {
    use std::time::Duration;

    use flaxative::{Config, Runtime};
    use flaxative_core::games::{GamesAction, GamesSettingChange};
    use flaxative_core::{App, UserAction};
    use flaxative_platform::Paths;

    use super::*;

    const STEP: Duration = Duration::from_secs(30);

    async fn wait_for(handle: &flaxative::Handle, what: &str, condition: impl Fn(&App) -> bool) {
        let mut snapshots = handle.snapshots();
        tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime ended waiting for: {what}"));
    }

    fn detect(on: bool) -> CoreEvent {
        CoreEvent::User(UserAction::Games(GamesAction::Set(
            GamesSettingChange::Detect(on),
        )))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_switch_starts_and_stops_detection() {
        let dir = tempfile::tempdir().expect("temp dir");
        let control = FakeGamesControl::new();
        control.set_games(vec![quest(vec![PID])]);
        let factory = {
            let control = control.clone();
            move || Ok(Box::new(control.detector()) as Box<dyn GameDetector>)
        };
        let config = Config {
            devserver: Some("activity".to_owned()),
            ..Config::default()
        };
        let (events, applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_games(Some(DetectorSource::Custom(Box::new(factory))))
                .start();
        drop(applied);
        wait_for(&handle, "the settings are loaded", |app| {
            app.machine.settings.is_some()
        })
        .await;
        assert_eq!(control.scans(), 0, "nothing scans at launch");
        events.send(detect(true)).await.expect("runtime");
        wait_for(&handle, "the detector is ready and has scanned", |app| {
            app.machine.games.availability == GamesAvailability::Ready
                && app.machine.games.session_seen.len() == 1
        })
        .await;
        events.send(detect(false)).await.expect("runtime");
        wait_for(&handle, "detection is off", |app| {
            !app.machine
                .settings
                .as_ref()
                .is_some_and(|settings| settings.games.detect)
        })
        .await;
        let scans = control.scans();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(control.scans(), scans);
        handle.shutdown().await;
    }
}
