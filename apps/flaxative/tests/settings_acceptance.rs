//! User settings acceptance (Settings plan, Task 24; spec §2, §13): the whole client, end to
//! end, on the in-process `DevServer` playing the `settings` scenario, with a fake keyring, a
//! fake system colour scheme, the capture-program detector's answer and a fake game detector:
//! no window, no account, no process read, no desktop setting, never the live server.
//!
//! The scenario is `settings_acceptance`, written into a copy of the fixtures by this test:
//! `extends = "settings"` with the account's recovery kit present at the start and game
//! activity on (`[activity] presence_activities`), so that the password change has a kit to end
//! and the presence frames can carry a game. The copy's discovery says the instance signs in
//! by username (as the owner's does), and its `READY` holds a member of the account's settings
//! and a synced-preferences snapshot with members this client does not know (one at the top
//! level, one inside the accessibility block): both must survive every write byte for byte.
//!
//! Each settings page is driven as the window drives it: every click is a
//! `flaxative_ui::screens::settings::Message` through `apply_local` and `update_with`, and the
//! screen's `sync` takes each new snapshot. The main window is read through its models
//! (`screens::main::messages::model`, `rich_text::spans`, the bar) and its own functions
//! (`flaxative_ui::app::app_theme`, `scale_factor`), and its clicks go through
//! `screens::main::update` with the window's `Local`. The identity check is answered with the
//! store's `SudoAction::Submit` (its modal is the one the Profile page uses). The system's
//! colour scheme comes from `flaxative_platform::appearance` with `Source::Fake`, handed to the
//! window's `Services` by `appearance_rt::hand_to`; a capture program "runs" because the
//! capture-program detector is the devserver's fake (`StreamerSource::fake`, given with
//! `Runtime::with_streamer_source` so that the test keeps its control) and its control says one
//! runs: the detector thread's own looks report it, so nothing races them.
//!
//! 1. `appearance_time_accessibility_and_a_refused_write`: Themes (Light: one PATCH with
//!    `theme` only, the next frame is Light; the other device's theme; sync off and Coal: no
//!    PATCH, the local table holds it; System following the fake scheme) → Appearance (Dense,
//!    spacing 8, font 18, zoom 125: the message list's display and the scale factor follow,
//!    the PATCHes merged) → Language (Auto is 12-hour; 24-hour changes a rendered time) →
//!    Accessibility (saturation 0, underline links: the theme and the span model follow) →
//!    Advanced (hide blocked messages: the list drops them) → a DM call asks first, Shift
//!    skips → the server refuses the next write (the member restored, the toast) → the
//!    unknown members survive.
//! 2. `account_password_swap_and_continued_use`: Devices (the other sessions; "Sign out all
//!    other devices" leaves one) → "Change password" (a mismatch refused locally; the identity
//!    check; the new token in the API client, the fake keyring and the gateway, never in the
//!    store; the old token refused; the kit ended) → and on with the new token: "Create
//!    recovery kit" (a key in the modal, gone after close) → two-factor (the runtime's secret,
//!    a code computed here, ten backup codes, "Turn off" with a backup code) → Authorized apps
//!    → Privacy ("Everyone" off, "Block all incoming calls", the DM switch with "apply to
//!    all") → "Export my data" (pending → the export completes → "Download export" leaves as
//!    `Effect::OpenUrl` only) → "Delete my messages" with a date range (nothing before
//!    Submit; then the identity check; exactly the messages in range gone).
//! 3. `streaming_privacy_masks_everything_and_turn_off_ends_it`: streaming privacy on through
//!    the detector (the three account pages are the gate, invites masked, no notification,
//!    the overlay hidden, no game in the next presence frame) → "Turn off" on the bar (all
//!    back) → on by hand (the gate again).
//!
//! Every test captures the log of the whole process at trace level (one subscriber for this
//! binary) and its `--record` output, and searches both for every secret it used. What only
//! the real instance can show is Charles's checklist, `docs/acceptance/settings.md`.

#![cfg(feature = "devserver")]

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flaxative::admin_rt::SudoTokens;
use flaxative::appearance_rt;
use flaxative::desktop_rt::LinkOpener;
use flaxative::games_rt::{DetectorSource, GamesClock, GamesWaker, SCAN_PLAYING_MS};
use flaxative::overlay_rt::{FrameRenderer, RendererFactory, SurfaceSource};
use flaxative::record::{GATEWAY_FILE, REST_FILE};
use flaxative::streamer_rt::StreamerSource;
use flaxative::{AppSnapshot, Config, Desktop, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::{SudoAction, SudoAnswer};
use flaxative_core::event::SettingsTab;
use flaxative_core::games::{GameKey, GamesAction, GamesSettingChange, Source};
use flaxative_core::overlay::visibility::{self, HiddenBecause, Verdict};
use flaxative_core::overlay::{
    OverlayAction, OverlayAvailability, OverlayFrame, OverlaySettingChange,
};
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::account::PasswordError;
use flaxative_core::settings::data_requests::DateMode;
use flaxative_core::settings::privacy::{DmAnswer, DmSenders, FriendSource, Permission};
use flaxative_core::settings::security::TotpModal;
use flaxative_core::settings::streamer;
use flaxative_core::settings::{Private, StreamerKey, Typed};
use flaxative_core::{AdminAction, App, Auth, CoreEvent, GatewayState, Notification, UserAction};
use flaxative_platform::appearance::fake::FakeAppearance;
use flaxative_platform::appearance::{AppearanceReader, Source as AppearanceSource};
use flaxative_platform::files::SoundFiles;
use flaxative_platform::games::fake::FakeGamesControl;
use flaxative_platform::games::{GameDetector, SeenGame};
use flaxative_platform::streamer::fake::FakeCaptureAppsControl;
use flaxative_platform::{NotificationIcon, Notifier, OnClick, Paths};
use flaxative_ui::app::{Local, Services, app_theme, scale_factor};
use flaxative_ui::overlay::{Avatars, OverlayBitmap};
use flaxative_ui::screens::main::{self, calls, messages, streamer_bar};
use flaxative_ui::screens::settings::account::{AccountMessage, PasswordField};
use flaxative_ui::screens::settings::{
    self, Message as Screen, Outcome, Panel, accessibility, advanced_chat, appearance,
    backup_codes_modal, data_request, devices, language, privacy, security, themes, totp_modal,
};
use flaxative_ui::theme::palette::{Theme, ThemeId};
use flaxative_ui::widgets::rich_text::{
    INVITE_LINK_MASKED, RenderCtx, TextDisplay, mask_invite_links, parse_message, spans,
};
use flaxative_video::FrameBus;
use flaxative_voice::FakeRoom;
use fluxer_api::ApiClient;
use fluxer_devserver::{ChatStep, DEMO_PASSWORD, GatewayControl, SettingsScript};
use fluxer_proto::models::HarvestStatus;
use fluxer_proto::prefs::SyncedPreferences;
use fluxer_proto::{Snowflake, Theme as ThemeChoice, TimeFormat};
use iced::theme::Mode;
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

/// The signed-in user (charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// ada, a friend, whose DM is `DM_ADA`.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// mallory, blocked.
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_006);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "Big", 300 members (`dailyuse/big_guild.json`).
const BIG: Snowflake = Snowflake(1_554_245_914_976_059_400);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
const STEP: Duration = Duration::from_secs(30);
/// How long something that must not come is waited for.
const QUIET: Duration = Duration::from_millis(1500);
/// The fake keyring's file (`Runtime::with_devserver_session`).
const TOKEN_FILE: &str = "devserver-token";
/// The scenario this test writes into its copy of the fixtures.
const SCENARIO: &str = "settings_acceptance";
/// The passwords of the run: the demo account's, then the one it is changed to.
const NEW_PASSWORD: &str = "EXAMPLE-NEW-PASSWORD-4f1c";
const MISMATCHED: &str = "EXAMPLE-MISMATCH-PASSWORD-9a0e";
/// A member of the account's settings and of the synced snapshot that this client does not
/// know; neither may be lost by a write.
const UNKNOWN_SETTING: &str = "example_future_setting";
const UNKNOWN_SNAPSHOT_TEXT: &[u8] = b"EXAMPLE-UNKNOWN-SNAPSHOT-MEMBER";
/// The scenario's refusal (`refuse-next-write`).
const REFUSAL: &str = "Your settings could not be saved. Try again.";
/// The made-up game of the presence step.
const GAME: &str = "Example Quest";
const GAME_APP: u32 = 4_242_420;
const GAME_PID: u32 = 31_337;
/// The games clock starts this far behind the system clock (the games it sees must have
/// started before the store's clock).
const GAMES_CLOCK_BEHIND_MS: u64 = 2 * 60 * 60 * 1000;

// ---- the log ----------------------------------------------------------------------------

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
            .with_env_filter("trace,hyper=info,h2=info,rustls=info,reqwest=info")
            .with_writer(writer)
            .with_ansi(false)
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

fn log_text() -> String {
    String::from_utf8_lossy(&logs().lock().unwrap()).into_owned()
}

/// Whether `text` holds `secret` as a whole token (not inside a longer run of letters and
/// digits: a six-digit code may be part of a snowflake).
fn holds(text: &str, secret: &str) -> bool {
    text.match_indices(secret).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + secret.len()..].chars().next();
        !before.is_some_and(|c| c.is_ascii_alphanumeric())
            && !after.is_some_and(|c| c.is_ascii_alphanumeric())
    })
}

// ---- the fixtures -------------------------------------------------------------------------

/// The synced snapshot of the copy's `READY`: an accessibility block holding only a member
/// this client does not know (field 900, varint 7), then a top-level member it does not know
/// (field 900, bytes).
fn unknown_snapshot() -> Vec<u8> {
    let inner = [0xA0, 0x38, 0x07];
    let mut bytes = vec![0x0A, 3];
    bytes.extend_from_slice(&inner);
    bytes.extend_from_slice(&unknown_top_level());
    bytes
}

/// The top-level unknown member, as encoded: tag (900, length-delimited), length, text.
fn unknown_top_level() -> Vec<u8> {
    let mut bytes = vec![
        0xA2,
        0x38,
        u8::try_from(UNKNOWN_SNAPSHOT_TEXT.len()).unwrap(),
    ];
    bytes.extend_from_slice(UNKNOWN_SNAPSHOT_TEXT);
    bytes
}

/// The unknown member of the account's settings, as the fixture has it.
fn unknown_setting() -> Value {
    json!({"kept": [1, "two", {"three": null}], "flag": true})
}

/// The repository's fixtures, but: discovery says the instance signs in by username; the
/// `READY` of the daily-use scenario carries the unknown members; and `scenarios/` holds
/// [`SCENARIO`].
fn fixtures() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("settings_acceptance_fixtures");
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("remove the previous copy");
        }
        std::fs::create_dir_all(&dir).expect("make the copy");
        let changed = ["rest", "gateway", "scenarios"];
        for entry in std::fs::read_dir(&repo).expect("the fixtures") {
            let entry = entry.expect("an entry");
            let name = entry.file_name();
            if changed.iter().any(|changed| name == *changed) {
                std::fs::create_dir_all(dir.join(&name)).expect("a folder of the copy");
                for inner in std::fs::read_dir(entry.path()).expect("a fixture folder") {
                    let inner = inner.expect("an entry");
                    link(&inner.path(), &dir.join(&name).join(inner.file_name()));
                }
            } else {
                link(&entry.path(), &dir.join(&name));
            }
        }
        // Discovery: username sign-in.
        let well_known_path = dir.join("rest/well_known.json");
        let mut well_known: Value = read_json(&repo.join("rest/well_known.json"));
        well_known["features"]["account_identity"] = Value::from("username");
        replace(&well_known_path, &well_known.to_string());
        // READY: the unknown members.
        let ready_path = dir.join("gateway/dailyuse_ready.json");
        let mut ready: Value = read_json(&repo.join("gateway/dailyuse_ready.json"));
        let settings = if ready.get("d").is_some() {
            &mut ready["d"]["user_settings"]
        } else {
            &mut ready["user_settings"]
        };
        settings[UNKNOWN_SETTING] = unknown_setting();
        settings["synced_preferences"] = Value::from(
            SyncedPreferences::from_bytes(unknown_snapshot())
                .expect("a snapshot this client reads")
                .encode(),
        );
        replace(&ready_path, &ready.to_string());
        // The scenario: the settings scenario with a kit at the start and game activity on.
        std::fs::write(
            dir.join("scenarios").join(format!("{SCENARIO}.toml")),
            "extends = \"settings\"\n\n[settings]\nrecovery_kit = true\n\n[activity]\npresence_activities = true\n",
        )
        .expect("write the scenario");
        dir
    })
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("a fixture")).expect("JSON")
}

/// Writes `text` at `path`, where a link to the repository's file was.
fn replace(path: &Path, text: &str) {
    std::fs::remove_file(path).expect("remove the link");
    std::fs::write(path, text).expect("write the changed fixture");
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(from, to).expect("link a fixture");
}

#[cfg(windows)]
fn link(from: &Path, to: &Path) {
    if from.is_dir() {
        std::os::windows::fs::symlink_dir(from, to).expect("link a fixture folder");
    } else {
        std::fs::copy(from, to).expect("copy a fixture");
    }
}

// ---- the fakes ----------------------------------------------------------------------------

/// The links the store asked to open (`Effect::OpenUrl`).
#[derive(Default)]
struct Links(Mutex<Vec<String>>);

impl LinkOpener for Links {
    fn open(&self, url: &url::Url) {
        self.0.lock().unwrap().push(url.to_string());
    }
}

/// The desktop notifications shown.
#[derive(Default)]
struct Shown(Mutex<Vec<Notification>>);

struct FakeNotifier(Arc<Shown>);

impl Notifier for FakeNotifier {
    fn notify(&self, notification: &Notification) -> flaxative_platform::notify::Result<()> {
        self.notify_with_icon(notification, None)
    }

    fn notify_with_icon(
        &self,
        notification: &Notification,
        _icon: Option<&NotificationIcon>,
    ) -> flaxative_platform::notify::Result<()> {
        self.0.0.lock().unwrap().push(notification.clone());
        Ok(())
    }
}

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

/// A renderer that draws a small bitmap per frame.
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

fn game() -> SeenGame {
    SeenGame {
        key: GameKey::Steam(GAME_APP),
        name: GAME.to_owned(),
        source: Source::Steam,
        pids: vec![GAME_PID],
        started: None,
    }
}

// ---- the rig ------------------------------------------------------------------------------

/// The whole runtime on [`SCENARIO`], with the fakes, recording into its temporary directory,
/// with the settings screen's and the main window's own state as the window keeps them.
struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    _dir: tempfile::TempDir,
    home: PathBuf,
    record: PathBuf,
    sudo: SudoTokens,
    links: Arc<Links>,
    shown: Arc<Shown>,
    games: FakeGamesControl,
    /// Streaming privacy's detector: the devserver's fake, whose control the test keeps (the
    /// detector's looks answer what it says; nothing reads a process).
    capture: FakeCaptureAppsControl,
    games_clock: Arc<FakeGamesClock>,
    waker: GamesWaker,
    /// The desktop's colour scheme, and the reader that hands it to the window.
    desktop: FakeAppearance,
    _reader: AppearanceReader,
    scheme: watch::Receiver<Option<Mode>>,
    /// Every event the store applied, in order.
    applied: Arc<Mutex<Vec<CoreEvent>>>,
    screen: settings::State,
    window: Local,
    /// The account's password as the identity check takes it now.
    password: String,
    /// Everything this run must keep out of the log and the recording.
    secrets: Vec<String>,
}

impl Rig {
    async fn start() -> Rig {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let home = dir.path().join("home");
        let record = dir.path().join("record");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let config = Config {
            devserver: Some(SCENARIO.to_owned()),
            record: Some(record.clone()),
            ..Config::default()
        };
        let sudo = SudoTokens::new();
        let links = Arc::new(Links::default());
        let shown = Arc::new(Shown::default());
        let games = FakeGamesControl::new();
        let factory = {
            let games = games.clone();
            move || Ok(Box::new(games.detector()) as Box<dyn GameDetector>)
        };
        let games_clock = Arc::new(FakeGamesClock(AtomicU64::new(
            system_ms().saturating_sub(GAMES_CLOCK_BEHIND_MS),
        )));
        let waker = GamesWaker::new();
        let (surfaces, _surface) = SurfaceSource::fake();
        let renderer: RendererFactory =
            Arc::new(|| Box::new(PlainRenderer) as Box<dyn FrameRenderer>);
        let notifier = Arc::clone(&shown);
        let (streamer_source, capture) = StreamerSource::fake();
        let (events, mut applied_rx, handle) = Runtime::new(config, Paths::under(&home))
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .with_devserver_session()
            .with_devserver_fixtures(fixtures().to_path_buf())
            .with_sudo_tokens(sudo.clone())
            .with_utc_offset(Arc::new(|| 0))
            .with_streamer_source(streamer_source)
            .with_games(Some(DetectorSource::Custom(Box::new(factory))))
            .with_games_clock(
                Arc::clone(&games_clock) as Arc<dyn GamesClock>,
                waker.clone(),
            )
            .with_overlay(renderer, Some(surfaces))
            .with_notifier(move |_on_click: OnClick| Box::new(FakeNotifier(notifier)))
            .with_desktop(
                Desktop::new().with_link_opener(Arc::clone(&links) as Arc<dyn LinkOpener>),
            )
            .start();
        let applied: Arc<Mutex<Vec<CoreEvent>>> = Arc::default();
        {
            let applied = Arc::clone(&applied);
            tokio::spawn(async move {
                while let Some(event) = applied_rx.recv().await {
                    applied.lock().unwrap().push(event);
                }
            });
        }
        // The desktop's scheme as the window gets it (`main.rs`): the reader's channel in the
        // window's services.
        let desktop = FakeAppearance::new(Some(Mode::Dark), None);
        let reader = AppearanceReader::start(AppearanceSource::Fake(desktop.clone()));
        let mut services = Services::new(Arc::new(SoundFiles::new()), FrameBus::new());
        appearance_rt::hand_to(&reader, &mut services);
        let scheme = services.system_scheme.take().expect("the reader's scheme");
        let mut rig = Rig {
            events,
            handle,
            _dir: dir,
            home,
            record,
            sudo,
            links,
            shown,
            games,
            capture,
            games_clock,
            waker,
            desktop,
            _reader: reader,
            scheme,
            applied,
            screen: settings::State::default(),
            window: Local::default(),
            password: DEMO_PASSWORD.to_owned(),
            secrets: Vec::new(),
        };
        rig.wait_for("login, READY and the settings", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && matches!(app.session.gateway, GatewayState::Ready { .. })
                && app.session.user().is_some()
                && app.machine.settings.is_some()
                && app.user_settings.queue.settings().is_some()
        })
        .await;
        rig.until("the token in the fake keyring", || {
            std::fs::read_to_string(Paths::under(&rig.home).data_dir.join(TOKEN_FILE)).is_ok()
        })
        .await;
        let token = rig.token();
        rig.secrets.push(token);
        rig
    }

    async fn wait_for(&mut self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        let snapshot = AppSnapshot::clone(&snapshot);
        for action in settings::sync(&mut self.screen, &snapshot) {
            self.send(action).await;
        }
        snapshot
    }

    /// Waits for something outside the store.
    async fn until(&self, what: &str, condition: impl Fn() -> bool) {
        tokio::time::timeout(STEP, async {
            while !condition() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"));
    }

    fn now(&self) -> AppSnapshot {
        self.handle.snapshot()
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    /// A click on the settings screen, and what the shell does about it.
    async fn click(&mut self, message: Screen) {
        let app = self.now();
        settings::apply_local(&mut self.screen, &message);
        match settings::update_with(&mut self.screen, message, &app) {
            Outcome::None | Outcome::Copy(_) => {}
            Outcome::Action(action) => self.send(action).await,
            Outcome::Actions(actions) => {
                for action in actions {
                    self.send(action).await;
                }
            }
            other => panic!("a settings page asked for {other:?}"),
        }
    }

    /// A click in the main window, through `screens::main::update` and the window's `Local`;
    /// the store's actions it gave.
    async fn click_window(&mut self, message: main::Message) -> Vec<UserAction> {
        let app = self.now();
        let actions = main::update(&mut self.window, message, &app);
        for action in &actions {
            self.send(action.clone()).await;
        }
        actions
    }

    /// Opens the settings on `tab` (the user area's gear, then the navigation).
    async fn open(&mut self, tab: SettingsTab) {
        if self.now().ui.settings.is_none() {
            self.send(UserAction::OpenSettings(Some(tab))).await;
        } else {
            self.click(Screen::SelectTab(tab)).await;
        }
        self.wait_for("the tab open", |app| app.ui.settings == Some(tab))
            .await;
    }

    async fn close_settings(&mut self) {
        self.click(Screen::Close).await;
        self.wait_for("the settings closed", |app| app.ui.settings.is_none())
            .await;
    }

    /// Answers the identity check once it asks.
    async fn answer_sudo(&mut self, answer: SudoAnswer) {
        self.wait_for("the identity check", |app| app.admin.sudo.prompt.is_some())
            .await;
        self.send(UserAction::Admin(AdminAction::Sudo(SudoAction::Submit(
            answer,
        ))))
        .await;
    }

    /// Answers the identity check with the current password if it asks (a sudo token held
    /// from an earlier request answers it by itself), then waits for `done`.
    async fn password_if_asked(&mut self, what: &str, done: impl Fn(&App) -> bool) -> AppSnapshot {
        let app = self
            .wait_for(what, |app| app.admin.sudo.prompt.is_some() || done(app))
            .await;
        if !done(&app) {
            let password = SecretString::from(self.password.clone());
            self.answer_sudo(SudoAnswer::Password(password)).await;
        }
        self.wait_for(what, done).await
    }

    /// Waits until the settings queue has nothing left to send.
    async fn settled(&mut self) -> AppSnapshot {
        // A change made a moment ago may not have reached the queue yet.
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.wait_for("the settings queue settled", |app| {
            !app.user_settings.queue.busy()
        })
        .await
    }

    async fn open_channel(&mut self, guild: Snowflake, channel: Snowflake) -> AppSnapshot {
        self.send(UserAction::SelectGuild(Some(guild))).await;
        self.wait_for("the guild shown", |app| {
            app.ui.selected_guild == Some(guild)
        })
        .await;
        self.send(UserAction::SelectChannel(channel)).await;
        self.wait_for("the channel open with its messages", |app| {
            app.ui.selected_channel == Some(channel)
                && app
                    .messages
                    .by_channel
                    .get(&channel)
                    .is_some_and(|loaded| !loaded.items.is_empty())
        })
        .await
    }

    fn token(&self) -> String {
        self.now()
            .session
            .token()
            .expect("a token")
            .expose_secret()
            .to_owned()
    }

    /// The fake keyring's content.
    fn keyring(&self) -> Option<String> {
        std::fs::read_to_string(Paths::under(&self.home).data_dir.join(TOKEN_FILE)).ok()
    }

    fn gateway(&self) -> GatewayControl {
        self.handle.devserver_gateway().expect("the devserver runs")
    }

    fn script(&self) -> SettingsScript {
        self.handle.settings_script().expect("the devserver runs")
    }

    /// A client of the devserver signed in with `token`.
    fn client(&self, token: &str) -> ApiClient {
        ApiClient::new(self.now().session.instance.clone(), Uuid::nil())
            .with_token(SecretString::from(token.to_owned()))
    }

    /// The recording's REST lines.
    fn rest(&self) -> Vec<Value> {
        std::fs::read_to_string(self.record.join(REST_FILE))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("a JSON line"))
            .collect()
    }

    /// The writes of the account's settings so far, as the recording has them.
    fn settings_writes(&self) -> Vec<Value> {
        self.rest()
            .into_iter()
            .filter(|line| {
                line["method"] == "PATCH"
                    && line["path"]
                        .as_str()
                        .is_some_and(|path| path.ends_with("/users/@me/settings"))
            })
            .collect()
    }

    /// The theme the next frame draws with: the window's theme function on the latest
    /// snapshot and the scheme the desktop's reader last reported.
    fn frame_theme(&self) -> Theme {
        app_theme(&self.now(), *self.scheme.borrow())
    }

    /// Moves the games clock one scan period on and lets the thread scan.
    fn scan(&self) {
        self.games_clock
            .0
            .fetch_add(SCAN_PLAYING_MS, Ordering::SeqCst);
        self.waker.tick();
        self.waker.sync();
    }

    /// Every op 3 the server received, in order.
    fn presences(&self) -> Vec<Value> {
        self.handle
            .devserver_presence()
            .expect("the devserver runs")
            .ops()
    }

    /// Waits for an op 3 after the first `seen` that satisfies `wanted`.
    async fn presence_after(&self, seen: usize, what: &str, wanted: impl Fn(&Value) -> bool) {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            if self.presences().iter().skip(seen).any(&wanted) {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for the presence frame: {what}; received: {:?}",
                self.presences()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn notifications(&self) -> Vec<Notification> {
        self.shown.0.lock().unwrap().clone()
    }

    /// The other members' clients: `user_id` writes `content` in `channel_id`.
    fn says(&self, channel_id: Snowflake, user_id: Snowflake, content: &str) {
        self.handle
            .chat_script()
            .expect("the devserver runs")
            .run(&ChatStep::Message {
                channel_id,
                user_id,
                content: content.to_owned(),
            })
            .expect("the step plays");
    }

    /// The end of a run: what the wire showed of the settings queue, then the log and the
    /// recording searched for every secret of the run.
    async fn finish(self) {
        let writes = self.settings_writes();
        assert_queue_on_the_wire(&writes);
        let record = self.record.clone();
        let secrets = self.secrets.clone();
        self.handle.shutdown().await;
        let log = log_text();
        let recording = {
            let read = |name: &str| std::fs::read_to_string(record.join(name)).unwrap_or_default();
            format!("{}\n{}", read(REST_FILE), read(GATEWAY_FILE))
        };
        assert!(
            log.contains("TRACE") || log.contains("DEBUG"),
            "the log was captured"
        );
        assert!(
            recording.contains("\"path\":\"/api/v1/") && recording.contains("\"frame\""),
            "the session was recorded"
        );
        for secret in &secrets {
            assert!(!secret.is_empty(), "an empty secret");
            assert!(
                !holds(&log, secret),
                "a secret of the run is in the log ({} characters)",
                secret.len()
            );
            assert!(
                !holds(&recording, secret),
                "a secret of the run is in the recording ({} characters)",
                secret.len()
            );
        }
        // The identity check's demo password is also the demo login's name: only as a
        // password.
        for text in [&log, &recording] {
            assert!(!text.contains(&format!("\"password\":\"{DEMO_PASSWORD}\"")));
            assert!(!text.contains(&format!("password={DEMO_PASSWORD}")));
        }
    }
}

/// The settings queue on the wire: every write taken, at least 450 ms after the previous one
/// (500 ms after its send: the answers' times are each a little after their send), and every
/// synced-preferences write carrying the base hash of the snapshot it was built on (the
/// account has a stored snapshot from the start, so this holds from the first one on).
fn assert_queue_on_the_wire(writes: &[Value]) {
    for pair in writes.windows(2) {
        let gap = pair[1]["at_ms"].as_u64().unwrap() - pair[0]["at_ms"].as_u64().unwrap();
        assert!(gap >= 450, "two settings writes {gap} ms apart");
    }
    for write in writes {
        if write["request"].get("synced_preferences").is_some() {
            assert!(
                write["request"]["synced_preferences_base_hash"]
                    .as_str()
                    .is_some_and(|hash| hash.len() == 64
                        && hash.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))),
                "a synced write without its base hash: {}",
                write["request"]
            );
        }
    }
}

/// The request members of a recorded write, sorted.
fn members(write: &Value) -> Vec<String> {
    let mut keys: Vec<String> = write["request"]
        .as_object()
        .map(|members| members.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

fn messages_model(app: &App) -> messages::MessagesModel {
    messages::model(app, &messages::State::default())
}

/// The time a row of the message list shows for `id`.
fn row_time(app: &App, id: Snowflake) -> String {
    messages_model(app)
        .rows
        .into_iter()
        .find(|row| row.id == id)
        .map(|row| row.time)
        .expect("the row")
}

fn name(_: Snowflake) -> String {
    "someone".to_owned()
}

fn no_color(_: Snowflake) -> Option<iced::Color> {
    None
}

static NONE_REVEALED: BTreeSet<usize> = BTreeSet::new();

/// The spans a message row draws for `content` in `app` (with streaming privacy's masks).
fn drawn_spans(app: &App, content: &str) -> Vec<flaxative_ui::widgets::rich_text::SpanModel> {
    let nodes = parse_message(content);
    let nodes = mask_invite_links(app, &nodes).unwrap_or(nodes);
    let ctx = RenderCtx {
        resolve_user: &name,
        resolve_channel: &name,
        resolve_role: &name,
        resolve_role_color: &no_color,
        revealed_spoilers: &NONE_REVEALED,
        utc_offset: app.utc_offset(),
        now_unix: 0,
        emoji: None,
        animate_emoji: false,
        display: TextDisplay::of(app),
    };
    spans(&nodes, &ctx)
}

fn sync_theme(app: &App) -> ThemeChoice {
    app.user_settings
        .queue
        .settings()
        .map_or(ThemeChoice::Dark, |settings| settings.theme())
}

/// `ms` (Unix milliseconds) as the wizard's date fields take it, in UTC (the run's offset).
fn wizard_date(ms: u64) -> String {
    let at = time::OffsetDateTime::from_unix_timestamp(i64::try_from(ms / 1000).unwrap())
        .expect("a date");
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute()
    )
}

// ---- 1. Themes, Appearance, Language, Accessibility, Advanced ------------------------------

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines, reason = "one session, step by step")]
async fn appearance_time_accessibility_and_a_refused_write() {
    let mut rig = Rig::start().await;
    let script = rig.script();
    let app = rig.open_channel(FORKED, GENERAL).await;
    // A message of the history and its time: Auto is the 12-hour form.
    let shown_id = *app.messages.by_channel[&GENERAL]
        .items
        .keys()
        .next_back()
        .expect("a message");
    let before = row_time(&app, shown_id);
    assert!(
        before.ends_with(" AM") || before.ends_with(" PM"),
        "Auto is 12-hour: {before}"
    );
    // The fixture's unknown member of the settings is in the store as the server sent it.
    let stored =
        serde_json::to_value(app.user_settings.queue.settings().expect("settings")).expect("JSON");
    assert_eq!(stored[UNKNOWN_SETTING], unknown_setting());

    // ---- Themes: Light, synced: one PATCH with `theme` only; the next frame is Light -------
    assert_eq!(rig.frame_theme().id(), ThemeId::Dark);
    rig.open(SettingsTab::Themes).await;
    let writes = rig.settings_writes().len();
    rig.click(Screen::Themes(themes::Message::Pick(ThemeChoice::Light)))
        .await;
    rig.wait_for("the theme Light", |app| {
        sync_theme(app) == ThemeChoice::Light
    })
    .await;
    assert_eq!(rig.frame_theme(), Theme::new(ThemeId::Light, 1.0));
    rig.settled().await;
    let new: Vec<Value> = rig.settings_writes().split_off(writes);
    assert_eq!(new.len(), 1, "one PATCH: {new:?}");
    assert_eq!(members(&new[0]), ["theme"]);
    assert_eq!(new[0]["request"]["theme"], "light");
    assert_eq!(new[0]["status"], 200);

    // ---- the account's other device changes the theme: the window follows ---------------
    rig.click(Screen::Themes(themes::Message::Pick(ThemeChoice::Dark)))
        .await;
    rig.wait_for("the theme Dark", |app| sync_theme(app) == ThemeChoice::Dark)
        .await;
    rig.settled().await;
    assert_eq!(rig.frame_theme().id(), ThemeId::Dark);
    script.trigger("other-device-theme").expect("the step");
    rig.wait_for("the other device's theme", |app| {
        sync_theme(app) == ThemeChoice::Light
    })
    .await;
    assert_eq!(rig.frame_theme().id(), ThemeId::Light);

    // ---- sync off, Coal: no PATCH, the local table holds it ------------------------------
    let writes = rig.settings_writes().len();
    rig.click(Screen::Themes(themes::Message::Sync(false)))
        .await;
    rig.wait_for("sync off", |app| {
        app.machine
            .settings
            .as_ref()
            .is_some_and(|local| !local.appearance.theme_sync)
    })
    .await;
    rig.click(Screen::Themes(themes::Message::Pick(ThemeChoice::Coal)))
        .await;
    rig.wait_for("Coal in the local table", |app| {
        app.machine
            .settings
            .as_ref()
            .is_some_and(|local| local.appearance.local_theme == ThemeChoice::Coal)
    })
    .await;
    assert_eq!(rig.frame_theme().id(), ThemeId::Coal);
    tokio::time::sleep(QUIET).await;
    assert_eq!(
        rig.settings_writes().len(),
        writes,
        "no PATCH for a local theme"
    );
    assert_eq!(
        sync_theme(&rig.now()),
        ThemeChoice::Light,
        "the account keeps its own"
    );

    // ---- System follows the desktop's scheme (the fake), at once ---------------------------
    rig.click(Screen::Themes(themes::Message::Pick(ThemeChoice::System)))
        .await;
    rig.wait_for("System in the local table", |app| {
        app.machine
            .settings
            .as_ref()
            .is_some_and(|local| local.appearance.local_theme == ThemeChoice::System)
    })
    .await;
    assert_eq!(rig.frame_theme().id(), ThemeId::Dark, "the desktop is dark");
    rig.desktop.set_scheme(Some(Mode::Light));
    rig.until("the reader reports light", || {
        *rig.scheme.borrow() == Some(Mode::Light)
    })
    .await;
    assert_eq!(rig.frame_theme().id(), ThemeId::Light);
    rig.desktop.set_scheme(Some(Mode::Dark));
    rig.until("the reader reports dark", || {
        *rig.scheme.borrow() == Some(Mode::Dark)
    })
    .await;
    assert_eq!(rig.frame_theme().id(), ThemeId::Dark);
    tokio::time::sleep(QUIET).await;
    assert_eq!(rig.settings_writes().len(), writes, "still no PATCH");

    // ---- Appearance: Dense, spacing 8, font 18, zoom 125; the PATCHes merged ---------------
    rig.open(SettingsTab::Appearance).await;
    let display = settings_pages::message_display(&rig.now());
    assert!(!display.compact);
    assert!((display.font_size - 16.0).abs() < f32::EPSILON);
    assert!((scale_factor(&rig.now()) - 1.0).abs() < f32::EPSILON);
    let writes = rig.settings_writes().len();
    rig.click(Screen::Appearance(appearance::Message::Compact(true)))
        .await;
    rig.click(Screen::Appearance(appearance::Message::Spacing(8)))
        .await;
    rig.click(Screen::Appearance(appearance::Message::FontSize(18)))
        .await;
    rig.click(Screen::Appearance(appearance::Message::Zoom(125)))
        .await;
    rig.click(Screen::Appearance(appearance::Message::ZoomReleased))
        .await;
    // The message list's display follows each change before it is answered.
    let app = rig
        .wait_for("the display changed", |app| {
            let display = settings_pages::message_display(app);
            display.compact
                && (display.group_spacing - 8.0).abs() < f32::EPSILON
                && (display.font_size - 18.0).abs() < f32::EPSILON
                && app
                    .machine
                    .settings
                    .as_ref()
                    .is_some_and(|local| local.appearance.zoom == 125)
        })
        .await;
    assert!((scale_factor(&app) - 1.25).abs() < 1e-6);
    assert!(
        (TextDisplay::of(&app).font_size - 18.0).abs() < f32::EPSILON,
        "the text of the rows"
    );
    let app = rig.settled().await;
    let display = settings_pages::message_display(&app);
    assert!(display.compact && (display.font_size - 18.0).abs() < f32::EPSILON);
    let new: Vec<Value> = rig.settings_writes().split_off(writes);
    assert!(
        !new.is_empty() && new.len() < 3,
        "three account changes, merged: {} writes",
        new.len()
    );
    assert!(new.iter().all(|write| write["status"] == 200));
    assert!(
        new.iter()
            .any(|write| write["request"]["message_display_compact"] == true)
    );
    assert!(
        new.iter()
            .any(|write| write["request"].get("synced_preferences").is_some())
    );
    // The zoom is this machine's: no request names it.
    assert!(
        new.iter()
            .all(|write| !members(write).contains(&"zoom".to_owned()))
    );

    // ---- Language: 24-hour changes a rendered time ---------------------------------------
    rig.open(SettingsTab::Language).await;
    rig.click(Screen::Language(language::Message::TimeFormat(
        TimeFormat::TwentyFourHour,
    )))
    .await;
    let app = rig
        .wait_for("24-hour", |app| {
            app.user_settings
                .queue
                .settings()
                .is_some_and(|settings| settings.time_format() == TimeFormat::TwentyFourHour)
        })
        .await;
    let after = row_time(&app, shown_id);
    assert_ne!(after, before, "the row's time changed");
    assert!(
        !after.contains("AM") && !after.contains("PM") && after.contains(':'),
        "24-hour: {after}"
    );
    rig.settled().await;

    // ---- Accessibility: saturation 0, underline links -------------------------------------
    rig.open(SettingsTab::Accessibility).await;
    let link_text = "see https://example.org/notes for the plan";
    let link_span = |app: &App| {
        drawn_spans(app, link_text)
            .into_iter()
            .find(|span| span.link.is_some())
            .expect("the link's span")
    };
    assert!(
        !link_span(&rig.now()).underline,
        "links not underlined by default"
    );
    let full = rig.frame_theme();
    rig.click(Screen::Accessibility(accessibility::Message::Saturation(0)))
        .await;
    rig.click(Screen::Accessibility(
        accessibility::Message::SaturationReleased,
    ))
    .await;
    rig.click(Screen::Accessibility(
        accessibility::Message::UnderlineLinks(true),
    ))
    .await;
    let app = rig
        .wait_for("saturation 0 and underlined links", |app| {
            let values = settings_pages::accessibility(app);
            values.saturation_factor == 0.0 && values.always_underline_links
        })
        .await;
    assert!(
        link_span(&app).underline,
        "the span model underlines the link"
    );
    let grey = rig.frame_theme();
    assert_eq!(
        grey,
        Theme::new(full.id(), 0.0),
        "the next frame at saturation 0"
    );
    assert_ne!(grey, full);
    rig.settled().await;

    // ---- Advanced: hide blocked messages; the list drops them -----------------------------
    let app = rig.now();
    let model = messages_model(&app);
    assert!(
        !model.blocked_groups.is_empty(),
        "mallory's messages are a blocked group"
    );
    let rows = model.rows.len();
    rig.open(SettingsTab::AdvancedSettings).await;
    rig.click(Screen::AdvancedChat(advanced_chat::Message::Setting(
        advanced_chat::SettingRow::HideBlockedMessages,
        true,
    )))
    .await;
    let app = rig
        .wait_for("blocked messages hidden", |app| {
            app.machine
                .settings
                .as_ref()
                .is_some_and(|local| local.chat_local.hide_blocked_messages)
        })
        .await;
    let model = messages_model(&app);
    assert!(model.blocked_groups.is_empty(), "no blocked group left");
    assert_eq!(model.rows.len(), rows, "the other rows stay");
    assert!(
        !app.messages.by_channel[&GENERAL]
            .items
            .values()
            .filter(|record| record.message.author.id == MALLORY)
            .any(|record| model.rows.iter().any(|row| row.id == record.message.id)),
        "no row of mallory's"
    );

    // ---- a DM call asks first by default; Shift skips --------------------------------------
    rig.close_settings().await;
    rig.send(UserAction::SelectGuild(None)).await;
    rig.send(UserAction::SelectChannel(DM_ADA)).await;
    rig.wait_for("the DM open", |app| app.ui.selected_channel == Some(DM_ADA))
        .await;
    assert!(settings_pages::accessibility(&rig.now()).confirm_before_starting_calls);
    let app = rig.now();
    let actions = main::update(
        &mut rig.window,
        main::Message::Calls(calls::Message::Start(DM_ADA)),
        &app,
    );
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, UserAction::StartCall(_))),
        "held back: {actions:?}"
    );
    assert_eq!(
        rig.window.account.call_confirm,
        Some(DM_ADA),
        "the confirmation is open"
    );
    let actions = main::update(
        &mut rig.window,
        main::Message::Calls(calls::Message::CancelStart),
        &app,
    );
    assert!(actions.is_empty());
    assert_eq!(rig.window.account.call_confirm, None);
    rig.window.account.messages.actions.shift = true;
    let actions = main::update(
        &mut rig.window,
        main::Message::Calls(calls::Message::Start(DM_ADA)),
        &app,
    );
    rig.window.account.messages.actions.shift = false;
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, UserAction::StartCall(channel) if *channel == DM_ADA)),
        "Shift skips the confirmation: {actions:?}"
    );
    assert_eq!(rig.window.account.call_confirm, None);
    // (The call is not started: this run has no voice server.)

    // ---- the server refuses the next settings write: the member restored, the toast -------
    rig.open(SettingsTab::Appearance).await;
    rig.settled().await;
    script.trigger("refuse-next-write").expect("the step");
    rig.click(Screen::Appearance(appearance::Message::FontSize(20)))
        .await;
    let app = rig
        .wait_for("the refusal's toast", |app| {
            app.admin.toast.as_deref() == Some(REFUSAL)
        })
        .await;
    let app = if (settings_pages::message_display(&app).font_size - 18.0).abs() < f32::EPSILON {
        app
    } else {
        rig.wait_for("the font size restored", |app| {
            (settings_pages::message_display(app).font_size - 18.0).abs() < f32::EPSILON
        })
        .await
    };
    let display = settings_pages::message_display(&app);
    assert!(display.compact, "what was not refused stays");
    assert!((display.group_spacing - 8.0).abs() < f32::EPSILON);
    let refused = rig
        .settings_writes()
        .into_iter()
        .rev()
        .find(|write| write["status"] == 400)
        .expect("the refused write");
    assert!(refused["request"].get("synced_preferences").is_some());
    rig.settled().await;

    // ---- the unknown members survived every write, byte for byte --------------------------
    let token = rig.token();
    let served = rig
        .client(&token)
        .user_settings()
        .await
        .expect("the server's settings");
    let served = serde_json::to_value(&served).expect("JSON");
    assert_eq!(served[UNKNOWN_SETTING], unknown_setting());
    let snapshot = served["synced_preferences"]
        .as_str()
        .expect("a stored snapshot");
    let bytes = SyncedPreferences::decode(snapshot)
        .expect("the server's snapshot")
        .to_bytes();
    let top = unknown_top_level();
    assert!(
        bytes
            .windows(top.len())
            .any(|window| window == top.as_slice()),
        "the top-level unknown member survived"
    );
    assert!(
        bytes.windows(3).any(|window| window == [0xA0, 0x38, 0x07]),
        "the accessibility block's unknown member survived"
    );
    // And the server took what was asked.
    let prefs = SyncedPreferences::decode(snapshot).expect("decoded");
    let values = prefs.accessibility.values();
    assert!((values.font_size - 18.0).abs() < f64::EPSILON);
    assert!(values.saturation_factor.abs() < f64::EPSILON);
    assert!(values.always_underline_links);
    rig.finish().await;
}

// ---- 2. Account, the token swap, and the rest of the session on the new token --------------

/// The secret in the set-up modal's `otpauth://` text.
fn setup_secret(app: &App) -> Option<String> {
    match app.user_settings.security.totp.as_ref()? {
        TotpModal::Setup(setup) => {
            let otpauth = setup.otpauth()?.expose_secret().to_owned();
            flaxative_core::settings::security::setup_key(&otpauth).map(str::to_owned)
        }
        TotpModal::Disable(_) => None,
    }
}

fn sessions(app: &App) -> Option<usize> {
    app.user_settings
        .security
        .sessions
        .value
        .as_ref()
        .map(Vec::len)
}

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines, reason = "one session, step by step")]
async fn account_password_swap_and_continued_use() {
    let mut rig = Rig::start().await;
    let script = rig.script();
    let old = rig.token();

    // ---- Devices: the other sessions; "Sign out all other devices" leaves one -------------
    rig.open(SettingsTab::Devices).await;
    let app = rig
        .wait_for("the sessions", |app| sessions(app).is_some())
        .await;
    let listed = serde_json::to_value(
        app.user_settings
            .security
            .sessions
            .value
            .as_ref()
            .expect("listed"),
    )
    .expect("JSON");
    let listed = listed.as_array().expect("a list");
    assert!(
        listed.len() >= 2,
        "this device and the others: {}",
        listed.len()
    );
    for session in listed {
        rig.secrets
            .push(session["id_hash"].as_str().expect("a hash").to_owned());
        if let Some(ip) = session["masked_ip"].as_str() {
            rig.secrets.push(ip.to_owned());
        }
        for part in ["city", "region", "country"] {
            if let Some(place) = session["client_info"]["location"][part].as_str() {
                rig.secrets.push(place.to_owned());
            }
        }
    }
    rig.click(Screen::Security(security::Message::Devices(
        devices::Message::SignOutAll,
    )))
    .await;
    rig.wait_for("the sign-out confirm", |app| {
        app.user_settings.security.sign_out.is_some()
    })
    .await;
    rig.click(Screen::Security(security::Message::Devices(
        devices::Message::ConfirmSignOut,
    )))
    .await;
    rig.password_if_asked("one device left", |app| sessions(app) == Some(1))
        .await;

    // ---- Account: the kit exists; "Change password" ---------------------------------------
    rig.open(SettingsTab::AccountSecurity).await;
    let app = rig
        .wait_for("the kit status", |app| {
            app.user_settings.account.kit.is_some()
        })
        .await;
    let page = settings_pages::account_page(&app).expect("the account page");
    assert!(
        !page.kit.expect("the kit row").missing,
        "a kit at the start"
    );
    let gateway = rig.gateway();
    let identifies = gateway.identifies();
    rig.click(Screen::Account(AccountMessage::OpenPassword))
        .await;
    rig.wait_for("the password modal", |app| {
        app.user_settings.account.password.is_some()
    })
    .await;
    // Two different passwords: refused here, nothing sent.
    rig.click(Screen::Account(AccountMessage::PasswordInput(
        PasswordField::New,
        Typed::new(NEW_PASSWORD),
    )))
    .await;
    rig.click(Screen::Account(AccountMessage::PasswordInput(
        PasswordField::Confirm,
        Typed::new(MISMATCHED),
    )))
    .await;
    rig.click(Screen::Account(AccountMessage::SubmitPassword))
        .await;
    let app = rig
        .wait_for("the mismatch", |app| {
            app.user_settings
                .account
                .password
                .as_ref()
                .is_some_and(|modal| modal.error == Some(PasswordError::Mismatch))
        })
        .await;
    assert!(
        app.admin.sudo.prompt.is_none(),
        "no identity check for a mismatch"
    );
    tokio::time::sleep(QUIET).await;
    // Nothing reached the server (the account requests are not shown to `--record`, so the
    // server is asked): the old token is still taken, the keyring unchanged.
    assert!(
        rig.client(&old).me().await.is_ok(),
        "nothing sent: the token still works"
    );
    assert_eq!(rig.keyring().as_deref(), Some(old.as_str()));
    // The same password twice: the identity check, then the new token.
    rig.click(Screen::Account(AccountMessage::PasswordInput(
        PasswordField::Confirm,
        Typed::new(NEW_PASSWORD),
    )))
    .await;
    rig.click(Screen::Account(AccountMessage::SubmitPassword))
        .await;
    rig.password_if_asked("the password changed", |app| {
        app.user_settings.account.password.is_none()
            && app.admin.toast.as_deref() == Some("Password changed")
    })
    .await;
    rig.secrets.push(NEW_PASSWORD.to_owned());
    rig.secrets.push(MISMATCHED.to_owned());
    rig.password = NEW_PASSWORD.to_owned();
    rig.until("a new IDENTIFY answered", || {
        gateway.identifies() > identifies
    })
    .await;
    rig.wait_for("the gateway live again", |app| {
        matches!(app.session.gateway, GatewayState::Ready { .. })
    })
    .await;
    rig.until("one live connection", || gateway.live_connections() == 1)
        .await;
    let new_token = rig.keyring().expect("the new token in the fake keyring");
    assert_ne!(new_token, old);
    rig.secrets.push(new_token.clone());
    // The store keeps the old token: the new one never reaches `flaxative-core`, not even in
    // an event.
    assert_eq!(rig.token(), old);
    assert!(
        !rig.applied
            .lock()
            .unwrap()
            .iter()
            .any(|event| format!("{event:?}").contains(&new_token)),
        "the new token in an event of the store"
    );
    assert!(
        rig.client(&old).me().await.is_err(),
        "the old token is refused"
    );
    assert!(
        rig.client(&new_token).me().await.is_ok(),
        "the new one is taken"
    );
    // The kit ended with the password.
    rig.close_settings().await;
    rig.open(SettingsTab::AccountSecurity).await;
    let app = rig
        .wait_for("the kit status: none", |app| {
            settings_pages::account_page(app)
                .and_then(|page| page.kit)
                .is_some_and(|kit| kit.missing)
        })
        .await;
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));

    // ---- "Create recovery kit": a key in the modal, gone from the state after close -------
    rig.click(Screen::Account(AccountMessage::CreateKit)).await;
    let app = rig
        .password_if_asked("the kit", |app| {
            app.user_settings.account.kit_modal.is_some()
        })
        .await;
    let key = app
        .user_settings
        .account
        .kit_modal
        .as_ref()
        .expect("shown")
        .key()
        .expose_secret()
        .to_owned();
    assert!(!key.is_empty());
    rig.secrets.push(key.clone());
    rig.click(Screen::Account(AccountMessage::SetKitSaved(true)))
        .await;
    rig.click(Screen::Account(AccountMessage::CloseKit)).await;
    let app = rig
        .wait_for("the kit modal closed", |app| {
            app.user_settings.account.kit_modal.is_none()
        })
        .await;
    assert!(
        !format!("{:?}", app.user_settings).contains(&key),
        "the key is gone"
    );

    // ---- Security: "Set up" two-factor; ten backup codes ----------------------------------
    let app = rig
        .wait_for("the passkeys", |app| {
            app.user_settings.security.passkeys.value.is_some()
        })
        .await;
    for passkey in app
        .user_settings
        .security
        .passkeys
        .value
        .as_ref()
        .expect("listed")
    {
        rig.secrets.push(passkey.name.clone());
        rig.secrets.push(passkey.id.clone());
    }
    rig.click(Screen::Security(security::Message::SetUpTotp))
        .await;
    let app = rig
        .wait_for("the runtime's secret", |app| setup_secret(app).is_some())
        .await;
    let secret = setup_secret(&app).expect("a secret");
    rig.secrets.push(secret.clone());
    let code = fluxer_devserver::totp_code(&secret, script.clock_ms()).expect("a code");
    rig.secrets.push(code.clone());
    rig.click(Screen::Security(security::Message::Totp(
        totp_modal::Message::Input(code.clone()),
    )))
    .await;
    rig.click(Screen::Security(security::Message::Totp(
        totp_modal::Message::Submit,
    )))
    .await;
    let app = rig
        .password_if_asked("the backup codes", |app| {
            app.user_settings.security.backup_codes.is_some()
        })
        .await;
    let codes: Vec<String> = app
        .user_settings
        .security
        .backup_codes
        .as_ref()
        .expect("shown")
        .codes()
        .backup_codes
        .iter()
        .map(|code| code.code.expose_secret().to_owned())
        .collect();
    assert_eq!(codes.len(), 10, "ten backup codes");
    rig.secrets.extend(codes.iter().cloned());
    rig.click(Screen::Security(security::Message::BackupCodes(
        backup_codes_modal::Message::Close,
    )))
    .await;
    rig.wait_for("two-factor on", |app| {
        app.user_settings.security.backup_codes.is_none()
            && app.session.user().is_some_and(|me| me.mfa_enabled)
    })
    .await;

    // ---- "Turn off" with a backup code ----------------------------------------------------
    rig.click(Screen::Security(security::Message::TurnOffTotp))
        .await;
    rig.wait_for("the turn-off modal", |app| {
        matches!(app.user_settings.security.totp, Some(TotpModal::Disable(_)))
    })
    .await;
    rig.click(Screen::Security(security::Message::Totp(
        totp_modal::Message::Input(codes[3].clone()),
    )))
    .await;
    rig.click(Screen::Security(security::Message::Totp(
        totp_modal::Message::Submit,
    )))
    .await;
    rig.wait_for("two-factor off", |app| {
        app.user_settings.security.totp.is_none()
            && app.session.user().is_some_and(|me| !me.mfa_enabled)
    })
    .await;
    rig.until("the sudo token dropped", || !rig.sudo.holds())
        .await;

    // ---- Authorized apps: listed (their names are secrets) -------------------------------
    rig.open(SettingsTab::AuthorizedApps).await;
    let app = rig
        .wait_for("the apps", |app| {
            app.user_settings.security.authorizations.value.is_some()
        })
        .await;
    for authorization in app
        .user_settings
        .security
        .authorizations
        .value
        .as_ref()
        .expect("listed")
    {
        rig.secrets.push(authorization.application.name.clone());
    }

    // ---- Privacy: "Everyone" off; calls blocked; the DM switch for every community --------
    rig.open(SettingsTab::PrivacySafety).await;
    rig.settled().await;
    let writes = rig.settings_writes().len();
    rig.click(Screen::Privacy(privacy::Message::FriendSource(
        FriendSource::Everyone,
        false,
    )))
    .await;
    rig.settled().await;
    rig.click(Screen::Privacy(privacy::Message::Callers(
        Permission::Nobody,
    )))
    .await;
    let app = rig.settled().await;
    assert_eq!(
        settings_pages::incoming_calls(&app).choice,
        Permission::Nobody
    );
    let new: Vec<Value> = rig.settings_writes().split_off(writes);
    assert!(
        new.iter()
            .any(|write| write["request"].get("friend_source_flags").is_some()),
        "{new:?}"
    );
    assert!(
        new.iter()
            .any(|write| write["request"].get("incoming_call_flags").is_some()),
        "{new:?}"
    );
    assert!(new.iter().all(|write| write["status"] == 200));
    let writes = rig.settings_writes().len();
    rig.click(Screen::Privacy(privacy::Message::DirectMessages(
        DmSenders::Members,
        false,
    )))
    .await;
    rig.wait_for("the question", |app| {
        app.user_settings.privacy.dm_question.is_some()
    })
    .await;
    tokio::time::sleep(QUIET).await;
    assert_eq!(
        rig.settings_writes().len(),
        writes,
        "nothing before the answer"
    );
    rig.click(Screen::Privacy(privacy::Message::AnswerDm(
        DmAnswer::ApplyToAll,
    )))
    .await;
    let app = rig.settled().await;
    let new: Vec<Value> = rig.settings_writes().split_off(writes);
    assert_eq!(new.len(), 1, "one PATCH: {new:?}");
    assert_eq!(new[0]["request"]["default_guilds_restricted"], true);
    let mut restricted: Vec<String> = new[0]["request"]["restricted_guilds"]
        .as_array()
        .expect("the guilds")
        .iter()
        .map(|id| id.as_str().expect("an id").to_owned())
        .collect();
    restricted.sort();
    let mut every: Vec<String> = app.guilds.by_id.keys().map(ToString::to_string).collect();
    every.sort();
    assert_eq!(restricted, every, "every community");
    assert!(every.contains(&FORKED.to_string()));

    // ---- "Export my data": pending → completes → "Download export" opens the link ---------
    rig.click(Screen::Privacy(privacy::Message::ExportMyData))
        .await;
    rig.wait_for("the wizard", |app| {
        app.user_settings.data_requests.wizard.is_some()
    })
    .await;
    rig.click(Screen::Privacy(privacy::Message::Wizard(
        data_request::Message::Next,
    )))
    .await;
    rig.click(Screen::Privacy(privacy::Message::Wizard(
        data_request::Message::Submit,
    )))
    .await;
    let app = rig
        .wait_for("the export asked for", |app| {
            app.user_settings.data_requests.wizard.is_none()
                && app.user_settings.data_requests.latest.is_some()
        })
        .await;
    assert_eq!(
        app.user_settings
            .data_requests
            .latest
            .as_ref()
            .expect("the export")
            .status,
        HarvestStatus::Pending
    );
    script.trigger("harvest-completes").expect("the step");
    // Opening the page again fetches the latest export.
    rig.close_settings().await;
    rig.open(SettingsTab::PrivacySafety).await;
    rig.wait_for("the export ready", |app| {
        app.user_settings
            .data_requests
            .latest
            .as_ref()
            .is_some_and(|harvest| harvest.status == HarvestStatus::Completed)
    })
    .await;
    rig.click(Screen::Privacy(privacy::Message::DownloadExport))
        .await;
    rig.until("the link opened", || {
        !rig.links.0.lock().unwrap().is_empty()
    })
    .await;
    let link = rig.links.0.lock().unwrap()[0].clone();
    assert!(link.contains("EXAMPLE-DOWNLOAD-TOKEN"), "the export link");
    rig.secrets.push(link.clone());
    rig.secrets.push("EXAMPLE-DOWNLOAD-TOKEN".to_owned());
    assert!(
        !rig.applied
            .lock()
            .unwrap()
            .iter()
            .any(|event| format!("{event:?}").contains("EXAMPLE-DOWNLOAD-TOKEN")),
        "the link is in no event's Debug"
    );

    // ---- "Delete my messages" with a date range ------------------------------------------
    // #general's history, as the window shows it behind the settings.
    rig.close_settings().await;
    let app = rig.open_channel(FORKED, GENERAL).await;
    let mut mine: Vec<Snowflake> = app.messages.by_channel[&GENERAL]
        .items
        .values()
        .filter(|record| record.message.author.id == ME)
        .map(|record| record.message.id)
        .collect();
    mine.sort();
    assert!(
        mine.len() >= 3,
        "the user's own messages in #general: {}",
        mine.len()
    );
    let minute = |id: Snowflake| id.timestamp_millis() / 60_000 * 60_000;
    // From the minute of the second of the user's messages to the minute of the last
    // (exclusive): the first and the last stay.
    let (start_ms, end_ms) = (minute(mine[1]), minute(mine[mine.len() - 1]));
    assert!(start_ms < end_ms, "two different minutes");
    let in_range = |id: Snowflake| {
        let at = id.timestamp_millis();
        at >= start_ms && at < end_ms
    };
    let doomed: Vec<Snowflake> = mine.iter().copied().filter(|id| in_range(*id)).collect();
    assert!(!doomed.is_empty());
    let (start, end) = (wizard_date(start_ms), wizard_date(end_ms));
    rig.secrets.push(start.clone());
    rig.secrets.push(end.clone());
    let others_before: Vec<Snowflake> = app.messages.by_channel[&GENERAL]
        .items
        .values()
        .filter(|record| record.message.author.id != ME)
        .map(|record| record.message.id)
        .collect();
    let applied_before = rig.applied.lock().unwrap().len();
    rig.open(SettingsTab::PrivacySafety).await;
    rig.click(Screen::Privacy(privacy::Message::DeleteMyMessages))
        .await;
    rig.wait_for("the wizard", |app| {
        app.user_settings.data_requests.wizard.is_some()
    })
    .await;
    let wizard =
        |message: data_request::Message| Screen::Privacy(privacy::Message::Wizard(message));
    // Scope ("Choose what to include") → kinds → communities (Big left out) → when (the
    // range) → confirm.
    rig.click(wizard(data_request::Message::Next)).await;
    rig.click(wizard(data_request::Message::Next)).await;
    rig.wait_for("the communities step", |app| {
        settings_pages::data_request_guilds(app)
            .iter()
            .any(|(id, _)| *id == BIG)
    })
    .await;
    rig.click(wizard(data_request::Message::Guild(Private(BIG), true)))
        .await;
    rig.click(wizard(data_request::Message::Next)).await;
    rig.click(wizard(data_request::Message::DateMode(DateMode::Custom)))
        .await;
    rig.click(wizard(data_request::Message::Start(start.clone())))
        .await;
    rig.click(wizard(data_request::Message::End(end.clone())))
        .await;
    rig.click(wizard(data_request::Message::Next)).await;
    tokio::time::sleep(QUIET).await;
    // Nothing went out before Submit: no identity check, no answer, the history untouched.
    let app = rig.now();
    assert!(
        app.admin.sudo.prompt.is_none(),
        "no identity check before Submit"
    );
    assert!(
        !rig.applied.lock().unwrap()[applied_before..]
            .iter()
            .any(|event| matches!(
                event,
                CoreEvent::Api(flaxative_core::ApiResult::MessagesDeletionRequested)
            )),
        "nothing sent before Submit"
    );
    assert!(
        doomed
            .iter()
            .all(|id| app.messages.by_channel[&GENERAL].items.contains_key(id))
    );
    rig.click(wizard(data_request::Message::Submit)).await;
    rig.password_if_asked("the deletion requested", |app| {
        app.user_settings.data_requests.wizard.is_none() && app.admin.sudo.prompt.is_none()
    })
    .await;
    // Exactly the user's messages in range are gone, in the store and on the server.
    let app = rig
        .wait_for("the messages gone", |app| {
            doomed
                .iter()
                .all(|id| !app.messages.by_channel[&GENERAL].items.contains_key(id))
        })
        .await;
    let items = &app.messages.by_channel[&GENERAL].items;
    for id in &mine {
        assert_eq!(items.contains_key(id), !in_range(*id), "{id:?}");
    }
    for id in &others_before {
        assert!(items.contains_key(id), "another member's message stays");
    }
    let served = rig
        .client(&new_token)
        .messages(
            GENERAL,
            &fluxer_proto::models::MessagesQuery {
                limit: 100,
                before: None,
                after: None,
                around: None,
            },
        )
        .await
        .expect("the server's history");
    let served: BTreeSet<Snowflake> = served.into_iter().map(|message| message.id).collect();
    for id in &mine {
        assert_eq!(served.contains(id), !in_range(*id), "on the server: {id:?}");
    }
    // The filter went to no log line and no recorded request.
    for word in ["excluded_guild_ids", "start_date", "end_date"] {
        assert!(!log_text().contains(word), "the filter in the log: {word}");
        assert!(
            !rig.rest()
                .iter()
                .any(|line| line.to_string().contains(word)),
            "the filter in the recording: {word}"
        );
    }
    let iso = |ms: u64| {
        fluxer_proto::Timestamp::from_unix_millis(i64::try_from(ms).unwrap())
            .expect("a time")
            .to_string()
    };
    rig.secrets.push(iso(start_ms));
    rig.secrets.push(iso(end_ms));
    rig.finish().await;
}

// ---- 3. Streaming privacy -----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines, reason = "one session, step by step")]
async fn streaming_privacy_masks_everything_and_turn_off_ends_it() {
    let mut rig = Rig::start().await;
    let app = rig.open_channel(FORKED, GENERAL).await;
    assert!(
        app.session.presence_activities,
        "the server takes game activity"
    );
    // #general's invite links, as the devserver serves them (pointing at itself).
    let invites: Vec<String> = app.messages.by_channel[&GENERAL]
        .items
        .values()
        .map(|record| record.message.content.clone())
        .filter(|content| content.contains("/invite/"))
        .collect();
    assert!(!invites.is_empty(), "invite links in #general");
    let codes = ["forked", "oldparty", "w33kend"];
    for content in &invites {
        let drawn: String = drawn_spans(&app, content)
            .iter()
            .map(|span| span.text.clone())
            .collect();
        assert!(drawn.contains("/invite/"), "shown while off: {drawn}");
    }

    // The overlay on (the fake surface), a game running and shown in the presence.
    rig.send(UserAction::Overlay(OverlayAction::Set(
        OverlaySettingChange::Enabled(true),
    )))
    .await;
    // The overlay's back end starts when it is first wanted: in a call, or for "Show a
    // preview" (Voice & video → Overlay), which this run uses.
    rig.send(UserAction::Overlay(OverlayAction::Preview)).await;
    rig.wait_for("the overlay ready", |app| {
        matches!(
            app.machine.overlay.availability,
            OverlayAvailability::Ready { .. }
        )
    })
    .await;
    assert_eq!(
        visibility::wanted(&rig.now()),
        Verdict::Hidden(HiddenBecause::NotInCall)
    );
    rig.send(UserAction::Games(GamesAction::Set(
        GamesSettingChange::Detect(true),
    )))
    .await;
    rig.wait_for("detection on", |app| {
        app.machine
            .settings
            .as_ref()
            .is_some_and(|local| local.games.detect)
    })
    .await;
    let seen = rig.presences().len();
    rig.games.set_games(vec![game()]);
    rig.scan();
    rig.wait_for("the game running", |app| {
        !app.machine.games.running.is_empty()
    })
    .await;
    rig.presence_after(seen, "the game in the presence", |op| {
        op["activities"]
            .as_array()
            .is_some_and(|activities| !activities.is_empty())
    })
    .await;
    // A message elsewhere notifies (the notifier works).
    rig.says(ANNOUNCEMENTS, ADA, "the release notes are up");
    rig.until("a notification", || {
        rig.notifications()
            .iter()
            .any(|notification| notification.channel_id == ANNOUNCEMENTS)
    })
    .await;
    let notified = rig.notifications().len();

    // ---- on, because a capture program runs ("auto" and the detector's answer) ----------
    // A capture program runs; while "auto" is off nothing looks at it.
    rig.capture.set_running(true);
    rig.open(SettingsTab::Appearance).await;
    tokio::time::sleep(QUIET).await;
    assert_eq!(rig.capture.made(), 0, "no detector while auto is off");
    assert!(!streamer::active(&rig.now()), "not before auto is on");
    let seen = rig.presences().len();
    rig.click(Screen::Streamer(settings::streamer::Message::Set(
        StreamerKey::AutoEnable,
        true,
    )))
    .await;
    // The detector's first look, made as soon as "auto" is on, sees the capture program.
    let app = rig
        .wait_for("streaming privacy active", streamer::active)
        .await;
    assert!(streamer_bar::shown(&app), "the bar");
    let masks = streamer::masks(&app);
    assert!(
        masks.personal_information && masks.invite_links && masks.sounds && masks.notifications
    );
    // The account pages are the gate.
    for tab in [
        SettingsTab::AccountSecurity,
        SettingsTab::Devices,
        SettingsTab::AuthorizedApps,
    ] {
        rig.open(tab).await;
        assert_eq!(
            settings::model(&rig.now()).panels,
            [Panel::StreamerGate],
            "{tab:?}"
        );
    }
    rig.close_settings().await;
    // Invite links in chat are masked: no code is drawn.
    let app = rig.now();
    for content in &invites {
        let drawn: String = drawn_spans(&app, content)
            .iter()
            .map(|span| span.text.clone())
            .collect();
        assert!(drawn.contains(INVITE_LINK_MASKED), "{drawn}");
        assert!(!drawn.contains("/invite/"), "{drawn}");
        for code in codes {
            assert!(!holds(&drawn, code), "an invite code is drawn");
        }
    }
    // The overlay is hidden; the next presence frame has no game.
    assert_eq!(
        visibility::wanted(&app),
        Verdict::Hidden(HiddenBecause::Streaming)
    );
    rig.presence_after(seen, "a presence without the game", |op| {
        op["activities"] == json!([])
    })
    .await;
    assert_eq!(
        rig.presences().last().expect("a frame")["activities"],
        json!([]),
        "the latest frame has no game"
    );
    // No notification.
    rig.says(ANNOUNCEMENTS, ADA, "anyone streaming tonight?");
    // (The first notification came well within this.)
    tokio::time::sleep(QUIET * 2).await;
    assert_eq!(
        rig.notifications().len(),
        notified,
        "no notification while streaming"
    );

    // ---- "Turn off" on the bar: everything back -----------------------------------------
    let seen = rig.presences().len();
    let actions = rig
        .click_window(main::Message::TurnOffStreamingPrivacy)
        .await;
    assert!(!actions.is_empty(), "the bar's button tells the store");
    let app = rig
        .wait_for("streaming privacy off: both switches off", |app| {
            app.machine
                .settings
                .as_ref()
                .is_some_and(|local| !local.streamer.enabled && !local.streamer.auto_enable)
                && !streamer::active(app)
        })
        .await;
    let local = app.machine.settings.as_ref().expect("settings");
    assert!(!local.streamer.enabled && !local.streamer.auto_enable);
    assert!(!streamer_bar::shown(&app));
    for content in &invites {
        let drawn: String = drawn_spans(&app, content)
            .iter()
            .map(|span| span.text.clone())
            .collect();
        assert!(drawn.contains("/invite/") && !drawn.contains(INVITE_LINK_MASKED));
    }
    assert_eq!(
        visibility::wanted(&app),
        Verdict::Hidden(HiddenBecause::NotInCall)
    );
    rig.presence_after(seen, "the game in the presence again", |op| {
        op["activities"]
            .as_array()
            .is_some_and(|activities| !activities.is_empty())
    })
    .await;
    rig.says(ANNOUNCEMENTS, ADA, "the stream is over");
    rig.until("a notification again", || {
        rig.notifications().len() > notified
    })
    .await;
    for tab in [
        SettingsTab::AccountSecurity,
        SettingsTab::Devices,
        SettingsTab::AuthorizedApps,
    ] {
        rig.open(tab).await;
        assert!(
            !settings::model(&rig.now())
                .panels
                .contains(&Panel::StreamerGate),
            "{tab:?}"
        );
    }

    // ---- on by hand: the gate again --------------------------------------------------------
    rig.open(SettingsTab::Appearance).await;
    rig.click(Screen::Streamer(settings::streamer::Message::Set(
        StreamerKey::Enabled,
        true,
    )))
    .await;
    rig.wait_for("on by hand", streamer::active).await;
    rig.open(SettingsTab::Devices).await;
    assert_eq!(settings::model(&rig.now()).panels, [Panel::StreamerGate]);
    rig.secrets.push(GAME.to_owned());
    rig.finish().await;
}
