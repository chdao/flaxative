//! Game activity acceptance (Game activity plan, Task 18; #872): the whole client, end to end,
//! in-process, on the `DevServer` playing `fixtures/scenarios/activity.toml` (the server takes
//! and publishes `activities`) and `activity_unsupported.toml` (an unmodified server), with the
//! fake game detector (`flaxative_platform::games::fake`) on a games clock that moves only when
//! the test says, the scripted `FakeRoom` in place of LiveKit, the fake capture back end and
//! the fake overlay surface. No process list, no window, no display, no Steam folder: nothing
//! here looks at the machine it runs on. The games are made up ("Example Quest", app id
//! 4242420, process id 31337).
//!
//! `the_whole_feature_on_a_server_with_game_activity`: login with detection off (no scan
//! through ten minutes; Identify and every op 3 carry `activities: []`) → the notice, "Set up"
//! → detection on → the game seen once (the own line, one op 3 with the game, the custom
//! status as it was, no settings write) → an hour of scans with nothing
//! changing (no op 3) → the other members' games in the member list, the DM list, the friends
//! list, the profile card (a counter that moves) and the voice rows; the unknown activity type
//! shows nothing → another session of the account (no op 3; the game stays published) → a
//! custom status set and cleared by hand (the game stays in the frame) → "Don't show" (a clear
//! at once; "Only you can see this") → shown again (paced) → hide, show, hide within two
//! seconds (one clear, no show) → shown → "Show how long" off and on → invisible (a clear at
//! once) and online → a game added by hand → voice: the stream button, quick share on the one
//! matching window (gaming profile, the game's sound, the stored settings untouched), two
//! matching windows (the picker) → the overlay "Only while a game is running" → the gateway
//! dropped (Identify carries the game) → the game ends (one clear; no stream button; the
//! overlay goes) → the detector panics (the call goes on; the settings say unavailable) →
//! detection off (the thread ends) → on, the game back, shut down (the session's game goes).
//!
//! `nothing_is_sent_to_a_server_without_game_activity`: the same client against
//! `activity_unsupported` with a back end without an in-app picker: the settings say the
//! server does not support it, no notice, the own line says so, quick share asks the system's
//! dialog, the overlay rule works, and no frame of the run has the key `activities` — the op 3s
//! are exactly those of the same run with detection off.
//!
//! Across both: no two frames that show or change the game less than 15 s apart, removals at
//! once, no op 3 while nothing changes, the custom status only ever what the user set, no
//! settings write but the user's own, and neither the log (captured at `trace` for the
//! client's crates) nor the `--record` directory names a game, an executable or an app id.
//!
//! What only Charles can check (real games, Steam, KDE Wayland, X11, Windows, a second account
//! on his upgraded instance) is his checklist, `docs/acceptance/activity.md`.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flaxative::games_rt::{DetectorSource, GamesClock, GamesWaker, SCAN_PLAYING_MS};
use flaxative::overlay_rt::{FrameRenderer, RendererFactory, SurfaceSource};
use flaxative::{AppSnapshot, CaptureBackend, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_capture::fake::FakeCaptureControl;
use flaxative_capture::{
    AppMatch, AudioMode, CaptureCapabilities, CaptureSource, SourceChoice as CaptureChoice,
    SourceKind as CaptureKind,
};
use flaxative_core::games::rules::{self, Why};
use flaxative_core::games::{
    AddedGame, GameKey, GamesAction, GamesAvailability, GamesSettingChange, Reason, Source,
};
use flaxative_core::overlay::visibility::{self, HiddenBecause, Verdict};
use flaxative_core::overlay::{
    OverlayAction, OverlayAvailability, OverlayFrame, OverlaySettingChange, ShowWhen,
};
use flaxative_core::presence::{op3_held, op3_room};
use flaxative_core::social::friends_page;
use flaxative_core::voice::VoiceConnection;
use flaxative_core::voice::stream::{GoLive, ShareProfile, share_profile};
use flaxative_core::{
    App, Auth, CoreEvent, CustomStatusDraft, FriendsTab, SettingsTab, UserAction,
};
use flaxative_platform::Paths;
use flaxative_platform::games::fake::FakeGamesControl;
use flaxative_platform::games::{
    Candidate, GameDetector, GamesOptions, SeenGame, Unavailable, forbidden, system_games,
};
use flaxative_platform::overlay::fake::FakeOverlayControl;
use flaxative_ui::overlay::{Avatars, OverlayBitmap};
use flaxative_ui::screens::main::status_popout::{self, ActivityItem, RowLine};
use flaxative_ui::screens::main::{profile_popout, screenshare, user_area, voice_participants};
use flaxative_ui::screens::settings::game_activity;
use fluxer_devserver::ActivityStep;
use fluxer_proto::{Snowflake, UserStatus};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// The made-up Steam game, its app id and its process.
const QUEST: &str = "Example Quest";
const QUEST_APP: u32 = 4_242_420;
const PID: u32 = 31_337;
/// The made-up game added by hand, its executable and process.
const ADDED: &str = "Example Quest Deluxe";
const ADDED_EXE: &str = "examplequestdeluxe.exe";
const ADDED_PID: u32 = 31_338;
/// A made-up candidate of "Add a game".
const CANDIDATE_EXE: &str = "examplelauncher.exe";
/// Everything that names a game, its executable or its id: none may reach a log or a file.
const SECRETS: [&str; 10] = [
    QUEST,
    ADDED,
    ADDED_EXE,
    CANDIDATE_EXE,
    "examplequest",
    "Example Racer",
    "Example Farm",
    "Example Song",
    "4242420",
    "31337",
];

/// "Forked" and its voice channel "Hangout" (`fixtures/gateway/ready_activity.json`).
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// Its text channel #general, whose member list brings the members' presences.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// ada: idle, playing "Example Quest" since 18:30Z, a friend, in Hangout; three seconds in,
/// dnd with the custom status "heads down" and "Example Quest" without a time.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The 1:1 DM with ada.
const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// relay: an activity of another type (2) only.
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// grace: playing "Example Racer", no time, no custom status.
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
/// linus: the custom status "brb" and no game.
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_005);
/// hedy: the custom status "heads down" and "Example Farm" since 17:30Z.
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_006);

const STEP: Duration = Duration::from_secs(30);
/// How far behind the system's clock the games clock starts.
const GAMES_CLOCK_BEHIND_MS: u64 = 2 * 60 * 60 * 1000;
/// The pace of shows and changes (Game activity spec §5.2), and the wait for a paced frame.
const PACE_MS: u64 = 15_000;
const PACED: Duration = Duration::from_secs(25);
/// How long a removal may take to reach the server: the turn that caused it, and the socket.
const AT_ONCE: Duration = Duration::from_secs(3);
/// How long a frame that must not come is waited for.
const QUIET: Duration = Duration::from_millis(1500);
/// Two frames recorded this close together were sent in the same turn or the one after; the
/// recording's clock lags the store's by at most this much (a pace measured on the recording
/// may look this much shorter than the store kept it).
const RECORD_SLACK_MS: u64 = 500;

// ---- the log ------------------------------------------------------------------------------

/// Everything the client logs, at `trace` for its own crates (the server's and the third-party
/// crates' at `info`), from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || LogCapture(Arc::clone(&logs))
        };
        let filter = [
            "info",
            "flaxative=trace",
            "flaxative_core=trace",
            "fluxer_api=trace",
            "fluxer_gateway=trace",
            "flaxative_platform=trace",
            "flaxative_capture=trace",
            "flaxative_voice=trace",
            "flaxative_ui=trace",
            "fluxer_proto=trace",
        ]
        .join(",");
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn log_text() -> String {
    String::from_utf8_lossy(&logs().lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
}

/// Whether `text` names `secret`. A numeric secret (an app id, a process id) counts only as a
/// whole number: digits on either side make it part of another number (a log line's
/// microseconds, a snowflake, a port), which named it by chance once in a parallel run
/// (#1522 item 6). Any other secret counts wherever it appears.
fn names(text: &str, secret: &str) -> bool {
    if !secret.bytes().all(|b| b.is_ascii_digit()) {
        return text.contains(secret);
    }
    let bytes = text.as_bytes();
    text.match_indices(secret).any(|(at, _)| {
        let before = at.checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(at + secret.len()).copied();
        !before.is_some_and(|b| b.is_ascii_digit()) && !after.is_some_and(|b| b.is_ascii_digit())
    })
}

/// #1522 item 6: a number that only contains a numeric secret's digits (a log line's
/// microseconds, a snowflake, a port) does not name it; the number itself, or a name, does.
#[test]
fn names_matches_whole_numbers_only() {
    assert!(names("pid=31337 started", "31337"));
    assert!(names("31337", "31337"));
    assert!(names("app 4242420,", "4242420"));
    assert!(names("Example Quest is running", QUEST));
    assert!(names("examplequest.exe", "examplequest"));
    assert!(!names(
        "2026-11-30T23:41:45.231337Z TRACE flaxative",
        "31337"
    ));
    assert!(!names("id 1554245914313370001", "31337"));
    assert!(!names("127.0.0.1:313370", "31337"));
    assert!(!names("42424201", "4242420"));
}

/// Nothing logged names a game, an executable, an app id or a process.
fn assert_log_names_nothing() {
    let text = log_text();
    assert!(
        text.contains("games"),
        "the run logged nothing of the games"
    );
    for secret in SECRETS {
        assert!(!names(&text, secret), "{secret:?} in the log");
    }
}

/// No file under `dir` names a game, an executable, an app id or a process.
fn assert_files_name_nothing(dir: &Path) {
    let mut read = 0;
    for (file, bytes) in files_under(dir) {
        let text = String::from_utf8_lossy(&bytes);
        for secret in SECRETS {
            assert!(!names(&text, secret), "{secret:?} in {}", file.display());
        }
        read += 1;
    }
    assert!(read >= 2, "the recording was read ({read} files)");
}

fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read a directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("read a file");
                files.push((path, bytes));
            }
        }
    }
    files
}

// ---- the fakes ----------------------------------------------------------------------------

/// The games thread's clock: Unix milliseconds that move only when the test says.
struct FakeGamesClock(AtomicU64);

impl GamesClock for FakeGamesClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    fn waits(&self) -> bool {
        false
    }
}

fn system_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0))
}

/// A renderer that draws a small bitmap per frame: the overlay maps a window for any frame
/// with rows.
struct PlainRenderer;

impl FrameRenderer for PlainRenderer {
    fn render(
        &mut self,
        frame: &OverlayFrame,
        _avatars: &Avatars,
        scale: f32,
        _opaque: bool,
    ) -> OverlayBitmap {
        let lines = u32::try_from(frame.rows.len() + frame.notes.len() + 1).expect("few lines");
        OverlayBitmap {
            width: 8,
            height: lines,
            scale,
            pixels: vec![0; (8 * lines * 4) as usize],
        }
    }
}

fn quest() -> SeenGame {
    SeenGame {
        key: GameKey::Steam(QUEST_APP),
        name: QUEST.to_owned(),
        source: Source::Steam,
        pids: vec![PID],
        started: None,
    }
}

fn added_game() -> SeenGame {
    SeenGame {
        key: GameKey::Exe(ADDED_EXE.to_owned()),
        name: ADDED.to_owned(),
        source: Source::Added,
        pids: vec![ADDED_PID],
        started: None,
    }
}

fn window(id: &str, pid: u32) -> CaptureSource {
    CaptureSource {
        id: id.to_owned(),
        kind: CaptureKind::Window,
        title: "Game window".to_owned(),
        app_name: None,
        pid: Some(pid),
        thumbnail: None,
        hints: Default::default(),
    }
}

fn screen() -> CaptureSource {
    CaptureSource {
        id: "screen:0".to_owned(),
        kind: CaptureKind::Screen,
        title: "Screen 1".to_owned(),
        app_name: None,
        pid: None,
        thumbnail: None,
        hints: Default::default(),
    }
}

// ---- the rig ------------------------------------------------------------------------------

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    games: FakeGamesControl,
    clock: Arc<FakeGamesClock>,
    waker: GamesWaker,
    capture: FakeCaptureControl,
    surface: FakeOverlayControl,
    record_dir: PathBuf,
    dir: tempfile::TempDir,
}

impl Rig {
    /// A client of `scenario`, recording, with the fakes; `in_app_picker`: the capture back
    /// end has the client's own picker (X11, Windows) or only the system's (Wayland).
    fn start(scenario: &str, in_app_picker: bool) -> Self {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let record_dir = dir.path().join("record");
        let games = FakeGamesControl::new();
        let factory = {
            let games = games.clone();
            move || Ok(Box::new(games.detector()) as Box<dyn GameDetector>)
        };
        // Two hours back: the run moves it on by about an hour and a quarter, and the games it
        // sees must have started before the store's (system) clock.
        let clock = Arc::new(FakeGamesClock(AtomicU64::new(
            system_ms().saturating_sub(GAMES_CLOCK_BEHIND_MS),
        )));
        let waker = GamesWaker::new();
        let (room, _room) = flaxative_voice::FakeRoom::new();
        let (host, audio) = NullHost::new();
        let capture = FakeCaptureControl::new();
        capture.set_capabilities(CaptureCapabilities {
            in_app_picker,
            window_audio: true,
        });
        let (surfaces, surface) = SurfaceSource::fake();
        let renderer: RendererFactory =
            Arc::new(|| Box::new(PlainRenderer) as Box<dyn FrameRenderer>);
        let config = Config {
            devserver: Some(scenario.to_owned()),
            record: Some(record_dir.clone()),
            ..Config::default()
        };
        let (events, _applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_games(Some(DetectorSource::Custom(Box::new(factory))))
                .with_games_clock(Arc::clone(&clock) as Arc<dyn GamesClock>, waker.clone())
                .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
                .with_capture_backend(CaptureBackend::fake(capture.clone()))
                .with_overlay(renderer, Some(surfaces))
                .start();
        Self {
            events,
            handle,
            games,
            clock,
            waker,
            capture,
            surface,
            record_dir,
            dir,
        }
    }

    /// Waits until `frames` more op 3s fit the gateway's budget (five in 20 s per
    /// connection, the sixth dropped silently), as the store counts it (#1154): nothing held
    /// and room for `frames` that show or change. The store never loses a frame to the
    /// budget now: what does not fit waits for the window and goes then. The steps of this
    /// run follow one another faster than a person would and each asserts that its frame
    /// goes at once (or with the pace), which a frame waiting for the window would not; the
    /// wait keeps those assertions about the step, not about the budget. The store's count is
    /// the conservative one (its margin, and the slot it keeps for removals), so the server
    /// always has the room too.
    async fn room_for(&self, frames: usize) {
        wait_until("room in the op 3 budget", || {
            let app = self.handle.snapshot();
            !op3_held(&app) && op3_room(&app) >= frames
        })
        .await;
    }

    /// Waits until the server has every presence the store has sent so far: the last one on
    /// the wire (op 3, or Identify's) is the store's last, and the server took or dropped
    /// every op 3 sent. Returns how many op 3s it has. A count read before that may miss a
    /// frame still on its way (#1169: the first op 3 after `READY`).
    async fn settled(&self) -> usize {
        let presence = self.presence();
        wait_until("the presences sent so far reach the server", || {
            let Some(last) = self.handle.snapshot().presence.me.last_sent.clone() else {
                return presence.ops().is_empty();
            };
            let mut last = serde_json::to_value(&last).expect("a presence");
            // As the recording keeps it: the game struck out.
            flaxative::record::redact(&mut last);
            let sent = self.sent();
            let recorded = sent.iter().filter(|sent| sent.op == 3).count();
            sent.last().map(|sent| &sent.presence) == Some(&last)
                && presence.ops().len() + presence.op3_dropped() == recorded
        })
        .await;
        presence.ops().len()
    }

    async fn act(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        self.wait_long(what, STEP, condition).await
    }

    async fn wait_long(
        &self,
        what: &str,
        limit: Duration,
        condition: impl Fn(&App) -> bool,
    ) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(limit, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    async fn logged_in(&self) -> AppSnapshot {
        self.wait_for("login, READY and the settings", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&GUILD)
                && app.machine.settings.is_some()
        })
        .await
    }

    /// Moves the games clock one scan period on and lets the thread scan.
    fn scan(&self) {
        self.clock.0.fetch_add(SCAN_PLAYING_MS, Ordering::SeqCst);
        self.waker.tick();
        self.waker.sync();
    }

    /// The detector sees `games` from now on; one scan, and the store has counted them.
    async fn run_games(&self, games: Vec<SeenGame>, what: &str) -> AppSnapshot {
        self.games.set_games(games.clone());
        self.scan();
        let keys: Vec<GameKey> = games.into_iter().map(|game| game.key).collect();
        self.wait_for(what, |app| {
            app.machine
                .games
                .running
                .iter()
                .map(|running| running.game.key.clone())
                .collect::<Vec<_>>()
                == keys
        })
        .await
    }

    async fn games(&self, action: GamesAction) {
        self.act(UserAction::Games(action)).await;
    }

    async fn setting(&self, change: GamesSettingChange) {
        self.games(GamesAction::Set(change)).await;
        self.wait_for("the setting is stored", |app| {
            app.machine.settings.as_ref().is_some_and(|settings| {
                let mut games = (*settings.games).clone();
                games.apply(change);
                games == *settings.games
            })
        })
        .await;
    }

    fn presence(&self) -> fluxer_devserver::PresenceWatch {
        self.handle
            .devserver_presence()
            .expect("the devserver runs")
    }

    /// Every op 3 the server received, in order.
    fn ops(&self) -> Vec<Value> {
        self.presence().ops()
    }

    /// Waits until the server has received more than `seen` op 3s; the first new one.
    async fn op3_after(&self, seen: usize, limit: Duration, what: &str) -> Value {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            if let Some(op) = self.ops().get(seen) {
                return op.clone();
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for an op 3: {what}; sent: {:?}; received: {:?}",
                self.sent(),
                self.ops()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// No op 3 after the first `seen` for a while.
    async fn no_op3(&self, seen: usize, what: &str) {
        tokio::time::sleep(QUIET).await;
        let ops = self.ops();
        assert_eq!(
            ops.len(),
            seen,
            "an op 3 that nothing caused: {what}: {ops:?}"
        );
    }

    /// The presences the client sent, in order: Identify's `presence` (op 2) and every op 3,
    /// each with the time since recording started.
    fn sent(&self) -> Vec<Sent> {
        sent_presences(&self.record_dir)
    }

    fn rest(&self) -> Vec<Value> {
        jsonl(&self.record_dir.join(flaxative::record::REST_FILE))
    }

    /// The writes of the account's settings so far.
    fn settings_writes(&self) -> Vec<Value> {
        self.rest()
            .into_iter()
            .filter(|exchange| {
                exchange["method"] == "PATCH"
                    && exchange["path"]
                        .as_str()
                        .is_some_and(|path| path.ends_with("/users/@me/settings"))
            })
            .collect()
    }

    async fn shutdown(self) -> (PathBuf, tempfile::TempDir, fluxer_devserver::PresenceWatch) {
        let presence = self.presence();
        self.waker.sync();
        self.handle.shutdown().await;
        (self.record_dir, self.dir, presence)
    }
}

/// One presence the client sent.
#[derive(Clone, Debug)]
struct Sent {
    at_ms: u64,
    op: u64,
    presence: Value,
}

/// The complete lines of a recording file. The recorder may be writing the last one while
/// the test reads (#1169: "EOF while parsing a string"), so a line counts once its newline is
/// there.
fn jsonl(path: &Path) -> Vec<Value> {
    let mut bytes = std::fs::read(path).unwrap_or_default();
    let complete = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    bytes.truncate(complete);
    String::from_utf8(bytes)
        .expect("UTF-8 lines")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("a JSON line"))
        .collect()
}

fn sent_presences(record_dir: &Path) -> Vec<Sent> {
    jsonl(&record_dir.join(flaxative::record::GATEWAY_FILE))
        .into_iter()
        .filter(|line| line["dir"] == "send")
        .filter_map(|line| {
            let op = line["frame"]["op"].as_u64()?;
            let presence = match op {
                2 => line["frame"]["d"]["presence"].clone(),
                3 => line["frame"]["d"].clone(),
                _ => return None,
            };
            Some(Sent {
                at_ms: line["at_ms"].as_u64().unwrap_or(0),
                op,
                presence,
            })
        })
        .collect()
}

/// The game a presence shows: `None` for `[]`; panics on anything else than `[]` or one entry
/// of type 0.
fn shown(presence: &Value) -> Option<Value> {
    let activities = presence["activities"]
        .as_array()
        .unwrap_or_else(|| panic!("no activities in {presence}"));
    match activities.as_slice() {
        [] => None,
        [entry] => {
            assert_eq!(entry["type"], 0, "{presence}");
            Some(entry.clone())
        }
        _ => panic!("more than one activity: {presence}"),
    }
}

/// Across a run: frames that show or change the game are at least the pace apart (on the
/// recording's clock), and the recording and the server saw the same op 3s.
fn assert_paced(record: &[Sent], ops: &[Value]) {
    let recorded: Vec<&Sent> = record.iter().filter(|sent| sent.op == 3).collect();
    assert_eq!(
        recorded.len(),
        ops.len(),
        "every op 3 sent reached the server"
    );
    let mut last: Option<Value> = None;
    let mut last_show_ms: Option<u64> = None;
    // `last` came from an Identify, whose recorded copy has the game's name struck out.
    let mut last_identified = false;
    let mut op3 = ops.iter();
    for sent in record {
        if sent.presence.is_null() {
            // The first Identify, before the settings: no presence at all.
            continue;
        }
        // The server's copy names the game; the recording's does not.
        let presence = if sent.op == 3 {
            op3.next().expect("an op 3").clone()
        } else {
            sent.presence.clone()
        };
        let game = shown(&presence);
        let game_name = game.as_ref().map(|game| game["name"].clone());
        let last_name = last.as_ref().map(|game| game["name"].clone());
        let changes = game.is_some()
            && sent.op == 3
            // The op 3 after READY (#1154) repeats what Identify carried: only its start can
            // tell them apart.
            && ((game_name != last_name && !last_identified)
                || game.as_ref().map(|game| game.get("started_at").cloned())
                    != last.as_ref().map(|game| game.get("started_at").cloned()));
        if changes {
            if let Some(at) = last_show_ms {
                assert!(
                    sent.at_ms + RECORD_SLACK_MS >= at + PACE_MS,
                    "a show {} ms after the previous one: {:?}",
                    sent.at_ms - at,
                    record
                        .iter()
                        .map(|sent| (sent.op, sent.at_ms, shown_count(&sent.presence)))
                        .collect::<Vec<_>>()
                );
            }
            last_show_ms = Some(sent.at_ms);
        }
        if sent.op == 3 || game.is_some() {
            last_identified = sent.op != 3;
            last = game;
        }
    }
}

/// How many activities a recorded presence carries; `None` without the key.
fn shown_count(presence: &Value) -> Option<usize> {
    presence
        .get("activities")
        .and_then(Value::as_array)
        .map(Vec::len)
}

fn row_of(app: &App, user: Snowflake) -> Option<RowLine> {
    status_popout::row_line(app, user)
}

fn friend_row(app: &App, user: Snowflake) -> Option<RowLine> {
    let row = friends_page(app)
        .sections
        .into_iter()
        .flat_map(|section| section.rows)
        .find(|row| row.user == user)
        .expect("the friend's row");
    status_popout::friend_line(app, &row)
}

fn voice_row_activity(app: &App, user: Snowflake) -> Option<String> {
    voice_participants::channel(app, HANGOUT, &voice_participants::State::default())
        .participants
        .into_iter()
        .find(|participant| participant.user_id == user)
        .and_then(|participant| participant.activity)
}

fn own_note(app: &App) -> Option<&'static str> {
    user_area::own_line(app).expect("the own line").note
}

fn connected(app: &App) -> bool {
    matches!(app.voice.connection, VoiceConnection::Connected { .. })
}

fn detect(on: bool) -> UserAction {
    UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(on)))
}

fn draft(text: &str) -> CustomStatusDraft {
    CustomStatusDraft {
        text: text.to_owned(),
        emoji: None,
        clear_after: None,
    }
}

// ---- the server with game activity --------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines, reason = "one session, step by step")]
async fn the_whole_feature_on_a_server_with_game_activity() {
    let rig = Rig::start("activity", true);
    let app = rig.logged_in().await;
    assert!(
        app.session.presence_activities,
        "the server has the capability"
    );

    // ---- detection off: nothing scans through ten minutes; the frames carry `[]` ----------
    rig.games.set_games(vec![quest()]);
    for _ in 0..60 {
        rig.scan();
    }
    assert!(
        !rig.waker.is_started(),
        "no games thread while detection is off"
    );
    assert_eq!(rig.games.scans(), 0, "no scan while detection is off");
    let identify = rig
        .sent()
        .into_iter()
        .find(|sent| sent.op == 2)
        .expect("Identify was recorded");
    // The first Identify goes before the settings are loaded: it carries no presence at all
    // (as before game activity), or one with `[]`; never a game.
    assert!(
        identify.presence.is_null() || identify.presence["activities"] == json!([]),
        "{identify:?}"
    );
    for op in rig.ops() {
        assert_eq!(op["activities"], json!([]), "{op}");
    }

    // ---- the notice; "Set up" opens the section ------------------------------------------
    assert!(
        status_popout::game_notice(&app).is_some(),
        "the notice is shown"
    );
    let mut popout = status_popout::State::default();
    for action in status_popout::update(&mut popout, status_popout::Message::GameNoticeSetUp, &app)
    {
        rig.act(action).await;
    }
    let app = rig
        .wait_for("Privacy & safety is open and the notice answered", |app| {
            app.ui.settings == Some(SettingsTab::PrivacySafety)
                && app
                    .machine
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.games.notice_seen)
        })
        .await;
    assert!(status_popout::game_notice(&app).is_none());
    rig.act(UserAction::CloseSettings).await;

    // ---- detection on: scans start --------------------------------------------------------
    rig.games.set_games(Vec::new());
    let ops_before = rig.settled().await;
    let writes_before = rig.settings_writes().len();
    let custom_before = rig.ops().last().map(|op| op["custom_status"].clone());
    rig.act(detect(true)).await;
    rig.wait_for("the detector is ready", |app| {
        app.machine.games.availability == GamesAvailability::Ready
    })
    .await;
    assert!(rig.waker.is_started());
    // The thread says it is ready before its first scan, which needs no tick of the clock.
    wait_until("the first scan", || rig.games.scans() > 0).await;
    assert_eq!(rig.games.scans(), 1, "one scan at once");

    // ---- "Example Quest" seen once: the line and one op 3 (#1549: one scan is enough) -------
    rig.games.set_games(vec![quest()]);
    rig.scan();
    let app = rig
        .wait_for("the own line", |app| user_area::own_line(app).is_some())
        .await;
    let line = user_area::own_line(&app).expect("the own line");
    assert_eq!(line.name, QUEST);
    assert_eq!(line.note, None, "shown to others");
    let op = rig
        .op3_after(ops_before, AT_ONCE, "the game is shown")
        .await;
    let game = shown(&op).expect("the game");
    assert_eq!(game["name"], QUEST);
    assert!(game["started_at"].is_u64(), "{op}");
    assert_eq!(
        Some(op["custom_status"].clone()),
        custom_before,
        "custom status as it was"
    );
    rig.no_op3(ops_before + 1, "the game shown once").await;
    assert_eq!(
        rig.settings_writes().len(),
        writes_before,
        "the account's settings are not written"
    );
    let published = rig.presence().published();
    assert!(
        published
            .last()
            .is_some_and(|presence| presence["activities"][0]["name"] == QUEST),
        "the server publishes the game"
    );

    // ---- an hour with nothing changing: no op 3 ------------------------------------------
    let ops_now = rig.ops().len();
    let scans_now = rig.games.scans();
    for _ in 0..360 {
        rig.scan();
    }
    assert_eq!(rig.games.scans(), scans_now + 360, "the scans went on");
    rig.no_op3(ops_now, "an hour of the same game").await;

    // ---- the other members' games ---------------------------------------------------------
    // Forked is opened: its member list (op 14) brings the members' presences.
    rig.act(UserAction::SelectGuild(Some(GUILD))).await;
    rig.act(UserAction::SelectChannel(GENERAL)).await;
    let app = rig
        .wait_for("the members' presences", |app| {
            [GRACE, HEDY, LINUS, RELAY]
                .iter()
                .all(|user| app.presence.status(*user) != UserStatus::Offline)
        })
        .await;
    assert_eq!(
        row_of(&app, GRACE),
        Some(RowLine::Playing("Example Racer".to_owned())),
        "the game takes the line of a member without a custom status"
    );
    match row_of(&app, HEDY) {
        Some(RowLine::Custom { status, game }) => {
            assert_eq!(status.text.as_deref(), Some("heads down"));
            assert_eq!(
                game.as_deref(),
                Some("Example Farm"),
                "the icon names the game"
            );
        }
        other => panic!("hedy's row: {other:?}"),
    }
    assert!(
        matches!(
            row_of(&app, LINUS),
            Some(RowLine::Custom { game: None, .. })
        ),
        "a custom status alone is unchanged"
    );
    assert_eq!(
        row_of(&app, RELAY),
        None,
        "an unknown activity type shows nothing"
    );
    assert_eq!(
        voice_row_activity(&app, HEDY).as_deref(),
        Some("Example Farm")
    );
    assert_eq!(
        voice_row_activity(&app, GRACE).as_deref(),
        Some("Example Racer")
    );
    let card = profile_popout::activity_card(&app, HEDY).expect("hedy's card");
    assert_eq!(card.name, "Example Farm");
    assert!(card.time.is_some(), "a counter from the start");
    // The counters count on the store's clock, once a second (the fixtures' starts may lie
    // ahead of this machine's clock, where a counter stands at 0:00: the own line's start is
    // the games clock's, now).
    let first = user_area::own_line(&app).expect("the own line").counter;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let later = user_area::own_line(&rig.handle.snapshot())
        .expect("the own line")
        .counter;
    assert_ne!(first, later, "the counter moves with the clock");
    assert!(
        profile_popout::activity_card(&app, GRACE).is_some_and(|card| card.time.is_none()),
        "no time without a start"
    );
    // Three seconds in, ada turns dnd with a custom status and plays without a time.
    let app = rig
        .wait_for("ada's PRESENCE_UPDATE", |app| {
            app.presence.status(ADA) == UserStatus::Dnd
        })
        .await;
    let ada = row_of(&app, ADA);
    assert!(
        matches!(&ada, Some(RowLine::Custom { game: Some(game), .. }) if game == QUEST),
        "{ada:?}"
    );
    assert_eq!(
        status_popout::dm_line(&app, DM_ADA),
        ada,
        "the DM row as the member row"
    );
    rig.act(UserAction::OpenFriends(FriendsTab::All)).await;
    let app = rig
        .wait_for("the friends page", |app| {
            friends_page(app)
                .sections
                .iter()
                .any(|section| !section.rows.is_empty())
        })
        .await;
    assert_eq!(
        friend_row(&app, ADA),
        ada,
        "the friends row as the member row"
    );
    assert_eq!(voice_row_activity(&app, ADA).as_deref(), Some(QUEST));
    let log = log_text();
    for line in log
        .lines()
        .filter(|line| line.contains(" WARN ") || line.contains("ERROR"))
    {
        assert!(
            !line.contains("activit") && !line.contains("presence"),
            "a presence logged above debug: {line}"
        );
    }

    // ---- another session of the account sends a presence without the key ----------------
    let ops_now = rig.ops().len();
    rig.presence()
        .run(&ActivityStep::OtherSessionPresence {
            session: "phone".to_owned(),
            presence: json!({ "status": "online", "afk": false, "mobile": true }),
        })
        .expect("the step runs");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        rig.presence()
            .published()
            .last()
            .is_some_and(|presence| presence["activities"][0]["name"] == QUEST),
        "the published game stays"
    );
    rig.no_op3(ops_now, "another session's presence").await;

    // ---- a custom status by hand: the frame carries it and the game -----------------------
    rig.room_for(2).await;
    let ops_now = rig.ops().len();
    rig.act(UserAction::SetCustomStatus(Some(draft("raiding"))))
        .await;
    let op = rig.op3_after(ops_now, AT_ONCE, "the custom status").await;
    assert_eq!(op["custom_status"]["text"], "raiding");
    assert_eq!(shown(&op).expect("the game")["name"], QUEST);
    rig.act(UserAction::SetCustomStatus(None)).await;
    let op = rig
        .op3_after(ops_now + 1, AT_ONCE, "the custom status cleared")
        .await;
    assert!(op["custom_status"].is_null(), "{op}");
    assert_eq!(shown(&op).expect("the game")["name"], QUEST);

    // ---- "Don't show Example Quest": a clear at once; "Only you can see this" -------------
    let app = rig.handle.snapshot();
    let mut state = status_popout::State::default();
    status_popout::update(
        &mut state,
        status_popout::Message::ActivityMenu(iced::Rectangle::default()),
        &app,
    );
    let hide = status_popout::update(
        &mut state,
        status_popout::Message::Activity(ActivityItem::DontShow),
        &app,
    );
    rig.room_for(2).await;
    let ops_now = rig.ops().len();
    for action in hide {
        rig.act(action).await;
    }
    let op = rig
        .op3_after(ops_now, AT_ONCE, "the hidden game is cleared")
        .await;
    assert_eq!(shown(&op), None);
    let app = rig
        .wait_for("the line says why", |app| {
            user_area::own_line(app).is_some_and(|line| line.note.is_some())
        })
        .await;
    assert_eq!(own_note(&app), Some(user_area::ONLY_YOU));

    // ---- shown again: not sooner than the pace after the last show ------------------------
    let quest_key = GameKey::Steam(QUEST_APP);
    let ops_now = rig.ops().len();
    rig.games(GamesAction::Unhide(quest_key.clone())).await;
    let op = rig.op3_after(ops_now, PACED, "the game is back").await;
    assert_eq!(shown(&op).expect("the game")["name"], QUEST);

    // ---- hide, show, hide within two seconds: one clear and no show -----------------------
    rig.room_for(2).await;
    let ops_now = rig.ops().len();
    rig.games(GamesAction::Hide(quest_key.clone())).await;
    rig.op3_after(ops_now, AT_ONCE, "the clear").await;
    rig.games(GamesAction::Unhide(quest_key.clone())).await;
    rig.games(GamesAction::Hide(quest_key.clone())).await;
    // Past the pace of the show before: the held-back show, had it been kept, would be sent.
    tokio::time::sleep(Duration::from_millis(PACE_MS + 1000)).await;
    let ops = rig.ops();
    assert_eq!(
        ops.len(),
        ops_now + 1,
        "exactly one frame: {:?}",
        &ops[ops_now..]
    );
    assert_eq!(shown(&ops[ops_now]), None);
    // Shown: the pace has passed, so at once.
    rig.games(GamesAction::Unhide(quest_key.clone())).await;
    let op = rig.op3_after(ops_now + 1, AT_ONCE, "shown again").await;
    assert_eq!(shown(&op).expect("the game")["name"], QUEST);

    // ---- "Show how long I've been playing" off and on ------------------------------------
    rig.room_for(2).await;
    let ops_now = rig.ops().len();
    rig.setting(GamesSettingChange::ShowElapsed(false)).await;
    let op = rig
        .op3_after(ops_now, PACED, "the game without a time")
        .await;
    let game = shown(&op).expect("the game");
    assert_eq!(game["name"], QUEST);
    assert!(game.get("started_at").is_none_or(Value::is_null), "{op}");
    rig.setting(GamesSettingChange::ShowElapsed(true)).await;
    let op = rig
        .op3_after(ops_now + 1, PACED, "the game with its time")
        .await;
    assert!(shown(&op).expect("the game")["started_at"].is_u64(), "{op}");

    // ---- invisible: a clear at once; online: the game back -------------------------------
    rig.room_for(3).await;
    let ops_now = rig.ops().len();
    rig.act(UserAction::SetStatus {
        status: UserStatus::Invisible,
        duration: None,
    })
    .await;
    let op = rig.op3_after(ops_now, AT_ONCE, "invisible").await;
    assert_eq!(op["status"], "invisible");
    assert_eq!(shown(&op), None);
    let app = rig
        .wait_for("the line says invisible", |app| {
            user_area::own_line(app).is_some_and(|line| line.note.is_some())
        })
        .await;
    assert_eq!(own_note(&app), Some(user_area::NOT_WHILE_INVISIBLE));
    assert!(matches!(
        rules::broadcast(&app, app.notif_settings.now()),
        rules::Broadcast::Not(Why::Invisible)
    ));
    rig.act(UserAction::SetStatus {
        status: UserStatus::Online,
        duration: None,
    })
    .await;
    let op = rig.op3_after(ops_now + 1, AT_ONCE, "online").await;
    assert_eq!(op["status"], "online");
    let ops_now = rig.ops().len();
    if shown(&op).is_none() {
        let op = rig
            .op3_after(ops_now, PACED, "the game after invisible")
            .await;
        let game = shown(&op).unwrap_or_else(|| {
            panic!(
                "the game after invisible: {op}; sent: {:?}; received: {:?}",
                rig.sent(),
                rig.ops()
            )
        });
        assert_eq!(game["name"], QUEST);
    }

    // ---- a game added by hand -------------------------------------------------------------
    rig.games.set_candidates(vec![Candidate {
        exe: CANDIDATE_EXE.to_owned(),
        started: None,
    }]);
    rig.games(GamesAction::OpenAddDialog).await;
    rig.wait_for("the candidates", |app| {
        app.machine.games.candidates.len() == 1
    })
    .await;
    assert_eq!(rig.games.candidate_calls(), 1, "candidates asked once");
    rig.games(GamesAction::Add(
        AddedGame::new(ADDED_EXE, ADDED).expect("an added game"),
    ))
    .await;
    rig.wait_for("the dialog closed", |app| {
        !app.machine.games.add_dialog_open
    })
    .await;
    // The store closes the dialog as it hands the list to the games thread, which takes it
    // on its own thread.
    wait_until("the detector takes the added game", || {
        !rig.games.added().is_empty()
    })
    .await;
    assert_eq!(
        rig.games.added().len(),
        1,
        "the detector has the added game"
    );
    rig.room_for(2).await;
    let ops_now = rig.ops().len();
    let app = rig
        .run_games(vec![quest(), added_game()], "the added game is detected")
        .await;
    let added = app
        .machine
        .games
        .session_seen
        .iter()
        .find(|seen| seen.key == GameKey::Exe(ADDED_EXE.to_owned()))
        .expect("the added game was seen");
    assert_eq!(added.name, ADDED, "under the typed name");
    assert_eq!(added.source, Source::Added);
    assert_eq!(
        rig.games.candidate_calls(),
        1,
        "the scans ask for no candidates"
    );
    // The game started last is the one shown: the old one is cleared at once unless the pace
    // allows the new one already, then the new one is shown (Game activity spec §5.2).
    assert_eq!(
        rules::current(&app).map(|running| running.game.name.clone()),
        Some(ADDED.to_owned())
    );
    let mut op = rig.op3_after(ops_now, AT_ONCE, "the game changes").await;
    if shown(&op).is_none() {
        op = rig
            .op3_after(ops_now + 1, PACED, "the added game is shown")
            .await;
    }
    assert_eq!(shown(&op).expect("the game")["name"], ADDED);

    // ---- voice: the stream button ---------------------------------------------------------
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    let app = rig.wait_for("connected to Hangout", connected).await;
    let button = screenshare::quick_share_button(&app).expect("the stream button");
    assert!(format!("{button:?}").len() < 400);
    assert_eq!(
        rules::quick_share(&app).map(|share| share.name),
        Some(ADDED.to_owned())
    );

    // ---- quick share: one window of the game starts without the picker --------------------
    rig.capture.set_sources(vec![
        screen(),
        window("window:300", ADDED_PID),
        window("window:100", PID),
    ]);
    let video_before = app.machine.voice.settings.video.clone();
    let stored_before = app
        .machine
        .settings
        .as_ref()
        .map(|settings| settings.voice_settings.clone());
    rig.act(UserAction::QuickShareGame).await;
    let app = rig
        .wait_for("the game's window is shared", |app| {
            app.voice.streams.outgoing.is_published()
        })
        .await;
    assert_eq!(
        rig.capture.current_source(),
        Some(CaptureChoice::Source("window:300".to_owned())),
        "the one window of the game, without the picker"
    );
    assert!(
        matches!(share_profile(&app), ShareProfile::Game { gaming: true, .. }),
        "the gaming profile"
    );
    let rule = rig.capture.audio_rule().expect("the share has sound");
    assert_eq!(
        rule.mode,
        AudioMode::Applications(vec![
            AppMatch::Pid(ADDED_PID),
            AppMatch::Binary(ADDED_EXE.to_owned())
        ]),
        "the game's processes, then its executable"
    );
    assert_eq!(
        app.machine.voice.settings.video, video_before,
        "the stored stream settings"
    );
    assert_eq!(
        app.machine
            .settings
            .as_ref()
            .map(|settings| settings.voice_settings.clone()),
        stored_before
    );
    assert!(
        screenshare::quick_share_button(&app).is_none(),
        "not while live"
    );
    rig.act(UserAction::StopScreenShare).await;
    rig.wait_for("the share stopped", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;

    // ---- two windows of the game: the picker --------------------------------------------
    rig.capture.set_sources(vec![
        screen(),
        window("window:300", ADDED_PID),
        window("window:301", ADDED_PID),
    ]);
    rig.act(UserAction::QuickShareGame).await;
    rig.wait_for("the picker opens", |app| {
        app.voice.streams.outgoing == GoLive::Picking { switch: false }
    })
    .await;
    assert!(!rig.capture.is_running(), "no window guessed");
    rig.act(UserAction::CloseScreenSharePicker).await;
    rig.wait_for("the picker closed", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;

    // ---- the overlay: "Only while a game is running" --------------------------------------
    for change in [
        OverlaySettingChange::Enabled(true),
        OverlaySettingChange::ShowWhen(ShowWhen::GameRunning),
    ] {
        rig.act(UserAction::Overlay(OverlayAction::Set(change)))
            .await;
    }
    rig.act(UserAction::WindowFocus(false)).await;
    rig.wait_for("the overlay is wanted while the game runs", |app| {
        matches!(
            app.machine.overlay.availability,
            OverlayAvailability::Ready { .. }
        ) && visibility::wanted(app) == Verdict::Shown
    })
    .await;
    wait_until("the overlay is mapped", || rig.surface.mapped() > 0).await;

    // ---- the gateway drops: Identify carries the game -------------------------------------
    let gateway = rig.handle.devserver_gateway().expect("the devserver runs");
    let identifies = gateway.identifies();
    gateway.drop_connections(false);
    wait_until("a new Identify", || {
        gateway.identifies() > identifies && gateway.live_connections() == 1
    })
    .await;
    let identify = rig
        .sent()
        .into_iter()
        .rfind(|sent| sent.op == 2)
        .expect("the new Identify");
    let game = shown(&identify.presence).expect("Identify carries the game");
    assert_eq!(
        game["name"],
        flaxative::record::REDACTED,
        "the recording names no game"
    );
    wait_until("the server publishes the game again", || {
        rig.presence()
            .published()
            .last()
            .is_some_and(|presence| presence["activities"][0]["name"] == ADDED)
    })
    .await;

    // A new session leaves the call (the server ended the old one): once the client has seen
    // that, back in Hangout, where the overlay shows again.
    let mut snapshots = rig.handle.snapshots();
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        snapshots.wait_for(|app| !connected(app)),
    )
    .await;
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("back in Hangout with the overlay", |app| {
        connected(app) && visibility::wanted(app) == Verdict::Shown
    })
    .await;
    tokio::time::sleep(QUIET).await;
    assert!(connected(&rig.handle.snapshot()), "still in the call");

    // ---- the game ends: one clear; no stream button; the overlay goes ---------------------
    rig.room_for(1).await;
    let ops_now = rig.ops().len();
    let app = rig.run_games(Vec::new(), "the games ended").await;
    assert!(user_area::own_line(&app).is_none());
    assert!(
        screenshare::quick_share_button(&app).is_none(),
        "the stream button is gone"
    );
    assert_eq!(
        visibility::wanted(&app),
        Verdict::Hidden(HiddenBecause::NoGame)
    );
    let op = rig.op3_after(ops_now, AT_ONCE, "the clear").await;
    assert_eq!(shown(&op), None);
    rig.no_op3(ops_now + 1, "the game ended").await;
    wait_until("the overlay is unmapped", || rig.surface.mapped() == 0).await;

    // ---- the detector panics: the call goes on; the settings say unavailable --------------
    rig.games.panic_next_scan();
    rig.scan();
    let app = rig
        .wait_for("detection unavailable", |app| {
            app.machine.games.availability == GamesAvailability::Unavailable(Reason::Failed)
        })
        .await;
    assert!(connected(&app), "the call goes on");
    assert!(rig.handle.is_running(), "the client goes on");
    assert_eq!(
        game_activity::model(&app).notice,
        Some(Reason::Failed.sentence())
    );

    // ---- detection off: the thread ends ---------------------------------------------------
    rig.act(detect(false)).await;
    rig.wait_for("detection off", |app| {
        !app.machine
            .settings
            .as_ref()
            .is_some_and(|settings| settings.games.detect)
    })
    .await;
    wait_until("the games thread ended", || !rig.waker.is_started()).await;
    let scans = rig.games.scans();
    for _ in 0..4 {
        rig.scan();
    }
    assert_eq!(rig.games.scans(), scans, "no scan once off");

    // ---- on again with the game; shut down: the session's game goes -----------------------
    rig.act(UserAction::LeaveVoice).await;
    rig.games.set_games(vec![quest()]);
    rig.act(detect(true)).await;
    rig.wait_for("the detector is ready again", |app| {
        app.machine.games.availability == GamesAvailability::Ready
    })
    .await;
    rig.room_for(1).await;
    let ops_now = rig.ops().len();
    rig.scan();
    let op = rig.op3_after(ops_now, PACED, "the game once more").await;
    assert_eq!(shown(&op).expect("the game")["name"], QUEST);
    let writes = rig.settings_writes();
    let (record_dir, dir, presence) = rig.shutdown().await;
    wait_until("the session's game goes with it", || {
        presence
            .published()
            .last()
            .is_some_and(|presence| presence["activities"] == json!([]))
    })
    .await;

    // ---- across the run -------------------------------------------------------------------
    let ops = presence.ops();
    assert_eq!(
        presence.op3_dropped(),
        0,
        "no op 3 past the gateway's budget"
    );
    assert_paced(&sent_presences(&record_dir), &ops);
    for op in &ops {
        let custom = &op["custom_status"];
        assert!(
            custom.is_null() || custom["text"] == "raiding",
            "a custom status the user did not set: {op}"
        );
    }
    // The settings writes are the user's own: two custom statuses and two statuses.
    assert_eq!(writes.len(), 4, "{writes:?}");
    for write in &writes {
        let body = write["request"].as_object().expect("a JSON body");
        assert!(
            body.keys().all(|key| {
                [
                    "status",
                    "status_resets_at",
                    "status_resets_to",
                    "custom_status",
                ]
                .contains(&key.as_str())
            }),
            "{write}"
        );
    }
    // The recording and anything else the client wrote under its directory (with
    // `--devserver` the settings stay in memory unless a test asks otherwise).
    assert_files_name_nothing(dir.path());
    assert_log_names_nothing();
}

async fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + STEP;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// ---- a server without game activity -------------------------------------------------------

/// The status steps both runs take: a custom status set and cleared, invisible and online.
async fn status_steps(rig: &Rig) {
    for action in [
        UserAction::SetCustomStatus(Some(draft("raiding"))),
        UserAction::SetCustomStatus(None),
        UserAction::SetStatus {
            status: UserStatus::Invisible,
            duration: None,
        },
        UserAction::SetStatus {
            status: UserStatus::Online,
            duration: None,
        },
    ] {
        rig.room_for(1).await;
        let before = rig.ops().len();
        rig.act(action).await;
        rig.op3_after(before, AT_ONCE, "a status step").await;
    }
}

/// The op 3s of a run on `activity_unsupported` with detection off and only the status steps.
async fn ops_without_games() -> Vec<Value> {
    let rig = Rig::start("activity_unsupported", false);
    rig.logged_in().await;
    tokio::time::sleep(QUIET).await;
    status_steps(&rig).await;
    tokio::time::sleep(QUIET).await;
    let (_, _, presence) = rig.shutdown().await;
    presence.ops()
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines, reason = "one session, step by step")]
async fn nothing_is_sent_to_a_server_without_game_activity() {
    let without = ops_without_games().await;

    let rig = Rig::start("activity_unsupported", false);
    let app = rig.logged_in().await;
    assert!(!app.session.presence_activities);

    // The settings say so; the sharing switch is disabled; no notice.
    let model = game_activity::model(&app);
    assert!(!model.supported);
    assert_eq!(
        model.unsupported_note,
        Some(game_activity::UNSUPPORTED_NOTE)
    );
    assert!(!model.share_enabled, "the sharing switch is disabled");
    assert!(status_popout::game_notice(&app).is_none(), "no notice");

    // Detection on and a game running: the own line says the server does not support it.
    rig.act(detect(true)).await;
    rig.wait_for("the detector is ready", |app| {
        app.machine.games.availability == GamesAvailability::Ready
    })
    .await;
    let app = rig.run_games(vec![quest()], "the game runs").await;
    assert_eq!(own_note(&app), Some(user_area::UNSUPPORTED_SERVER));
    tokio::time::sleep(QUIET).await;

    // Quick share without an in-app picker asks the system's dialog directly; the overlay
    // rule works.
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    let app = rig.wait_for("connected to Hangout", connected).await;
    assert!(
        screenshare::quick_share_button(&app).is_some(),
        "the stream button"
    );
    rig.act(UserAction::QuickShareGame).await;
    rig.wait_for("the system's dialog is asked", |app| {
        matches!(
            app.voice.streams.outgoing,
            GoLive::Starting { .. } | GoLive::Live { .. }
        )
    })
    .await;
    wait_until("the capture runs on the system's choice", || {
        rig.capture.current_source() == Some(CaptureChoice::SystemPicker)
    })
    .await;
    rig.act(UserAction::StopScreenShare).await;
    rig.wait_for("the share stopped", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    for change in [
        OverlaySettingChange::Enabled(true),
        OverlaySettingChange::ShowWhen(ShowWhen::GameRunning),
    ] {
        rig.act(UserAction::Overlay(OverlayAction::Set(change)))
            .await;
    }
    rig.act(UserAction::WindowFocus(false)).await;
    rig.wait_for("the overlay is wanted while the game runs", |app| {
        visibility::wanted(app) == Verdict::Shown
    })
    .await;
    rig.act(UserAction::LeaveVoice).await;
    rig.wait_for("left", |app| !connected(app)).await;

    // The same status steps as the run without games, with the game running.
    status_steps(&rig).await;
    rig.run_games(Vec::new(), "the game ended").await;
    tokio::time::sleep(QUIET).await;
    let (record_dir, _dir, presence) = rig.shutdown().await;

    // No frame of the run has the key, and the op 3s are those of the run without games.
    let record = sent_presences(&record_dir);
    assert!(
        record.iter().any(|sent| sent.op == 2),
        "Identify was recorded"
    );
    for sent in &record {
        assert!(
            sent.presence.get("activities").is_none(),
            "a frame with the key: {sent:?}"
        );
    }
    assert_eq!(
        presence.ops(),
        without,
        "the frames of the run without games"
    );
    assert_files_name_nothing(&record_dir);
    assert_log_names_nothing();
}

// ---- the switches and the hard rule --------------------------------------------------------

/// `cargo xtask ci` forbids game detection in every test it runs, and under the switch the
/// system's detector reads nothing: it is refused before a back end is opened.
#[test]
fn the_ci_forbids_detection_and_the_system_detector_reads_nothing() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let xtask = std::fs::read_to_string(root.join("xtask/src/main.rs")).expect("xtask");
    assert!(xtask.contains("const GAMES_FORBID_ENV: &str = \"FLUXER_GAMES_FORBID\";"));
    assert!(xtask.contains(".env(GAMES_FORBID_ENV, \"1\")"));
    if std::env::var_os("FLUXER_XTASK_NESTED").is_some() {
        assert!(forbidden(), "cargo xtask ci sets FLUXER_GAMES_FORBID=1");
    }
    if !forbidden() {
        // Never ask the system's detector outside the switch: it would read this machine.
        eprintln!("FLUXER_GAMES_FORBID is not set: the system detector is not asked");
        return;
    }
    match system_games(&GamesOptions::default()) {
        Err(Unavailable::Forbidden) => {}
        Err(other) => panic!("refused, but not by the switch: {other:?}"),
        Ok(_) => panic!("a detector was made under FLUXER_GAMES_FORBID"),
    }
}

/// The hard rule (spec §12): nothing in the games modules of the core, the platform, the UI
/// and the app, nor the probe, names an API that reads or changes another process; the one
/// `OpenProcess` asks for limited query access, as a constant.
#[test]
fn games_modules_name_nothing_that_touches_another_process() {
    const FORBIDDEN: [&str; 13] = [
        "PROCESS_VM",
        "PROCESS_ALL_ACCESS",
        "ReadProcessMemory",
        "WriteProcessMemory",
        "CreateRemoteThread",
        "SetWindowsHookEx",
        "SetWinEventHook",
        "TH32CS_SNAPMODULE",
        "ptrace",
        "process_vm_",
        "/mem",
        "/maps",
        "LD_PRELOAD",
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let places = [
        "crates/flaxative-core/src/games",
        "crates/flaxative-platform/src/games",
        "crates/flaxative-platform/examples/game_probe.rs",
        "crates/flaxative-ui/src/screens/settings/game_activity.rs",
        "apps/flaxative/src/games_rt.rs",
    ];
    let mut read = 0;
    let mut open_process = Vec::new();
    for place in places {
        let path = root.join(place);
        let files = if path.is_dir() {
            files_under(&path)
        } else {
            vec![(path.clone(), std::fs::read(&path).expect(place))]
        };
        assert!(!files.is_empty(), "{place} has files");
        for (file, bytes) in files {
            if file.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            for name in FORBIDDEN {
                assert!(!text.contains(name), "{} names {name}", file.display());
            }
            // `PROCESS_QUERY_INFORMATION` as a whole word (the limited right contains it).
            for (at, _) in text.match_indices("PROCESS_QUERY_INFORMATION") {
                let next = text[at + "PROCESS_QUERY_INFORMATION".len()..]
                    .chars()
                    .next();
                assert!(
                    next.is_some_and(|next| next.is_alphanumeric() || next == '_'),
                    "{} names PROCESS_QUERY_INFORMATION",
                    file.display()
                );
            }
            for (at, _) in text.match_indices("OpenProcess(") {
                open_process.push((file.clone(), at));
            }
            read += 1;
        }
    }
    assert!(read >= 15, "the games modules were read ({read})");
    assert_eq!(
        open_process.len(),
        1,
        "one OpenProcess call in the games modules: {open_process:?}"
    );
    let windows =
        std::fs::read_to_string(root.join("crates/flaxative-platform/src/games/windows.rs"))
            .expect("the Windows back end");
    assert!(windows.contains("OpenProcess(ACCESS, false, pid)"));
    assert!(
        windows
            .contains("const ACCESS: PROCESS_ACCESS_RIGHTS = PROCESS_QUERY_LIMITED_INFORMATION;")
    );
    assert_eq!(
        flaxative_platform::games::windows::IMAGE_PATH_ACCESS,
        0x1000
    );
}
