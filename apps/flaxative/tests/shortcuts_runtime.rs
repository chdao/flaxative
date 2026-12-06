//! The global shortcuts runtime (Desktop shell plan, Task 34; spec §8.3, §12) against an
//! in-process `DevServer` playing `fixtures/scenarios/shell.toml`. The back end is
//! `flaxative_platform::shortcuts::FakeBackend`, made by the runtime's back-end factory for the
//! kind the store asks for, and the environment is given, so nothing here reads a keyboard,
//! opens a portal session or installs a hook on the desktop it runs on.

#![cfg(feature = "devserver")]

use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::shortcuts_rt::{BackendFactory, ShortcutsPlatform};
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::shell::{
    BackendFailure, BackendKind, BackendStatus, Desktop, Env, KeyCombo, KeybindAction, Modifiers,
    SessionEvent, SessionType, ShellAction, ShortcutAction, ShortcutInput,
};
use flaxative_core::voice::{TransmitMode, VoiceSettingChange};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_platform::shortcuts::{BackendError, BackendOutput, FakeBackend, FakeControl};
use flaxative_voice::FakeRoom;
use tokio::sync::mpsc;

const STEP: Duration = Duration::from_secs(30);

/// The back ends the runtime made, in order.
#[derive(Default)]
struct Seen {
    made: Mutex<Vec<(BackendKind, FakeControl)>>,
    /// The next back end made fails to start so.
    fail_next: Mutex<Option<BackendError>>,
}

impl Seen {
    fn last(&self) -> Option<FakeControl> {
        self.made
            .lock()
            .unwrap()
            .last()
            .map(|(_, control)| control.clone())
    }

    fn kinds(&self) -> Vec<BackendKind> {
        self.made
            .lock()
            .unwrap()
            .iter()
            .map(|(kind, _)| *kind)
            .collect()
    }
}

struct Options {
    config: Config,
    env: Env,
    capture_limit: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            config: Config {
                devserver: Some("shell".to_owned()),
                ..Config::default()
            },
            env: Env::linux(SessionType::X11, Desktop::Other),
            capture_limit: flaxative::shortcuts_rt::CAPTURE_LIMIT,
        }
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Option<Handle>,
    seen: Arc<Seen>,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn start(options: Options) -> Rig {
        let dir = tempfile::tempdir().expect("temp dir");
        let seen = Arc::new(Seen::default());
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let backends: BackendFactory = {
            let seen = Arc::clone(&seen);
            Arc::new(move |kind| {
                let (backend, control) = FakeBackend::new(kind);
                if let Some(error) = seen.fail_next.lock().unwrap().take() {
                    control.fail_next_start(error);
                }
                seen.made.lock().unwrap().push((kind, control));
                Some(Box::new(backend) as Box<dyn flaxative_platform::shortcuts::ShortcutBackend>)
            })
        };
        let mut platform = ShortcutsPlatform::inert();
        platform.env = Some(options.env);
        platform.backends = backends;
        platform.capture_limit = options.capture_limit;
        let runtime = Runtime::new(options.config, Paths::under(&dir.path().join("home")))
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .with_shortcuts(platform);
        let (events, _applied, handle) = runtime.start();
        Rig {
            events,
            handle: Some(handle),
            seen,
            _dir: dir,
        }
    }

    fn handle(&self) -> &Handle {
        self.handle.as_ref().expect("the runtime runs")
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle().snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    async fn until(&self, what: &str, condition: impl Fn(&Seen) -> bool) {
        tokio::time::timeout(STEP, async {
            while !condition(&self.seen) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"));
    }

    async fn send(&self, event: CoreEvent) {
        self.events.send(event).await.expect("the runtime runs");
    }

    async fn keybind(&self, action: KeybindAction) {
        self.send(CoreEvent::User(UserAction::Shell(ShellAction::Keybind(
            action,
        ))))
        .await;
    }

    /// Binds `combo` (made global) to `action`, as the Keybinds page's recorder does.
    async fn bind(&self, action: ShortcutAction, combo: KeyCombo) {
        self.keybind(KeybindAction::Record(action)).await;
        self.keybind(KeybindAction::Captured(KeyCombo {
            global: true,
            ..combo
        }))
        .await;
    }

    /// Logged in and the settings loaded: the store has asked for its back end by now.
    async fn ready(&self) -> AppSnapshot {
        self.wait_for("the settings and the session", |app| {
            app.machine.settings.is_some() && app.session.user().is_some()
        })
        .await
    }

    /// The running fake back end, once the store asked for one and it started.
    async fn running(&self) -> FakeControl {
        self.until("a running back end", |seen| {
            seen.last().is_some_and(|control| control.running())
        })
        .await;
        self.seen.last().expect("a back end")
    }

    async fn stop(mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown().await;
        }
    }
}

/// A raw code per DOM code, as a hook gives one.
fn raw(code: &str) -> u32 {
    code.bytes().fold(7, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(u32::from(byte))
    })
}

fn key(code: &str, layout: Option<&str>, modifiers: Modifiers, pressed: bool) -> BackendOutput {
    BackendOutput::Input(ShortcutInput {
        code: Some(code.to_owned()),
        layout_key: layout.map(str::to_owned),
        raw_code: raw(code),
        mouse_button: None,
        modifiers,
        unflagged_modifiers: Vec::new(),
        pressed,
    })
}

const NONE: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
    meta: false,
};

const CTRL_SHIFT: Modifiers = Modifiers {
    ctrl: true,
    alt: false,
    shift: true,
    meta: false,
};

fn combo(code: &str, key: &str) -> KeyCombo {
    KeyCombo {
        code: Some(code.to_owned()),
        key: key.to_owned(),
        ..KeyCombo::default()
    }
}

/// Turns the global switch of the default global combos (mute, deafen, the overlay's
/// toggle) off or on.
async fn default_globals(rig: &Rig, on: bool) {
    for action in [
        ShortcutAction::ToggleMute,
        ShortcutAction::ToggleDeafen,
        ShortcutAction::ToggleOverlay,
    ] {
        rig.keybind(KeybindAction::SetGlobal(action, 0, on)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn backend_started_only_with_global_binding() {
    let rig = Rig::start(Options::default());
    rig.ready().await;
    // The defaults bind mute, deafen and the overlay's toggle system-wide: XRecord runs for
    // them.
    let first = rig.running().await;
    assert_eq!(rig.seen.kinds(), [BackendKind::XRecord]);
    default_globals(&rig, false).await;
    rig.until("the back end stopped", |_| !first.running())
        .await;
    // Nothing global: no back end, whatever else is bound.
    rig.bind(ShortcutAction::Disconnect, combo("KeyQ", "q"))
        .await;
    rig.keybind(KeybindAction::SetGlobal(
        ShortcutAction::Disconnect,
        0,
        false,
    ))
    .await;
    rig.wait_for("disconnect bound in the window only", |app| {
        app.machine.shell.recording.is_none()
            && app
                .machine
                .shell
                .keybinds
                .effective(ShortcutAction::Disconnect)
                .iter()
                .all(|combo| !combo.global)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        rig.seen.last().is_some_and(|control| !control.running()),
        "no back end runs without a global binding"
    );
    // One global binding: started again.
    rig.keybind(KeybindAction::SetGlobal(
        ShortcutAction::Disconnect,
        0,
        true,
    ))
    .await;
    let second = rig.running().await;
    assert_eq!(second.starts(), 1);
    assert_eq!(rig.seen.kinds(), [BackendKind::XRecord; 3]);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopped_when_last_binding_cleared() {
    let rig = Rig::start(Options::default());
    rig.ready().await;
    let control = rig.running().await;
    rig.keybind(KeybindAction::Clear(ShortcutAction::ToggleMute, 0))
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(control.running(), "deafen is still bound system-wide");
    rig.keybind(KeybindAction::Clear(ShortcutAction::ToggleDeafen, 0))
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        control.running(),
        "the overlay's toggle is still bound system-wide"
    );
    rig.keybind(KeybindAction::Clear(ShortcutAction::ToggleOverlay, 0))
        .await;
    rig.until("the back end stopped", |_| !control.running())
        .await;
    let app = rig
        .wait_for("no back end reported", |app| {
            app.machine.shell.backend.is_none()
        })
        .await;
    assert_eq!(
        app.machine.shell.system_shortcuts.running,
        BackendKind::None
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ptt_hold_through_fake_backend_unmutes_and_remutes_after_delay() {
    let rig = Rig::start(Options::default());
    rig.ready().await;
    rig.send(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    )))
    .await;
    rig.send(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::PttReleaseDelayMs(400),
    )))
    .await;
    rig.bind(ShortcutAction::PushToTalk, combo("KeyF", "f"))
        .await;
    rig.wait_for("push-to-talk applies, muted", |app| {
        app.machine.voice.ptt_active() && app.machine.voice.ptt_muted()
    })
    .await;
    let control = rig.running().await;
    // The window does not have the focus: only the back end sees the key.
    rig.send(CoreEvent::User(UserAction::WindowFocus(false)))
        .await;
    assert!(control.emit(key("KeyF", Some("f"), NONE, true)));
    rig.wait_for("push-to-talk held", |app| !app.machine.voice.ptt_muted())
        .await;
    assert!(control.emit(key("KeyF", Some("f"), NONE, false)));
    let released = std::time::Instant::now();
    let app = rig
        .wait_for("the matcher let go", |app| {
            !app.machine
                .shell
                .matcher
                .is_held(ShortcutAction::PushToTalk)
        })
        .await;
    assert!(
        !app.machine.voice.ptt_muted() || released.elapsed() >= Duration::from_millis(400),
        "still transmitting during the release delay"
    );
    rig.wait_for("muted again after the delay", |app| {
        app.machine.voice.ptt_muted()
    })
    .await;
    assert!(
        released.elapsed() >= Duration::from_millis(350),
        "muted again only after the delay ({:?})",
        released.elapsed()
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn toggle_mute_while_unfocused() {
    let rig = Rig::start(Options::default());
    let before = rig.ready().await.machine.voice.local.self_mute;
    let control = rig.running().await;
    rig.send(CoreEvent::User(UserAction::WindowFocus(false)))
        .await;
    assert!(control.emit(key("ControlLeft", None, NONE, true)));
    assert!(control.emit(key(
        "ShiftLeft",
        None,
        Modifiers { ctrl: true, ..NONE },
        true
    )));
    assert!(control.emit(key("KeyM", Some("M"), CTRL_SHIFT, true)));
    rig.wait_for("muted by Ctrl+Shift+M", |app| {
        app.machine.voice.local.self_mute != before
    })
    .await;
    assert!(control.emit(key("KeyM", Some("M"), CTRL_SHIFT, false)));
    // A press is one toggle, however long it is held.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_ne!(
        rig.handle().snapshot().machine.voice.local.self_mute,
        before
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn backend_failure_reported_and_in_window_keys_still_work() {
    let rig = Rig::start(Options::default());
    *rig.seen.fail_next.lock().unwrap() = Some(BackendError::Permission);
    rig.ready().await;
    let app = rig
        .wait_for("the failure reported", |app| {
            app.machine.shell.backend.is_some()
        })
        .await;
    assert_eq!(
        app.machine.shell.backend,
        Some(BackendStatus::Failed {
            kind: BackendKind::XRecord,
            failure: BackendFailure::Permission,
        })
    );
    // No fallback: nothing else was tried.
    assert_eq!(rig.seen.kinds(), [BackendKind::XRecord]);
    // The window's own keys still work.
    let before = app.machine.voice.local.self_mute;
    rig.send(CoreEvent::User(UserAction::ToggleSelfMute)).await;
    rig.wait_for("muted from the window", |app| {
        app.machine.voice.local.self_mute != before
    })
    .await;
    rig.send(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    )))
    .await;
    rig.send(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::PttKey(Some("KeyF".to_owned())),
    )))
    .await;
    rig.wait_for("push-to-talk muted", |app| app.machine.voice.ptt_muted())
        .await;
    rig.send(CoreEvent::User(UserAction::PttKey { down: true }))
        .await;
    rig.wait_for("held from the window", |app| !app.machine.voice.ptt_muted())
        .await;
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn capture_session_forwards_one_input_and_times_out() {
    let rig = Rig::start(Options {
        capture_limit: Duration::from_millis(600),
        ..Options::default()
    });
    rig.ready().await;
    let control = rig.running().await;
    rig.keybind(KeybindAction::Record(ShortcutAction::Disconnect))
        .await;
    rig.until("capture asked of the back end", |_| control.capturing())
        .await;
    // A modifier alone is not a combo yet; the key pressed with it is.
    assert!(control.emit(key("ControlLeft", None, NONE, true)));
    assert!(control.emit(key(
        "KeyK",
        Some("k"),
        Modifiers { ctrl: true, ..NONE },
        true
    )));
    let app = rig
        .wait_for("the combo recorded", |app| {
            app.machine.shell.recording.is_none()
        })
        .await;
    let recorded = app
        .machine
        .shell
        .keybinds
        .effective(ShortcutAction::Disconnect);
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].code.as_deref(), Some("KeyK"));
    assert!(recorded[0].ctrl && !recorded[0].shift);
    assert!(
        recorded[0].global,
        "recorded through the system-wide back end"
    );
    rig.until("capture closed", |_| !control.capturing()).await;
    // Only one input was forwarded: a later key records nothing.
    assert!(control.emit(key("KeyL", Some("l"), NONE, true)));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        rig.handle()
            .snapshot()
            .machine
            .shell
            .keybinds
            .effective(ShortcutAction::Disconnect)
            .len(),
        1
    );
    // A recorder left open is closed after the limit. Timed from before it is asked for, so
    // a late look at the recording on a busy runner cannot shorten what is measured.
    let opened = std::time::Instant::now();
    rig.keybind(KeybindAction::Record(ShortcutAction::ToggleVoiceActivity))
        .await;
    rig.wait_for("recording", |app| app.machine.shell.recording.is_some())
        .await;
    rig.wait_for("the recorder timed out", |app| {
        app.machine.shell.recording.is_none()
    })
    .await;
    assert!(opened.elapsed() >= Duration::from_millis(500));
    assert!(
        rig.handle()
            .snapshot()
            .machine
            .shell
            .keybinds
            .effective(ShortcutAction::ToggleVoiceActivity)
            .is_empty()
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn escape_cancels_the_capture() {
    let rig = Rig::start(Options::default());
    rig.ready().await;
    let control = rig.running().await;
    rig.keybind(KeybindAction::Record(ShortcutAction::Disconnect))
        .await;
    rig.until("capture asked of the back end", |_| control.capturing())
        .await;
    assert!(control.emit(key("Escape", None, NONE, true)));
    let app = rig
        .wait_for("the recorder closed", |app| {
            app.machine.shell.recording.is_none()
        })
        .await;
    assert!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::Disconnect)
            .is_empty()
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_releases_holds() {
    let rig = Rig::start(Options::default());
    rig.ready().await;
    rig.send(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    )))
    .await;
    rig.bind(ShortcutAction::PushToTalk, combo("KeyG", "g"))
        .await;
    let control = rig.running().await;
    rig.wait_for("push-to-talk muted", |app| app.machine.voice.ptt_muted())
        .await;
    assert!(control.emit(key("KeyG", Some("g"), NONE, true)));
    rig.wait_for("held", |app| !app.machine.voice.ptt_muted())
        .await;
    // Locked while held: the key's release is never seen, the hold goes anyway.
    assert!(control.emit(BackendOutput::Session(SessionEvent::Locked)));
    rig.wait_for("released on lock", |app| {
        !app.machine
            .shell
            .matcher
            .is_held(ShortcutAction::PushToTalk)
            && app.machine.voice.ptt_muted()
    })
    .await;
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn backend_stop_releases_holds() {
    let rig = Rig::start(Options::default());
    rig.ready().await;
    rig.send(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    )))
    .await;
    rig.bind(ShortcutAction::PushToTalk, combo("KeyG", "g"))
        .await;
    let control = rig.running().await;
    assert!(control.emit(key("KeyG", Some("g"), NONE, true)));
    rig.wait_for("held", |app| !app.machine.voice.ptt_muted())
        .await;
    // The back end was lost (it says `Stopped` on its own).
    assert!(control.emit(BackendOutput::Status(BackendStatus::Stopped)));
    rig.wait_for("released when the back end stopped", |app| {
        !app.machine
            .shell
            .matcher
            .is_held(ShortcutAction::PushToTalk)
            && app.machine.voice.ptt_muted()
    })
    .await;
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn input_hook_off_starts_nothing() {
    let rig = Rig::start(Options {
        config: Config {
            devserver: Some("shell".to_owned()),
            input_hook: flaxative_core::shell::InputHookMode::Off,
            ..Config::default()
        },
        ..Options::default()
    });
    let app = rig.ready().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(rig.seen.kinds().is_empty());
    assert_eq!(
        app.machine
            .shell
            .system_shortcuts
            .env
            .map(|env| env.input_hook),
        Some(flaxative_core::shell::InputHookMode::Off)
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn wayland_asks_for_the_portal() {
    let rig = Rig::start(Options {
        env: Env::linux(SessionType::Wayland, Desktop::Kde { major: 6 }),
        ..Options::default()
    });
    rig.ready().await;
    rig.running().await;
    assert_eq!(rig.seen.kinds(), [BackendKind::Portal]);
    let control = rig.seen.last().expect("the portal");
    // The portal is given the global bindings (it binds actions, not keys).
    rig.until("bindings given", |_| !control.bindings().is_empty())
        .await;
    let actions: Vec<ShortcutAction> = control.bindings().iter().map(|(a, _)| *a).collect();
    assert_eq!(
        actions,
        [
            ShortcutAction::ToggleMute,
            ShortcutAction::ToggleDeafen,
            ShortcutAction::ToggleOverlay,
        ]
    );
    rig.stop().await;
}

// ---------------------------------------------------------------------------------------
// No key in the log (spec §12)
// ---------------------------------------------------------------------------------------

struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Everything this test binary logs at `trace` (the client's own crates), from the first
/// call on.
fn log() -> Arc<Mutex<Vec<u8>>> {
    static LOG: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    Arc::clone(LOG.get_or_init(|| {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&buffer);
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::new(
                "warn,flaxative=trace,flaxative_core=trace,flaxative_platform=trace,flaxative_ui=trace",
            ))
            .with_ansi(false)
            .with_writer(move || LogWriter(Arc::clone(&writer)))
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
        buffer
    }))
}

fn files_text(dir: &Path) -> String {
    let mut text = String::new();
    for entry in walk(dir) {
        if let Ok(bytes) = std::fs::read(&entry) {
            text.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    text
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}

#[tokio::test(flavor = "multi_thread")]
async fn log_contains_no_key() {
    let log = log();
    let record = tempfile::tempdir().expect("record dir");
    const SENTENCE: &str = "quiz box jam";
    let rig = Rig::start(Options {
        config: Config {
            devserver: Some("shell".to_owned()),
            record: Some(record.path().to_path_buf()),
            ..Config::default()
        },
        ..Options::default()
    });
    rig.ready().await;
    let control = rig.running().await;
    // A binding of its own, so a key of the sentence is matched too.
    rig.bind(ShortcutAction::Disconnect, combo("KeyX", "x"))
        .await;
    rig.keybind(KeybindAction::SetGlobal(
        ShortcutAction::Disconnect,
        0,
        false,
    ))
    .await;
    let code_of = |c: char| {
        if c == ' ' {
            "Space".to_owned()
        } else {
            format!("Key{}", c.to_ascii_uppercase())
        }
    };
    for c in SENTENCE.chars() {
        let code = code_of(c);
        let layout = c.to_string();
        for pressed in [true, false] {
            assert!(control.emit(key(&code, Some(&layout), NONE, pressed)));
        }
    }
    // And once more while the recorder is open: the one input it takes is not logged either.
    rig.keybind(KeybindAction::Record(ShortcutAction::ToggleVoiceActivity))
        .await;
    rig.until("capturing", |_| control.capturing()).await;
    assert!(control.emit(key("KeyJ", Some("j"), NONE, true)));
    rig.wait_for("recorded", |app| app.machine.shell.recording.is_none())
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    rig.stop().await;

    let logged = String::from_utf8_lossy(&log.lock().unwrap()).into_owned();
    assert!(
        logged.contains("shortcut"),
        "the test's log is captured (it names the shortcuts runtime)"
    );
    let recorded = files_text(record.path());
    for (name, text) in [("log", &logged), ("--record", &recorded)] {
        assert!(!text.contains(SENTENCE), "the sentence is in the {name}");
        for c in SENTENCE.chars().filter(|c| *c != ' ') {
            let code = code_of(c);
            assert!(!text.contains(&code), "{code} is in the {name}");
            for quoted in [format!("\"{c}\""), format!("'{c}'"), format!("key={c}")] {
                assert!(!text.contains(&quoted), "{quoted} is in the {name}");
            }
        }
        assert!(!text.contains("KeyX"), "a binding's key is in the {name}");
    }
}
