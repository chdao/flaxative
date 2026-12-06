//! The desktop shell runtime (Desktop shell plan, Task 33; spec §6, §7, §9) against an
//! in-process `DevServer` playing `fixtures/scenarios/shell.toml`: the single-instance
//! channel of a second launch, the tray, the window rules, autostart, the badge and the
//! relaunch. Every OS integration is a fake (`FakeTray`, `FakeAutostart`, `FakeBadge`, a
//! recording relauncher) and the single-instance channel lives in a temporary directory, so
//! nothing here shows an icon, writes an entry or starts a process on the desktop it runs on.

#![cfg(feature = "devserver")]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative::desktop_rt::{Desktop, WindowControl};
use flaxative::shell_rt::{
    Activator, InstanceServer, InstanceStart, ShellPlatform, WindowHostEvents, relaunch_args,
    start_instance, window_host,
};
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::shell::window::{opens_at_start, start_placement};
use flaxative_core::shell::{
    ActivationToken, AutostartState, BadgeState, InstanceMessage, ShellAction, ShellSettingChange,
    TrayAction, TrayAvailability, TrayItem, WindowRequest,
};
use flaxative_core::voice::VoiceConnection;
use flaxative_core::{App, Auth, CoreEvent, UserAction, WindowCommand, WindowSettings};
use flaxative_platform::Paths;
use flaxative_platform::autostart::{FakeAutostart, FakeCall};
use flaxative_platform::badge::FakeBadge;
use flaxative_platform::single_instance::{self, Instance, SendOutcome};
use flaxative_platform::tray::{FakeTray, TrayEvent};
use flaxative_voice::FakeRoom;
use fluxer_proto::Snowflake;
use tokio::sync::mpsc;

/// "Forked" and its voice channel Hangout (`gateway/voice_ready.json`).
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const STEP: Duration = Duration::from_secs(30);

/// What the fakes saw.
#[derive(Default)]
struct Seen {
    window: Mutex<Vec<WindowCommand>>,
    tray: Mutex<Option<FakeTray>>,
    relaunched: Mutex<Vec<Relaunch>>,
}

/// One call of the relauncher: its arguments, and whether the instance lock was free then.
#[derive(Clone, Debug)]
struct Relaunch {
    args: Vec<OsString>,
    instance_free: bool,
}

struct FakeWindow(Arc<Seen>);

impl WindowControl for FakeWindow {
    fn command(&self, command: WindowCommand) {
        self.0.window.lock().unwrap().push(command);
    }
}

/// Where the single-instance channel of a test lives: its own runtime directory and scope.
struct Channel {
    runtime_dir: PathBuf,
    scope: PathBuf,
}

impl Channel {
    fn new(dir: &Path) -> Self {
        let runtime_dir = dir.join("run");
        std::fs::create_dir_all(&runtime_dir).expect("runtime dir");
        Self {
            runtime_dir,
            scope: dir.join("data"),
        }
    }

    fn acquire(&self) -> Instance {
        single_instance::acquire_in(&self.runtime_dir, &self.scope).expect("acquire")
    }

    fn primary(&self) -> single_instance::InstanceListener {
        match self.acquire() {
            Instance::Primary(listener) => listener,
            Instance::Secondary(_) => panic!("another client holds the test's instance"),
        }
    }
}

struct Options {
    config: Config,
    tray: Option<TrayAvailability>,
    autostart: Arc<FakeAutostart>,
    badge: FakeBadge,
    args: Vec<OsString>,
    instance: bool,
    /// Replaces the system's activator (#941).
    activate: Option<Activator>,
    /// The UI's window host, as `main` gives it.
    host: Option<WindowHostEvents>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            config: Config {
                devserver: Some("shell".to_owned()),
                ..Config::default()
            },
            tray: Some(TrayAvailability::Available),
            autostart: Arc::new(FakeAutostart::default()),
            badge: FakeBadge::default(),
            args: Vec::new(),
            instance: false,
            activate: None,
            host: None,
        }
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Option<Handle>,
    seen: Arc<Seen>,
    channel: Arc<Channel>,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn start(options: Options) -> Rig {
        let dir = tempfile::tempdir().expect("temp dir");
        let channel = Arc::new(Channel::new(dir.path()));
        let seen = Arc::new(Seen::default());
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let desktop = Desktop::new().with_window(Arc::new(FakeWindow(Arc::clone(&seen))));
        let mut platform = ShellPlatform::inert();
        platform.tray = options.tray.map(|availability| {
            let seen = Arc::clone(&seen);
            let factory: flaxative::shell_rt::TrayFactory = Box::new(move |sink| {
                let tray = FakeTray::new(sink);
                *seen.tray.lock().unwrap() = Some(tray.clone());
                tray.emit(TrayEvent::Availability(availability));
                Box::new(tray)
            });
            factory
        });
        platform.autostart = options.autostart.clone();
        let badge = options.badge.clone();
        platform.badge = Arc::new(move |_window| Arc::new(badge.clone()));
        platform.args = options.args;
        if let Some(activate) = options.activate {
            platform.activate = activate;
        }
        platform.relaunch = {
            let seen = Arc::clone(&seen);
            let channel = Arc::clone(&channel);
            Arc::new(move |args: &[OsString]| {
                let instance_free = matches!(channel.acquire(), Instance::Primary(_));
                seen.relaunched.lock().unwrap().push(Relaunch {
                    args: args.to_vec(),
                    instance_free,
                });
                Ok(())
            })
        };
        let mut runtime = Runtime::new(options.config, Paths::under(&dir.path().join("home")))
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .with_desktop(desktop)
            .with_shell(platform);
        if options.instance {
            runtime = runtime.with_instance(channel.primary());
        }
        if let Some(host) = options.host {
            runtime = runtime.with_window_host(host);
        }
        let (events, _applied, handle) = runtime.start();
        Rig {
            events,
            handle: Some(handle),
            seen,
            channel,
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

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    async fn logged_in(&self) -> AppSnapshot {
        self.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&FORKED)
        })
        .await
    }

    fn tray(&self) -> FakeTray {
        self.seen
            .tray
            .lock()
            .unwrap()
            .clone()
            .expect("a tray was made")
    }

    fn window(&self) -> Vec<WindowCommand> {
        self.seen.window.lock().unwrap().clone()
    }

    /// A second launch with `args`, as `main` makes it.
    fn second_launch(&self, args: &[&str], token: Option<&str>) -> InstanceStart {
        let config = Config::parse(
            std::iter::once("flaxative").chain(args.iter().copied()),
            |_| None,
        )
        .expect("config");
        start_instance(
            &config,
            &self.channel.scope,
            &self.channel.runtime_dir,
            token.map(str::to_owned),
            None,
        )
    }
}

fn labels(items: &[TrayItem]) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        match item {
            TrayItem::Action { label, .. } | TrayItem::Radio { label, .. } => {
                out.push(label.clone());
            }
            TrayItem::Submenu { label, items } => {
                out.push(label.clone());
                out.extend(labels(items));
            }
            TrayItem::Separator => {}
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn second_start_activates_and_exits() {
    let rig = Rig::start(Options {
        instance: true,
        ..Options::default()
    });
    rig.logged_in().await;
    let start = rig.second_launch(&[], Some("launcher-token"));
    assert!(matches!(start, InstanceStart::Handed), "{start:?}");
    rig.until(
        "the window is activated with the launcher's token",
        |seen| {
            seen.window
                .lock()
                .unwrap()
                .contains(&WindowCommand::Activate(ActivationToken::new(
                    "launcher-token",
                )))
        },
    )
    .await;
    // Without a token, a raise.
    assert!(matches!(
        rig.second_launch(&[], None),
        InstanceStart::Handed
    ));
    rig.until("the window is raised", |seen| {
        seen.window.lock().unwrap().contains(&WindowCommand::Raise)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn link_argument_reaches_running_client() {
    let rig = Rig::start(Options {
        instance: true,
        ..Options::default()
    });
    rig.logged_in().await;
    // A bare link, as the desktop entry's `%U` passes it.
    assert!(matches!(
        rig.second_launch(&["fluxer://invite/lounge"], None),
        InstanceStart::Handed
    ));
    rig.wait_for("the invite's modal", |app| {
        app.invites
            .modal
            .as_ref()
            .is_some_and(|modal| modal.code == "lounge")
    })
    .await;
    // `--task open-settings`, as the desktop entry's action passes it.
    assert!(matches!(
        rig.second_launch(&["--task", "open-settings"], None),
        InstanceStart::Handed
    ));
    rig.wait_for("the settings", |app| app.ui.settings.is_some())
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn link_given_to_the_first_launch_runs_after_login() {
    let rig = Rig::start(Options {
        config: Config {
            devserver: Some("shell".to_owned()),
            ..Config::parse(["flaxative", "--url", "flaxative://invite/lounge"], |_| {
                None
            })
            .expect("config")
        },
        ..Options::default()
    });
    rig.wait_for("the invite's modal", |app| {
        app.invites
            .modal
            .as_ref()
            .is_some_and(|modal| modal.code == "lounge")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn busy_during_shutdown_then_takeover() {
    let dir = tempfile::tempdir().expect("temp dir");
    let channel = Channel::new(dir.path());
    let received = Arc::new(Mutex::new(Vec::new()));
    let server = {
        let received = Arc::clone(&received);
        InstanceServer::start(
            channel.primary(),
            Arc::new(move |message: InstanceMessage| received.lock().unwrap().push(message)),
        )
    };
    let send = |message: InstanceMessage| match channel.acquire() {
        Instance::Secondary(sender) => sender.send(&message, Duration::from_secs(2)),
        Instance::Primary(_) => panic!("the first client still holds the instance"),
    };
    assert_eq!(
        tokio::task::block_in_place(|| send(InstanceMessage::Task(
            flaxative_core::shell::ShellTask::OpenSettings
        ))),
        SendOutcome::Ok
    );
    // The shutdown began: later launches are told to wait, and nothing reaches the store.
    server.begin_shutdown();
    assert_eq!(
        tokio::task::block_in_place(|| send(InstanceMessage::Activate { token: None })),
        SendOutcome::Busy
    );
    assert_eq!(received.lock().unwrap().len(), 1);
    // The waiting launch takes over once the first has gone.
    let runtime_dir = channel.runtime_dir.clone();
    let scope = channel.scope.clone();
    let waiter = std::thread::spawn(move || {
        single_instance::wait_and_acquire_in(&runtime_dir, &scope, Duration::from_secs(10))
            .map(|instance| matches!(instance, Instance::Primary(_)))
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    server.close().await;
    assert!(waiter.join().expect("waiter").expect("acquire"));
}

/// #1558: a launch that waited for a quitting client which installed an update meanwhile (the
/// AppImage swapped) starts the new image instead of running the old version; one whose image
/// is unchanged takes over as before. Linux only: AppImages (and their swap) exist only there.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_launch_waiting_for_an_update_install_starts_the_new_image() {
    for swapped in [true, false] {
        let dir = tempfile::tempdir().expect("temp dir");
        let channel = Channel::new(dir.path());
        let image = dir.path().join("Flaxative.AppImage");
        std::fs::write(&image, b"old").expect("old image");
        let server = InstanceServer::start(channel.primary(), Arc::new(|_: InstanceMessage| {}));
        server.begin_shutdown();
        let (scope, runtime_dir, path) = (
            channel.scope.clone(),
            channel.runtime_dir.clone(),
            image.clone(),
        );
        let launch = std::thread::spawn(move || {
            let config = Config::parse(["flaxative"], |_| None).expect("config");
            start_instance(&config, &scope, &runtime_dir, None, Some(&path))
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        if swapped {
            // The quitting client installs while it still holds the instance.
            let staging = dir.path().join(".staging");
            std::fs::create_dir(&staging).expect("staging");
            std::fs::write(staging.join("new"), b"new").expect("new image");
            flaxative_platform::update::appimage::apply(&image, &staging.join("new"))
                .expect("swap");
        }
        server.close().await;
        let start = launch.join().expect("launch");
        if swapped {
            assert!(
                matches!(&start, InstanceStart::Replaced { path } if *path == image),
                "{start:?}"
            );
            // The instance is free for the new image.
            assert!(matches!(channel.acquire(), Instance::Primary(_)));
        } else {
            assert!(matches!(start, InstanceStart::Primary(_)), "{start:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn relaunch_releases_locks_first() {
    let mut rig = Rig::start(Options {
        instance: true,
        args: [
            "--devserver",
            "shell",
            "--autostart",
            "--url",
            "fluxer://invite/lounge",
            "--relaunched-from",
            "12",
        ]
        .into_iter()
        .map(OsString::from)
        .collect(),
        ..Options::default()
    });
    rig.logged_in().await;
    rig.send(UserAction::Shell(ShellAction::Tray(TrayAction::Restart)))
        .await;
    rig.until("the relaunch", |seen| {
        !seen.relaunched.lock().unwrap().is_empty()
    })
    .await;
    let relaunch = rig.seen.relaunched.lock().unwrap()[0].clone();
    assert!(
        relaunch.instance_free,
        "the instance lock is released before the relaunch"
    );
    let pid = std::process::id().to_string();
    assert_eq!(
        relaunch.args,
        ["--devserver", "shell", "--relaunched-from", pid.as_str()]
            .into_iter()
            .map(OsString::from)
            .collect::<Vec<_>>()
    );
    // The window was asked to quit, and the runtime stopped on request.
    assert!(rig.window().contains(&WindowCommand::Quit));
    let handle = rig.handle.take().expect("handle");
    assert!(handle.stopped_on_request());
    handle.shutdown().await;
}

#[test]
fn relaunch_arguments_leave_one_shot_options_out() {
    let args: Vec<OsString> = [
        "--instance",
        "https://example.org",
        "--autostart",
        "--url=fluxer://users/1",
        "--task",
        "open-settings",
        "flaxative://channels/@me",
        "--relaunched-from=99",
        "--reset-window-state",
        "--no-tray",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    assert_eq!(
        relaunch_args(args, 7),
        [
            "--instance",
            "https://example.org",
            "--no-tray",
            "--relaunched-from",
            "7"
        ]
        .into_iter()
        .map(OsString::from)
        .collect::<Vec<_>>()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn tray_follows_voice_and_unread() {
    let rig = Rig::start(Options::default());
    rig.logged_in().await;
    rig.until("a tray model", |seen| {
        seen.tray
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|tray| tray.shown())
    })
    .await;
    let before = rig.tray().last().expect("a model");
    assert!(
        !labels(&before.menu)
            .iter()
            .any(|label| label.starts_with("Disconnect")),
        "{:?}",
        labels(&before.menu)
    );
    rig.send(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("connected", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    rig.until("the voice rows", |_| {
        rig.tray().last().is_some_and(|model| {
            let labels = labels(&model.menu);
            labels.iter().any(|label| label == "Mute microphone")
                && labels
                    .iter()
                    .any(|label| label.starts_with("Disconnect from"))
        })
    })
    .await;
    // grace mentions the user 1.5 s after READY: the dot.
    rig.until("the unread dot", |_| {
        rig.tray().last().is_some_and(|model| model.indicator)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tray_actions_run() {
    let rig = Rig::start(Options::default());
    rig.logged_in().await;
    rig.send(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("connected", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    rig.until("a tray", |seen| seen.tray.lock().unwrap().is_some())
        .await;
    rig.tray().emit(TrayEvent::Item(TrayAction::ToggleMute));
    rig.wait_for("muted from the tray", |app| {
        app.machine.voice.local.self_mute
    })
    .await;
    rig.tray().emit(TrayEvent::Item(TrayAction::OpenSettings));
    rig.wait_for("the settings from the tray", |app| {
        app.ui.settings.is_some()
    })
    .await;
    rig.tray().emit(TrayEvent::Activate { token: None });
    rig.until("the icon's click hides the shown window", |seen| {
        seen.window.lock().unwrap().contains(&WindowCommand::Hide)
    })
    .await;
    rig.tray()
        .emit(TrayEvent::Item(TrayAction::DisconnectVoice));
    rig.wait_for("disconnected from the tray", |app| {
        matches!(app.voice.connection, VoiceConnection::Idle)
    })
    .await;
    rig.tray().emit(TrayEvent::Item(TrayAction::Quit));
    rig.until("quit from the tray", |seen| {
        seen.window.lock().unwrap().contains(&WindowCommand::Quit)
    })
    .await;
}

/// A Wayland window's handles that are never used: the test's activator does not touch them.
fn fake_wayland_window() -> flaxative_ui::shell::WindowRef {
    use iced::window::raw_window_handle::{
        RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
    };
    let dangling = std::ptr::NonNull::<std::ffi::c_void>::dangling();
    flaxative_ui::shell::WindowRef::new(
        RawWindowHandle::Wayland(WaylandWindowHandle::new(dangling)),
        RawDisplayHandle::Wayland(WaylandDisplayHandle::new(dangling)),
    )
}

/// #941: a tray click's activation token raises the window it shows; a token the compositor
/// cannot be asked to use leaves the window asking for attention.
#[tokio::test(flavor = "multi_thread")]
async fn tray_click_activates_with_its_token() {
    let tokens = Arc::new(Mutex::new(Vec::<String>::new()));
    let activate: Activator = {
        let tokens = Arc::clone(&tokens);
        Arc::new(move |window, token| {
            assert_eq!(
                window.system(),
                Some(flaxative_ui::shell::WindowSystem::Wayland)
            );
            tokens.lock().unwrap().push(token.as_str().to_owned());
            if token.as_str().starts_with("refused") {
                Err(flaxative_platform::activation::ActivationError::NotOffered)
            } else {
                Ok(())
            }
        })
    };
    let (host, host_events) = window_host();
    let rig = Rig::start(Options {
        activate: Some(activate),
        host: Some(host_events),
        ..Options::default()
    });
    rig.logged_in().await;
    rig.until("a tray", |seen| seen.tray.lock().unwrap().is_some())
        .await;
    flaxative_ui::shell::WindowHost::opened(&host, fake_wayland_window());

    let hidden = || {
        rig.send(UserAction::Shell(ShellAction::Window(
            WindowRequest::Hidden,
        )))
    };
    let activation = |token: &str| WindowCommand::Activate(ActivationToken::new(token));

    // A minimised or hidden window: the click shows it, with the click's token.
    hidden().await;
    rig.wait_for("the window hidden", |app| !app.machine.shell.window.shown())
        .await;
    rig.tray().emit(TrayEvent::Activate {
        token: Some(ActivationToken::new("tray-token")),
    });
    rig.until("the window activated with the tray's token", |seen| {
        seen.window
            .lock()
            .unwrap()
            .contains(&activation("tray-token"))
    })
    .await;
    assert_eq!(*tokens.lock().unwrap(), ["tray-token"]);
    assert!(!rig.window().contains(&WindowCommand::Attention));

    // The compositor cannot be asked, but the window has the focus (as the store starts):
    // nothing to ask attention for.
    hidden().await;
    rig.wait_for("the window hidden again", |app| {
        !app.machine.shell.window.shown()
    })
    .await;
    rig.tray().emit(TrayEvent::Activate {
        token: Some(ActivationToken::new("refused-focused")),
    });
    rig.until("the refused activation of a focused window", |seen| {
        seen.window
            .lock()
            .unwrap()
            .contains(&activation("refused-focused"))
    })
    .await;
    assert!(!rig.window().contains(&WindowCommand::Attention));

    // Without the focus, a refused activation asks for attention.
    rig.send(UserAction::WindowFocus(false)).await;
    hidden().await;
    rig.wait_for("unfocused and hidden", |app| {
        !app.machine.ui.window_focused && !app.machine.shell.window.shown()
    })
    .await;
    rig.tray().emit(TrayEvent::Activate {
        token: Some(ActivationToken::new("refused")),
    });
    rig.until("attention after the refused activation", |seen| {
        let window = seen.window.lock().unwrap();
        let at = window.iter().position(|c| *c == activation("refused"));
        at.is_some_and(|at| window[at + 1..].contains(&WindowCommand::Attention))
    })
    .await;
    assert_eq!(
        *tokens.lock().unwrap(),
        ["tray-token", "refused-focused", "refused"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn close_to_tray_keeps_voice() {
    let rig = Rig::start(Options::default());
    rig.logged_in().await;
    rig.send(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("connected", |app| {
        matches!(app.voice.connection, VoiceConnection::Connected { .. })
    })
    .await;
    rig.wait_for("the tray is there", |app| {
        app.machine.shell.tray == Some(TrayAvailability::Available)
    })
    .await;
    rig.send(UserAction::Shell(ShellAction::Window(
        WindowRequest::CloseRequested,
    )))
    .await;
    rig.until("the window hides", |seen| {
        seen.window.lock().unwrap().contains(&WindowCommand::Hide)
    })
    .await;
    assert!(!rig.window().contains(&WindowCommand::Quit));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let app = rig.handle().snapshot();
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    assert!(!rig.handle().stopped_on_request());
}

#[tokio::test(flavor = "multi_thread")]
async fn no_tray_close_quits() {
    for (tray, config) in [
        // No tray host.
        (Some(TrayAvailability::NoHost), Config::default()),
        // `--no-tray`: the tray is never made.
        (
            Some(TrayAvailability::Available),
            Config::parse(["flaxative", "--no-tray"], |_| None).expect("config"),
        ),
    ] {
        let rig = Rig::start(Options {
            config: Config {
                devserver: Some("shell".to_owned()),
                ..config.clone()
            },
            tray,
            ..Options::default()
        });
        rig.logged_in().await;
        rig.wait_for("the tray's availability", |app| {
            app.machine.shell.tray.is_some()
        })
        .await;
        if config.no_tray {
            assert_eq!(
                rig.handle().snapshot().machine.shell.tray,
                Some(TrayAvailability::Disabled)
            );
            assert!(rig.seen.tray.lock().unwrap().is_none(), "no tray made");
        }
        rig.send(UserAction::Shell(ShellAction::Window(
            WindowRequest::CloseRequested,
        )))
        .await;
        rig.until("the window quits", |seen| {
            seen.window.lock().unwrap().contains(&WindowCommand::Quit)
        })
        .await;
        assert!(!rig.window().contains(&WindowCommand::Hide));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn autostart_reconciled_at_start() {
    // The setting is off (spec §18 Q5) and an entry is there: it is removed at start.
    let autostart = Arc::new(FakeAutostart::new(AutostartState::On));
    let rig = Rig::start(Options {
        autostart: Arc::clone(&autostart),
        ..Options::default()
    });
    rig.wait_for("the entry's state", |app| {
        app.machine.shell.autostart == Some(AutostartState::Off)
    })
    .await;
    assert_eq!(autostart.calls(), [FakeCall::Disable]);
    // The switch turns it on, and the state is read again.
    rig.send(UserAction::Shell(ShellAction::SetSetting(
        ShellSettingChange::Autostart(true),
    )))
    .await;
    rig.wait_for("the entry is on", |app| {
        app.machine.shell.autostart == Some(AutostartState::On)
    })
    .await;
    assert!(matches!(
        autostart.calls().as_slice(),
        [FakeCall::Disable, FakeCall::Enable(_)]
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn badge_set_and_cleared() {
    let badge = FakeBadge::default();
    let rig = Rig::start(Options {
        badge: badge.clone(),
        ..Options::default()
    });
    rig.logged_in().await;
    // grace's mention (1.5 s after READY) and hedy's friend request (3.5 s).
    rig.until("the count", |_| badge.current() == BadgeState::Count(2))
        .await;
    rig.send(UserAction::Logout).await;
    rig.until("the badge is cleared", |_| {
        badge.current() == BadgeState::None
    })
    .await;
    assert!(
        badge.states().contains(&BadgeState::Count(1)),
        "{:?}",
        badge.states()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn start_minimised_only_with_autostart() {
    for (args, opens) in [(&["--autostart"][..], false), (&[][..], true)] {
        let config = Config {
            devserver: Some("shell".to_owned()),
            ..Config::parse(
                std::iter::once("flaxative").chain(args.iter().copied()),
                |_| None,
            )
            .expect("config")
        };
        let launch = config.launch();
        let rig = Rig::start(Options {
            config,
            ..Options::default()
        });
        rig.wait_for("the tray's availability", |app| {
            app.machine.settings.is_some()
                && app.machine.shell.tray == Some(TrayAvailability::Available)
        })
        .await;
        rig.send(UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::StartMinimized(true),
        )))
        .await;
        let app = rig
            .wait_for("start minimized is on", |app| {
                app.machine
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.shell.start_minimized)
            })
            .await;
        assert_eq!(opens_at_start(&app, &launch), opens, "{args:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reset_window_state_option() {
    let config = Config::parse(["flaxative", "--reset-window-state"], |_| None).expect("config");
    let launch = config.launch();
    assert!(launch.reset_window_state);
    assert!(!Config::default().launch().reset_window_state);
    let rig = Rig::start(Options::default());
    rig.wait_for("the settings", |app| app.machine.settings.is_some())
        .await;
    let mut app = (*rig.handle().snapshot()).clone();
    let saved = WindowSettings {
        w: 900,
        h: 700,
        ..WindowSettings::default()
    };
    if let Some(settings) = Arc::make_mut(&mut app.machine).settings.as_mut() {
        settings.window = saved;
    }
    assert_eq!(
        start_placement(&app, &Config::default().launch()).size,
        (900, 700)
    );
    assert_eq!(
        start_placement(&app, &launch).size,
        (WindowSettings::default().w, WindowSettings::default().h)
    );
}

#[tokio::test]
async fn status_port_warning_follows_the_bind_error() {
    // The companion apps' port warning (#889): reported while another program holds the
    // status API's port, cleared once it binds; nothing for another error.
    assert_eq!(
        flaxative::shell_rt::status_port_in_use(Some(std::io::ErrorKind::AddrInUse), 21863),
        Some(21863)
    );
    assert_eq!(
        flaxative::shell_rt::status_port_in_use(Some(std::io::ErrorKind::PermissionDenied), 21863),
        None
    );
    assert_eq!(flaxative::shell_rt::status_port_in_use(None, 21863), None);

    let error = Arc::new(Mutex::new(Some(std::io::ErrorKind::AddrInUse)));
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn({
        let error = Arc::clone(&error);
        flaxative::shell_rt::status_port_loop(
            move || *error.lock().expect("lock"),
            21863,
            Duration::from_millis(5),
            move |event| tx.send(event).is_ok(),
        )
    });
    let mut events = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while events.is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
        events.extend(rx.try_recv().ok());
    }
    *error.lock().expect("lock") = None;
    while events.len() < 2 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
        events.extend(rx.try_recv().ok());
    }
    task.abort();
    assert!(
        matches!(
            events.as_slice(),
            [
                CoreEvent::Shell(flaxative_core::shell::ShellEvent::StatusApiPortInUse(Some(
                    21863
                ))),
                CoreEvent::Shell(flaxative_core::shell::ShellEvent::StatusApiPortInUse(None)),
            ]
        ),
        "one event per change: {events:?}"
    );
}
