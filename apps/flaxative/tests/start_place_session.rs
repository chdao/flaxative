//! The start goes back to the place of the last quit (#615) the way an installed client
//! starts: a stored token and a cached `READY` on disk, no login screen. The session is
//! restored from the token (`GET /users/@me`), the cached `READY` fills the store at once,
//! and the live `READY` arrives a moment later. `dailyuse_acceptance`'s
//! `starts_on_the_channel_it_was_closed_on` covers the demo login, which stores neither.
//!
//! The devserver keeps the session under the test's directories
//! (`Runtime::with_devserver_session`): the token in a plain file, the cache in its SQLite
//! file, the settings in `settings.toml`.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::{Cache, Paths};
use fluxer_proto::Snowflake;
use tokio::sync::mpsc;

/// "Big", second in the rail.
const BIG: Snowflake = Snowflake(1_554_245_914_976_059_400);
/// Big's #chatter, its second channel.
const BIG_CHATTER: Snowflake = Snowflake(1_554_245_923_565_994_001);
/// "Forked", first in the rail.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "Release checklist", an active thread under Forked's #general, in the `READY`.
const RELEASE_CHECKLIST: Snowflake = Snowflake(1_554_256_794_769_948_672);
const STEP: Duration = Duration::from_secs(30);

/// What the core logs at INFO, from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("flaxative_core=info")
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

fn logged() -> String {
    String::from_utf8_lossy(&logs().lock().unwrap()).into_owned()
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

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    /// Every snapshot published, from the start, as (logged in, cached store, selection).
    seen: Arc<Mutex<Vec<Seen>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    logged_in: bool,
    stale: bool,
    guild: Option<Snowflake>,
    channel: Option<Snowflake>,
}

impl Rig {
    fn start(home: &Path, record_dir: PathBuf) -> Self {
        let config = Config {
            devserver: Some("dailyuse".to_owned()),
            record: Some(record_dir),
            ..Config::default()
        };
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home))
            .with_devserver_session()
            .start();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut snapshots = handle.snapshots();
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            loop {
                {
                    let app = snapshots.borrow_and_update();
                    let now = Seen {
                        logged_in: matches!(app.session.auth, Auth::LoggedIn { .. }),
                        stale: app.stale,
                        guild: app.ui.selected_guild,
                        channel: app.ui.selected_channel,
                    };
                    let mut log = log.lock().unwrap();
                    if log.last() != Some(&now) {
                        log.push(now);
                    }
                }
                if snapshots.changed().await.is_err() {
                    break;
                }
            }
        });
        Self {
            events,
            handle,
            seen,
        }
    }

    async fn act(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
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

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

fn at(app: &App) -> (Option<Snowflake>, Option<Snowflake>) {
    (app.ui.selected_guild, app.ui.selected_channel)
}

/// The paths the client asked the devserver for, from `--record`'s `rest.jsonl`.
fn requested(record_dir: &Path) -> Vec<String> {
    std::fs::read_to_string(record_dir.join("rest.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|exchange| exchange["path"].as_str().map(str::to_owned))
        .collect()
}

/// First run: the demo login stores the token and the `READY`; the user opens `channel`
/// of `guild` with `open` and quits. What an installed client has on disk after a day of
/// use.
async fn first_run(
    home: &Path,
    record_dir: PathBuf,
    guild: Snowflake,
    channel: Snowflake,
    open: UserAction,
) {
    let rig = Rig::start(home, record_dir);
    rig.wait_for("login and READY", |app| {
        matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&guild)
    })
    .await;
    rig.act(UserAction::OpenGuild(guild)).await;
    rig.wait_for("the community shown", |app| {
        app.ui.selected_guild == Some(guild)
    })
    .await;
    rig.act(open).await;
    rig.wait_for("the place written to settings.toml", |app| {
        app.local_settings().as_ref().is_some_and(|settings| {
            settings.navigation.last_location
                == Some(flaxative_core::LastLocation {
                    guild_id: Some(guild),
                    channel_id: Some(channel),
                })
                && settings.navigation.selected_channels.get(&Some(guild)) == Some(&channel)
        })
    })
    .await;
    rig.handle.shutdown().await;
}

/// What is on disk between the two runs: the place in `settings.toml`, a token, a cached
/// `READY` with the community in it.
fn assert_stored_session(home: &Path, guild: Snowflake, channel: Snowflake) {
    let paths = Paths::under(home);
    let settings = std::fs::read_to_string(paths.config_dir.join("settings.toml"))
        .expect("settings.toml written");
    assert!(
        settings.contains("[navigation.last_location]")
            && settings.contains(&guild.0.to_string())
            && settings.contains(&channel.0.to_string()),
        "{settings}"
    );
    assert!(
        paths.data_dir.join("devserver-token").exists(),
        "the token is stored"
    );
    let cached = Cache::open(&paths)
        .get_ready()
        .expect("the cache reads")
        .expect("a cached READY");
    assert!(
        cached.guilds.iter().any(|ready| ready.id == guild),
        "the community in the cached READY"
    );
}

/// Quits on `channel` of `guild` (opened with `open`), starts again with the stored session
/// and checks that `channel` is on screen from the live `READY` on, and from the cached one
/// when `at_once`.
async fn restart_on(guild: Snowflake, channel: Snowflake, open: UserAction, at_once: bool) {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = dir.path().join("home");
    logs();
    first_run(&home, dir.path().join("record-1"), guild, channel, open).await;
    assert_stored_session(&home, guild, channel);

    let record = dir.path().join("record-2");
    let rig = Rig::start(&home, record.clone());
    let cached = rig
        .wait_for(
            "the session restored from the token, on the cached READY",
            |app| matches!(app.session.auth, Auth::LoggedIn { .. }) && app.stale,
        )
        .await;
    if at_once {
        assert_eq!(
            at(&cached),
            (Some(guild), Some(channel)),
            "on screen with the cached READY"
        );
    }
    let live = rig
        .wait_for("the place after the live READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && !app.stale
                && app.guilds.by_id.contains_key(&guild)
                && app.ui.selected_channel.is_some()
        })
        .await;
    assert_eq!(
        at(&live),
        (Some(guild), Some(channel)),
        "after the live READY"
    );
    // What comes after the READY (the channel's messages, the threads of op 14, the
    // passive updates) leaves it there.
    rig.wait_for("the channel's messages", |app| {
        app.messages
            .by_channel
            .get(&channel)
            .is_some_and(|loaded| !loaded.items.is_empty())
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(at(&rig.handle.snapshot()), (Some(guild), Some(channel)));

    // Once logged in, never another channel, nor the home once the place is shown.
    let seen = rig.seen();
    let logged_in: Vec<&Seen> = seen.iter().filter(|seen| seen.logged_in).collect();
    let first_there = logged_in
        .iter()
        .position(|seen| (seen.guild, seen.channel) == (Some(guild), Some(channel)))
        .expect("the place shown");
    assert!(
        logged_in[..first_there]
            .iter()
            .all(|seen| (seen.guild, seen.channel) == (None, None))
            && logged_in[first_there..]
                .iter()
                .all(|seen| (seen.guild, seen.channel) == (Some(guild), Some(channel))),
        "{seen:#?}"
    );
    if at_once {
        assert_eq!(first_there, 0, "{seen:#?}");
    }
    // The path of an installed client: no login, the token asked about.
    let paths = requested(&record);
    assert!(
        paths.iter().any(|path| path.ends_with("/users/@me")),
        "{paths:?}"
    );
    assert!(
        !paths.iter().any(|path| path.contains("/auth/login")),
        "{paths:?}"
    );
    rig.handle.shutdown().await;

    // Said in the log, with the ids of the community and the channel.
    let logged = logged();
    let restored = logged
        .lines()
        .find(|line| {
            line.contains("start place restored")
                && line.contains(&guild.0.to_string())
                && line.contains(&channel.0.to_string())
        })
        .unwrap_or_else(|| panic!("no restore logged: {logged}"));
    let from = if at_once {
        "cached READY"
    } else {
        "live READY"
    };
    assert!(restored.contains(from), "{restored}");
    assert!(
        logged.contains("start place: none stored; starting on the home"),
        "the first run: {logged}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_with_a_stored_session_goes_back_to_the_channel_of_the_last_quit() {
    restart_on(
        BIG,
        BIG_CHATTER,
        UserAction::SelectChannel(BIG_CHATTER),
        true,
    )
    .await;
}

/// A thread opened in full view: the cached `READY` puts no threads in the store, so the
/// place waits for the live `READY` (it gave way to the community's default channel,
/// which was then kept).
#[tokio::test(flavor = "multi_thread")]
async fn a_start_with_a_stored_session_goes_back_to_the_thread_of_the_last_quit() {
    restart_on(
        FORKED,
        RELEASE_CHECKLIST,
        UserAction::OpenThreadFull(RELEASE_CHECKLIST),
        false,
    )
    .await;
}
