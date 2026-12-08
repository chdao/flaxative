//! The I/O baseline (Multi-instance plan Task 1): what the client writes and asks the keyring
//! over a scripted session, pinned before anything moves. Phase A1 of the multiple instances
//! work restructures the store and the runtime without changing any of it: the files under
//! `fixtures/io_baseline/` are that contract and change in no A1 task.
//!
//! The runtime keeps local storage as an installed client does (`Runtime::with_token_store`):
//! `settings.toml`, the SQLite cache, and the token in a `MemoryTokenStore` that records the
//! entries asked for (names only, never tokens). The instance is the devserver's `basic`
//! scenario.
//!
//! The devserver listens on an ephemeral port, and the keyring entry and the instance URL
//! name it: the test writes and compares them with the port as `<port>`. The restart serves
//! on the first start's port (`Runtime::with_devserver_port`), so it is a client restarted
//! against the same instance: it finds the stored token and starts from the cached `READY`,
//! which the test asserts. The token store sees the entry names port-blind as well.
//!
//! Multi-instance plan Task 15 regenerated the files on purpose, to the per-account layout
//! of spec §10.1: the seed is upgraded (`settings.toml.pre-accounts`), `settings.toml` holds
//! the machine's half and `[[accounts]]`, the account's half and cache are under
//! `accounts/1/`, and the token is filed under `http://127.0.0.1:<port>#<user id>` once the
//! login names the user (the host's entry until then). Signing out removes the account and
//! its files (spec §10.2).
//!
//! #1360 changed one line on purpose: the seed is a signed-out install of another instance,
//! and the command line's instance (the devserver's) no longer moves its record before the
//! load, so the first keyring read is that record's own entry (`fluxer.forked.io`, a read of
//! the in-memory store, nothing sent); the instance is then picked on its login screen, as
//! the one-account build did, and everything after is as before.
//!
//! #1365 changed the entry names of the devserver, a plain http instance, and nothing else:
//! a scheme other than https is part of the name (`http://127.0.0.1:<port>#<user id>`), so
//! http and https on one host never share an entry; the https entry (`fluxer.forked.io`)
//! keeps the name every release used.
//!
//! The review of #1278 (F2) changed the keyring names on purpose, and no file: a token saved
//! before its user is known goes to the account's own pending entry
//! (`http://127.0.0.1:<port>#pending-1`), never the instance's bare entry another account of
//! that instance could read; the upgraded account (the released profile's) still reads the
//! bare entry it may hold (`fluxer.forked.io`); once its new login is
//! filed under its user its right to the bare entry ends without touching it; and the
//! sign-out clears its pending entry too.
//!
//! The second review of PR #1412 (S2) removed one line on purpose: the upgraded account no
//! longer reads `fluxer.forked.io#pending-1` at the start, since no pending login of its key
//! is recorded in `keyring-cleanup.toml`.
//!
//! The review of PR #1412 (N3) added one line on purpose: the sign-out's list records the
//! removed key (`removed_accounts = [1]` in `settings_after_logout.toml`), so a folder whose
//! deletion failed is never listed again; the next start drops it once the folder is gone.
//!
//! Charles's decision of 2026-11-25 ("Log out" keeps the account's local data, as the
//! released build; only an explicit removal deletes it) changed the files after the logout on
//! purpose, back towards the released build's: `settings_after_logout.toml` keeps the
//! account's record (with its user) and no `removed_accounts`, `files_after_logout.txt`
//! keeps `accounts/1/account.toml` (the half: drafts, navigation, volumes) and the emptied
//! cache file; the keyring calls of the sign-out are the same.
//!
//! #575 added two lines on purpose to both settings files, and nothing else: the playback
//! rate of audio files and of voice messages is saved in `[media]` (`audio_rate = 1.0` and
//! `voice_message_rate = 1.0`, the defaults), written always as `volume` and `muted` beside
//! them are. The files written and the keyring calls are the same.
//!
//! Camera backgrounds (#993, plan Task 6) added two voice settings on purpose,
//! `background_image_id = "none"` and `background_blur_strength = 50`, to both settings files;
//! nothing else changed.
//!
//! `IO_BASELINE_RECORD=1` writes the expected files from the current code and then fails, so
//! that it is never left on.

#![cfg(feature = "devserver")]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::PersistResult;
use flaxative_core::voice::VoiceSettingChange;
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::{Cache, MemoryTokenStore, Paths, SecretsError, TokenStore};
use fluxer_proto::{Snowflake, Timestamp, UserStatus};
use secrecy::SecretString;
use tokio::sync::mpsc;

/// `#general` of "Forked": the first text channel of the fixture's first guild.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// "Forked", the fixture's first guild.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Ada, the fixture's second user (the first is the demo user itself).
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// The `MESSAGE_CREATE` of the `basic` timeline, in `#general`, 3 s after `READY`.
const LIVE_MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_002);
const DRAFT: &str = "half a thought";
const STEP: Duration = Duration::from_secs(30);
const RECORD_ENV: &str = "IO_BASELINE_RECORD";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn baseline_dir() -> PathBuf {
    repo().join("fixtures/io_baseline")
}

/// `127.0.0.1:<digits>` as `127.0.0.1:<port>`: the devserver's port changes at every start.
fn without_port(text: &str) -> String {
    const HOST: &str = "127.0.0.1:";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(HOST) {
        let (before, after) = rest.split_at(at + HOST.len());
        out.push_str(before);
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            out.push_str("<port>");
        }
        rest = &after[digits..];
    }
    out.push_str(rest);
    out
}

/// The `MemoryTokenStore`, asked with the devserver's port as `<port>`.
struct PortBlind(Arc<MemoryTokenStore>);

impl TokenStore for PortBlind {
    fn load(&self, user: &str) -> Result<Option<SecretString>, SecretsError> {
        self.0.load(&without_port(user))
    }

    fn save(&self, user: &str, token: &SecretString) -> Result<(), SecretsError> {
        self.0.save(&without_port(user), token)
    }

    fn clear(&self, user: &str) -> Result<(), SecretsError> {
        self.0.clear(&without_port(user))
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
}

impl Rig {
    /// Starts the client on the devserver serving on `port` (`0`: an ephemeral one).
    fn start(home: &Path, tokens: &Arc<MemoryTokenStore>, port: u16) -> Self {
        let config = Config {
            devserver: Some("basic".to_owned()),
            ..Config::default()
        };
        let (events, applied, handle) = Runtime::new(config, Paths::under(home))
            .with_devserver_fixtures(repo().join("fixtures"))
            .with_devserver_port(port)
            .with_token_store(Arc::new(PortBlind(Arc::clone(tokens))))
            .with_clock(Clock::Fixed(
                Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
            ))
            .start();
        Self {
            events,
            applied,
            handle,
        }
    }

    /// The `READY` the startup load restored from the cache, if any.
    async fn restored_ready(&mut self) -> Option<Vec<Snowflake>> {
        let loaded = tokio::time::timeout(STEP, async {
            while let Some(event) = self.applied.recv().await {
                if let CoreEvent::Persisted(PersistResult::Loaded { cached_ready, .. }) = event {
                    return Some(cached_ready);
                }
            }
            None
        })
        .await
        .expect("timed out waiting for the startup load")
        .expect("the runtime stopped before the startup load");
        loaded.map(|ready| ready.guilds.iter().map(|guild| guild.id).collect())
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
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
}

/// The live `READY` is in: logged in, not the cached store, the fixture's guild there.
fn live_ready(app: &App) -> bool {
    logged_in(app) && !app.stale && app.guilds.by_id.contains_key(&FORKED)
}

/// The port of the settings' instance URL: the devserver's of the last start.
fn instance_port(home: &Path) -> u16 {
    let path = Paths::under(home).config_dir.join("settings.toml");
    let text = std::fs::read_to_string(&path).expect("settings.toml written");
    let at = text
        .find("127.0.0.1:")
        .expect("the devserver's instance URL")
        + "127.0.0.1:".len();
    let digits: String = text[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().expect("a port")
}

/// Waits until the stopped devserver has let go of `port`.
async fn port_free(port: u16) {
    for _ in 0..100 {
        if std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("port {port} is still taken after the first start");
}

fn settings_text(home: &Path) -> String {
    let path = Paths::under(home).config_dir.join("settings.toml");
    without_port(&std::fs::read_to_string(&path).expect("settings.toml written"))
}

/// The files under the config, cache and data directories, relative to `home`, sorted.
fn files(home: &Path) -> String {
    fn walk(dir: &Path, home: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, home, out);
            } else {
                let relative = path.strip_prefix(home).expect("under home");
                out.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let paths = Paths::under(home);
    let mut out = Vec::new();
    for dir in [&paths.config_dir, &paths.cache_dir, &paths.data_dir] {
        walk(dir, home, &mut out);
    }
    out.sort();
    out.iter().map(|file| format!("{file}\n")).collect()
}

/// The cached `READY`'s guild ids, then the cached messages' ids of each of its channels.
fn cache_content(home: &Path) -> String {
    // The one account's cache in the per-account layout (multi-instance plan, Task 15).
    let cache = Cache::open_account(&Paths::under(home), flaxative_core::AccountKey::FIRST);
    let mut out = String::new();
    let Some(ready) = cache.get_ready().expect("the cache reads") else {
        return "no ready\n".to_owned();
    };
    for guild in &ready.guilds {
        writeln!(out, "guild {}", guild.id).unwrap();
    }
    let channels = ready
        .guilds
        .iter()
        .flat_map(|guild| guild.channels.iter().map(|channel| channel.id))
        .chain(ready.private_channels.iter().map(|channel| channel.id));
    for channel in channels {
        for message in cache.get_messages(channel, 1000).expect("the cache reads") {
            writeln!(out, "message {channel} {}", message.id).unwrap();
        }
    }
    out
}

fn keyring_calls(tokens: &MemoryTokenStore) -> String {
    tokens
        .calls()
        .iter()
        .map(|call| format!("{call:?}\n"))
        .collect()
}

/// What this run produced, by fixture file name.
type Observed = Vec<(&'static str, String)>;

async fn run_session(home: &Path) -> Observed {
    let paths = Paths::under(home);
    std::fs::create_dir_all(&paths.config_dir).expect("config dir");
    std::fs::copy(
        baseline_dir().join("settings_seed.toml"),
        paths.config_dir.join("settings.toml"),
    )
    .expect("the seed settings");
    let tokens = Arc::new(MemoryTokenStore::new());
    let mut observed = Observed::new();

    // 1–2: the demo login (the devserver's, as `--devserver` logs in) and the live READY.
    let rig = Rig::start(home, &tokens, 0);
    rig.wait_for("login and the live READY", live_ready).await;
    // The end of the `basic` timeline (Ada's presence, after its message): the history
    // fetched below holds the timeline's message at every run.
    rig.wait_for("the end of the timeline", |app| {
        app.presence.status(ADA) == UserStatus::Dnd
    })
    .await;
    // 3: the first text channel, as the rail and the channel list are clicked.
    rig.act(UserAction::OpenGuild(FORKED)).await;
    rig.act(UserAction::SelectChannel(GENERAL)).await;
    rig.wait_for("#general's history", |app| {
        app.ui.selected_guild == Some(FORKED)
            && app.ui.selected_channel == Some(GENERAL)
            && app
                .messages
                .by_channel
                .get(&GENERAL)
                .is_some_and(|messages| messages.items.contains_key(&LIVE_MESSAGE))
    })
    .await;
    // 4: a draft, written 400 ms after the last change.
    rig.act(UserAction::ComposerEdited {
        channel_id: GENERAL,
        text: DRAFT.to_owned(),
        cursor: DRAFT.len(),
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    rig.wait_for("the draft in the settings", |app| {
        app.local_settings().as_ref().is_some_and(|settings| {
            settings.chat.drafts.get(&GENERAL).map(String::as_str) == Some(DRAFT)
        })
    })
    .await;
    // 5–8.
    rig.act(UserAction::SidebarResized(300)).await;
    rig.act(UserAction::ToggleSelfMute).await;
    rig.act(UserAction::SetUserVolume {
        user_id: ADA,
        percent: 150,
    })
    .await;
    rig.act(UserAction::SetVoiceSetting(
        VoiceSettingChange::OutputVolume(80),
    ))
    .await;
    rig.wait_for("the four changes in the settings", |app| {
        app.local_settings().as_ref().is_some_and(|settings| {
            settings.sidebar_width == 300
                && settings.voice.self_mute
                && settings.participant_volumes.volume(ADA) == 150
                && settings.voice_settings.output_volume == 80
        })
    })
    .await;
    // 9: quit; the queued writes land.
    rig.handle.shutdown().await;
    observed.push(("settings_after_session.toml", settings_text(home)));
    observed.push(("files_after_session.txt", files(home)));
    observed.push(("cache_after_session.txt", cache_content(home)));

    // 10: the next start, against the same instance, restores the session from the stored
    // token and starts from the cached READY.
    let port = instance_port(home);
    port_free(port).await;
    let mut rig = Rig::start(home, &tokens, port);
    let restored = rig.restored_ready().await;
    assert!(
        restored
            .as_ref()
            .is_some_and(|guilds| guilds.contains(&FORKED)),
        "the restart against the same instance starts from the cached READY; restored: {restored:?}"
    );
    rig.wait_for("the restored session's live READY", live_ready)
        .await;
    // 11–12: log out, quit.
    rig.act(UserAction::Logout).await;
    rig.wait_for("logged out", |app| !logged_in(app)).await;
    rig.handle.shutdown().await;
    observed.push(("settings_after_logout.toml", settings_text(home)));
    observed.push(("files_after_logout.txt", files(home)));
    observed.push(("keyring_calls.txt", keyring_calls(&tokens)));
    observed
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn io_baseline_is_unchanged() {
    let home = tempfile::tempdir().expect("temp dir");
    let observed = run_session(home.path()).await;

    if std::env::var_os(RECORD_ENV).is_some() {
        for (name, text) in &observed {
            std::fs::write(baseline_dir().join(name), text).expect("write the baseline");
        }
        panic!("{RECORD_ENV} is set: the baseline was written; unset it and run again");
    }
    let mut differ = Vec::new();
    for (name, text) in &observed {
        let expected = std::fs::read_to_string(baseline_dir().join(name))
            .unwrap_or_else(|error| panic!("fixtures/io_baseline/{name}: {error}"));
        // Byte for byte (`.gitattributes` checks fixtures out with LF on every OS).
        if expected != *text {
            differ.push(format!(
                "--- fixtures/io_baseline/{name}\n{expected}\n+++ this run\n{text}"
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "what the client writes or asks the keyring changed:\n{}",
        differ.join("\n")
    );
}
