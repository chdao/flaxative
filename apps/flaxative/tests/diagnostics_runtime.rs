//! "Copy voice diagnostics" through the whole runtime (#1226) against an in-process
//! `DevServer` playing `fixtures/scenarios/settings.toml`: in developer mode the press reaches
//! the runtime as `SettingsCommand::CollectDiagnostics`, the runtime gathers the text with the
//! source it was given (the application gives `--debug-info`'s, `debug_info::ReportSource`;
//! here a fake, so no GPU, camera or codec is asked) on a thread of its own, and the text
//! reaches the clipboard exactly as the source wrote it, with the toast. Without a source
//! nothing is copied. The text never reaches the log.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::desktop_rt::{DiagnosticsSource, TextClipboard};
use flaxative::{AppSnapshot, Config, Desktop, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::settings::diagnostics::COPIED;
use flaxative_core::settings::{SettingsAction, developer_mode_change};
use flaxative_core::{App, CoreEvent, GatewayState, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::FakeRoom;
use tokio::sync::mpsc;

const STEP: Duration = Duration::from_secs(30);
/// What the fake source answers: a made-up `--debug-info` text, with a folder that names the
/// machine's user, as the real one's does.
const REPORT: &str = "flaxative 0.1.0 (git 0123456789ab)\nos: linux x86_64 (Example OS)\n\
                      config dir: /home/example-diagnostics-user/.config/flaxative\n";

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

#[derive(Default)]
struct Clipboard(Mutex<Vec<String>>);

impl TextClipboard for Clipboard {
    fn write_text(&self, text: String) {
        self.0.lock().unwrap().push(text);
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    clipboard: Arc<Clipboard>,
    _dir: tempfile::TempDir,
}

impl Rig {
    /// Signed in on the `settings` scenario, developer mode on.
    async fn start(source: Option<DiagnosticsSource>) -> Rig {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let clipboard = Arc::new(Clipboard::default());
        let mut desktop =
            Desktop::new().with_text_clipboard(Arc::clone(&clipboard) as Arc<dyn TextClipboard>);
        if let Some(source) = source {
            desktop = desktop.with_diagnostics(source);
        }
        let config = Config {
            devserver: Some("settings".to_owned()),
            ..Config::default()
        };
        let (events, applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
                .with_desktop(desktop)
                .start();
        let rig = Rig {
            events,
            applied,
            handle,
            clipboard,
            _dir: dir,
        };
        rig.wait_for("login and READY", |app| {
            app.session.user().is_some()
                && matches!(app.session.gateway, GatewayState::Ready { .. })
        })
        .await;
        rig.send(UserAction::Settings(developer_mode_change(true)))
            .await;
        rig.wait_for("developer mode", |app| app.user_settings.developer_mode())
            .await;
        rig
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    fn copied(&self) -> Vec<String> {
        self.clipboard.0.lock().unwrap().clone()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reports_text_reaches_the_clipboard_as_it_is() {
    let calls = Arc::new(AtomicUsize::new(0));
    let source: DiagnosticsSource = {
        let calls = Arc::clone(&calls);
        Arc::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            // Gathering takes a moment in the application (the GPUs, the codecs); it runs
            // on a thread of its own, not on the runtime's.
            std::thread::sleep(Duration::from_millis(50));
            REPORT.to_owned()
        })
    };
    let rig = Rig::start(Some(source)).await;
    rig.send(UserAction::Settings(SettingsAction::CopyVoiceDiagnostics))
        .await;
    let app = rig
        .wait_for("copied", |app| {
            !app.user_settings.diagnostics.collecting()
                && app.admin.toast.as_deref() == Some(COPIED)
        })
        .await;
    assert!(!app.user_settings.diagnostics.collecting());
    tokio::time::timeout(STEP, async {
        while rig.copied().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the clipboard written");
    assert_eq!(
        rig.copied(),
        vec![REPORT.to_owned()],
        "exactly the source's text"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let logs = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
    assert!(
        !logs.contains("example-diagnostics-user"),
        "the text reached the log"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_source_nothing_is_copied() {
    let mut rig = Rig::start(None).await;
    // The applied events are advisory and dropped once their channel is full: empty it first.
    while rig.applied.try_recv().is_ok() {}
    rig.send(UserAction::Settings(SettingsAction::CopyVoiceDiagnostics))
        .await;
    tokio::time::timeout(STEP, async {
        loop {
            let event = rig.applied.recv().await.expect("the runtime is running");
            if matches!(
                event,
                CoreEvent::Api(flaxative_core::ApiResult::DiagnosticsCollected(None))
            ) {
                return;
            }
        }
    })
    .await
    .expect("the runtime answered that it has no text");
    rig.wait_for("answered", |app| {
        !app.user_settings.diagnostics.collecting()
    })
    .await;
    assert!(rig.copied().is_empty());
}
