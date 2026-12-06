//! Back in the voice channel after the updater's restart (#784), end to end against the
//! devserver's `voice` scenario with the scripted `FakeRoom` and the dry-run installer of
//! `--devserver`: the first run joins Hangout, mutes, and installs an update with relaunch
//! from the in-call confirmation; the dry run installs nothing and keeps the client running,
//! but the intent is written to `settings.toml` as before a real relaunch. The next start
//! with the same settings joins Hangout by itself, still muted, and forgets the intent.
//!
//! The same for the tray's "Restart" (#1261): `ShellCommand::Restart` stops the runtime and
//! relaunches through a recording relauncher, which reads `settings.toml` at the moment the
//! new process would start; the next start is a new runtime on the same settings.
//!
//! The settings file lives under the test's directory (`Runtime::with_devserver_settings`);
//! the second start logs in again as the same user.

#![cfg(feature = "devserver")]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative::shell_rt::ShellPlatform;
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::shell::{ShellAction, TrayAction};
use flaxative_core::update::{UpdateAction, UpdateStatus};
use flaxative_core::voice::VoiceConnection;
use flaxative_core::{App, Auth, CoreEvent, UserAction, VoiceRejoin};
use flaxative_platform::{Paths, settings};
use flaxative_voice::FakeRoom;
use fluxer_proto::Snowflake;
use tokio::sync::mpsc;

/// The "Forked" guild of `fixtures/gateway/voice_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channel "Hangout".
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The signed-in user, charlie.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const STEP: Duration = Duration::from_secs(30);

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
}

/// What the settings file held each time the relauncher was called.
type Relaunched = Arc<Mutex<Vec<Option<VoiceRejoin>>>>;

impl Rig {
    fn start(home: &Path) -> Rig {
        Self::start_with(home, ShellPlatform::inert())
    }

    /// With a relauncher that records the `[rejoin_voice]` table on disk when it is called,
    /// and starts nothing.
    fn start_relaunching(home: &Path) -> (Rig, Relaunched) {
        let relaunched: Relaunched = Arc::default();
        let mut platform = ShellPlatform::inert();
        platform.relaunch = {
            let relaunched = Arc::clone(&relaunched);
            let home: PathBuf = home.to_owned();
            Arc::new(move |_: &[OsString]| {
                let on_disk = settings::load(&Paths::under(&home))
                    .rejoin_voice
                    .as_deref()
                    .copied();
                relaunched.lock().unwrap().push(on_disk);
                Ok(())
            })
        };
        (Self::start_with(home, platform), relaunched)
    }

    fn start_with(home: &Path, platform: ShellPlatform) -> Rig {
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let backend = VoiceBackend::paced_null(room, host, audio);
        let config = Config {
            devserver: Some("voice".to_owned()),
            ..Config::default()
        };
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home))
            .with_devserver_settings()
            .with_voice_backend(backend)
            .with_shell(platform)
            .start();
        Rig { events, handle }
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    async fn act(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&GUILD)
}

/// Where the connection is heading or is, if anywhere.
fn voice_channel(app: &App) -> Option<Snowflake> {
    match &app.voice.connection {
        VoiceConnection::Idle | VoiceConnection::Failed { .. } => None,
        connection => connection.target().map(|target| target.channel_id),
    }
}

/// Polls `condition` (something outside the store) until it holds.
async fn poll(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + STEP;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_restart_in_a_call_joins_the_channel_again_on_the_next_start() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = dir.path().join("home");
    let paths = Paths::under(&home);

    // First run: in Hangout, muted, with an update ready.
    let rig = Rig::start(&home);
    rig.wait_for("login and READY", logged_in).await;
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("connected to Hangout", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    rig.act(UserAction::ToggleSelfMute).await;
    rig.wait_for("muted", |app| app.machine.voice.local.self_mute)
        .await;
    rig.wait_for("the updater started", |app| {
        app.machine.update.build().is_some()
    })
    .await;
    rig.act(UserAction::Update(UpdateAction::CheckNow)).await;
    rig.wait_for("the update ready", |app| {
        matches!(app.machine.update.status, UpdateStatus::Ready { .. })
    })
    .await;

    // The button asks first in a call; "Restart" re-checks the feed and installs with
    // relaunch (the dry run installs nothing and the client goes on).
    rig.act(UserAction::Update(UpdateAction::ButtonClicked))
        .await;
    rig.wait_for("the in-call confirmation", |app| {
        app.machine.update.confirm_restart
    })
    .await;
    rig.act(UserAction::Update(UpdateAction::ConfirmRestart))
        .await;
    let written = rig
        .wait_for("the voice rejoin remembered", |app| {
            app.machine
                .settings
                .as_ref()
                .is_some_and(|settings| settings.rejoin_voice.is_some())
        })
        .await;
    let rejoin = written
        .machine
        .settings
        .as_ref()
        .and_then(|settings| settings.rejoin_voice.as_deref().copied())
        .expect("the intent");
    assert_eq!(rejoin.user_id, ME);
    assert_eq!(rejoin.guild_id, Some(GUILD));
    assert_eq!(rejoin.channel_id, HANGOUT);
    assert!(rejoin.self_mute);
    assert!(!rejoin.self_deaf);
    poll("the intent in settings.toml", || {
        settings::load(&paths).rejoin_voice.as_deref() == Some(&rejoin)
    })
    .await;
    rig.handle.shutdown().await;
    assert_eq!(
        settings::load(&paths).rejoin_voice.as_deref(),
        Some(&rejoin),
        "the quit keeps it"
    );

    // Next start with the same settings: back in Hangout by itself, still muted.
    let rig = Rig::start(&home);
    let back = rig
        .wait_for("back in Hangout", |app| voice_channel(app) == Some(HANGOUT))
        .await;
    assert!(
        back.machine.voice.local.self_mute,
        "the switches are put back"
    );
    assert!(!back.machine.voice.local.self_deaf);
    rig.wait_for("connected to Hangout again", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    // Consumed: gone from the file, so a later start does not join again.
    poll("the intent forgotten in settings.toml", || {
        settings::load(&paths).rejoin_voice.is_none()
    })
    .await;
    rig.handle.shutdown().await;

    // A third, ordinary start never joins voice by itself.
    let rig = Rig::start(&home);
    rig.wait_for("login and READY", logged_in).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let now = rig.handle.snapshots().borrow().clone();
    assert_eq!(voice_channel(&now), None, "{:?}", now.voice.connection);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tray_restart_in_a_call_joins_the_channel_again_on_the_next_start() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = dir.path().join("home");
    let paths = Paths::under(&home);

    // First run: in Hangout, muted; then the tray's "Restart".
    let (rig, relaunched) = Rig::start_relaunching(&home);
    rig.wait_for("login and READY", logged_in).await;
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("connected to Hangout", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    rig.act(UserAction::ToggleSelfMute).await;
    rig.wait_for("muted", |app| app.machine.voice.local.self_mute)
        .await;
    rig.act(UserAction::Shell(ShellAction::Tray(TrayAction::Restart)))
        .await;
    poll("the relaunch", || !relaunched.lock().unwrap().is_empty()).await;
    let on_disk = relaunched.lock().unwrap()[0].expect("the intent on disk at the relaunch");
    assert_eq!(on_disk.user_id, ME);
    assert_eq!(on_disk.guild_id, Some(GUILD));
    assert_eq!(on_disk.channel_id, HANGOUT);
    assert!(on_disk.self_mute);
    assert!(!on_disk.self_deaf);
    assert!(rig.handle.stopped_on_request(), "the restart stopped it");
    rig.handle.shutdown().await;
    assert_eq!(relaunched.lock().unwrap().len(), 1, "relaunched once");

    // Next start with the same settings: back in Hangout by itself, still muted.
    let rig = Rig::start(&home);
    let back = rig
        .wait_for("back in Hangout", |app| voice_channel(app) == Some(HANGOUT))
        .await;
    assert!(
        back.machine.voice.local.self_mute,
        "the switches are put back"
    );
    assert!(!back.machine.voice.local.self_deaf);
    rig.wait_for("connected to Hangout again", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    poll("the intent forgotten in settings.toml", || {
        settings::load(&paths).rejoin_voice.is_none()
    })
    .await;
    rig.handle.shutdown().await;

    // A third, ordinary start does not join again.
    let rig = Rig::start(&home);
    rig.wait_for("login and READY", logged_in).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let now = rig.handle.snapshots().borrow().clone();
    assert_eq!(voice_channel(&now), None, "{:?}", now.voice.connection);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn quitting_in_a_call_leaves_no_intent_and_the_next_start_does_not_join() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = dir.path().join("home");
    let paths = Paths::under(&home);

    let rig = Rig::start(&home);
    rig.wait_for("login and READY", logged_in).await;
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("connected to Hangout", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    rig.act(UserAction::Shell(ShellAction::Tray(TrayAction::Quit)))
        .await;
    rig.handle.shutdown().await;
    assert_eq!(settings::load(&paths).rejoin_voice, None);

    let rig = Rig::start(&home);
    rig.wait_for("login and READY", logged_in).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let now = rig.handle.snapshots().borrow().clone();
    assert_eq!(voice_channel(&now), None, "{:?}", now.voice.connection);
    rig.handle.shutdown().await;
}

/// #1269: once the old process relaunches, it writes nothing more to `settings.toml`, so the
/// new process's consuming `[rejoin_voice]` cannot be undone by the old one's copy. The
/// shutdown waits for the storage worker, then releases the locks, then relaunches
/// (`runtime.rs`, `run`); a worker still busy past the wait is stopped from writing first.
/// The relauncher here plays the new process: it consumes the intent at once and keeps the
/// file as it left it; the old runtime then stops, and the file is unchanged.
#[tokio::test(flavor = "multi_thread")]
async fn the_old_process_writes_nothing_after_the_relaunch() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = dir.path().join("home");
    let paths = Paths::under(&home);
    let file = settings::file(&paths);
    let consumed: Arc<Mutex<Option<Vec<u8>>>> = Arc::default();
    let mut platform = ShellPlatform::inert();
    platform.relaunch = {
        let consumed = Arc::clone(&consumed);
        let paths = paths.clone();
        let file = file.clone();
        Arc::new(move |_: &[OsString]| {
            let mut local = settings::load(&paths);
            assert!(
                local.rejoin_voice.is_some(),
                "the intent on disk at the relaunch"
            );
            local.rejoin_voice = None;
            settings::save(&paths, &local).expect("the new process saves");
            *consumed.lock().unwrap() = Some(std::fs::read(&file).expect("the settings file"));
            Ok(())
        })
    };
    let rig = Rig::start_with(&home, platform);
    rig.wait_for("login and READY", logged_in).await;
    rig.act(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("connected to Hangout", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    rig.act(UserAction::Shell(ShellAction::Tray(TrayAction::Restart)))
        .await;
    poll("the relaunch", || consumed.lock().unwrap().is_some()).await;
    rig.handle.shutdown().await;

    let at_relaunch = consumed.lock().unwrap().clone().expect("relaunched");
    assert_eq!(
        std::fs::read(&file).expect("the settings file"),
        at_relaunch,
        "the old process wrote settings.toml after the relaunch"
    );
    assert_eq!(settings::load(&paths).rejoin_voice, None);
}
