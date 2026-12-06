//! In-game overlay acceptance (Overlay plan, Task 14; #705): one session of the whole client,
//! end to end, on the in-process `DevServer` playing `fixtures/scenarios/overlay.toml`, with the
//! scenario's scripted `FakeRoom` in place of LiveKit, the fake screen capture, the fake overlay
//! surface (`flaxative_platform::overlay::fake`) in place of a window, a renderer that records the
//! frames it is asked to draw in place of iced's, and a fake clock that moves only when the test
//! says. No window, no display, no GPU: nothing here can reach the desktop.
//!
//! login with the overlay off (nothing drawn through a whole call) → switched on outside a call
//! (nothing mapped) → "Show a preview" (five sample rows, gone after 10 s) → join Hangout with the
//! window focused (nothing mapped) → the window loses focus (10 rows and "+4 more", the own row
//! first, the scenario's marks) → a member speaks and stops → the fourteenth row speaks
//! (promoted, back after the linger) → a join and a leave (two notes, gone after 4 s) → six
//! change at once (no notes) → own mute and deafen → "Only people speaking" → the shortcut →
//! corner, size, opacity, display → the session locks → screen shares (a surface that cannot
//! keep the window out of captures, one that can, a window share) → the media connection drops
//! and returns → the surface is lost → the renderer panics (the call goes on) → off and on → the
//! DM call → leave → shut down in a call. Every step is asserted on the published snapshots, on
//! the fake surface's calls and on the frames drawn; across the run, presents match distinct
//! frames, nothing is drawn while the clock stands still, and the log carries no name.
//!
//! The users are the scenario's, all made up. What only Charles can check (a real compositor, a
//! real game, Windows) is his checklist in `docs/acceptance/overlay.md`.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use flaxative::overlay_rt::{
    FrameRenderer, OverlayClock, OverlayRuntime, OverlayServices, OverlayWaker, RendererFactory,
    SurfaceSource,
};
use flaxative::{AppSnapshot, CaptureBackend, Config, Handle, Runtime};
use flaxative_capture::fake::FakeCaptureControl;
use flaxative_core::overlay::{
    Banner, CaptureExclusion, DeafMark, MuteMark, NoteKind, OverlayAvailability, OverlayBackend,
    OverlayCorner, OverlayFrame, OverlayList, OverlayOutput, OverlaySettingChange, OverlaySize,
    Unavailable,
};
use flaxative_core::selectors::voice_status;
use flaxative_core::shell::{SessionEvent, ShellEvent, ShortcutAction, ShortcutEvent};
use flaxative_core::voice::stream::GoLive;
use flaxative_core::voice::{SourceChoice, VoiceConnection};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_platform::overlay::fake::{FakeCall, FakeOverlayControl};
use flaxative_platform::overlay::{
    OverlayOptions, SurfaceEvent, display_connections, forbidden, system_overlay,
};
use flaxative_ui::overlay::{Avatars, OverlayBitmap};
use flaxative_ui::screens::settings::voice_video::overlay::{self as page, Message};
use fluxer_proto::Snowflake;
use fluxer_proto::status::VoiceStatusParticipant;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/overlay_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Hangout: 13 members besides the signed-in user.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The DM with ada.
const DM_WITH_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
const CHARLIE: &str = "1554240000000000001";
const ADA: &str = "1554240000000000002";
const GRACE: &str = "1554240000000000004";
const LINUS: &str = "1554240000000000005";
const HEDY: &str = "1554240000000000006";
const JUNIPER: &str = "1554240000000001004";
const KESTREL: &str = "1554240000000001005";
const MARLOWE: &str = "1554240000000001006";
const ZEPHYR: &str = "1554240000000001010";
/// The members of `six-leave` and `six-return`.
const SIX: [&str; 6] = [
    "1554240000000001001",
    "1554240000000001002",
    "1554240000000001003",
    "1554240000000001007",
    "1554240000000001008",
    "1554240000000001009",
];
/// Every display name of the scenario's members: none may reach the log.
const NAMES: [&str; 15] = [
    "Ada L.",
    "Grace H.",
    "Linus",
    "Hedy",
    "Bartholomew",
    "Featherstonehaugh",
    "نور الهدى",
    "Pixel 🎮",
    "Juniper",
    "Kestrel",
    "Marlowe",
    "Odette",
    "Quill",
    "Rosalind",
    "Zephyr",
];
/// Hangout's rows with the window unfocused, in the panel's order: the own row, then by name.
const HANGOUT_ROWS: [&str; 10] = [
    "Charlie",
    "ada",
    "Bartholomew Featherstonehaugh-Winterbottom the Third",
    "Grace H.",
    "Hedy",
    "Juniper",
    "Kestrel",
    "Marlowe",
    "Odette",
    "Pixel 🎮",
];
const STEP: Duration = Duration::from_secs(30);

/// Everything the process logs, at every level but `trace`, from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || LogCapture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("debug,hyper=info,h2=info,rustls=info,reqwest=info")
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

/// The overlay's clock: it moves only when the test says, and the thread is told
/// ([`OverlayWaker::tick`]).
#[derive(Default)]
struct FakeClock(AtomicU64);

impl OverlayClock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    fn waits(&self) -> bool {
        false
    }
}

/// What the recording renderer saw, a switch that makes its next frame panic, and a gate that
/// holds its next draw (a slow draw: the thread is busy while the store goes on).
#[derive(Clone, Default)]
struct Drawn {
    frames: Arc<Mutex<Vec<OverlayFrame>>>,
    panic_next: Arc<AtomicBool>,
    /// `(closed, waiting)`.
    gate: Arc<(Mutex<(bool, bool)>, Condvar)>,
}

impl Drawn {
    fn frames(&self) -> Vec<OverlayFrame> {
        self.frames
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn last(&self) -> OverlayFrame {
        self.frames().last().cloned().expect("a frame was drawn")
    }

    fn close_gate(&self) {
        let (state, _) = &*self.gate;
        state.lock().unwrap_or_else(PoisonError::into_inner).0 = true;
    }

    fn open_gate(&self) {
        let (state, wake) = &*self.gate;
        state.lock().unwrap_or_else(PoisonError::into_inner).0 = false;
        wake.notify_all();
    }

    /// A draw is held at the gate.
    fn held(&self) -> bool {
        let (state, _) = &*self.gate;
        state.lock().unwrap_or_else(PoisonError::into_inner).1
    }
}

/// Records each frame and draws a bitmap 40 logical pixels wide and one device pixel high per
/// line (the rows, the notes, one more).
struct RecordingRenderer(Drawn);

impl FrameRenderer for RecordingRenderer {
    fn render(
        &mut self,
        frame: &OverlayFrame,
        _avatars: &Avatars,
        scale: f32,
        opaque: bool,
    ) -> OverlayBitmap {
        {
            let (state, wake) = &*self.0.gate;
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            while state.0 {
                state.1 = true;
                state = wake.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
            state.1 = false;
        }
        assert!(
            !self.0.panic_next.swap(false, Ordering::SeqCst),
            "the recording renderer was told to fail"
        );
        self.0
            .frames
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(frame.clone());
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "small positive test sizes"
        )]
        let width = (40.0 * scale).ceil() as u32;
        let lines = frame.rows.len() + frame.notes.len() + 1;
        let height = u32::try_from(lines).expect("few lines");
        let fill = if opaque { 255 } else { 0 };
        OverlayBitmap {
            width,
            height,
            scale,
            pixels: vec![fill; (width * height * 4) as usize],
        }
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    surface: FakeOverlayControl,
    clock: Arc<FakeClock>,
    waker: OverlayWaker,
    drawn: Drawn,
    capture: FakeCaptureControl,
    record_dir: PathBuf,
    /// Present counts after which the same frame may be presented again: the window was lost
    /// or moved to another display.
    repeats: Vec<usize>,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn start() -> Self {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let record_dir = dir.path().join("record");
        let (surfaces, surface) = SurfaceSource::fake();
        // A back end that cannot keep the window out of captures (X11, Wayland).
        surface.set_exclusion(CaptureExclusion::NotSupported);
        let drawn = Drawn::default();
        let renderer: RendererFactory = {
            let drawn = drawn.clone();
            Arc::new(move || Box::new(RecordingRenderer(drawn.clone())) as Box<dyn FrameRenderer>)
        };
        let clock = Arc::new(FakeClock(AtomicU64::new(1_000)));
        let waker = OverlayWaker::new();
        let capture = FakeCaptureControl::new();
        let config = Config {
            devserver: Some("overlay".to_owned()),
            record: Some(record_dir.clone()),
            ..Config::default()
        };
        // The scenario's own voice backend: its script drives the fake room.
        let (events, _applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_capture_backend(CaptureBackend::fake(capture.clone()))
                .with_overlay(renderer, Some(surfaces))
                .with_overlay_clock(Arc::clone(&clock) as Arc<dyn OverlayClock>, waker.clone())
                .start();
        Self {
            events,
            handle,
            surface,
            clock,
            waker,
            drawn,
            capture,
            record_dir,
            repeats: Vec::new(),
            _dir: dir,
        }
    }

    async fn act(&self, action: UserAction) {
        self.send(CoreEvent::User(action)).await;
    }

    async fn send(&self, event: CoreEvent) {
        self.events
            .send(event)
            .await
            .expect("the runtime is running");
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    fn app(&self) -> AppSnapshot {
        self.handle.snapshot()
    }

    /// What the settings page sends for `message`, sent; `None` from the page (a disabled
    /// control) fails the test.
    async fn page(&self, message: Message) {
        let action = page::update(message.clone(), &self.app())
            .unwrap_or_else(|| panic!("the page refused {message:?}"));
        self.act(action).await;
    }

    /// A control of the overlay section changed; waits until the store has it and the
    /// overlay's thread has handled it.
    async fn set(&self, change: OverlaySettingChange) {
        self.page(Message::Set(change.clone())).await;
        let expected = change.clone();
        self.wait_for(&format!("the setting {change:?}"), move |app| {
            app.machine.settings.as_ref().is_some_and(|settings| {
                let mut overlay = (*settings.overlay).clone();
                let before = overlay.clone();
                overlay.apply(expected.clone());
                overlay == before
            })
        })
        .await;
        self.sync();
    }

    /// Runs a scripted step of the scenario.
    fn trigger(&self, step: &str) {
        self.handle
            .voice_script()
            .expect("a devserver")
            .trigger(step)
            .unwrap_or_else(|error| panic!("step {step}: {error}"));
    }

    /// Waits until the overlay's thread has handled everything sent to it.
    fn sync(&self) {
        self.waker.sync();
    }

    fn now(&self) -> u64 {
        self.clock.now_ms()
    }

    /// The clock moves on by `ms`; the thread looks at its deadlines.
    fn advance(&self, ms: u64) {
        self.clock.0.fetch_add(ms, Ordering::SeqCst);
        self.waker.tick();
        self.sync();
    }

    fn presented(&self) -> usize {
        self.surface.presented()
    }

    fn mapped(&self) -> usize {
        self.surface.mapped()
    }

    /// Nothing is drawn while the clock stands still and nothing changes.
    fn quiet(&self, when: &str) {
        let before = self.presented();
        for _ in 0..3 {
            self.waker.tick();
            self.sync();
        }
        assert_eq!(
            self.presented(),
            before,
            "a present with nothing new: {when}"
        );
    }

    /// Exactly `count` presents since `before`, and the last frame drawn is `frame`'s.
    fn presents_since(&self, before: usize, count: usize, what: &str) -> OverlayFrame {
        assert_eq!(self.presented(), before + count, "presents: {what}");
        assert_eq!(self.mapped(), 1, "mapped: {what}");
        self.drawn.last()
    }

    /// Opens the picker, shares `source` and waits until the store counts the share.
    async fn share(&self, source: &str) {
        self.act(UserAction::OpenScreenSharePicker { switch: false })
            .await;
        self.wait_for("the picker lists the sources", |app| {
            app.voice.streams.outgoing == GoLive::Picking { switch: false }
                && app.voice.streams.capture_sources.is_some()
        })
        .await;
        self.act(UserAction::StartScreenShare(SourceChoice::Source(
            source.to_owned(),
        )))
        .await;
        // The own row's "LIVE" comes with the server's echo of the op 4.
        self.wait_for("the share is live and echoed", |app| {
            matches!(app.voice.streams.outgoing, GoLive::Live { .. })
                && participant(app, CHARLIE).is_some_and(|row| row.streaming)
        })
        .await;
        self.sync();
    }

    async fn stop_share(&self) {
        self.act(UserAction::StopScreenShare).await;
        self.wait_for("the share stopped and the stop echoed", |app| {
            app.voice.streams.outgoing == GoLive::Idle
                && participant(app, CHARLIE).is_some_and(|row| !row.streaming)
        })
        .await;
        self.sync();
    }

    async fn join(&self, channel_id: Snowflake) {
        self.act(UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id,
        })
        .await;
        self.wait_for("connected", |app| connected_to(app, channel_id))
            .await;
        self.sync();
    }

    async fn shortcut(&self) {
        for pressed in [true, false] {
            self.send(CoreEvent::Shell(ShellEvent::Shortcut(ShortcutEvent {
                action: ShortcutAction::ToggleOverlay,
                pressed,
            })))
            .await;
        }
    }

    /// Waits until `user` speaks (or stops), as the store's voice status says.
    async fn speaking(&self, user: &str, speaking: bool) {
        self.wait_for(&format!("{user} speaking: {speaking}"), |app| {
            participant(app, user).is_some_and(|row| row.speaking == speaking)
        })
        .await;
        self.sync();
    }

    async fn availability(&self, what: &str, condition: impl Fn(&OverlayAvailability) -> bool) {
        self.wait_for(what, |app| condition(&app.machine.overlay.availability))
            .await;
        self.sync();
    }
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
        && app.guilds.by_id.contains_key(&GUILD)
        && app.machine.settings.is_some()
}

fn connected_to(app: &App, channel_id: Snowflake) -> bool {
    matches!(&app.voice.connection, VoiceConnection::Connected { target, .. } if target.channel_id == channel_id)
}

fn participant(app: &App, user: &str) -> Option<VoiceStatusParticipant> {
    voice_status(app)?
        .channel?
        .participants
        .into_iter()
        .find(|participant| participant.user_id == user)
}

/// The user ids of the current call, as the store's voice status lists them.
fn participants_of(app: &App) -> Vec<String> {
    voice_status(app)
        .and_then(|status| status.channel)
        .map(|channel| {
            channel
                .participants
                .into_iter()
                .map(|participant| participant.user_id)
                .collect()
        })
        .unwrap_or_default()
}

fn in_call(app: &App, user: &str) -> bool {
    participant(app, user).is_some()
}

fn names(frame: &OverlayFrame) -> Vec<&str> {
    frame.rows.iter().map(|row| row.name.as_str()).collect()
}

fn row<'a>(frame: &'a OverlayFrame, user: &str) -> &'a flaxative_core::overlay::OverlayRow {
    frame
        .rows
        .iter()
        .find(|row| row.user_id == user)
        .unwrap_or_else(|| panic!("{user} has a row"))
}

fn ready(exclusion: CaptureExclusion) -> impl Fn(&OverlayAvailability) -> bool {
    move |availability| {
        *availability
            == OverlayAvailability::Ready {
                backend: OverlayBackend::Fake,
                experimental: false,
                exclusion,
            }
    }
}

fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            found.push((path, bytes));
        }
    }
    found
}

/// Polls `condition` (something outside the store) until it holds.
async fn poll(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + STEP;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // One session, in order, as the acceptance list reads.
async fn overlay_session_end_to_end() {
    let mut rig = Rig::start();

    // ---- login with the overlay off: nothing through a whole call -----------------------------
    let app = rig.wait_for("login and READY", logged_in).await;
    assert!(
        !app.machine
            .settings
            .as_ref()
            .expect("loaded")
            .overlay
            .enabled,
        "off by default"
    );
    rig.join(HANGOUT).await;
    rig.act(UserAction::WindowFocus(false)).await;
    rig.trigger("ada-speaks");
    rig.speaking(ADA, true).await;
    rig.trigger("ada-stops");
    rig.speaking(ADA, false).await;
    rig.act(UserAction::WindowFocus(true)).await;
    rig.act(UserAction::LeaveVoice).await;
    rig.wait_for("left", |app| {
        voice_status(app).is_none_or(|status| status.channel.is_none())
    })
    .await;
    assert!(!rig.waker.is_started(), "no overlay thread while it is off");
    assert_eq!(rig.presented(), 0);
    assert!(
        rig.surface.calls().is_empty(),
        "no window was asked for anything"
    );

    // ---- switched on outside a call: nothing mapped ---------------------------------------------
    rig.set(OverlaySettingChange::Enabled(true)).await;
    assert!(!rig.waker.is_started(), "not wanted outside a call");
    assert_eq!(rig.mapped(), 0);
    assert_eq!(rig.presented(), 0);

    // ---- "Show a preview": five sample rows for 10 s ---------------------------------------------
    let preview_at = rig.now();
    rig.page(Message::Preview).await;
    poll("the overlay's thread started", || rig.waker.is_started()).await;
    rig.availability("a back end is ready", ready(CaptureExclusion::NotSupported))
        .await;
    rig.wait_for("not in a call", |app| {
        page::model(app).notice.is_none() && page::model(app).preview_enabled
    })
    .await;
    rig.sync();
    let preview = rig.presents_since(0, 1, "the preview");
    assert_eq!(preview.rows.len(), 5, "five sample rows");
    assert_eq!(preview.corner, OverlayCorner::TopLeft);
    rig.quiet("the preview");
    rig.advance(preview_at + 9_999 - rig.now());
    assert_eq!(rig.mapped(), 1, "still there just before 10 s");
    rig.advance(1);
    assert_eq!(rig.mapped(), 0, "gone after 10 s");
    assert_eq!(rig.presented(), 1);

    // ---- join Hangout with the window focused: nothing mapped ------------------------------------
    rig.advance(1_000);
    rig.join(HANGOUT).await;
    rig.quiet("joined, focused");
    assert_eq!(rig.mapped(), 0, "hidden while Flaxative has the focus");
    assert_eq!(rig.presented(), 1);

    // ---- the window loses focus: 10 rows and "+4 more", own row first, the marks --------------
    rig.act(UserAction::WindowFocus(false)).await;
    rig.wait_for("unfocused", |app| !app.machine.ui.window_focused)
        .await;
    rig.sync();
    let frame = rig.presents_since(1, 1, "the window lost focus");
    assert_eq!(names(&frame), HANGOUT_ROWS);
    assert_eq!(
        frame.more, 4,
        "Quill, Rosalind, Zephyr and نور الهدى left out"
    );
    assert_eq!(frame.more_text().as_deref(), Some("+4 more"));
    assert!(
        frame.rows[0].is_self && frame.rows[0].user_id == CHARLIE,
        "own row first"
    );
    assert!(frame.notes.is_empty() && frame.banner.is_none());
    assert!(row(&frame, ADA).camera, "ada's camera");
    assert!(row(&frame, GRACE).live, "grace streams");
    assert_eq!(row(&frame, HEDY).deaf, DeafMark::Deafened);
    assert_eq!(
        row(&frame, HEDY).mute,
        MuteMark::Unmuted,
        "deafened replaces muted"
    );
    assert_eq!(row(&frame, JUNIPER).mute, MuteMark::Muted);
    assert_eq!(row(&frame, KESTREL).mute, MuteMark::Muted);
    assert_eq!(row(&frame, MARLOWE).mute, MuteMark::ServerMuted);
    assert!(frame.rows.iter().all(|row| !row.speaking));
    rig.quiet("the panel is up");

    // ---- a member speaks: one present, the ring on, at once --------------------------------------
    rig.advance(1_000);
    let before = rig.presented();
    rig.trigger("ada-speaks");
    rig.speaking(ADA, true).await;
    let frame = rig.presents_since(before, 1, "ada speaks");
    assert!(row(&frame, ADA).speaking, "the ring is on");
    rig.quiet("ada speaking");
    rig.advance(1_000);
    rig.trigger("ada-stops");
    rig.speaking(ADA, false).await;
    let frame = rig.presents_since(before, 2, "ada stopped");
    assert!(!row(&frame, ADA).speaking);
    rig.advance(2_000);
    assert_eq!(
        rig.presented(),
        before + 2,
        "her linger changes nothing in this mode"
    );

    // ---- the fourteenth row speaks: promoted, back after the linger -------------------------------
    let before = rig.presented();
    rig.trigger("zephyr-speaks");
    rig.speaking(ZEPHYR, true).await;
    let frame = rig.presents_since(before, 1, "zephyr speaks");
    assert_eq!(frame.rows.len(), 10);
    assert!(
        row(&frame, ZEPHYR).speaking,
        "promoted into the visible rows"
    );
    assert!(
        !names(&frame).contains(&"Pixel 🎮"),
        "in the last quiet row's place"
    );
    assert_eq!(frame.more, 4);
    rig.advance(1_000);
    rig.trigger("zephyr-stops");
    rig.speaking(ZEPHYR, false).await;
    let frame = rig.presents_since(before, 2, "zephyr stopped");
    assert!(!row(&frame, ZEPHYR).speaking, "still listed for the linger");
    rig.advance(1_499);
    assert_eq!(rig.presented(), before + 2);
    rig.advance(1);
    let frame = rig.presents_since(before, 3, "the linger is over");
    assert_eq!(names(&frame), HANGOUT_ROWS, "back in place");

    // ---- one joins and one leaves: two notes, gone after 4 s --------------------------------------
    rig.advance(1_000);
    let before = rig.presented();
    let joined_at = rig.now();
    rig.trigger("linus-joins");
    rig.wait_for("linus joined", |app| in_call(app, LINUS))
        .await;
    rig.sync();
    let frame = rig.presents_since(before, 1, "linus joined");
    assert_eq!(frame.notes.len(), 1);
    assert_eq!(frame.notes[0].user_id, LINUS);
    assert_eq!(frame.notes[0].kind, NoteKind::Joined);
    assert_eq!(frame.more, 5);
    rig.advance(1_000);
    rig.trigger("linus-leaves");
    rig.wait_for("linus left", |app| !in_call(app, LINUS)).await;
    rig.sync();
    let frame = rig.presents_since(before, 2, "linus left");
    let kinds: Vec<NoteKind> = frame.notes.iter().map(|note| note.kind).collect();
    assert_eq!(kinds, [NoteKind::Joined, NoteKind::Left]);
    assert_eq!(frame.notes[1].text(), "Linus left");
    rig.advance(joined_at + 4_000 - rig.now());
    let frame = rig.presents_since(before, 3, "the join note ended");
    assert_eq!(frame.notes.len(), 1, "the leave note stays its own 4 s");
    rig.advance(1_000);
    let frame = rig.presents_since(before, 4, "the leave note ended");
    assert!(frame.notes.is_empty());
    rig.quiet("the notes are gone");

    // ---- six change at once: no notes ----------------------------------------------------------------
    // The draw of ada's ring is held while the six leave, as a slow draw would be: the thread
    // takes the six snapshots in one wake.
    rig.advance(1_000);
    let before = rig.presented();
    rig.drawn.close_gate();
    rig.trigger("ada-speaks");
    rig.speaking(ADA, true).await;
    poll("the draw is held", || rig.drawn.held()).await;
    rig.trigger("six-leave");
    rig.wait_for("six left", |app| SIX.iter().all(|user| !in_call(app, user)))
        .await;
    rig.drawn.open_gate();
    rig.sync();
    rig.advance(100);
    let frame = rig.presents_since(before, 2, "six left");
    assert!(frame.notes.is_empty(), "six at once is no note");
    assert_eq!(frame.rows.len(), 8, "the own row and seven others");
    assert_eq!(frame.more, 0);
    rig.advance(1_000);
    rig.drawn.close_gate();
    rig.trigger("ada-stops");
    rig.speaking(ADA, false).await;
    poll("the draw is held", || rig.drawn.held()).await;
    rig.trigger("six-return");
    rig.wait_for("six are back", |app| {
        SIX.iter().all(|user| in_call(app, user))
    })
    .await;
    rig.drawn.open_gate();
    rig.sync();
    rig.advance(100);
    let frame = rig.presents_since(before, 4, "six are back");
    assert!(frame.notes.is_empty(), "six at once is no note");
    assert_eq!(names(&frame), HANGOUT_ROWS);
    rig.advance(2_000);

    // ---- own mute and deafen: the own row's marks --------------------------------------------------
    let before = rig.presented();
    rig.act(UserAction::ToggleSelfMute).await;
    rig.wait_for("muted", |app| {
        participant(app, CHARLIE).is_some_and(|row| row.self_mute)
    })
    .await;
    rig.sync();
    let frame = rig.presents_since(before, 1, "own mute");
    assert_eq!(frame.rows[0].mute, MuteMark::Muted);
    rig.advance(1_000);
    rig.act(UserAction::ToggleSelfDeaf).await;
    rig.wait_for("deafened", |app| {
        participant(app, CHARLIE).is_some_and(|row| row.self_deaf)
    })
    .await;
    rig.sync();
    let frame = rig.presents_since(before, 2, "own deafen");
    assert_eq!(frame.rows[0].deaf, DeafMark::Deafened);
    assert_eq!(
        frame.rows[0].mute,
        MuteMark::Unmuted,
        "deafened replaces muted"
    );
    rig.advance(1_000);
    rig.act(UserAction::ToggleSelfDeaf).await;
    rig.wait_for("hearing", |app| {
        participant(app, CHARLIE).is_some_and(|row| !row.self_deaf)
    })
    .await;
    rig.sync();
    rig.advance(1_000);
    if participant(&rig.app(), CHARLIE).is_some_and(|row| row.self_mute) {
        rig.act(UserAction::ToggleSelfMute).await;
    }
    rig.wait_for("unmuted", |app| {
        participant(app, CHARLIE).is_some_and(|row| !row.self_mute && !row.self_deaf)
    })
    .await;
    rig.sync();
    rig.advance(1_000);
    let frame = rig.drawn.last();
    assert_eq!(frame.rows[0].mute, MuteMark::Unmuted);
    assert_eq!(frame.rows[0].deaf, DeafMark::Hearing);

    // ---- "Only people speaking": unmapped while nobody speaks --------------------------------------
    rig.set(OverlaySettingChange::List(OverlayList::SpeakingOnly))
        .await;
    assert_eq!(rig.mapped(), 0, "nobody speaks");
    rig.advance(1_000);
    let before = rig.presented();
    rig.trigger("ada-speaks");
    rig.speaking(ADA, true).await;
    let frame = rig.presents_since(before, 1, "a speaker");
    assert_eq!(names(&frame), ["ada"]);
    rig.advance(1_000);
    let stopped_at = rig.now();
    rig.trigger("ada-stops");
    rig.speaking(ADA, false).await;
    assert_eq!(rig.mapped(), 1, "lingers");
    rig.advance(stopped_at + 1_499 - rig.now());
    assert_eq!(rig.mapped(), 1, "still lingering");
    rig.advance(1);
    assert_eq!(rig.mapped(), 0, "gone 1500 ms after");
    rig.advance(1_000);
    rig.set(OverlaySettingChange::List(OverlayList::Everyone))
        .await;
    assert_eq!(rig.mapped(), 1);

    // ---- the shortcut hides and shows -----------------------------------------------------------------
    rig.advance(1_000);
    rig.shortcut().await;
    rig.wait_for("toggled off", |app| app.machine.overlay.hidden)
        .await;
    rig.sync();
    assert_eq!(rig.mapped(), 0);
    rig.advance(1_000);
    let before = rig.presented();
    rig.shortcut().await;
    rig.wait_for("toggled on", |app| !app.machine.overlay.hidden)
        .await;
    rig.sync();
    rig.presents_since(before, 1, "shown again");

    // ---- corner, size, opacity, display: one present each ---------------------------------------------
    rig.advance(1_000);
    let before = rig.presented();
    rig.set(OverlaySettingChange::Corner(OverlayCorner::BottomRight))
        .await;
    let frame = rig.presents_since(before, 1, "corner");
    assert_eq!(frame.corner, OverlayCorner::BottomRight);
    let placement = rig.surface.last_placement().expect("placed");
    assert_eq!(placement.corner, OverlayCorner::BottomRight);
    rig.advance(1_000);
    rig.set(OverlaySettingChange::Size(OverlaySize::Large))
        .await;
    let frame = rig.presents_since(before, 2, "size");
    assert_eq!(frame.size, OverlaySize::Large);
    rig.advance(1_000);
    rig.set(OverlaySettingChange::Opacity(50)).await;
    let frame = rig.presents_since(before, 3, "opacity");
    assert_eq!(frame.opacity, 50);
    // The back end reports two outputs; the "Display" list shows them.
    rig.surface.send(SurfaceEvent::Outputs(vec![
        output("DP-1", 0),
        output("HDMI-A-1", 1920),
    ]));
    rig.advance(1_000);
    rig.wait_for("the outputs", |app| app.machine.overlay.outputs.len() == 2)
        .await;
    assert!(
        page::model(&rig.app()).displays.is_some(),
        "the list is shown"
    );
    assert_eq!(rig.presented(), before + 3, "outputs alone draw nothing");
    rig.advance(1_000);
    rig.repeats.push(before + 3);
    rig.set(OverlaySettingChange::Output(Some("HDMI-A-1".to_owned())))
        .await;
    rig.presents_since(before, 4, "display");
    let placement = rig.surface.last_placement().expect("placed");
    assert_eq!(placement.output.as_deref(), Some("HDMI-A-1"));
    rig.quiet("placed");

    // ---- the session locks and unlocks ---------------------------------------------------------------
    rig.advance(1_000);
    rig.send(CoreEvent::Shell(ShellEvent::Session(SessionEvent::Locked)))
        .await;
    rig.wait_for("locked", |app| app.machine.overlay.locked)
        .await;
    rig.sync();
    assert_eq!(rig.mapped(), 0);
    rig.advance(1_000);
    let before = rig.presented();
    rig.send(CoreEvent::Shell(ShellEvent::Session(
        SessionEvent::Unlocked,
    )))
    .await;
    rig.wait_for("unlocked", |app| !app.machine.overlay.locked)
        .await;
    rig.sync();
    rig.presents_since(before, 1, "unlocked");

    // ---- a screen share, the back end cannot exclude: hidden; "Show in screen captures": shown -----
    rig.advance(1_000);
    rig.share("screen:0").await;
    assert_eq!(rig.mapped(), 0, "hidden while sharing a screen");
    assert_eq!(rig.surface.capturable(), Some(false));
    rig.advance(1_000);
    rig.set(OverlaySettingChange::InCaptures(true)).await;
    assert_eq!(rig.surface.capturable(), Some(true));
    assert_eq!(rig.mapped(), 1, "shown in captures, as asked");
    rig.stop_share().await;

    // ---- the same with a back end that keeps the window out: it stays ------------------------------
    rig.surface.set_exclusion(CaptureExclusion::Excluded);
    rig.advance(1_000);
    rig.set(OverlaySettingChange::InCaptures(false)).await;
    rig.availability(
        "the window is kept out of captures",
        ready(CaptureExclusion::Excluded),
    )
    .await;
    assert_eq!(
        rig.surface.capturable(),
        Some(false),
        "set_capturable(false)"
    );
    let calls = rig.surface.calls();
    assert_eq!(
        calls.last(),
        Some(&FakeCall::SetCapturable(false)),
        "asked to keep the window out"
    );
    rig.advance(1_000);
    rig.share("screen:0").await;
    assert_eq!(rig.mapped(), 1, "excluded: no need to hide");
    rig.stop_share().await;

    // ---- a window share: it stays (the panel is not in the window) ----------------------------------
    rig.surface.set_exclusion(CaptureExclusion::NotSupported);
    rig.set(OverlaySettingChange::InCaptures(true)).await;
    rig.set(OverlaySettingChange::InCaptures(false)).await;
    rig.availability(
        "back to a back end that cannot exclude",
        ready(CaptureExclusion::NotSupported),
    )
    .await;
    rig.advance(1_000);
    rig.share("window:100").await;
    let window = flaxative_capture::SourceChoice::Source("window:100".to_owned());
    poll("the window is captured", || {
        rig.capture.current_source().as_ref() == Some(&window)
    })
    .await;
    rig.sync();
    assert_eq!(rig.mapped(), 1, "a window share does not show the panel");
    rig.stop_share().await;

    // ---- the media connection drops and returns: the banner ------------------------------------------
    rig.advance(1_000);
    let before = rig.presented();
    rig.trigger("connection-drops");
    rig.wait_for("reconnecting", |app| {
        matches!(app.voice.connection, VoiceConnection::Reconnecting { .. })
    })
    .await;
    rig.sync();
    let frame = rig.presents_since(before, 1, "reconnecting");
    assert_eq!(frame.banner, Some(Banner::Reconnecting));
    assert_eq!(frame.rows.len(), 10, "the last known rows stay");
    rig.advance(1_000);
    rig.trigger("connection-returns");
    rig.wait_for("connected again", |app| connected_to(app, HANGOUT))
        .await;
    rig.sync();
    let frame = rig.presents_since(before, 2, "back");
    assert_eq!(frame.banner, None);

    // ---- the surface is lost: a new one at the next frame ---------------------------------------------
    rig.advance(1_000);
    let before = rig.presented();
    let made = rig.surface.surfaces();
    rig.repeats.push(before);
    rig.surface.lose();
    assert_eq!(rig.mapped(), 0);
    rig.advance(1_000);
    rig.presents_since(before, 1, "a new window");
    assert_eq!(rig.surface.surfaces(), made + 1);

    // ---- the renderer panics: the call goes on, the settings say so ------------------------------------
    rig.advance(1_000);
    let before = rig.presented();
    rig.drawn.panic_next.store(true, Ordering::SeqCst);
    rig.trigger("ada-speaks");
    rig.speaking(ADA, true).await;
    rig.availability("the overlay failed", |availability| {
        matches!(availability, OverlayAvailability::Failed(_))
    })
    .await;
    assert_eq!(rig.mapped(), 0, "the window went with the fault");
    assert_eq!(rig.presented(), before);
    let app = rig.app();
    assert!(connected_to(&app, HANGOUT), "the call goes on");
    let notice = page::model(&app).notice.expect("the settings say why");
    assert!(notice.contains("Turn it off and on again"), "{notice}");
    rig.trigger("ada-stops");
    rig.speaking(ADA, false).await;
    rig.advance(1_000);
    assert_eq!(rig.presented(), before, "not restarted by itself");

    // ---- switched off and on: it works again --------------------------------------------------------
    rig.set(OverlaySettingChange::Enabled(false)).await;
    assert_eq!(rig.mapped(), 0);
    rig.advance(1_000);
    // A new window shows the frame the failed one could not.
    rig.repeats.push(before);
    rig.set(OverlaySettingChange::Enabled(true)).await;
    rig.availability("ready again", ready(CaptureExclusion::NotSupported))
        .await;
    rig.presents_since(before, 1, "working again");

    // ---- the DM call: its two rows --------------------------------------------------------------------
    rig.advance(1_000);
    rig.trigger("ada-calls");
    rig.wait_for("ada's call", |app| {
        app.voice.calls.by_channel.contains_key(&DM_WITH_ADA)
    })
    .await;
    rig.act(UserAction::AcceptCall(DM_WITH_ADA)).await;
    rig.wait_for("in the DM call", |app| connected_to(app, DM_WITH_ADA))
        .await;
    rig.sync();
    rig.advance(1_000);
    let frame = rig.drawn.last();
    assert_eq!(rig.mapped(), 1);
    // The DM's voice states: the signed-in user and ada, who joined the call she made
    // (#1080); the panel lists exactly the call.
    let users: Vec<&str> = frame.rows.iter().map(|row| row.user_id.as_str()).collect();
    let call: Vec<String> = participants_of(&rig.app());
    assert_eq!(users, call, "the DM call's rows");
    assert_eq!(users, [CHARLIE, ADA], "own row first, then the caller");
    assert!(!users.contains(&GRACE), "nobody of Hangout");
    assert_eq!(frame.more, 0);
    assert!(frame.notes.is_empty(), "a new call is no join");

    // ---- leave: nothing mapped ------------------------------------------------------------------------
    rig.act(UserAction::LeaveVoice).await;
    rig.wait_for("left", |app| {
        voice_status(app).is_none_or(|status| status.channel.is_none())
    })
    .await;
    rig.sync();
    assert_eq!(rig.mapped(), 0);
    rig.quiet("out of a call");

    // ---- shut down in a call: nothing mapped -----------------------------------------------------------
    rig.advance(1_000);
    let before = rig.presented();
    rig.join(HANGOUT).await;
    rig.presents_since(before, 1, "back in Hangout");

    // ---- across the run: one present per distinct frame -------------------------------------------------
    let frames = rig.drawn.frames();
    assert_eq!(
        frames.len(),
        rig.presented(),
        "every frame drawn was presented"
    );
    let calls = rig.surface.calls();
    let mut presents = 0;
    let mut hidden_since = true;
    let mut previous: Option<&OverlayFrame> = None;
    for call in &calls {
        match call {
            FakeCall::Present { .. } => {
                let frame = &frames[presents];
                if let Some(previous) = previous
                    && !hidden_since
                    && !rig.repeats.contains(&presents)
                {
                    assert_ne!(
                        previous, frame,
                        "present {presents} shows the same frame again"
                    );
                }
                previous = Some(frame);
                presents += 1;
                hidden_since = false;
            }
            FakeCall::Hide => hidden_since = true,
            FakeCall::SetCapturable(_) => {}
        }
    }
    assert_eq!(presents, frames.len());

    let Rig {
        handle,
        surface,
        waker,
        record_dir,
        ..
    } = rig;
    tokio::time::timeout(STEP, handle.shutdown())
        .await
        .expect("the shutdown ends");
    assert_eq!(surface.mapped(), 0, "nothing mapped after the shutdown");
    assert!(!waker.is_started(), "the overlay's thread ended");

    // ---- the log and the recording ----------------------------------------------------------------------
    let log = logs()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let text = String::from_utf8_lossy(&log);
    assert!(
        text.contains("overlay: frame shown"),
        "the test saw the overlay's log"
    );
    for name in NAMES {
        assert!(!text.contains(name), "{name} is in the log");
    }
    for word in ["joined", "+4 more", "Reconnecting…"] {
        assert!(
            !text.contains(word),
            "the overlay's text {word} is in the log"
        );
    }
    // The signed-in user's avatar is the only one of the scenario: its URL, and any other,
    // stays out of the log.
    assert!(!text.contains("/avatars/"), "an avatar URL is in the log");
    // `--record` is a tee of the server's traffic (which names the members, as the server sent
    // them); the overlay adds nothing to it: no file of its own, none of its texts.
    let recorded = files_under(&record_dir);
    assert!(!recorded.is_empty(), "the session was recorded");
    for (path, bytes) in recorded {
        let file = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        assert!(
            ["gateway.jsonl", "rest.jsonl"].contains(&file),
            "only the tee's files: {file}"
        );
        let text = String::from_utf8_lossy(&bytes);
        for word in ["Linus joined", "Linus left", "+4 more", "Reconnecting…"] {
            assert!(!text.contains(word), "{word} in {}", path.display());
        }
    }
}

/// "More than five changes, no note" counts per batch of the store's loop (#1083): six
/// members leaving in one burst of `VOICE_STATE_UPDATE`s give no note even while the overlay's
/// thread idles (nothing holds its draw). On one tokio thread the gateway's six events are all
/// queued before the store's loop runs again, so they are one batch.
#[tokio::test(flavor = "current_thread")]
async fn six_leaving_in_one_burst_is_no_note_while_the_thread_idles() {
    let rig = Rig::start();
    rig.wait_for("login and READY", logged_in).await;
    rig.set(OverlaySettingChange::Enabled(true)).await;
    rig.join(HANGOUT).await;
    rig.act(UserAction::WindowFocus(false)).await;
    rig.wait_for("unfocused", |app| !app.machine.ui.window_focused)
        .await;
    rig.sync();
    rig.advance(1_000);
    let before = rig.presented();
    assert!(before >= 1, "the panel is up");
    assert!(rig.drawn.last().notes.is_empty());

    rig.trigger("six-leave");
    rig.wait_for("six left", |app| SIX.iter().all(|user| !in_call(app, user)))
        .await;
    rig.sync();
    rig.advance(100);
    let frame = rig.drawn.last();
    assert!(
        frame
            .rows
            .iter()
            .all(|row| !SIX.contains(&row.user_id.as_str())),
        "the six rows are gone: {:?}",
        names(&frame)
    );
    assert!(rig.presented() > before, "the leave was drawn");
    assert!(
        frame.notes.is_empty(),
        "six at once is no note: {:?}",
        frame.notes
    );
    rig.handle.shutdown().await;
}

fn output(name: &str, x: i32) -> OverlayOutput {
    OverlayOutput {
        name: name.to_owned(),
        x,
        y: 0,
        width: 1920,
        height: 1080,
    }
}

/// `cargo xtask ci` runs every test with `FLUXER_OVERLAY_FORBID=1` (`xtask/src/main.rs` checks
/// that it sets it): then the system's back end refuses before it connects to anything, and the
/// client's overlay runtime reports why and starts nothing. Without the switch this test does
/// nothing, so that it can never reach the desktop.
#[test]
fn system_overlay_connects_to_nothing_under_the_ci_switch() {
    if !forbidden() {
        eprintln!("skipped: FLUXER_OVERLAY_FORBID is not set (cargo xtask ci sets it)");
        return;
    }
    let result = system_overlay(&OverlayOptions { no_overlay: false });
    assert!(matches!(result, Err(Unavailable::Forbidden)), "refused");
    assert_eq!(display_connections(), 0, "no display connection");

    let reported = Arc::new(Mutex::new(Vec::new()));
    let mut runtime = OverlayRuntime::start(OverlayServices {
        surfaces: SurfaceSource::system(false),
        renderer: Arc::new(|| -> Box<dyn FrameRenderer> { unreachable!("nothing is drawn") }),
        images: None,
        spawner: None,
        clock: Arc::new(FakeClock::default()),
        sink: {
            let reported = Arc::clone(&reported);
            Arc::new(move |event| {
                reported
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(event);
            })
        },
    });
    runtime.execute(flaxative_core::overlay::OverlayCommand::Preview);
    assert!(!runtime.is_started(), "no thread");
    let reported = reported
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert!(
        matches!(
            &reported[..],
            [CoreEvent::Overlay(
                flaxative_core::overlay::OverlayEvent::Availability(
                    OverlayAvailability::Unavailable(Unavailable::Forbidden)
                )
            )]
        ),
        "{reported:?}"
    );
    runtime.shutdown();
    assert_eq!(display_connections(), 0, "still no display connection");
}

/// The hard rule (spec §12.1): the overlay is a window of the client's own process. Nothing in
/// the overlay's modules of the three crates, the probe and the app's runtime names an API that
/// reaches into another process.
#[test]
fn overlay_modules_name_nothing_that_touches_another_process() {
    const FORBIDDEN: [&str; 8] = [
        "OpenProcess",
        "CreateRemoteThread",
        "WriteProcessMemory",
        "SetWindowsHookEx",
        "SetWinEventHook",
        "LD_PRELOAD",
        "ptrace",
        "process_vm_",
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let places = [
        "crates/flaxative-core/src/overlay",
        "crates/flaxative-platform/src/overlay",
        "crates/flaxative-platform/examples/overlay_probe.rs",
        "crates/flaxative-ui/src/overlay.rs",
        "crates/flaxative-ui/src/screens/settings/voice_video/overlay.rs",
        "apps/flaxative/src/overlay_rt.rs",
    ];
    let mut read = 0;
    for place in places {
        let path = root.join(place);
        let files = if path.is_dir() {
            files_under(&path)
        } else {
            vec![(path.clone(), std::fs::read(&path).expect(place))]
        };
        assert!(!files.is_empty(), "{place} has files");
        for (file, bytes) in files {
            let text = String::from_utf8_lossy(&bytes);
            for name in FORBIDDEN {
                assert!(!text.contains(name), "{} names {name}", file.display());
            }
            read += 1;
        }
    }
    assert!(read >= 12, "the overlay's files were read ({read})");
}
