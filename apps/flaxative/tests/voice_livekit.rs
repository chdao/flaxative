//! The application's real voice path end to end: the runtime with the `LiveKitRoom` (what a
//! release build joins with) and the virtual `NullHost`, against the in-process fixture
//! gateway (`fixtures/scenarios/basic.toml`) whose `VOICE_SERVER_UPDATE` points at a local
//! `livekit-server --dev` behind a `/livekit` path-prefix proxy, as on the instance.
//!
//! Every earlier app test joined the scripted `FakeRoom`, which connects at once; this one
//! is what catches what only a real media server does (Voice spec §11 "Whole app").
//!
//! Like the interop tests of `flaxative-voice`, it is `#[ignore]`d and does nothing unless
//! `FLUXER_LIVEKIT_TESTS=1`; `cargo xtask ci` starts the server and runs it when that is set.
//! By hand:
//!
//! ```text
//! tools/livekit-test-server.sh &
//! FLUXER_LIVEKIT_TESTS=1 cargo test -p flaxative --test voice_livekit -- --ignored
//! ```

#![cfg(feature = "devserver")]

#[path = "../../../crates/flaxative-voice/tests/support/livekit_server.rs"]
mod livekit_server;

use std::time::{Duration, Instant};

use flaxative::{
    AppSnapshot, CameraBackend, CaptureBackend, Config, Handle, Runtime, VoiceBackend,
};
use flaxative_audio::{Chime, Direction, NullControl, NullHost};
use flaxative_capture::camera::CameraDevice;
use flaxative_capture::camera::fake::{FakeCameraControl, capture_card_usb3_modes};
use flaxative_capture::fake::FakeCaptureControl;
use flaxative_core::voice::VoiceConnection;
use flaxative_core::voice::details::{DetailsTarget, TrackStats};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::LiveKitRoom;
use fluxer_proto::Snowflake;
use livekit_api::access_token::VideoGrants;
use livekit_server::{access_token, server};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

const ENABLE_ENV: &str = "FLUXER_LIVEKIT_TESTS";
/// The path the instance's reverse proxy serves the media server under.
const PREFIX: &str = "/livekit";

/// The signed-in user of `fixtures/gateway/ready.json` and the voice channel of "Forked".
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

/// From the click to "Voice connected" on loopback.
///
/// What the join is made of here: op 4 and its answer over the loopback gateway (a few ms),
/// the signalling WebSocket and its join response, ICE and DTLS between two processes on
/// 127.0.0.1, and the microphone's `AddTrack` round trip. Measured on the developer machine:
/// 180–410 ms (the high end while the WebRTC runtime was still being made on another core).
/// The code before this test paid for making the WebRTC runtime on every join, 700 ms to
/// 1.2 s on the same machine; a second connection attempt or any of the SDK's fallbacks (5 s
/// and up) is far beyond. 1 s leaves a loaded CI runner more than twice the room it needs.
/// That the runtime is made once is also checked exactly, in the log.
const JOIN_BOUND: Duration = Duration::from_secs(1);

/// How long the self-join chime may take to reach the loudspeaker once connected. The
/// original gives it 1500 ms to start; the virtual device plays in real time.
const CHIME_BOUND: Duration = Duration::from_millis(1500);

const STEP: Duration = Duration::from_secs(30);

fn enabled() -> bool {
    let enabled = std::env::var(ENABLE_ENV).is_ok_and(|value| value == "1");
    if !enabled {
        eprintln!("skipped: {ENABLE_ENV} is not 1");
    }
    enabled
}

// ---------------------------------------------------------------------------
// The reverse proxy (as in `crates/flaxative-voice/tests/livekit_interop.rs`)
// ---------------------------------------------------------------------------

/// Serves the test server under [`PREFIX`] only; 404 for everything else.
struct Proxy {
    port: u16,
    task: JoinHandle<()>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Proxy {
    async fn start() -> Self {
        let upstream = server()
            .trim_start_matches("ws://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_owned();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind proxy");
        let port = listener.local_addr().expect("proxy address").port();
        let task = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                tokio::spawn(serve(client, upstream.clone()));
            }
        });
        Self { port, task }
    }

    /// The endpoint `VOICE_SERVER_UPDATE` names, as the instance's does (`https://…/livekit`).
    fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}{PREFIX}", self.port)
    }
}

async fn serve(mut client: TcpStream, upstream: String) {
    let mut head = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        match client.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => head.extend_from_slice(&buffer[..read]),
        }
        if head.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
        if head.len() > 256 * 1024 {
            return;
        }
    }
    let Some(line_end) = head.windows(2).position(|window| window == b"\r\n") else {
        return;
    };
    let line = String::from_utf8_lossy(&head[..line_end]).into_owned();
    let mut parts = line.splitn(3, ' ');
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        return;
    };
    let Some(inner) = target
        .strip_prefix(PREFIX)
        .filter(|rest| rest.starts_with('/'))
    else {
        let _ = client
            .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .await;
        return;
    };
    let Ok(mut server) = TcpStream::connect(&upstream).await else {
        return;
    };
    let request_line = format!("{method} {inner} {version}");
    if server.write_all(request_line.as_bytes()).await.is_err()
        || server.write_all(&head[line_end..]).await.is_err()
    {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
}

// ---------------------------------------------------------------------------
// The client
// ---------------------------------------------------------------------------

/// The signed-in user's LiveKit identity in these tests.
fn own_identity() -> String {
    // The identity the instance gives: `user_<user id>_<connection id>`. The devserver hands
    // out one token for every join, so the connection id here is made up.
    format!("user_{}_e2e-join", CHARLIE.0)
}

fn token(room: &str) -> String {
    access_token()
        .with_identity(&own_identity())
        .with_grants(VideoGrants {
            room_join: true,
            room: room.to_owned(),
            ..VideoGrants::default()
        })
        .to_jwt()
        .expect("a token signed with the test key pair")
}

/// The log filter of the run: everything at `debug`, the most the LiveKit SDK's records are
/// passed on at (issue #126 asks for the SDK at its most verbose).
const LOG_FILTER: &str = "debug";

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    audio: NullControl,
    /// The access token the devserver hands out; it must never reach the log.
    token: String,
    /// Where this test's part of the process's log starts ([`take_log`]).
    log_marker: String,
    /// The LiveKit room the devserver sends the client to.
    room: String,
    proxy: Proxy,
    /// The fake cameras, when the rig has a capture card ([`start_card`]).
    cameras: Option<FakeCameraControl>,
    _dir: tempfile::TempDir,
}

/// The process's log directory. A process has one log subscriber, installed by the first
/// rig (`flaxative::logging::init`), so every test of this file logs to the same files, kept for
/// the whole run; each test reads its own part of them ([`take_log`]).
fn log_dir() -> &'static std::path::Path {
    static LOG: std::sync::OnceLock<(
        std::path::PathBuf,
        std::sync::Mutex<flaxative::logging::LogGuard>,
    )> = std::sync::OnceLock::new();
    &LOG.get_or_init(|| {
        let dir =
            std::env::temp_dir().join(format!("flaxative-voice-livekit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let guard = flaxative::logging::init(Some(LOG_FILTER), &dir);
        (dir, std::sync::Mutex::new(guard))
    })
    .0
}

/// Writes a line that marks a place in the log, and returns its text.
fn log_marker(what: &str) -> String {
    let marker = format!(
        "voice_livekit test marker {what} {}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    );
    tracing::info!("{marker}");
    marker
}

/// Everything logged since `start` (a rig's [`log_marker`]): the log between it and an end
/// marker written now, once the file writer has caught up with it (the writer keeps the
/// order in which lines were logged).
fn take_log(start: &str) -> String {
    let end = log_marker("end");
    let deadline = Instant::now() + STEP;
    loop {
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(log_dir())
            .expect("the log directory")
            .map(|entry| entry.expect("a log file").path())
            .collect();
        files.sort();
        let mut text = String::new();
        for path in files {
            text.push_str(&std::fs::read_to_string(path).expect("a readable log file"));
        }
        if let (Some(from), Some(to)) = (text.find(start), text.find(&end))
            && from < to
        {
            return text[from..to].to_owned();
        }
        assert!(Instant::now() < deadline, "the log was not written");
        std::thread::sleep(Duration::from_millis(20));
    }
}

async fn start() -> Rig {
    start_with("basic").await
}

async fn start_with(scenario: &str) -> Rig {
    start_rig(scenario, false).await
}

/// The `capture-card` scenario's machine: its card ([`CARD`], USB 3 modes) and webcam as the
/// fake cameras, the card's stereo sound ([`CARD_INPUT`], a tone on each side) and a
/// microphone picking up [`MIC_HZ`] as the virtual inputs. Nothing real is opened.
async fn start_card() -> Rig {
    start_rig("capture-card", true).await
}

async fn start_rig(scenario: &str, card: bool) -> Rig {
    let proxy = Proxy::start().await;
    let dir = tempfile::tempdir().expect("temp dir");
    log_dir();
    let log_marker = log_marker("start");
    let (host, audio) = NullHost::new();
    let backend = VoiceBackend::paced_null(LiveKitRoom::warmed_up(), host, audio.clone());
    let config = Config {
        devserver: Some(scenario.to_owned()),
        ..Config::default()
    };
    let mut runtime =
        Runtime::new(config, Paths::under(&dir.path().join("home"))).with_voice_backend(backend);
    let cameras = card.then(|| {
        audio.plug(Direction::Input, CARD_INPUT, CARD_INPUT_NAME);
        audio.set_stereo_tone(
            CARD_INPUT,
            Some([(CARD_LEFT_HZ, CARD_PEAK), (CARD_RIGHT_HZ, CARD_PEAK)]),
        );
        audio.set_tone(Some((MIC_HZ, MIC_PEAK)));
        let cameras = FakeCameraControl::new();
        cameras.set_devices(Vec::new());
        cameras.plug_with_modes(
            CameraDevice {
                id: CARD.to_owned(),
                name: CARD_NAME.to_owned(),
            },
            capture_card_usb3_modes(),
        );
        cameras.plug(CameraDevice {
            id: WEBCAM.to_owned(),
            name: WEBCAM_NAME.to_owned(),
        });
        cameras
    });
    if let Some(cameras) = &cameras {
        runtime = runtime
            .with_capture_backend(CaptureBackend::fake_with_devices(
                FakeCaptureControl::new(),
                cameras.clone(),
            ))
            .with_camera_backend(CameraBackend::fake(cameras.clone()));
    }
    let (events, _applied, handle) = runtime.start();
    wait_for(&handle, "login and READY", |app| {
        matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&FORKED)
    })
    .await;
    let room = format!(
        "fluxer-e2e-join-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    );
    let token = token(&room);
    handle
        .voice_script()
        .expect("the devserver runs")
        .set_media_server(&proxy.endpoint(), &token);
    Rig {
        events,
        handle,
        audio,
        token,
        log_marker,
        room,
        proxy,
        cameras,
        _dir: dir,
    }
}

async fn wait_for(handle: &Handle, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
    let mut snapshots = handle.snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    AppSnapshot::clone(&snapshot)
}

async fn send(rig: &Rig, action: UserAction) {
    rig.events
        .send(CoreEvent::User(action))
        .await
        .expect("the runtime is running");
}

/// Listens for a chime on the loudspeaker as its output comes in (interleaved stereo): the
/// chime is heard at the first position where the next 100 ms match the beginning of its
/// samples (the mixer plays it at the output volume, 100 %, so they match up to the soft
/// clip).
///
/// Each position is judged once. A judgement at an audible position is a 100 ms correlation,
/// ~0.2 ms in a debug build, so judging all of them again on every poll (as this did) cost
/// over a second per poll once a self-join chime's tail was in the output, and the deadline
/// was then checked against output taken before the chime played (task 9388).
struct ChimeEar {
    /// 100 ms of the chime from its first audible sample.
    window: Vec<i16>,
    energy: f64,
    played: Vec<i16>,
    /// The first position not judged yet.
    next: usize,
}

impl ChimeEar {
    fn new(chime: Chime) -> Self {
        let clip = chime.clip().expect("the chime decodes");
        let reference = clip.samples();
        // The chime's first audible sample, and 100 ms of stereo from there.
        // Rounded down to a whole stereo frame, so that left lines up with left.
        let lead = reference
            .iter()
            .position(|sample| sample.unsigned_abs() > 64)
            .expect("the chime is audible")
            & !1;
        let window = reference[lead..(lead + 9_600).min(reference.len())].to_vec();
        let energy = window.iter().map(|s| f64::from(*s).powi(2)).sum();
        Self {
            window,
            energy,
            played: Vec::new(),
            next: 0,
        }
    }

    /// Takes in what the loudspeaker played since the last call; whether the chime has been
    /// heard, now or before.
    fn hears(&mut self, output: Vec<i16>) -> bool {
        self.played.extend(output);
        let ends = self.played.len().saturating_sub(self.window.len());
        while self.next < ends {
            let start = self.next;
            if self.matches(start) {
                return true;
            }
            self.next += 2;
        }
        false
    }

    fn matches(&self, start: usize) -> bool {
        let candidate = &self.played[start..start + self.window.len()];
        if candidate[..2]
            .iter()
            .all(|sample| sample.unsigned_abs() <= 64)
        {
            return false;
        }
        let dot: f64 = candidate
            .iter()
            .zip(&self.window)
            .map(|(a, b)| f64::from(*a) * f64::from(*b))
            .sum();
        let other: f64 = candidate.iter().map(|s| f64::from(*s).powi(2)).sum();
        dot / (self.energy.sqrt() * other.sqrt()).max(1.0) > 0.95
    }
}

/// The disconnect chime is heard after the self-join chime's last notes, and output already
/// judged is not judged again on the next poll (task 9388).
#[test]
fn a_chime_is_heard_after_other_sounds_judging_each_position_once() {
    let join = Chime::UserJoin.clip().expect("the chime decodes");
    let disconnect = Chime::VoiceDisconnect.clip().expect("the chime decodes");
    let mut ear = ChimeEar::new(Chime::VoiceDisconnect);
    // 400–500 ms of the self-join chime: its audible end, then silence.
    assert!(!ear.hears(join.samples()[38_400..48_000].to_vec()));
    assert!(ear.next >= ear.played.len() - ear.window.len());
    assert!(!ear.hears(vec![0; 4_800]));
    let judged = ear.next;
    assert!(ear.hears(disconnect.samples().to_vec()));
    // Heard where it starts, after what had been judged.
    assert!(judged <= 14_400 && (14_400..14_400 + 9_600).contains(&ear.next));
}

/// Listens on the loudspeaker until `chime` is heard; panics with `missing` once output taken
/// [`CHIME_BOUND`] after `since` still does not have it. Judged by when the output was taken,
/// not by when the search ended.
async fn hear_the_chime(rig: &Rig, chime: Chime, since: Instant, missing: &str) {
    let mut ear = ChimeEar::new(chime);
    loop {
        let taken = Instant::now();
        if ear.hears(rig.audio.take_output()) {
            return;
        }
        assert!(taken.duration_since(since) < CHIME_BOUND, "{missing}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// How long the loudspeaker stays quiet before a leave ([`leave_and_hear_the_chime`]).
const QUIET: Duration = Duration::from_millis(200);

/// Waits until the loudspeaker has played nothing audible for [`QUIET`] (or plays nothing
/// at all), so that the next chime is heard alone.
async fn wait_for_quiet(rig: &Rig) {
    let deadline = Instant::now() + STEP;
    let mut last_sound = Instant::now();
    loop {
        if rig
            .audio
            .take_output()
            .iter()
            .any(|sample| sample.unsigned_abs() > 64)
        {
            last_sound = Instant::now();
        }
        if last_sound.elapsed() >= QUIET {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the loudspeaker did not fall quiet"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Clicks "Hangout" and waits for "Voice connected", then for the self-join chime on the
/// loudspeaker; returns the time from the click to "Voice connected".
async fn join_and_hear_the_chime(rig: &Rig) -> Duration {
    rig.audio.take_output();
    let clicked = Instant::now();
    send(
        rig,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    )
    .await;
    let snapshot = wait_for(&rig.handle, "Voice connected", |app| {
        matches!(
            app.voice.connection,
            VoiceConnection::Connected { .. } | VoiceConnection::Failed { .. }
        )
    })
    .await;
    let joined = clicked.elapsed();
    assert!(
        matches!(snapshot.voice.connection, VoiceConnection::Connected { .. }),
        "the join failed: {:?}",
        snapshot.voice.connection
    );

    let connected = Instant::now();
    hear_the_chime(
        rig,
        Chime::UserJoin,
        connected,
        &format!("the self-join chime was not played within {CHIME_BOUND:?} of connecting"),
    )
    .await;
    eprintln!(
        "self-join chime heard {:?} after Voice connected",
        connected.elapsed()
    );
    joined
}

/// Leaves once the loudspeaker is quiet and waits for the disconnect chime on it. A leave
/// right after the join would mix the disconnect chime into the self-join chime's last
/// notes: correct, but no longer the chime alone, which is what is listened for.
async fn leave_and_hear_the_chime(rig: &Rig) {
    wait_for_quiet(rig).await;
    rig.audio.take_output();
    send(rig, UserAction::LeaveVoice).await;
    wait_for(&rig.handle, "left voice", |app| {
        matches!(app.voice.connection, VoiceConnection::Idle)
    })
    .await;
    hear_the_chime(
        rig,
        Chime::VoiceDisconnect,
        Instant::now(),
        "the disconnect chime was not played",
    )
    .await;
}

/// Joins "Hangout" on a real media server: "Voice connected" within [`JOIN_BOUND`] of the
/// click, the self-join chime on the loudspeaker within [`CHIME_BOUND`] of that, and a clean
/// leave with the disconnect chime; twice. The log has every step and no secret.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a local livekit-server; run with FLUXER_LIVEKIT_TESTS=1"]
async fn joining_a_real_room_connects_fast_and_chimes() {
    if !enabled() {
        return;
    }
    let rig = start().await;
    // The application makes the WebRTC runtime when it starts, long before anyone can
    // click a channel; the test does not click sooner than a user could.
    let ready = Instant::now();
    while !flaxative_voice::rtc::webrtc_runtime_ready() {
        assert!(ready.elapsed() < STEP, "the WebRTC runtime was not made");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Nothing plays before the join.
    tokio::time::sleep(Duration::from_millis(300)).await;
    rig.audio.take_output();

    // Twice: the second join must not pay again for what the first one set up (the SDK
    // drops its WebRTC runtime with the last room).
    for attempt in 1..=2 {
        let joined = join_and_hear_the_chime(&rig).await;
        eprintln!("join {attempt}: click to Voice connected in {joined:?}");
        assert!(
            joined < JOIN_BOUND,
            "join {attempt} took {joined:?}, more than {JOIN_BOUND:?}"
        );
        // In the room for a moment, then out, with the disconnect chime.
        tokio::time::sleep(Duration::from_millis(1200)).await;
        leave_and_hear_the_chime(&rig).await;
        // The disconnect chime (1.2 s) plays out before the next click, so that the next
        // join chime is heard alone.
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    rig.handle.shutdown().await;

    // The voice lifecycle is in the log, and the access token is not, whatever the SDK said.
    let log = take_log(&rig.log_marker);
    let lifecycle: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("voice: "))
        .collect();
    eprintln!("--- voice lifecycle log ---\n{}", lifecycle.join("\n"));
    for step in [
        "voice: join requested",
        "voice: voice state sent",
        "voice: server update received",
        "voice: room connect requested",
        "voice: room connecting",
        "voice: room joined",
        "voice: microphone published",
        "voice: UI state Connected",
        "voice: chime played",
        "voice: audio output opened",
        "voice: audio input opened",
        "voice: disconnected",
    ] {
        assert!(log.contains(step), "no `{step}` line in the log");
    }
    assert!(
        log.lines().any(|line| line.contains("livekit_sdk")),
        "the SDK's records are in the log"
    );
    // The WebRTC runtime was made at most once, before the first click (an earlier test of
    // the process may have left it made), and kept for the second join.
    assert!(
        log.matches("LkRuntime::new()").count() <= 1,
        "the WebRTC runtime was made more than once"
    );
    let first_click = log
        .find("voice: join requested")
        .expect("a join in the log");
    assert_eq!(
        log[first_click..].matches("LkRuntime::new()").count(),
        0,
        "the WebRTC runtime was made again for a join"
    );
    let signature = rig.token.rsplit('.').next().expect("a JWT signature");
    assert!(!log.contains(&rig.token), "the access token is in the log");
    assert!(
        !log.contains(signature),
        "the token's signature is in the log"
    );
    assert!(
        !log.contains("access_token=ey"),
        "a URL with its query is in the log"
    );
}

// ---------------------------------------------------------------------------
// Watching a screen share
// ---------------------------------------------------------------------------

/// The "Forked" guild and its voice channel "Hangout" of `fixtures/scenarios/screenshare.toml`,
/// where ada streams on the connection `amber-kestrel`.
const SS_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const SS_HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const ADA_CONNECTION: &str = "amber-kestrel";
const ADA_IDENTITY: &str = "user_1554240000000000002_amber-kestrel";

fn ada_token(room: &str) -> String {
    access_token()
        .with_identity(ADA_IDENTITY)
        .with_grants(VideoGrants {
            room_join: true,
            room: room.to_owned(),
            ..VideoGrants::default()
        })
        .to_jwt()
        .expect("a token signed with the test key pair")
}

/// One new frame of the share on the bus, during the measured window.
#[derive(Clone, Copy, Debug)]
struct Arrival {
    /// When it arrived, since the window opened.
    at: Duration,
    /// The counter drawn in it; `None` when it does not read as the test pattern.
    counter: Option<u32>,
    /// The number of the frame ada's feeder had made last when it arrived.
    fed: u32,
}

/// What a window of the share showed, when it plays.
#[derive(Debug, PartialEq)]
struct SharePlays {
    /// New frames (each with a counter beyond every earlier one).
    delivered: u32,
    longest_gap: Duration,
    /// How far behind the feeder a frame on the bus was, at most (frames).
    most_behind: u32,
}

/// Whether the share plays, from the frames that arrived on the bus during `window` and the
/// number of frames ada's encoder put out in the same time (`sent`): new frames keep coming,
/// at least 15 of them (5 frames/s), at least 80% of what was sent, none more than 1 s after
/// the one before (or the window's edges), and none more than 30 frames (1 s) behind what the
/// feeder made. Measuring against what was sent, not the clock, lets a starved sender (which
/// drops frames before encoding them) pass, while a receiver that loses frames fails (#573).
fn judge_share(arrivals: &[Arrival], window: Duration, sent: u32) -> Result<SharePlays, String> {
    let (mut delivered, mut newest, mut most_behind) = (0u32, None::<u32>, 0u32);
    let (mut last, mut longest_gap) = (Duration::ZERO, Duration::ZERO);
    for (index, arrival) in arrivals.iter().enumerate() {
        let Some(counter) = arrival.counter else {
            return Err(format!(
                "frame {index} on the bus ({:?} into the window) does not read as the test \
                 pattern: misread or corrupt",
                arrival.at
            ));
        };
        if newest.is_none_or(|newest| counter > newest) {
            delivered += 1;
            newest = Some(counter);
        }
        most_behind = most_behind.max(arrival.fed.saturating_sub(counter));
        longest_gap = longest_gap.max(arrival.at.saturating_sub(last));
        last = arrival.at;
    }
    longest_gap = longest_gap.max(window.saturating_sub(last));
    if delivered < 15 {
        return Err(format!(
            "{delivered} new frames in {window:?}: under 5 frames/s"
        ));
    }
    if u64::from(delivered) * 5 < u64::from(sent) * 4 {
        return Err(format!(
            "{delivered} new frames in {window:?} of the {sent} ada sent: under 80%"
        ));
    }
    if longest_gap >= Duration::from_secs(1) {
        return Err(format!("no new frame for {longest_gap:?}"));
    }
    if most_behind > 30 {
        return Err(format!(
            "a frame on the bus was {most_behind} frames (more than 1 s) behind the feeder"
        ));
    }
    Ok(SharePlays {
        delivered,
        longest_gap,
        most_behind,
    })
}

/// Frames at a steady interval for 3 s: (arrival time, counter, feeder's last frame), with
/// the counter `step` apart and the feeder 2 frames ahead.
fn steady(count: u32, step: u32) -> Vec<Arrival> {
    let interval = Duration::from_secs(3) / count;
    (0..count)
        .map(|i| Arrival {
            at: interval * i + interval / 2,
            counter: Some(1000 + i * step),
            fed: 1000 + i * step + 2,
        })
        .collect()
}

const THREE_S: Duration = Duration::from_secs(3);

/// Unloaded: ada sends 90 frames in 3 s and all of them arrive.
#[test]
fn a_share_that_gets_every_frame_plays() {
    let plays = judge_share(&steady(90, 1), THREE_S, 90).expect("plays");
    assert_eq!(plays.delivered, 90);
}

/// A starved sender drops frames before encoding them (20 of 90 encoded): what it does send
/// arrives, and the share plays.
#[test]
fn a_share_from_a_starved_sender_plays() {
    judge_share(&steady(20, 4), THREE_S, 21).expect("plays");
}

/// A receiver that drops two frames in three (30 of 90 sent arrive, steadily: no long gap,
/// nothing far behind) does not pass.
#[test]
fn a_receiver_that_drops_two_frames_in_three_fails() {
    let error = judge_share(&steady(30, 3), THREE_S, 90).expect_err("fails");
    assert!(
        error.contains("30 new frames") && error.contains("90"),
        "{error}"
    );
}

/// A frozen share: one frame, then nothing for the rest of the window.
#[test]
fn a_frozen_share_fails() {
    let frozen = [Arrival {
        at: Duration::from_millis(20),
        counter: Some(1000),
        fed: 1001,
    }];
    judge_share(&frozen, THREE_S, 90).expect_err("fails");
    judge_share(&[], THREE_S, 90).expect_err("fails");
}

/// The same old frame posted again and again while the feeder moves on.
#[test]
fn a_stale_frame_reposted_fails() {
    let stale: Vec<_> = steady(90, 1)
        .into_iter()
        .map(|arrival| Arrival {
            counter: Some(1000),
            ..arrival
        })
        .collect();
    let error = judge_share(&stale, THREE_S, 90).expect_err("fails");
    assert!(error.contains("new frames"), "{error}");
    // Even counted as new each time, they are far behind the feeder.
    let mut behind = steady(90, 1);
    for arrival in &mut behind {
        arrival.fed += 60;
    }
    let error = judge_share(&behind, THREE_S, 90).expect_err("fails");
    assert!(error.contains("behind the feeder"), "{error}");
}

/// Frames for the first second, then nothing.
#[test]
fn a_share_that_stalls_after_a_second_fails() {
    let first_second: Vec<_> = steady(90, 1).into_iter().take(30).collect();
    let error = judge_share(&first_second, THREE_S, 30).expect_err("fails");
    assert!(error.contains("no new frame for"), "{error}");
}

/// A frame whose counter does not read fails the test with that reason, not a panic.
#[test]
fn a_frame_that_does_not_read_as_the_pattern_fails() {
    let mut arrivals = steady(90, 1);
    arrivals[40].counter = None;
    let error = judge_share(&arrivals, THREE_S, 90).expect_err("fails");
    assert!(
        error.contains("frame 40") && error.contains("test pattern"),
        "{error}"
    );
}

/// How many frames ada's share encoder has put out so far, and when (microseconds of the
/// statistics' own clock): her sender's `outbound-rtp`, asked for again if an answer does not
/// come.
async fn frames_ada_sent(
    ada: &flaxative_voice::VoiceHandle,
    answers: &mut mpsc::UnboundedReceiver<Option<TrackStats>>,
) -> (u64, i64) {
    use flaxative_core::voice::VoiceCommand;
    for _ in 0..5 {
        ada.send(VoiceCommand::ReadStreamStats(DetailsTarget::OwnScreenShare));
        if let Ok(Some(Some(TrackStats::Sent(sent)))) =
            tokio::time::timeout(Duration::from_secs(3), answers.recv()).await
        {
            let encoded = sent
                .layers
                .iter()
                .map(|layer| u64::from(layer.frames_encoded))
                .sum();
            return (encoded, sent.timestamp_us);
        }
    }
    panic!("ada's sender statistics did not come");
}

/// The application watches a screen share published by another native session in a real
/// room: the share's frames reach the `FrameBus` the stream tile draws, at the rate they
/// are sent.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a local livekit-server; run with FLUXER_LIVEKIT_TESTS=1"]
async fn watching_a_real_share_puts_its_frames_on_the_bus() {
    use flaxative_core::selectors::is_streaming;
    use flaxative_core::voice::{
        Degradation, EncodeParams, EncoderBackend, TrackSource, VideoCodec, VoiceCommand,
        VoiceEvent,
    };
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::{TestPattern, read_counter};
    use fluxer_proto::stream::StreamKey;

    if !enabled() {
        return;
    }
    let rig = start_with("screenshare").await;
    wait_for(&rig.handle, "ada is live", |app| is_streaming(app, ADA)).await;

    // ada: another native session in the same room, sharing the test pattern.
    let (ada_events_tx, mut ada_events) = mpsc::channel(256);
    let ada = std::sync::Arc::new(flaxative_voice::VoiceSession::livekit(ada_events_tx));
    let _ada_leaves = LeavesOnDrop(std::sync::Arc::clone(&ada));
    ada.send(VoiceCommand::Connect {
        url: url::Url::parse(&rig.proxy.endpoint().replace("http://", "ws://")).expect("url"),
        token: secrecy::SecretString::from(ada_token(&rig.room)),
        e2ee_key: None,
        max_bitrate: 64_000,
        stereo: false,
    });
    let codec = std::env::var("ADA_CODEC").map_or(VideoCodec::Vp8, |name| match name.as_str() {
        "vp9" => VideoCodec::Vp9,
        "av1" => VideoCodec::Av1,
        "h264" => VideoCodec::H264,
        _ => VideoCodec::Vp8,
    });
    // The number of the frame ada's feeder made last (the counter drawn in it).
    let made = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let feeder = {
        let ada = std::sync::Arc::clone(&ada);
        let made = std::sync::Arc::clone(&made);
        tokio::spawn(async move {
            let pattern = TestPattern::new(1280, 720);
            let mut clock = tokio::time::interval(Duration::from_secs(1) / 30);
            let mut number = 0;
            loop {
                clock.tick().await;
                ada.push_video(pattern.frame(number));
                made.store(number, std::sync::atomic::Ordering::Relaxed);
                number += 1;
            }
        })
    };
    let ada_sid = tokio::time::timeout(STEP, async {
        let mut published = false;
        while let Some(event) = ada_events.recv().await {
            match event {
                VoiceEvent::Connected if !published => {
                    published = true;
                    ada.send(VoiceCommand::PublishScreenShare {
                        share: flaxative_core::voice::ShareId(1),
                        codec,
                        params: EncodeParams {
                            width: 1280,
                            height: 720,
                            fps: 30,
                            max_bitrate: 2_500_000,
                            degradation: Degradation::MaintainResolution,
                            scalability_mode: None,
                            backend: EncoderBackend::Auto,
                            encoder_gpu: None,
                            motion: false,
                        },
                        with_audio: false,
                    });
                }
                VoiceEvent::LocalTrackPublished {
                    sid,
                    source: TrackSource::ScreenShare,
                    ..
                } => return sid,
                _ => {}
            }
        }
        panic!("ada's session ended");
    })
    .await
    .expect("ada publishes her share");
    // ada's events: only the answers about her share's sender are kept.
    let (sender_stats_tx, mut sender_stats) = mpsc::unbounded_channel();
    let drain = tokio::spawn(async move {
        while let Some(event) = ada_events.recv().await {
            if let VoiceEvent::StreamStats {
                target: DetailsTarget::OwnScreenShare,
                stats,
            } = event
            {
                let _ = sender_stats_tx.send(stats);
            }
        }
    });

    send(
        &rig,
        UserAction::JoinVoice {
            guild_id: Some(SS_GUILD),
            channel_id: SS_HANGOUT,
        },
    )
    .await;
    wait_for(&rig.handle, "connected", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    let key = StreamKey::new(Some(SS_GUILD), Some(SS_HANGOUT), ADA_CONNECTION);
    send(&rig, UserAction::WatchStream(key.clone())).await;
    wait_for(&rig.handle, "watching ada", |app| {
        app.voice.streams.is_watching(&key)
    })
    .await;

    let bus = rig.handle.frame_bus();
    let video = VideoKey::Remote {
        sid: ada_sid.clone(),
    };
    let started = Instant::now();
    while bus.generation(&video).is_none() {
        if started.elapsed() > STEP {
            let snapshot = rig.handle.snapshots();
            let app = snapshot.borrow();
            panic!(
                "no frame of ada's share {ada_sid} on the bus; remote streams: {:?}",
                app.voice.streams.remote
            );
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let first = started.elapsed();
    let (before, _) = bus.get(&video).expect("a frame");
    // For 3 s: every new frame on the bus, with the counter drawn in it and what ada's feeder
    // had made by then; and how many frames ada's encoder put out meanwhile.
    let (encoded_before, stats_before) = frames_ada_sent(&ada, &mut sender_stats).await;
    let window = Instant::now();
    let (mut generation, mut arrivals) = (before, Vec::new());
    while window.elapsed() < THREE_S {
        tokio::time::sleep(Duration::from_millis(5)).await;
        let (now, frame) = bus.get(&video).expect("a frame");
        if now != generation {
            generation = now;
            arrivals.push(Arrival {
                at: window.elapsed(),
                counter: read_counter(&frame),
                fed: made.load(std::sync::atomic::Ordering::Relaxed),
            });
        }
    }
    let measured = window.elapsed();
    let (encoded_after, stats_after) = frames_ada_sent(&ada, &mut sender_stats).await;
    // The statistics are taken a little before and after the window: scaled to its length by
    // their own clock.
    let encoded = encoded_after.saturating_sub(encoded_before);
    let span_us = stats_after.saturating_sub(stats_before);
    let sent = if span_us > 0 {
        (encoded as f64 * measured.as_micros() as f64 / span_us as f64).round() as u32
    } else {
        u32::try_from(encoded).unwrap_or(u32::MAX)
    };
    let (_, frame) = bus.get(&video).expect("a frame");
    let counters = arrivals
        .first()
        .and_then(|first| first.counter)
        .zip(arrivals.last().and_then(|last| last.counter));
    let verdict = judge_share(&arrivals, measured, sent);
    eprintln!(
        "first frame on the bus after {first:?}; {} frames on the bus in {measured:?}; ada \
         encoded {encoded} in {span_us} us of her statistics ({sent} in the window); {}x{}; \
         feeder counters {counters:?}; {verdict:?}",
        arrivals.len(),
        frame.width,
        frame.height
    );
    // The share plays: new frames keep coming, as many as ada sent, each close behind what
    // her feeder made (`judge_share`). The rate itself is the publisher's: under CPU load
    // libwebrtc drops frames before encoding (`MaintainResolution`), so a count against the
    // clock says how busy the machine is, not whether the pipeline works. The feeder makes 30
    // frames/s; the bus got 89-91 of them unloaded and with four busy cores, 41 on a loaded CI
    // runner (run 524), and 20-31 with the test and four busy loops on two cores, where the
    // longest wait for a new frame was 230 ms and the frame shown at most 7 behind the
    // feeder's. A stalled pipeline, or one that only gets the key frames, shows a gap of
    // seconds and a handful of frames at most; one that loses frames on the way gets fewer
    // than ada sent (#573).
    if let Err(why) = verdict {
        panic!("ada's share does not play: {why}");
    }
    ada.close().await;
    feeder.abort();
    drain.abort();
    rig.handle.shutdown().await;
}

// ---------------------------------------------------------------------------
// Streaming a capture card (Capture card plan, Task 7; spec §9 "Interop")
// ---------------------------------------------------------------------------

/// The devices of `fixtures/scenarios/capture-card.toml`: the card, its sound and the webcam.
const CARD: &str = "/dev/v4l/by-id/usb-Fake_USB_Video_0001-video-index0";
const CARD_NAME: &str = "USB Video";
const CARD_INPUT: &str = "pipewire:alsa_input.usb-Fake_USB_Video_0001-02.analog-stereo";
const CARD_INPUT_NAME: &str = "Digital Audio Interface (USB Video)";
const WEBCAM: &str = "fake:integrated";
const WEBCAM_NAME: &str = "Integrated Camera";
/// The card's sound: one tone on each side, as the scenario has it.
const CARD_LEFT_HZ: f32 = 440.0;
const CARD_RIGHT_HZ: f32 = 880.0;
const CARD_PEAK: f32 = 0.5;
/// What the microphone picks up: a tone of its own, neither of the card's.
const MIC_HZ: f32 = 1_000.0;
const MIC_PEAK: f32 = 0.3;
/// The watcher: hedy, in Hangout in the scenario's `READY`, as another native session.
const WATCHER_IDENTITY: &str = "user_1554240000000000006_hazel-marten";
/// How much of each audio track is measured once the stream's sound is audible.
const SOUND_SPAN: Duration = Duration::from_secs(2);
/// How far each channel's own tone stands above the other's (energy ratio), as the stereo
/// interop test of `flaxative-voice` asks.
const SEPARATION: f64 = 10.0;

fn card() -> flaxative_core::voice::DeviceId {
    flaxative_core::voice::DeviceId(CARD.to_owned())
}

/// The power of `hz` in one channel of interleaved 48 kHz `samples` (Goertzel), normalised to
/// the channel's length: about `peak² / 4` for a pure tone of that frequency at `peak`.
fn tone_power(samples: &[i16], channels: usize, channel: usize, hz: f32) -> f64 {
    let coefficient = 2.0 * (2.0 * std::f64::consts::PI * f64::from(hz) / 48_000.0).cos();
    let (mut previous, mut before) = (0.0_f64, 0.0_f64);
    let mut count = 0_usize;
    for frame in samples.chunks_exact(channels) {
        let sample = f64::from(frame[channel]) / f64::from(i16::MAX);
        let next = sample + coefficient * previous - before;
        before = previous;
        previous = next;
        count += 1;
    }
    if count == 0 {
        return 0.0;
    }
    let power = previous * previous + before * before - coefficient * previous * before;
    power / (count as f64 * count as f64)
}

/// Another native session in the room, watching the signed-in user: subscribed to his
/// stream's picture and sound and to his microphone.
struct Watcher {
    handle: std::sync::Arc<flaxative_voice::VoiceHandle>,
    events: mpsc::UnboundedReceiver<flaxative_core::voice::VoiceEvent>,
    video: mpsc::Receiver<flaxative_voice::RemoteVideo>,
    audio: mpsc::Receiver<flaxative_voice::RemoteAudio>,
    drain: JoinHandle<()>,
    /// The streamer's tracks heard of so far, whichever wait read their event: the server
    /// announces a share's picture and its sound in either order.
    announced: Vec<(flaxative_core::voice::TrackSource, String)>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // Left already when `leave` ran (then this returns at once); else (a failed
        // assertion) the room is left now, its peer connections closed.
        close_now(&self.handle);
        self.drain.abort();
    }
}

/// Closes a session of the test's own (ada's) when dropped, whether the test passed or a
/// failed assertion unwinds it: a session merely dropped leaves its room on a task the test's
/// runtime cancels as it ends, its peer connections dropped unclosed, and libwebrtc then
/// calls into their freed observers (SIGSEGV, CI run 628; `VoiceHandle::close`).
struct LeavesOnDrop(std::sync::Arc<flaxative_voice::VoiceHandle>);

impl Drop for LeavesOnDrop {
    fn drop(&mut self) {
        close_now(&self.0);
    }
}

/// [`flaxative_voice::VoiceHandle::close`] from synchronous code (a `Drop`) on the test's
/// multi-threaded runtime, waiting at most 10 s.
fn close_now(handle: &flaxative_voice::VoiceHandle) {
    tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(10), handle.close()).await;
        });
    });
}

impl Watcher {
    async fn join(rig: &Rig) -> Self {
        use flaxative_core::voice::{TrackSource, VoiceCommand, VoiceEvent};

        let (sender, mut session_events) = mpsc::channel(256);
        let handle = std::sync::Arc::new(flaxative_voice::VoiceSession::livekit(sender));
        // The session waits for room in its channel: read it at once, keep it for the test.
        let (forward, events) = mpsc::unbounded_channel();
        let drain = tokio::spawn(async move {
            while let Some(event) = session_events.recv().await {
                if forward.send(event).is_err() {
                    break;
                }
            }
        });
        let token = access_token()
            .with_identity(WATCHER_IDENTITY)
            .with_grants(VideoGrants {
                room_join: true,
                room: rig.room.clone(),
                ..VideoGrants::default()
            })
            .to_jwt()
            .expect("a token signed with the test key pair");
        handle.send(VoiceCommand::Connect {
            url: url::Url::parse(&rig.proxy.endpoint().replace("http://", "ws://")).expect("url"),
            token: secrecy::SecretString::from(token),
            e2ee_key: None,
            max_bitrate: 64_000,
            stereo: false,
        });
        let video = handle.remote_video();
        let audio = handle.remote_audio();
        let mut watcher = Self {
            handle,
            events,
            video,
            audio,
            drain,
            announced: Vec::new(),
        };
        watcher
            .wait_for("the watcher connects", |event| {
                matches!(event, VoiceEvent::Connected)
            })
            .await;
        for source in [
            TrackSource::ScreenShare,
            TrackSource::ScreenShareAudio,
            TrackSource::Microphone,
        ] {
            watcher.handle.send(VoiceCommand::SetSubscribed {
                identity: own_identity(),
                source,
                subscribed: true,
            });
        }
        watcher
    }

    async fn wait_for(
        &mut self,
        what: &str,
        wanted: impl Fn(&flaxative_core::voice::VoiceEvent) -> bool,
    ) -> flaxative_core::voice::VoiceEvent {
        tokio::time::timeout(STEP, async {
            loop {
                let event = self
                    .events
                    .recv()
                    .await
                    .unwrap_or_else(|| panic!("the watcher's session ended before: {what}"));
                if let flaxative_core::voice::VoiceEvent::TrackPublished {
                    identity,
                    sid,
                    source,
                } = &event
                    && *identity == own_identity()
                {
                    self.announced.push((*source, sid.clone()));
                }
                if wanted(&event) {
                    return event;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
    }

    /// The sid of the streamer's track of `source`, once the watcher hears it is published.
    async fn published(&mut self, source: flaxative_core::voice::TrackSource) -> String {
        use flaxative_core::voice::VoiceEvent;
        let streamer = own_identity();
        if let Some(at) = self.announced.iter().position(|(seen, _)| *seen == source) {
            return self.announced.remove(at).1;
        }
        let sid = match self
            .wait_for(&format!("the streamer's {source:?} track"), |event| {
                matches!(event, VoiceEvent::TrackPublished { identity, source: published, .. }
                    if *identity == streamer && *published == source)
            })
            .await
        {
            VoiceEvent::TrackPublished { sid, .. } => sid,
            _ => unreachable!(),
        };
        self.announced.retain(|(_, seen)| *seen != sid);
        sid
    }

    async fn leave(mut self) {
        use flaxative_core::voice::{VoiceCommand, VoiceEvent};
        self.handle.send(VoiceCommand::Disconnect);
        self.wait_for("the watcher leaves", |event| {
            matches!(event, VoiceEvent::Disconnected { .. })
        })
        .await;
    }
}

/// Waits until `condition` (something outside the store) holds.
async fn poll(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + STEP;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn card_sound_open(rig: &Rig) -> bool {
    rig.audio
        .open_devices(Direction::Input)
        .iter()
        .any(|device| device == CARD_INPUT)
}

/// Logs in with the card listed and paired with its sound, joins Hangout on the media server,
/// then streams the card from the Devices picker (selected first, as a user does) and waits
/// until the room confirmed its picture and its sound. Returns the size the card is captured
/// at: the size of the stream.
async fn stream_the_card(rig: &Rig) -> (u32, u32) {
    use flaxative_core::voice::SourceChoice;
    use flaxative_core::voice::stream::GoLive;

    wait_for(&rig.handle, "login, the card listed and paired", |app| {
        matches!(app.session.auth, Auth::LoggedIn { .. })
            && app.guilds.by_id.contains_key(&FORKED)
            && app
                .machine
                .voice
                .camera_devices
                .iter()
                .any(|d| d.id == card())
            && app
                .voice
                .streams
                .device
                .pairs
                .as_ref()
                .is_some_and(|pairs| pairs.iter().any(|(video, _)| *video == card()))
    })
    .await;
    send(
        rig,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    )
    .await;
    let joined = wait_for(&rig.handle, "Voice connected", |app| {
        matches!(
            app.voice.connection,
            VoiceConnection::Connected { .. } | VoiceConnection::Failed { .. }
        )
    })
    .await;
    assert!(
        matches!(joined.voice.connection, VoiceConnection::Connected { .. }),
        "the join failed: {:?}",
        joined.voice.connection
    );
    send(rig, UserAction::OpenDevicePicker { switch: false }).await;
    wait_for(&rig.handle, "the Devices picker", |app| {
        matches!(app.voice.streams.outgoing, GoLive::Picking { .. })
    })
    .await;
    send(rig, UserAction::PreviewShareDevice(Some(card()))).await;
    send(
        rig,
        UserAction::StartScreenShare(SourceChoice::Device(card())),
    )
    .await;
    wait_for(
        &rig.handle,
        "the card's picture and sound published",
        |app| {
            matches!(
                app.voice.streams.outgoing,
                GoLive::Live {
                    video_sid: Some(_),
                    audio_sid: Some(_),
                    ..
                }
            )
        },
    )
    .await;
    let cameras = rig.cameras.as_ref().expect("a rig with a card");
    let target = cameras.running_target().expect("the card is open");
    (target.width, target.height)
}

/// What the watcher received in a span: the stream's frames (and the largest of them), its
/// sound per channel, and the microphone.
#[derive(Default)]
struct Received {
    frames: u32,
    largest: (u32, u32),
    /// Interleaved stereo of the stream's sound, from when it was first audible.
    stream: Vec<i16>,
    /// The microphone, as it arrived (mono or stereo), with its channel count.
    microphone: Vec<i16>,
    microphone_channels: usize,
}

/// Reads the watcher's frames and sound until [`SOUND_SPAN`] of the stream's sound has
/// arrived once audible (or [`STEP`] has passed).
async fn receive(watcher: &mut Watcher) -> Received {
    use flaxative_core::voice::TrackSource;

    let streamer = own_identity();
    let wanted = 48_000 * 2 * SOUND_SPAN.as_secs() as usize;
    let deadline = tokio::time::Instant::now() + STEP;
    let mut received = Received::default();
    let mut audible = false;
    while received.stream.len() < wanted {
        tokio::select! {
            frame = watcher.video.recv() => {
                let Some(frame) = frame else { break };
                if frame.identity == streamer && frame.source == TrackSource::ScreenShare {
                    received.frames += 1;
                    let size = (frame.frame.width, frame.frame.height);
                    if u64::from(size.0) * u64::from(size.1)
                        > u64::from(received.largest.0) * u64::from(received.largest.1)
                    {
                        received.largest = size;
                    }
                }
            }
            sound = watcher.audio.recv() => {
                let Some(sound) = sound else { break };
                if sound.identity != streamer {
                    continue;
                }
                match sound.source {
                    TrackSource::ScreenShareAudio => {
                        assert_eq!(sound.channels, 2, "the stream's sound arrives in stereo");
                        audible = audible
                            || sound.samples.iter().any(|sample| sample.unsigned_abs() > 1_000);
                        if audible {
                            received.stream.extend_from_slice(&sound.samples);
                        }
                    }
                    TrackSource::Microphone if audible => {
                        received.microphone_channels = usize::from(sound.channels);
                        received.microphone.extend_from_slice(&sound.samples);
                    }
                    _ => {}
                }
            }
            () = tokio::time::sleep_until(deadline) => break,
        }
    }
    received
}

/// The whole path of a capture card share reaches another client (Capture card spec §9
/// "Interop"): the session runs the real runtime with the fake card (USB 3 modes) and the
/// virtual sound devices (the card's input playing 440 Hz left and 880 Hz right, the
/// microphone 1 kHz); a second native session in the room receives a `screen_share` video
/// track of the size the card is captured at, at a non-zero rate, and a stereo
/// `screen_share_audio` track whose left channel is 440 Hz and right 880 Hz. The
/// microphone's track carries neither of the card's tones.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a local livekit-server; run with FLUXER_LIVEKIT_TESTS=1"]
async fn capture_device_share_arrives_with_stereo_sound() {
    use flaxative_core::voice::TrackSource;

    if !enabled() {
        return;
    }
    let rig = start_card().await;
    let mut watcher = Watcher::join(&rig).await;
    let size = stream_the_card(&rig).await;
    watcher.published(TrackSource::ScreenShare).await;
    watcher.published(TrackSource::ScreenShareAudio).await;

    // The picture: frames of the stream's size, at a rate.
    let started = Instant::now();
    let received = receive(&mut watcher).await;
    let seconds = started.elapsed().as_secs_f64();
    eprintln!(
        "picture: {} frames in {seconds:.1} s, largest {}x{} (captured at {}x{})",
        received.frames, received.largest.0, received.largest.1, size.0, size.1
    );
    assert!(received.frames > 0, "no frame of the card's stream arrived");
    assert_eq!(received.largest, size, "the stream arrives at its size");

    // The sound: stereo, a tone per side.
    let stream = &received.stream;
    assert_eq!(
        stream.len(),
        48_000 * 2 * SOUND_SPAN.as_secs() as usize,
        "less than {SOUND_SPAN:?} of the stream's sound arrived"
    );
    let left = (
        tone_power(stream, 2, 0, CARD_LEFT_HZ),
        tone_power(stream, 2, 0, CARD_RIGHT_HZ),
    );
    let right = (
        tone_power(stream, 2, 1, CARD_RIGHT_HZ),
        tone_power(stream, 2, 1, CARD_LEFT_HZ),
    );
    eprintln!(
        "stream sound: left {CARD_LEFT_HZ} Hz {:.5} / {CARD_RIGHT_HZ} Hz {:.5}; \
         right {CARD_RIGHT_HZ} Hz {:.5} / {CARD_LEFT_HZ} Hz {:.5}",
        left.0, left.1, right.0, right.1
    );
    assert!(left.0 > 0.001, "the left tone arrived ({:.5})", left.0);
    assert!(right.0 > 0.001, "the right tone arrived ({:.5})", right.0);
    assert!(
        left.0 >= SEPARATION * left.1,
        "the left channel is the left tone: mixed down? {left:?}"
    );
    assert!(
        right.0 >= SEPARATION * right.1,
        "the right channel is the right tone: mixed down? {right:?}"
    );

    // The microphone: whatever it carries, none of the card's sound.
    let microphone = &received.microphone;
    let channels = received.microphone_channels.max(1);
    let in_microphone = (
        tone_power(microphone, channels, 0, CARD_LEFT_HZ),
        tone_power(microphone, channels, 0, CARD_RIGHT_HZ),
        tone_power(microphone, channels, 0, MIC_HZ),
    );
    eprintln!(
        "microphone: {} samples; {CARD_LEFT_HZ} Hz {:.6}, {CARD_RIGHT_HZ} Hz {:.6}, \
         {MIC_HZ} Hz {:.6}",
        microphone.len(),
        in_microphone.0,
        in_microphone.1,
        in_microphone.2
    );
    // The microphone's track was heard: its own tone is in it.
    assert!(
        in_microphone.2 > 0.001,
        "the microphone's own tone did not arrive ({:.6})",
        in_microphone.2
    );
    // A thousandth of the power the card's tones arrive with in the stream.
    let floor = left.0.min(right.0) / 1_000.0;
    assert!(
        in_microphone.0 < floor && in_microphone.1 < floor,
        "the card's sound is in the microphone track: {in_microphone:?} (floor {floor:.6})"
    );

    watcher.leave().await;
    rig.handle.shutdown().await;
}

/// A device share is published as a motion share (a non-screencast source, Capture card spec
/// §4.4) on the real room, and is still the `screen_share` track the watcher sees.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a local livekit-server; run with FLUXER_LIVEKIT_TESTS=1"]
async fn motion_flag_reaches_the_room() {
    use flaxative_core::voice::TrackSource;
    use flaxative_core::voice::stream::GoLive;

    if !enabled() {
        return;
    }
    let rig = start_card().await;
    let mut watcher = Watcher::join(&rig).await;
    stream_the_card(&rig).await;
    let app = rig.handle.snapshot();
    let GoLive::Live { params, .. } = &app.voice.streams.outgoing else {
        panic!("not live: {:?}", app.voice.streams.outgoing);
    };
    assert!(params.motion, "the share's encoding is a motion share's");
    assert_eq!(
        params.degradation,
        flaxative_core::voice::Degradation::Balanced
    );
    watcher.published(TrackSource::ScreenShare).await;
    watcher.leave().await;
    rig.handle.shutdown().await;

    // The room published it as one: what the LiveKit room logged at the publish.
    let log = take_log(&rig.log_marker);
    let published: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("voice: screen share published"))
        .collect();
    eprintln!("{}", published.join("\n"));
    assert_eq!(published.len(), 1, "one publish");
    assert!(
        published[0].contains("motion=true"),
        "published as a motion share: {}",
        published[0]
    );
}

/// Stopping the share unpublishes its picture and its sound (the watcher hears both go) and
/// closes the card and its sound input; the microphone stays as it was.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a local livekit-server; run with FLUXER_LIVEKIT_TESTS=1"]
async fn stopping_unpublishes_both_and_releases_devices() {
    use flaxative_core::voice::stream::GoLive;
    use flaxative_core::voice::{TrackSource, VoiceEvent};

    if !enabled() {
        return;
    }
    let rig = start_card().await;
    let mut watcher = Watcher::join(&rig).await;
    stream_the_card(&rig).await;
    let video = watcher.published(TrackSource::ScreenShare).await;
    let sound = watcher.published(TrackSource::ScreenShareAudio).await;
    poll("the card's sound is open", || card_sound_open(&rig)).await;
    let microphone = rig
        .audio
        .open_devices(Direction::Input)
        .into_iter()
        .filter(|device| device != CARD_INPUT)
        .collect::<Vec<_>>();
    assert_eq!(
        microphone.len(),
        1,
        "the microphone is open: {microphone:?}"
    );

    send(&rig, UserAction::StopScreenShare).await;
    // Both go, in whichever order the server tells them.
    let streamer = own_identity();
    let mut left = vec![video, sound];
    while !left.is_empty() {
        let gone = watcher
            .wait_for(&format!("tracks {left:?} unpublished"), |event| {
                matches!(event, VoiceEvent::TrackUnpublished { identity, sid }
                    if *identity == streamer && left.contains(sid))
            })
            .await;
        if let VoiceEvent::TrackUnpublished { sid, .. } = gone {
            left.retain(|track| *track != sid);
        }
    }
    wait_for(&rig.handle, "the share ended", |app| {
        app.voice.streams.outgoing == GoLive::Idle
    })
    .await;
    let cameras = rig.cameras.as_ref().expect("a rig with a card");
    poll("the card closed", || cameras.open_now() == 0).await;
    poll("the card's sound closed", || !card_sound_open(&rig)).await;
    assert_eq!(
        rig.audio
            .open_devices(Direction::Input)
            .into_iter()
            .filter(|device| device != CARD_INPUT)
            .collect::<Vec<_>>(),
        microphone,
        "the microphone is as it was"
    );
    assert!(matches!(
        rig.handle.snapshot().voice.connection,
        VoiceConnection::Connected { .. }
    ));

    watcher.leave().await;
    rig.handle.shutdown().await;
}

// ---------------------------------------------------------------------------
// A camera already on when this client joins (#1160)
// ---------------------------------------------------------------------------

/// ada, another native session in the room, with her camera on: the camera look of the test
/// pattern at 640×360, 30 fps, VP8 with its simulcast layers. Returns her session, the
/// camera's sid and the tasks feeding her camera and draining her events. No camera is opened.
async fn ada_camera_on(
    rig: &Rig,
) -> (
    std::sync::Arc<flaxative_voice::VoiceHandle>,
    String,
    JoinHandle<()>,
    JoinHandle<()>,
) {
    use flaxative_core::voice::camera::{CameraEncode, CameraId, params};
    use flaxative_core::voice::{TrackSource, VideoCodec, VoiceCommand, VoiceEvent};
    use flaxative_video::pattern::TestPattern;

    let (ada_events_tx, mut ada_events) = mpsc::channel(256);
    let ada = std::sync::Arc::new(flaxative_voice::VoiceSession::livekit(ada_events_tx));
    ada.send(VoiceCommand::Connect {
        url: url::Url::parse(&rig.proxy.endpoint().replace("http://", "ws://")).expect("url"),
        token: secrecy::SecretString::from(ada_token(&rig.room)),
        e2ee_key: None,
        max_bitrate: 64_000,
        stereo: false,
    });
    let feeder = {
        let ada = std::sync::Arc::clone(&ada);
        tokio::spawn(async move {
            let pattern = TestPattern::camera(640, 360);
            let mut clock = tokio::time::interval(Duration::from_secs(1) / 30);
            let mut number = 0;
            loop {
                clock.tick().await;
                ada.push_camera(pattern.frame(number));
                number += 1;
            }
        })
    };
    let sid = tokio::time::timeout(STEP, async {
        let mut published = false;
        while let Some(event) = ada_events.recv().await {
            match event {
                VoiceEvent::Connected if !published => {
                    published = true;
                    ada.send(VoiceCommand::PublishCamera {
                        id: CameraId(1),
                        codec: VideoCodec::Vp8,
                        encode: CameraEncode {
                            width: 640,
                            height: 360,
                            fps: 30,
                            max_bitrate: 1_700_000,
                            layers: params::layers(VideoCodec::Vp8),
                        },
                    });
                }
                VoiceEvent::LocalTrackPublished {
                    sid,
                    source: TrackSource::Camera,
                    ..
                } => return sid,
                _ => {}
            }
        }
        panic!("ada's session ended");
    })
    .await
    .expect("ada publishes her camera");
    let drain = tokio::spawn(async move { while ada_events.recv().await.is_some() {} });
    (ada, sid, feeder, drain)
}

/// This client shows ada's camera: her tile says it plays her publication, and its frames,
/// the camera look of the pattern, reach the `FrameBus` the tile draws.
async fn sees_ada_camera(rig: &Rig, sid: &str) {
    use flaxative_core::voice::camera::{CameraVideoKey, TileCamera, tile_camera};
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::read_counter;

    let video = VideoKey::Remote {
        sid: sid.to_owned(),
    };
    let bus = rig.handle.frame_bus();
    let started = Instant::now();
    while bus.generation(&video).is_none() {
        if started.elapsed() > STEP {
            let snapshot = rig.handle.snapshots();
            let app = snapshot.borrow();
            panic!(
                "no frame of ada's camera {sid} on the bus; her tile: {:?}, received: {}",
                tile_camera(&app, ADA_CONNECTION),
                app.voice.camera.remote.is_received(ADA_IDENTITY)
            );
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (_, frame) = bus.get(&video).expect("a frame");
    assert!(read_counter(&frame).is_some(), "the test pattern");
    let expected = TileCamera::Video {
        key: CameraVideoKey::Remote {
            sid: sid.to_owned(),
        },
        mirrored: false,
    };
    wait_for(&rig.handle, "ada's tile plays her camera", |app| {
        tile_camera(app, ADA_CONNECTION) == expected
    })
    .await;
}

/// #1160, the order that failed: ada's camera is on before this client joins. The call view
/// draws her tile from her voice state as soon as the join starts, before the room exists,
/// and reports it then, once; the camera is received when the room announces it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a local livekit-server; run with FLUXER_LIVEKIT_TESTS=1"]
async fn camera_on_before_joining_is_seen() {
    use flaxative_core::voice::camera::{CameraAction, has_live_camera};

    if !enabled() {
        return;
    }
    let rig = start_with("camera").await;
    let (ada, sid, feeder, drain) = ada_camera_on(&rig).await;
    let _ada_leaves = LeavesOnDrop(std::sync::Arc::clone(&ada));

    send(
        &rig,
        UserAction::JoinVoice {
            guild_id: Some(SS_GUILD),
            channel_id: SS_HANGOUT,
        },
    )
    .await;
    // What the call view does on its first redraw of Hangout: ada's camera is on in her
    // voice state, so her camera tile is drawn and reported.
    assert!(has_live_camera(&rig.handle.snapshot(), ADA_CONNECTION));
    send(
        &rig,
        UserAction::Camera(CameraAction::SetShown(vec![ADA_CONNECTION.to_owned()])),
    )
    .await;
    let app = wait_for(&rig.handle, "connected", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    assert!(has_live_camera(&app, ADA_CONNECTION));
    sees_ada_camera(&rig, &sid).await;
    // ada leaves before the test's runtime ends: dropped, her room's peer connections would
    // go unclosed (`VoiceHandle::close`).
    ada.close().await;
    feeder.abort();
    drain.abort();
    rig.handle.shutdown().await;
}

/// The order that always worked: this client is in the call and shows ada's tile when her
/// camera comes on.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a local livekit-server; run with FLUXER_LIVEKIT_TESTS=1"]
async fn camera_on_after_joining_is_seen() {
    use flaxative_core::voice::camera::CameraAction;

    if !enabled() {
        return;
    }
    let rig = start_with("camera").await;
    send(
        &rig,
        UserAction::JoinVoice {
            guild_id: Some(SS_GUILD),
            channel_id: SS_HANGOUT,
        },
    )
    .await;
    wait_for(&rig.handle, "connected", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    send(
        &rig,
        UserAction::Camera(CameraAction::SetShown(vec![ADA_CONNECTION.to_owned()])),
    )
    .await;
    let (ada, sid, feeder, drain) = ada_camera_on(&rig).await;
    let _ada_leaves = LeavesOnDrop(std::sync::Arc::clone(&ada));
    sees_ada_camera(&rig, &sid).await;
    // ada leaves before the test's runtime ends: dropped, her room's peer connections would
    // go unclosed (`VoiceHandle::close`).
    ada.close().await;
    feeder.abort();
    drain.abort();
    rig.handle.shutdown().await;
}

/// The bitrate ceilings the real microphone sender was given, in kbit/s, in the order the
/// log has them (`voice: microphone bitrate <n> kbit/s`, read back from the RTP sender once
/// a change was applied).
fn mic_kbps_logged(log: &str) -> Vec<u32> {
    log.lines()
        .filter_map(|line| {
            let rest = line.split("voice: microphone bitrate ").nth(1)?;
            rest.split(" kbit/s").next()?.trim().parse().ok()
        })
        .collect()
}

/// Saves `kbps` as Hangout's bitrate in Channel settings and waits for the store to have it
/// (the devserver's `CHANNEL_UPDATE`); the settings are closed again.
async fn save_hangout_bitrate(rig: &Rig, kbps: u32) {
    use flaxative_core::admin::{AdminAction, ChannelTab, FieldEdit, FormAction};

    send(
        rig,
        UserAction::Admin(AdminAction::OpenChannelSettings {
            channel_id: HANGOUT,
            tab: Some(ChannelTab::Overview),
        }),
    )
    .await;
    wait_for(&rig.handle, "the channel settings", |app| {
        app.admin.channel_settings.is_some()
    })
    .await;
    send(
        rig,
        UserAction::Admin(AdminAction::Form(FormAction::Edit(FieldEdit::Bitrate(
            kbps * 1000,
        )))),
    )
    .await;
    send(rig, UserAction::Admin(AdminAction::Form(FormAction::Save))).await;
    let bits = i32::try_from(kbps * 1000).expect("a bitrate");
    wait_for(&rig.handle, "the saved bitrate in the store", |app| {
        app.channels.by_id.get(&HANGOUT).and_then(|c| c.bitrate) == Some(bits)
    })
    .await;
    send(rig, UserAction::Admin(AdminAction::CloseSettings)).await;
}

/// #1561: the room is joined at Hangout's bitrate, and a bitrate saved in Channel settings
/// during the call reaches the real microphone sender in place: the devserver's
/// `CHANNEL_UPDATE`, the store, the session, `RtpSender::set_parameters`, read back.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a local livekit-server; run with FLUXER_LIVEKIT_TESTS=1"]
async fn a_saved_channel_bitrate_reaches_the_real_microphone_sender() {
    if !enabled() {
        return;
    }
    let rig = start().await;
    join_and_hear_the_chime(&rig).await;
    assert_eq!(mic_kbps_logged(&take_log(&rig.log_marker)), [64]);

    for kbps in [96, 24] {
        save_hangout_bitrate(&rig, kbps).await;
        let deadline = Instant::now() + STEP;
        while mic_kbps_logged(&take_log(&rig.log_marker)).last() != Some(&kbps) {
            assert!(
                Instant::now() < deadline,
                "the sender never held {kbps} kbit/s"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    assert_eq!(mic_kbps_logged(&take_log(&rig.log_marker)), [64, 96, 24]);
    let log = take_log(&rig.log_marker);
    assert_eq!(
        log.matches("voice: microphone published (muted)").count(),
        1,
        "one publish: the changes were made in place"
    );
    leave_and_hear_the_chime(&rig).await;
}

/// What the watcher hears of the signed-in user's microphone in `channels` channels, from
/// when it is audible: [`SOUND_SPAN`] of it, interleaved. Frames in the other count (the
/// track before a republish) are skipped.
async fn hear_microphone(watcher: &mut Watcher, channels: u8) -> Vec<i16> {
    use flaxative_core::voice::TrackSource;

    let me = own_identity();
    let wanted = 48_000 * usize::from(channels) * SOUND_SPAN.as_secs() as usize;
    let deadline = tokio::time::Instant::now() + STEP;
    let mut heard = Vec::with_capacity(wanted);
    while heard.len() < wanted {
        let Ok(Some(sound)) = tokio::time::timeout_at(deadline, watcher.audio.recv()).await else {
            break;
        };
        if sound.identity != me
            || sound.source != TrackSource::Microphone
            || sound.channels != channels
        {
            continue;
        }
        if heard.is_empty()
            && !sound
                .samples
                .iter()
                .any(|sample| sample.unsigned_abs() > 1_000)
        {
            continue;
        }
        heard.extend_from_slice(&sound.samples);
    }
    assert_eq!(
        heard.len(),
        wanted,
        "less than {SOUND_SPAN:?} of the microphone in {channels} channel(s) arrived"
    );
    heard
}

/// #1562: the whole path of a stereo microphone. With the studio profile, "Stereo
/// microphone" on and a two-channel input (the card's virtual one: 440 Hz left, 880 Hz
/// right), a call in
/// Hangout at 64 kbit/s publishes the microphone in stereo and another native session of the
/// real server hears each tone on its own side. Hangout saved at 48 kbit/s during the call
/// takes it back to one channel (`CHANNEL_UPDATE`, the store, the session, a new
/// publication), which the listener hears with both tones in it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a local livekit-server; run with FLUXER_LIVEKIT_TESTS=1"]
async fn a_stereo_microphone_reaches_a_listener_in_stereo() {
    use flaxative_core::voice::{DeviceId, TrackSource, VoiceProcessingMode, VoiceSettingChange};

    if !enabled() {
        return;
    }
    // The basic scenario (its user may edit Hangout) with the card's virtual devices: its
    // two-channel input is the microphone.
    let rig = start_rig("basic", true).await;
    send(
        &rig,
        UserAction::SetInputDevice(DeviceId(CARD_INPUT.to_owned())),
    )
    .await;
    send(
        &rig,
        UserAction::SetVoiceSetting(VoiceSettingChange::ProcessingMode(
            VoiceProcessingMode::Studio,
        )),
    )
    .await;
    send(
        &rig,
        UserAction::SetVoiceSetting(VoiceSettingChange::StereoMicrophone(Some(true))),
    )
    .await;
    let mut watcher = Watcher::join(&rig).await;
    join_and_hear_the_chime(&rig).await;
    watcher.published(TrackSource::Microphone).await;

    let stereo = hear_microphone(&mut watcher, 2).await;
    let left = (
        tone_power(&stereo, 2, 0, CARD_LEFT_HZ),
        tone_power(&stereo, 2, 0, CARD_RIGHT_HZ),
    );
    let right = (
        tone_power(&stereo, 2, 1, CARD_RIGHT_HZ),
        tone_power(&stereo, 2, 1, CARD_LEFT_HZ),
    );
    eprintln!(
        "stereo microphone: left {CARD_LEFT_HZ} Hz {:.5} / {CARD_RIGHT_HZ} Hz {:.5}; \
         right {CARD_RIGHT_HZ} Hz {:.5} / {CARD_LEFT_HZ} Hz {:.5}",
        left.0, left.1, right.0, right.1
    );
    assert!(left.0 > 0.001 && right.0 > 0.001, "both tones arrived");
    assert!(
        left.0 >= SEPARATION * left.1,
        "the left channel is the left tone: mixed down? {left:?}"
    );
    assert!(
        right.0 >= SEPARATION * right.1,
        "the right channel is the right tone: mixed down? {right:?}"
    );

    save_hangout_bitrate(&rig, 48).await;
    let mono = hear_microphone(&mut watcher, 1).await;
    let both = (
        tone_power(&mono, 1, 0, CARD_LEFT_HZ),
        tone_power(&mono, 1, 0, CARD_RIGHT_HZ),
    );
    eprintln!(
        "mono microphone: {CARD_LEFT_HZ} Hz {:.5}, {CARD_RIGHT_HZ} Hz {:.5}",
        both.0, both.1
    );
    assert!(
        both.0 > 0.001 && both.1 > 0.001,
        "both tones in the one channel: {both:?}"
    );

    watcher.leave().await;
    leave_and_hear_the_chime(&rig).await;
    rig.handle.shutdown().await;
}
