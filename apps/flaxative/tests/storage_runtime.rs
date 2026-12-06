//! Local storage in the per-account layout, live (multi-instance plan, Task 15; spec §10.1,
//! §10.2, §10.4): the runtime upgrades a one-account install, writes the machine's half and
//! the account list to `settings.toml`, each account's half and cache to its own files, and
//! files each token under `<[scheme://]host[:port]>#<user id>` once the user is known.
//!
//! The runtime keeps local storage as an installed client does (`Runtime::with_token_store`)
//! with a `MemoryTokenStore`, on the devserver's worlds; nothing here names the live
//! instance. The devserver logs in as the demo user when nothing is stored.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use flaxative::{AppSnapshot, ClientSnapshot, Config, Handle, Runtime};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::{Cache, MemoryTokenStore, Paths, TokenCall, TokenStore};
use fluxer_devserver::{DEMO_PASSWORD, DevServer, WorldHost};
use fluxer_proto::{ReadyPayload, Snowflake, Timestamp};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use url::Url;

/// `#general` of "Forked": the first text channel of the fixture's first guild.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// "Forked", the fixture's first guild.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The user of `fixtures/gateway/ready.json` (`charlie`): the devserver's demo login signs
/// in as it, and the upgrade fixture's cache has it.
const READY_USER: Snowflake = Snowflake(1_554_240_000_000_000_001);
const DRAFT: &str = "half a thought";
const STEP: Duration = Duration::from_secs(30);

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixtures() -> PathBuf {
    repo().join("fixtures")
}

fn json(path: &str) -> Value {
    let text = std::fs::read_to_string(fixtures().join(path)).expect("a fixture");
    serde_json::from_str(&text).expect("JSON")
}

/// The token and user id of a login answer fixture.
fn login_answer(path: &str) -> (String, Snowflake) {
    let answer = json(path);
    let token = answer["token"].as_str().expect("a token").to_owned();
    let id = answer["user_id"]
        .as_str()
        .expect("a user id")
        .parse()
        .expect("a snowflake");
    (token, Snowflake(id))
}

/// The repository's fixtures with one more scenario, `login_refused`: `basic` whose own
/// login is not `demo`, so the devserver's demo login is refused and the client stays on the
/// login screen.
fn refusing_fixtures() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let repo = fixtures();
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("storage_runtime_fixtures");
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("remove the previous copy");
        }
        std::fs::create_dir_all(dir.join("scenarios")).expect("make the copy");
        for entry in std::fs::read_dir(&repo).expect("the fixtures") {
            let entry = entry.expect("an entry");
            if entry.file_name() != "scenarios" {
                link(&entry.path(), &dir.join(entry.file_name()));
            }
        }
        for entry in std::fs::read_dir(repo.join("scenarios")).expect("the scenarios") {
            let entry = entry.expect("an entry");
            link(
                &entry.path(),
                &dir.join("scenarios").join(entry.file_name()),
            );
        }
        std::fs::write(
            dir.join("scenarios/login_refused.toml"),
            "extends = \"basic\"\n\n[instance]\nlogin = \"nobody-logs-in-as-this\"\n",
        )
        .expect("the scenario");
        dir
    })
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

/// A free loopback port, for a devserver whose port the stored instance URL must name.
fn free_port() -> u16 {
    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .expect("a port")
        .local_addr()
        .expect("its address")
        .port()
}

/// Waits until a stopped devserver has let go of `port`.
async fn port_free(port: u16) {
    for _ in 0..100 {
        if std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("port {port} is still taken");
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
}

impl Rig {
    /// The client on the devserver playing `scenario` on `port` (`0`: an ephemeral one),
    /// keeping local storage under `home` and its tokens in `tokens`.
    fn start(home: &Path, tokens: &Arc<MemoryTokenStore>, scenario: &str, port: u16) -> Self {
        let config = Config {
            devserver: Some(scenario.to_owned()),
            ..Config::default()
        };
        let (events, applied, handle) = Runtime::new(config, Paths::under(home))
            .with_devserver_fixtures(refusing_fixtures().to_path_buf())
            .with_devserver_port(port)
            .with_token_store(Arc::clone(tokens) as Arc<dyn TokenStore>)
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

    async fn wait_for_client(
        &self,
        what: &str,
        condition: impl Fn(&ClientSnapshot) -> bool,
    ) -> Arc<ClientSnapshot> {
        let mut snapshots: watch::Receiver<Arc<ClientSnapshot>> = self.handle.client_snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|client| condition(client)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        Arc::clone(&snapshot)
    }

    /// The `READY` the startup load restored from the cache, if any.
    async fn restored_ready(&mut self) -> Option<Box<ReadyPayload>> {
        tokio::time::timeout(STEP, async {
            while let Some(event) = self.applied.recv().await {
                if let CoreEvent::Persisted(flaxative_core::PersistResult::Loaded {
                    cached_ready,
                    ..
                }) = event
                {
                    return Some(cached_ready);
                }
            }
            None
        })
        .await
        .expect("timed out waiting for the startup load")
        .expect("the runtime stopped before the startup load")
    }
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
}

/// The live `READY` is in: logged in, not the cached store, the fixture's guild there.
fn live_ready(app: &App) -> bool {
    logged_in(app) && !app.stale && app.guilds.by_id.contains_key(&FORKED)
}

fn settings_text(home: &Path) -> String {
    std::fs::read_to_string(Paths::under(home).config_dir.join("settings.toml"))
        .expect("settings.toml written")
}

/// The files under the config, cache and data directories, relative to `home`, sorted.
fn files(home: &Path) -> Vec<String> {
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
    out
}

/// `http://host:port` of a devserver's instance URL, as the keyring names it (a plain http
/// instance: the scheme is in the name, #1365).
fn host_port(instance: &Url) -> String {
    format!(
        "http://{}:{}",
        instance.host_str().expect("a host"),
        instance.port().expect("a port")
    )
}

/// The token stored under `user`, without recording a call the test then has to skip.
fn stored(tokens: &MemoryTokenStore, user: &str) -> Option<String> {
    let calls = tokens.calls().len();
    let token = tokens
        .load(user)
        .expect("the memory store")
        .map(|token| token.expose_secret().to_owned());
    assert_eq!(tokens.calls().len(), calls + 1);
    token
}

/// Waits until the persist worker has done a sign-out's `ClearToken`: the keyring was asked
/// to clear the account's own entry `own`, then its pending one `pending` (a login's re-key
/// clears the pending entry too, earlier, so that one alone says nothing).
async fn sign_out_cleared(tokens: &MemoryTokenStore, own: &str, pending: &str) {
    for _ in 0..300 {
        let calls = tokens.calls();
        if let Some(at) = calls
            .iter()
            .rposition(|call| matches!(call, TokenCall::Clear(cleared) if cleared == own))
            && calls[at..]
                .iter()
                .any(|call| matches!(call, TokenCall::Clear(cleared) if cleared == pending))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the sign-out never cleared {own:?} and {pending:?}");
}

/// Waits until `settings.toml` holds `needle` (or, with `present` false, no longer holds it).
async fn settings_say(home: &Path, needle: &str, present: bool) {
    for _ in 0..300 {
        let text = std::fs::read_to_string(Paths::under(home).config_dir.join("settings.toml"))
            .unwrap_or_default();
        if text.contains(needle) == present {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "settings.toml never {} {needle:?}",
        if present { "had" } else { "lost" }
    );
}

/// Logs in (the devserver's demo login), waits for the live `READY`, writes a draft in
/// `#general`, and quits. Returns the instance it ran on.
async fn first_session(home: &Path, tokens: &Arc<MemoryTokenStore>) -> Url {
    let rig = Rig::start(home, tokens, "basic", 0);
    let app = rig.wait_for("login and the live READY", live_ready).await;
    let instance = app.session.instance.clone();
    rig.act(UserAction::OpenGuild(FORKED)).await;
    rig.act(UserAction::SelectChannel(GENERAL)).await;
    rig.act(UserAction::ComposerEdited {
        channel_id: GENERAL,
        text: DRAFT.to_owned(),
        cursor: DRAFT.len(),
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    rig.wait_for("the draft in the settings", |app| {
        app.local.as_ref().is_some_and(|local| {
            local.drafts.get(&GENERAL).map(String::as_str) == Some(DRAFT)
                && local
                    .navigation
                    .last_location
                    .as_ref()
                    .is_some_and(|place| place.channel_id == Some(GENERAL))
        })
    })
    .await;
    rig.handle.shutdown().await;
    instance
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fresh_start_shows_login_and_writes_no_account() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, "login_refused", 0);
    rig.wait_for("the refused login", |app| {
        matches!(app.session.auth, Auth::LoggedOut { error: Some(_) })
    })
    .await;
    let client = rig
        .wait_for_client("the login screen", |client| client.adding.is_some())
        .await;
    assert!(client.accounts.is_empty());
    rig.handle.shutdown().await;

    let text = settings_text(home.path());
    assert!(text.contains("next_account_key = 1"), "{text}");
    assert!(!text.contains("[[accounts]]"), "{text}");
    assert!(!text.contains("front"), "{text}");
    assert_eq!(files(home.path()), vec!["config/settings.toml".to_owned()]);
    assert!(
        tokens
            .calls()
            .iter()
            .all(|call| !matches!(call, TokenCall::Save(_))),
        "{:?}",
        tokens.calls()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn login_creates_account_1_with_its_files() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, "basic", 0);
    let app = rig.wait_for("login and the live READY", live_ready).await;
    let instance = app.session.instance.clone();
    settings_say(home.path(), "[[accounts]]", true).await;
    rig.handle.shutdown().await;

    let (token, _) = login_answer("rest/login_ok.json");
    // The devserver signs its persona in as its `READY`'s user.
    let user_id = READY_USER;
    let text = settings_text(home.path());
    assert!(text.contains("next_account_key = 2"), "{text}");
    assert!(text.contains("front = 1"), "{text}");
    assert!(
        text.contains(&format!("instance_url = \"{instance}\"")),
        "{text}"
    );
    assert!(
        text.contains(&format!("user_id = \"{}\"", user_id.0)),
        "{text}"
    );
    // The account's tables are in its own file.
    assert!(!text.contains("[chat.drafts]"), "{text}");
    assert_eq!(
        files(home.path()),
        vec![
            "cache/accounts/1/cache.sqlite3".to_owned(),
            "config/accounts/1/account.toml".to_owned(),
            "config/settings.toml".to_owned(),
        ]
    );
    let cache = Cache::open_account(
        &Paths::under(home.path()),
        flaxative_core::AccountKey::FIRST,
    );
    assert!(cache.get_ready().expect("the cache reads").is_some());
    // Filed under the account's pending entry until the user was known (never the host's,
    // review of #1278 F2), then moved under the user.
    let host = host_port(&instance);
    let pending = format!("{host}#pending-1");
    let entry = format!("{host}#{}", user_id.0);
    assert_eq!(
        tokens.calls(),
        vec![
            TokenCall::Save(pending.clone()),
            TokenCall::Load(pending.clone()),
            TokenCall::Save(entry.clone()),
            TokenCall::Load(entry.clone()),
            TokenCall::Clear(pending.clone()),
        ]
    );
    assert_eq!(stored(&tokens, &entry).as_deref(), Some(token.as_str()));
    assert_eq!(stored(&tokens, &pending), None);
    assert_eq!(stored(&tokens, &host), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_signs_in_again_with_drafts_and_last_channel() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let instance = first_session(home.path(), &tokens).await;

    let port = instance.port().expect("a port");
    port_free(port).await;
    let calls = tokens.calls().len();
    let mut rig = Rig::start(home.path(), &tokens, "basic", port);
    assert!(
        rig.restored_ready().await.is_some(),
        "the restart starts from the cached READY"
    );
    let app = rig
        .wait_for("the restored session's live READY", live_ready)
        .await;
    rig.handle.shutdown().await;

    let user_id = READY_USER;
    // The stored token, read from the account's entry; no new login.
    assert_eq!(
        tokens.calls()[calls..],
        [TokenCall::Load(format!(
            "{}#{}",
            host_port(&instance),
            user_id.0
        ))]
    );
    let local = app.local.as_ref().expect("loaded");
    assert_eq!(local.drafts.get(&GENERAL).map(String::as_str), Some(DRAFT));
    assert_eq!(
        local
            .navigation
            .last_location
            .as_ref()
            .and_then(|place| place.channel_id),
        Some(GENERAL)
    );
}

/// `fixtures/upgrade/one_account` installed under `home` for an instance on `port`: its
/// `settings.toml` (without the rejoin intent, so the start does not join a call), and a
/// cache with `fixtures/gateway/ready.json` when `with_cache`.
fn install_one_account(home: &Path, port: u16, with_cache: bool) -> Url {
    let paths = Paths::under(home);
    std::fs::create_dir_all(&paths.config_dir).expect("config dir");
    let text = std::fs::read_to_string(fixtures().join("upgrade/one_account/settings.toml"))
        .expect("the fixture");
    let rejoin = text.find("[rejoin_voice]").expect("the rejoin table");
    let after = text[rejoin..]
        .find("\n[")
        .map_or(text.len(), |at| rejoin + at + 1);
    let text = format!("{}{}", &text[..rejoin], &text[after..])
        .replace("127.0.0.1:4567", &format!("127.0.0.1:{port}"));
    std::fs::write(paths.config_dir.join("settings.toml"), text).expect("the settings");
    if with_cache {
        let frame = json("gateway/ready.json");
        let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("READY");
        Cache::open(&paths).put_ready(&ready).expect("the cache");
    }
    Url::parse(&format!("http://127.0.0.1:{port}/")).expect("url")
}

/// The fixture's drafts and last channel are on the signed-in store.
fn has_the_fixtures_account_data(app: &App) -> bool {
    app.local.as_ref().is_some_and(|local| {
        local.drafts.get(&GENERAL).map(String::as_str) == Some(DRAFT)
            && local.drafts.len() == 2
            && local
                .navigation
                .last_location
                .as_ref()
                .is_some_and(|place| place.channel_id == Some(GENERAL))
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recorded_one_account_install_upgrades_signed_in() {
    let home = tempfile::tempdir().expect("temp dir");
    let port = free_port();
    let instance = install_one_account(home.path(), port, true);
    let (token, _) = login_answer("rest/login_ok.json");
    let tokens = Arc::new(MemoryTokenStore::new());
    let host = host_port(&instance);
    tokens.insert(&host, SecretString::from(token.clone()));

    let rig = Rig::start(home.path(), &tokens, "basic", port);
    let app = rig
        .wait_for("the restored session's live READY", live_ready)
        .await;
    assert!(has_the_fixtures_account_data(&app));
    rig.handle.shutdown().await;

    // The cached READY named the user: the token moved before the session was restored
    // (from the host's entry, which only the upgrade's account reads; no pending login of its
    // key is recorded, so its pending entry is not read).
    let entry = format!("{host}#{}", READY_USER.0);
    assert_eq!(
        tokens.calls()[..4],
        [
            TokenCall::Load(entry.clone()),
            TokenCall::Load(host.clone()),
            TokenCall::Save(entry.clone()),
            TokenCall::Load(entry.clone()),
        ]
    );
    assert!(tokens.calls().contains(&TokenCall::Clear(host.clone())));
    assert_eq!(stored(&tokens, &entry).as_deref(), Some(token.as_str()));
    assert_eq!(stored(&tokens, &host), None);
    let files = files(home.path());
    for file in [
        "cache/accounts/1/cache.sqlite3",
        "config/accounts/1/account.toml",
        "config/settings.toml",
        "config/settings.toml.pre-accounts",
    ] {
        assert!(files.contains(&file.to_owned()), "{file}: {files:?}");
    }
    assert!(
        !files.contains(&"cache/cache.sqlite3".to_owned()),
        "{files:?}"
    );
}

/// The voice settings `VoiceSettings::stored` writes only when the user chose them, as a
/// released profile's `[voice.settings]` holds them.
const OPTIONAL_VOICE_SETTINGS: &str = "noise_suppression = \"deep_filter\"\n\
     stereo_microphone = false\n\
     stream_output_device = \"pipewire:test-device\"\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn upgrade_and_restart_keep_the_optional_voice_settings() {
    let home = tempfile::tempdir().expect("temp dir");
    let port = free_port();
    let instance = install_one_account(home.path(), port, true);
    let file = Paths::under(home.path()).config_dir.join("settings.toml");
    let text = std::fs::read_to_string(&file).expect("the settings");
    let text = text.replacen(
        "[voice.settings]\n",
        &format!("[voice.settings]\n{OPTIONAL_VOICE_SETTINGS}"),
        1,
    );
    std::fs::write(&file, text).expect("the settings");
    let (token, _) = login_answer("rest/login_ok.json");
    let tokens = Arc::new(MemoryTokenStore::new());
    tokens.insert(&host_port(&instance), SecretString::from(token));

    let kept = |app: &App| {
        let voice = &app.machine.voice.settings;
        voice.noise_suppression == Some(flaxative_core::voice::NoiseSuppressionBackend::DeepFilter)
            && voice.stereo_microphone == Some(false)
            && voice.stream_output_device.as_ref().map(|d| d.0.as_str())
                == Some("pipewire:test-device")
    };
    for run in 0_u8..2 {
        port_free(port).await;
        let rig = Rig::start(home.path(), &tokens, "basic", port);
        let app = rig
            .wait_for("the restored session's live READY", live_ready)
            .await;
        assert!(kept(&app), "run {run}: {:?}", app.machine.voice.settings);
        // A voice setting changed: the machine's half is written.
        rig.act(UserAction::SetVoiceSetting(
            flaxative_core::voice::VoiceSettingChange::OutputVolume(70 + run),
        ))
        .await;
        settings_say(home.path(), &format!("output_volume = {}", 70 + run), true).await;
        rig.handle.shutdown().await;
        let text = settings_text(home.path());
        for line in OPTIONAL_VOICE_SETTINGS.lines() {
            assert!(text.contains(line), "run {run}: {line} in {text}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn upgrade_without_cached_ready_rekeys_after_first_ready() {
    let home = tempfile::tempdir().expect("temp dir");
    let port = free_port();
    let instance = install_one_account(home.path(), port, false);
    let (token, _) = login_answer("rest/login_ok.json");
    let tokens = Arc::new(MemoryTokenStore::new());
    let host = host_port(&instance);
    tokens.insert(&host, SecretString::from(token.clone()));

    let rig = Rig::start(home.path(), &tokens, "basic", port);
    let app = rig
        .wait_for("the restored session's live READY", live_ready)
        .await;
    assert!(has_the_fixtures_account_data(&app));
    let user_id = app.session.user().expect("signed in").id;
    let entry = format!("{host}#{}", user_id.0);
    settings_say(home.path(), &format!("user_id = \"{}\"", user_id.0), true).await;
    rig.handle.shutdown().await;

    // No user was known at the start: the token was read from the host's entry (the
    // upgrade's account's), and moved once the session named the user.
    assert_eq!(tokens.calls()[0], TokenCall::Load(host.clone()));
    assert!(tokens.calls().contains(&TokenCall::Clear(host.clone())));
    assert_eq!(stored(&tokens, &entry).as_deref(), Some(token.as_str()));
    assert_eq!(stored(&tokens, &host), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn logout_clears_the_entry_and_the_cache_and_keeps_the_account() {
    // Charles, 2026-11-25 (spec §10.2 changed): "Log out" clears the token and the cache, as
    // the released build; the record and the account's own file stay (only "Remove this
    // account" deletes them).
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    // A first session records the account; the second one (the restored session, its list
    // naming the account from the start) caches what it receives.
    let instance = first_session(home.path(), &tokens).await;
    let port = instance.port().expect("a port");
    port_free(port).await;
    let rig = Rig::start(home.path(), &tokens, "basic", port);
    rig.wait_for("the restored session's live READY", live_ready)
        .await;
    // The cache holds the READY and a page of #general first, so its emptying is seen
    // (review of #1455, note 10).
    rig.act(UserAction::OpenGuild(FORKED)).await;
    rig.act(UserAction::SelectChannel(GENERAL)).await;
    let cache = Cache::open_account(
        &Paths::under(home.path()),
        flaxative_core::AccountKey::FIRST,
    );
    let mut filled = false;
    for _ in 0..300 {
        if cache.get_ready().expect("the cache reads").is_some()
            && !cache
                .get_messages(GENERAL, 50)
                .expect("the cache reads")
                .is_empty()
        {
            filled = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        filled,
        "the READY and #general's page are cached before the log-out"
    );
    rig.act(UserAction::Logout).await;
    rig.wait_for("logged out", |app| !logged_in(app)).await;
    rig.handle.shutdown().await;

    let user_id = READY_USER;
    let entry = format!("{}#{}", host_port(&instance), user_id.0);
    // Every entry that may hold the token: its own, then its pending one.
    let calls = tokens.calls();
    assert_eq!(
        calls[calls.len() - 2..],
        [
            TokenCall::Clear(entry.clone()),
            TokenCall::Clear(format!("{}#pending-1", host_port(&instance))),
        ]
    );
    assert_eq!(stored(&tokens, &entry), None);
    let files = files(home.path());
    assert!(
        files.contains(&"config/accounts/1/account.toml".to_owned()),
        "{files:?}"
    );
    assert!(
        cache.get_ready().expect("the cache reads").is_none()
            && cache
                .get_messages(GENERAL, 50)
                .expect("the cache reads")
                .is_empty(),
        "the cache is emptied"
    );
    let text = settings_text(home.path());
    assert!(text.contains("[[accounts]]"), "{text}");
    assert!(text.contains("next_account_key = 2"), "{text}");
    assert!(
        text.contains(&format!("user_id = \"{}\"", user_id.0)),
        "the record keeps its user: {text}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sign_out_and_in_on_another_world_never_sends_its_token_to_the_first() {
    // Review of plan Task 14: signed out of the first world, signed in on the second as
    // another user, restarted: the second world's token goes nowhere but to it.
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let second = DevServer::spawn_on(&fixtures(), "multi_second", WorldHost::Localhost);
    let (second_token, other_id) = login_answer("worlds/second/login_ok.json");

    let rig = Rig::start(home.path(), &tokens, "basic", 0);
    let app = rig.wait_for("login and the live READY", live_ready).await;
    let first = app.session.instance.clone();
    settings_say(home.path(), "[[accounts]]", true).await;
    rig.act(UserAction::Logout).await;
    rig.wait_for("logged out", |app| !logged_in(app)).await;
    // The account signed out of stays listed (Charles, 2026-11-25); the login on its screen
    // as another user, on another world, is a second account (spec §6.4).
    sign_out_cleared(
        &tokens,
        &format!("{}#{}", host_port(&first), READY_USER.0),
        &format!("{}#pending-1", host_port(&first)),
    )
    .await;
    let signed_out = tokens.calls().len();
    rig.act(UserAction::SetInstance(second.instance_url.clone()))
        .await;
    rig.act(UserAction::SubmitLogin {
        login: "other".to_owned(),
        password: SecretString::from(DEMO_PASSWORD),
    })
    .await;
    rig.wait_for("signed in on the second world", |app| {
        logged_in(app) && app.session.instance == second.instance_url
    })
    .await;
    settings_say(home.path(), &format!("user_id = \"{}\"", other_id.0), true).await;
    // Its cache too (written with its `READY`, after the list names it).
    for _ in 0..300 {
        if files(home.path()).contains(&"cache/accounts/2/cache.sqlite3".to_owned()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    rig.handle.shutdown().await;

    // The record is the second world's user, and so is the token's entry.
    let text = settings_text(home.path());
    assert!(
        text.contains(&format!("instance_url = \"{}\"", second.instance_url)),
        "{text}"
    );
    let entry = format!("{}#{}", host_port(&second.instance_url), other_id.0);
    assert_eq!(
        stored(&tokens, &entry).as_deref(),
        Some(second_token.as_str())
    );
    // Since the sign-out, every entry asked for is the second world's.
    let second_host = host_port(&second.instance_url);
    assert!(
        tokens.calls()[signed_out..].iter().all(|call| match call {
            TokenCall::Load(user) | TokenCall::Save(user) | TokenCall::Clear(user) =>
                user.starts_with(&second_host),
        }),
        "{:?}",
        &tokens.calls()[signed_out..]
    );

    // The restart on the first world (the devserver's instance, as `--instance`): the second
    // world's account stays listed and connects to its own world with its own token; the
    // first world's account signed out of comes to the front (#1360) and the devserver's demo
    // login signs it in again as its own user. Nothing of the second world's account is
    // deleted, moved or re-keyed.
    let files_before: Vec<String> = files(home.path())
        .into_iter()
        .filter(|file| file.contains("/accounts/2/"))
        .collect();
    assert_eq!(files_before.len(), 2, "{files_before:?}");
    let port = first.port().expect("a port");
    port_free(port).await;
    let calls = tokens.calls().len();
    let rig = Rig::start(home.path(), &tokens, "basic", port);
    rig.wait_for("the demo login on the first world", live_ready)
        .await;
    let client = rig
        .wait_for_client("both accounts signed in", |client| {
            client.adding.is_none()
                && client.accounts.len() == 2
                && client.accounts.iter().all(|(_, app)| logged_in(app))
        })
        .await;
    let instances: Vec<Url> = client
        .accounts
        .iter()
        .map(|(_, app)| app.session.instance.clone())
        .collect();
    assert_eq!(instances, vec![first.clone(), second.instance_url.clone()]);
    settings_say(
        home.path(),
        &format!("user_id = \"{}\"", READY_USER.0),
        true,
    )
    .await;
    rig.handle.shutdown().await;
    // The second world's account: its entry, record and files are all still there.
    assert_eq!(
        stored(&tokens, &entry).as_deref(),
        Some(second_token.as_str())
    );
    assert!(
        tokens.calls()[calls..].iter().all(
            |call| !matches!(call, TokenCall::Clear(user) | TokenCall::Save(user) if *user == entry)
        ),
        "{:?}",
        &tokens.calls()[calls..]
    );
    let now = files(home.path());
    for file in &files_before {
        assert!(now.contains(file), "{file} is gone: {now:?}");
    }
    let text = settings_text(home.path());
    assert!(
        text.contains(&format!("user_id = \"{}\"", other_id.0)),
        "{text}"
    );
    assert!(
        text.contains(&format!("instance_url = \"{}\"", second.instance_url)),
        "{text}"
    );
    // The first world's account has an entry of its own, on its own world.
    assert!(stored(&tokens, &format!("{}#{}", host_port(&first), READY_USER.0)).is_some());
    // Every request the second world had carried its own token or none.
    assert!(
        second.request_log().entries().iter().all(|seen| matches!(
            seen.auth,
            fluxer_devserver::AuthSeen::Own(_) | fluxer_devserver::AuthSeen::None
        )),
        "{:?}",
        second.request_log().entries()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sign_out_on_the_second_world_restarts_on_its_login_screen() {
    // Review of plan Task 15 (S1): an account on another instance signs out; the next start
    // (no command-line instance) shows the login screen of that instance, not the default
    // one, so its password is never typed into another instance's form. Since "Log out" keeps
    // the account (Charles, 2026-11-25) that is its own login screen: the first world's
    // account, signed out first, stays listed too, and the login of another user on the
    // second world is a second account.
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let second = DevServer::spawn_on(&fixtures(), "multi_second", WorldHost::Localhost);

    let rig = Rig::start(home.path(), &tokens, "basic", 0);
    let app = rig.wait_for("login and the live READY", live_ready).await;
    let first = app.session.instance.clone();
    settings_say(home.path(), "[[accounts]]", true).await;
    rig.act(UserAction::Logout).await;
    rig.wait_for("logged out", |app| !logged_in(app)).await;
    rig.act(UserAction::SetInstance(second.instance_url.clone()))
        .await;
    rig.act(UserAction::SubmitLogin {
        login: "other".to_owned(),
        password: SecretString::from(DEMO_PASSWORD),
    })
    .await;
    rig.wait_for("signed in on the second world", |app| {
        logged_in(app) && app.session.instance == second.instance_url
    })
    .await;
    settings_say(home.path(), "[[accounts]]", true).await;
    rig.act(UserAction::Logout).await;
    rig.wait_for("logged out of the second world", |app| !logged_in(app))
        .await;
    let (_, other_id) = login_answer("worlds/second/login_ok.json");
    sign_out_cleared(
        &tokens,
        &format!("{}#{}", host_port(&second.instance_url), other_id.0),
        &format!("{}#pending-2", host_port(&second.instance_url)),
    )
    .await;
    let line = format!("instance_url = \"{}\"", second.instance_url);
    settings_say(home.path(), &line, true).await;
    rig.handle.shutdown().await;

    // The restart: no command-line instance; the one it would fall back to is the first
    // world, a local one, so nothing can reach a real instance.
    let config = Config {
        update_feed_base: Some(second.update_feed().feed_base()),
        audio_null: true,
        ..Config::default()
    };
    let (_events, _applied, handle) = Runtime::new(config, Paths::under(home.path()))
        .with_default_instance(first.clone())
        .with_token_store(Arc::clone(&tokens) as Arc<dyn TokenStore>)
        .with_clock(Clock::Fixed(
            Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
        ))
        .start();
    let mut snapshots: watch::Receiver<Arc<ClientSnapshot>> = handle.client_snapshots();
    let client = tokio::time::timeout(
        STEP,
        snapshots.wait_for(|client| {
            client.accounts.len() == 2
                && client.adding.is_none()
                && client.shown().1.local.is_some()
        }),
    )
    .await
    .expect("timed out waiting for the login screen")
    .map(|client| Arc::clone(&client))
    .expect("the runtime stopped");
    let (key, app) = client.shown();
    assert_eq!(key.get(), 2, "the second world's account is in front");
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));
    assert_eq!(app.session.instance, second.instance_url);
    assert_eq!(
        app.local.as_ref().map(|local| &local.instance_url),
        Some(&second.instance_url)
    );
    handle.shutdown().await;
}

/// A log writer into a buffer shared by the tests of this binary.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Captured;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn logs_name_accounts_by_key_only() {
    // The client's own logs, from every thread (the runtime's, the persist worker's); the
    // devserver's are left out. Every test of this binary logs into it from here on.
    let log = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .with_ansi(false)
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "info,fluxer_devserver=off,tower_http=off",
        ))
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("the only subscriber");

    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    first_session(home.path(), &tokens).await;
    let rig = Rig::start(home.path(), &tokens, "basic", 0);
    rig.wait_for("login and the live READY", live_ready).await;
    rig.act(UserAction::Logout).await;
    rig.wait_for("logged out", |app| !logged_in(app)).await;
    rig.handle.shutdown().await;

    let text = String::from_utf8(log.0.lock().unwrap_or_else(PoisonError::into_inner).clone())
        .expect("UTF-8");
    assert!(text.contains("account=a1"), "{text}");
    let (token, login_id) = login_answer("rest/login_ok.json");
    let login = json("rest/login_ok.json");
    let username = login["user"]["username"].as_str().expect("a username");
    let ready = json("gateway/ready.json");
    let ready_name = ready["d"]["user"]["username"].as_str().expect("a username");
    for secret in [
        token.as_str(),
        &login_id.0.to_string(),
        &READY_USER.0.to_string(),
        username,
        ready_name,
    ] {
        assert!(!text.contains(secret), "the log names {secret:?}:\n{text}");
    }
}
