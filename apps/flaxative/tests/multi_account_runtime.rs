//! Several accounts at once, live (multi-instance plan, Task 18; spec §5.3, §10.2, §10.3,
//! §11): one link per account, the one being added included; at start every account connects
//! at once, none waiting for another; removing an account stops its link and deletes its files
//! only; each link's requests go to its own instance with its own token.
//!
//! The worlds are the devserver's `multi` (`DevWorlds`: `127.0.0.1` and `localhost`, other
//! ports), started by the test so that they outlive a restart of the client. The client keeps
//! local storage as an installed client does, with a `MemoryTokenStore`, and starts on the
//! first world: nothing here names the live instance.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use flaxative::{ClientSnapshot, Config, Handle, Runtime};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{AccountKey, App, Auth, ClientAction, ClientEvent, CoreEvent, UserAction};
use flaxative_platform::{MemoryTokenStore, Paths, TokenStore};
use fluxer_devserver::{
    AuthSeen, DEMO_LOGIN, DEMO_PASSWORD, DevServer, DevWorlds, OTHER_LOGIN, SECOND_LOGIN, WorldHost,
};
use fluxer_proto::{Snowflake, Timestamp};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use url::Url;

/// "Forked" on the first world, "Elsewhere" on the second: one id, two guilds.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// `#general` of "Forked", `#lobby` of "Elsewhere".
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The users `demo`, `demo2` and `other` sign in as.
const DEMO_ID: Snowflake = Snowflake(1_554_240_000_000_000_001);
const DEMO2_ID: Snowflake = Snowflake(1_554_240_000_000_000_004);
const OTHER_ID: Snowflake = Snowflake(1_554_290_000_000_000_001);
const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn json(path: &str) -> Value {
    let text = std::fs::read_to_string(fixtures().join(path)).expect("a fixture");
    serde_json::from_str(&text).expect("JSON")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

/// The client, keeping local storage under `home` and its tokens in `tokens`, starting on
/// `first` (where an account is added when none is stored). Its updater asks `first` too.
struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
}

impl Rig {
    fn start(home: &Path, tokens: &Arc<MemoryTokenStore>, first: &DevServer) -> Self {
        Self::start_on(home, tokens, first, None)
    }

    /// [`Rig::start`] with `instance` on the command line (`--instance`).
    fn start_on(
        home: &Path,
        tokens: &Arc<MemoryTokenStore>,
        first: &DevServer,
        instance: Option<&Url>,
    ) -> Self {
        let config = Config {
            instance: instance.cloned(),
            update_feed_base: Some(first.update_feed().feed_base()),
            audio_null: true,
            ..Config::default()
        };
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home))
            .with_default_instance(first.instance_url.clone())
            .with_token_store(Arc::clone(tokens) as Arc<dyn TokenStore>)
            .with_clock(Clock::Fixed(
                Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
            ))
            .start();
        Self {
            _events: events,
            handle,
        }
    }

    async fn send(&self, event: ClientEvent) {
        self.handle
            .client_events()
            .send(event)
            .await
            .expect("the runtime is running");
    }

    /// Waits until account `key`'s sign-in has had its answers: besides the gateway, a
    /// sign-in sends the soundboard probe at `READY`, and a sign-out before its answer could
    /// let it reach the server after the logout, with the ended session's token.
    async fn sign_in_answered(&self, key: AccountKey) {
        self.wait_for(&format!("{key}'s soundboard probe answered"), |client| {
            app_of(client, key).is_some_and(|app| {
                app.session.soundboard != flaxative_core::SoundboardSupport::Unknown
            })
        })
        .await;
    }

    async fn wait_for(
        &self,
        what: &str,
        condition: impl Fn(&ClientSnapshot) -> bool,
    ) -> Arc<ClientSnapshot> {
        let mut snapshots: watch::Receiver<Arc<ClientSnapshot>> = self.handle.client_snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|client| condition(client)))
            .await
            .unwrap_or_else(|_| {
                let client = self.handle.client_snapshots().borrow().clone();
                panic!("timed out waiting for: {what}; {}", describe(&client))
            })
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        Arc::clone(&snapshot)
    }

    /// Signs in as `login` on `instance` as one more account; waits for its live `READY`.
    /// Returns its key.
    async fn add(&self, instance: &Url, login: &str) -> AccountKey {
        self.send(ClientEvent::Client(ClientAction::StartAdding {
            instance: Some(instance.clone()),
        }))
        .await;
        let client = self
            .wait_for("an account being added", |client| client.adding.is_some())
            .await;
        let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
        self.sign_in(adding, instance, login).await
    }

    /// Signs in as `login` on `instance` at the login screen of a client without accounts;
    /// waits for its live `READY`. Returns its key.
    async fn first(&self, instance: &Url, login: &str) -> AccountKey {
        let client = self
            .wait_for("the login screen", |client| {
                client.accounts.is_empty() && client.adding.is_some()
            })
            .await;
        let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
        self.sign_in(adding, instance, login).await
    }

    async fn sign_in(&self, adding: AccountKey, instance: &Url, login: &str) -> AccountKey {
        self.send(ClientEvent::Account(
            adding,
            CoreEvent::User(UserAction::SetInstance(instance.clone())),
        ))
        .await;
        self.send(ClientEvent::Account(
            adding,
            CoreEvent::User(UserAction::SubmitLogin {
                login: login.to_owned(),
                password: SecretString::from(DEMO_PASSWORD),
            }),
        ))
        .await;
        self.wait_for(&format!("{login} signed in as {adding}"), |client| {
            client.adding.is_none() && app_of(client, adding).is_some_and(live)
        })
        .await;
        adding
    }
}

/// Keys, the front and each account's state, for a failure's message (no names, no tokens).
fn describe(client: &ClientSnapshot) -> String {
    let state = |app: &App| {
        format!(
            "{} on {} stale={} guilds={} error={:?}",
            match &app.session.auth {
                Auth::LoggedIn { .. } => "logged in",
                Auth::LoggedOut { .. } => "logged out",
                _ => "signing in",
            },
            app.session.instance,
            app.stale,
            app.guilds.by_id.len(),
            matches!(app.session.auth, Auth::LoggedOut { error: Some(_) }),
        )
    };
    let accounts: Vec<String> = client
        .accounts
        .iter()
        .map(|(key, app)| format!("{key}: {}", state(app)))
        .collect();
    format!(
        "accounts {accounts:?}, front {:?}, adding {:?}",
        client.front,
        client
            .adding
            .as_ref()
            .map(|(key, app)| format!("{key}: {}", state(app)))
    )
}

fn app_of(client: &ClientSnapshot, key: AccountKey) -> Option<&App> {
    client
        .accounts
        .iter()
        .find(|(listed, _)| *listed == key)
        .map(|(_, app)| &**app)
}

/// The account's live `READY` is in: signed in, not the cached store, the fixture's guild
/// there.
fn live(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
        && !app.stale
        && app.guilds.by_id.contains_key(&FORKED)
}

fn user_of(client: &ClientSnapshot, key: AccountKey) -> Option<Snowflake> {
    app_of(client, key).and_then(|app| app.session.user().map(|user| user.id))
}

/// Waits until `settings.toml` names `count` accounts with their users.
async fn records_saved(home: &Path, count: usize) {
    let path = Paths::under(home).config_dir.join("settings.toml");
    for _ in 0..300 {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if text.matches("[[accounts]]").count() == count
            && text.matches("user_id = ").count() == count
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "settings.toml never listed {count} accounts:\n{}",
        std::fs::read_to_string(&path).unwrap_or_default()
    );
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

fn account_files(home: &Path, key: AccountKey) -> Vec<String> {
    let folder = format!("/accounts/{}/", key.get());
    files(home)
        .into_iter()
        .filter(|file| file.contains(&folder))
        .collect()
}

/// Waits until account `key`'s own files are on disk: its half (`account.toml`) and its
/// cache. The persist worker writes them after `settings.toml` names the account (the
/// account list first, then the half of an account it names for the first time; the cache
/// with its `READY`), so [`records_saved`] alone does not mean they are there.
async fn own_files_written(home: &Path, key: AccountKey) {
    let wanted = |files: &[String]| {
        ["account.toml", "cache.sqlite3"].iter().all(|name| {
            let own = format!("/accounts/{}/{name}", key.get());
            files.iter().any(|file| file.ends_with(&own))
        })
    };
    for _ in 0..300 {
        if wanted(&account_files(home, key)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "account {} has only {:?}",
        key.get(),
        account_files(home, key)
    );
}

/// `http://host:port#user`: the keyring entry of an account of the devserver (plain http,
/// so the scheme is in the name, #1365).
fn entry(instance: &Url, user: Snowflake) -> String {
    format!(
        "http://{}:{}#{}",
        instance.host_str().expect("a host"),
        instance.port().expect("a port"),
        user.0
    )
}

fn stored(tokens: &MemoryTokenStore, user: &str) -> Option<String> {
    tokens
        .load(user)
        .expect("the memory store")
        .map(|token| token.expose_secret().to_owned())
}

/// The token under `user` (an entry of [`entry`]), once it is there: a login is saved under
/// the account's pending entry, and the persist worker moves it under the user
/// (`RekeyToken`, queued after the `SaveAccounts` that names the user) some moments after
/// the snapshot a sign-in waits for. Every read of a login before the client's shutdown
/// (which drains the worker) waits here; panics after [`STEP`].
async fn saved_token(tokens: &MemoryTokenStore, user: &str) -> String {
    let deadline = tokio::time::Instant::now() + STEP;
    loop {
        if let Some(token) = stored(tokens, user) {
            return token;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "no token was stored under the user's entry within {STEP:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Every request `world` saw carried its own token or none.
fn only_own_tokens(world: &DevServer) {
    let entries = world.request_log().entries();
    assert!(
        entries
            .iter()
            .all(|seen| matches!(seen.auth, AuthSeen::Own(_) | AuthSeen::None)),
        "{} saw another token: {entries:?}",
        world.instance_url
    );
}

/// The users whose tokens reached `world`'s gateway.
fn gateway_users(world: &DevServer) -> Vec<Snowflake> {
    let mut users: Vec<Snowflake> = world
        .request_log()
        .entries()
        .into_iter()
        .filter(|seen| seen.path == "/gateway")
        .filter_map(|seen| match seen.auth {
            AuthSeen::Own(user) => Some(user),
            _ => None,
        })
        .collect();
    users.sort_unstable();
    users.dedup();
    users
}

/// Waits until `world`'s gateway has `count` live sessions.
async fn live_sessions(world: &DevServer, count: usize) {
    let gateway = world.gateway();
    for _ in 0..600 {
        if gateway.live_connections() == count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "{} has {} live gateway sessions, not {count}",
        world.instance_url,
        gateway.live_connections()
    );
}

fn worlds() -> DevWorlds {
    DevWorlds::spawn(&fixtures(), "multi")
}

/// Two accounts: `demo` on the first world (account 1), `other` on the second (account 2,
/// in front).
async fn two_worlds(rig: &Rig, worlds: &DevWorlds) -> (AccountKey, AccountKey) {
    let first = rig.first(&worlds.first.instance_url, DEMO_LOGIN).await;
    let second = rig.add(&worlds.second.instance_url, OTHER_LOGIN).await;
    (first, second)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_accounts_on_two_worlds_connect_in_parallel() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (first, second) = two_worlds(&rig, &worlds).await;
    records_saved(home.path(), 2).await;
    rig.handle.shutdown().await;

    // Two restarts, each holding one world's READY while the other answers: first the front
    // account's world (account 2, added last), so the account not in front must not wait for
    // the shown one; then the other way round.
    for (held, held_world, waiting, other_world) in [
        (second, &worlds.second, first, "the first world"),
        (first, &worlds.first, second, "the second world"),
    ] {
        held_world.gateway().hold_ready(true);
        let identified = held_world.gateway().identifies();
        let rig = Rig::start(home.path(), &tokens, &worlds.first);
        let client = rig
            .wait_for(&format!("{other_world}'s live READY"), |client| {
                app_of(client, waiting).is_some_and(live)
            })
            .await;
        assert_eq!(client.front, Some(second), "the stored front is restored");
        assert!(
            !app_of(&client, held).is_some_and(live),
            "the held world's READY came while it was held"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(held_world.gateway().identifies(), identified);
        let client = rig.handle.client_snapshots().borrow().clone();
        assert!(!app_of(&client, held).is_some_and(live));

        held_world.gateway().hold_ready(false);
        let released = Instant::now();
        rig.wait_for("the held world's live READY", |client| {
            app_of(client, first).is_some_and(live) && app_of(client, second).is_some_and(live)
        })
        .await;
        // Measured from the release. The bound is loose: on the Windows runner this takes
        // 2.0 s every time (run 487), which looks like the `localhost` world's first
        // connection trying `::1` before `127.0.0.1` (#1380); on Linux it is milliseconds.
        assert!(
            released.elapsed() < Duration::from_secs(5),
            "both READYs within 5 s of the release: {:?}",
            released.elapsed()
        );
        rig.handle.shutdown().await;
    }
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn second_login_on_the_same_world_gets_its_own_link() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let first = rig.first(&worlds.first.instance_url, DEMO_LOGIN).await;
    let second = rig.add(&worlds.first.instance_url, SECOND_LOGIN).await;
    assert_ne!(first, second);
    let client = rig
        .wait_for("both accounts live", |client| {
            app_of(client, first).is_some_and(live) && app_of(client, second).is_some_and(live)
        })
        .await;
    assert_eq!(user_of(&client, first), Some(DEMO_ID));
    assert_eq!(user_of(&client, second), Some(DEMO2_ID));
    // Two gateway sessions on the one world, each signed in with its own account's token.
    live_sessions(&worlds.first, 2).await;
    assert_eq!(gateway_users(&worlds.first), vec![DEMO_ID, DEMO2_ID]);
    records_saved(home.path(), 2).await;
    rig.handle.shutdown().await;
    assert!(worlds.second.request_log().entries().is_empty());
    only_own_tokens(&worlds.first);
    // Each token under its own entry.
    let instance = &worlds.first.instance_url;
    assert_ne!(
        stored(&tokens, &entry(instance, DEMO_ID)),
        stored(&tokens, &entry(instance, DEMO2_ID))
    );
    assert!(stored(&tokens, &entry(instance, DEMO2_ID)).is_some());
}

/// The review of plan Task 13: the executor routes an account's effects to that account's
/// link, with two real links, whichever account is in front.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_accounts_effects_run_on_its_own_link() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (first, second) = two_worlds(&rig, &worlds).await;
    let client = rig.handle.client_snapshots().borrow().clone();
    assert_eq!(
        client.front,
        Some(second),
        "the account added last is in front"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;

    // The channel id is the same on both worlds: only the account's key tells them apart.
    let channel_path = format!("/channels/{}/", GENERAL.0);
    let channel_requests = |world: &DevServer| -> Vec<AuthSeen> {
        world
            .request_log()
            .entries()
            .into_iter()
            .filter(|seen| seen.path.contains(&channel_path))
            .map(|seen| seen.auth)
            .collect()
    };
    for (key, world, other, user) in [
        (first, &worlds.first, &worlds.second, DEMO_ID),
        (second, &worlds.second, &worlds.first, OTHER_ID),
    ] {
        worlds.first.request_log().clear();
        worlds.second.request_log().clear();
        for action in [
            UserAction::OpenGuild(FORKED),
            UserAction::SelectChannel(GENERAL),
            UserAction::ComposerEdited {
                channel_id: GENERAL,
                text: "hello".to_owned(),
                cursor: 5,
            },
        ] {
            rig.send(ClientEvent::Account(key, CoreEvent::User(action)))
                .await;
        }
        let mut seen = Vec::new();
        for _ in 0..200 {
            seen = channel_requests(world);
            if !seen.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!seen.is_empty(), "{key}'s channel requests reach its world");
        assert!(
            seen.iter().all(|auth| *auth == AuthSeen::Own(user)),
            "{key}: {seen:?}"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            channel_requests(other).is_empty(),
            "{key}'s requests reached the other world"
        );
    }
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remove_stops_the_link_and_deletes_only_its_files() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (first, second) = two_worlds(&rig, &worlds).await;
    records_saved(home.path(), 2).await;
    live_sessions(&worlds.first, 1).await;
    live_sessions(&worlds.second, 1).await;
    // Written after the list `records_saved` saw (#1377).
    own_files_written(home.path(), first).await;
    own_files_written(home.path(), second).await;
    let first_files = account_files(home.path(), first);
    let first_entry = entry(&worlds.first.instance_url, DEMO_ID);
    let second_entry = entry(&worlds.second.instance_url, OTHER_ID);
    saved_token(&tokens, &first_entry).await;
    saved_token(&tokens, &second_entry).await;
    rig.sign_in_answered(second).await;

    rig.send(ClientEvent::Client(ClientAction::Remove(second)))
        .await;
    let client = rig
        .wait_for("account 2 removed", |client| {
            client.accounts.len() == 1 && client.adding.is_none()
        })
        .await;
    assert_eq!(client.front, Some(first));
    // Its gateway session ends; the other account's goes on.
    live_sessions(&worlds.second, 0).await;
    records_saved(home.path(), 1).await;
    for _ in 0..200 {
        if account_files(home.path(), second).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(account_files(home.path(), second), Vec::<String>::new());
    assert_eq!(account_files(home.path(), first), first_files);
    assert_eq!(stored(&tokens, &second_entry), None);
    assert!(stored(&tokens, &first_entry).is_some());
    assert_eq!(worlds.first.gateway().live_connections(), 1);
    // Nothing more goes to the second world.
    // The logout, sent first, may still be on its way: the log is cleared once it is in.
    let deadline = Instant::now() + STEP;
    while !worlds
        .second
        .request_log()
        .entries()
        .iter()
        .any(|seen| seen.path == "/api/v1/auth/logout" && seen.auth == AuthSeen::Own(OTHER_ID))
    {
        assert!(
            Instant::now() < deadline,
            "account 2's logout never reached its world"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    worlds.second.request_log().clear();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(worlds.second.request_log().entries(), Vec::new());
    let client = rig.handle.client_snapshots().borrow().clone();
    assert!(app_of(&client, first).is_some_and(live));
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// Spec §10.3: up to five accounts. `demo` and `demo2` on the first world, `other` on the
/// second and on two more worlds (other ports of `localhost`: other instances).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn five_accounts_connect() {
    let worlds = worlds();
    let third = DevServer::spawn_on(&fixtures(), "multi_second", WorldHost::Localhost);
    let fourth = DevServer::spawn_on(&fixtures(), "multi_second", WorldHost::Localhost);
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let mut keys = Vec::new();
    for (world, login) in [
        (&worlds.first, DEMO_LOGIN),
        (&worlds.first, SECOND_LOGIN),
        (&worlds.second, OTHER_LOGIN),
        (&third, OTHER_LOGIN),
        (&fourth, OTHER_LOGIN),
    ] {
        let key = if keys.is_empty() {
            rig.first(&world.instance_url, login).await
        } else {
            rig.add(&world.instance_url, login).await
        };
        keys.push(key);
    }
    let client = rig
        .wait_for("five accounts live", |client| {
            client.accounts.len() == 5 && client.accounts.iter().all(|(_, app)| live(app))
        })
        .await;
    assert_eq!(keys, (1..=5).map(key).collect::<Vec<_>>());
    let listed: Vec<AccountKey> = client.accounts.iter().map(|(key, _)| *key).collect();
    assert_eq!(listed, keys);
    live_sessions(&worlds.first, 2).await;
    for world in [&worlds.second, &third, &fourth] {
        live_sessions(world, 1).await;
        assert_eq!(gateway_users(world), vec![OTHER_ID]);
    }
    records_saved(home.path(), 5).await;
    rig.handle.shutdown().await;
    for world in [&worlds.first, &worlds.second] {
        only_own_tokens(world);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_reconnects_every_account_and_keeps_the_front() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (first, second) = two_worlds(&rig, &worlds).await;
    rig.send(ClientEvent::Client(ClientAction::BringToFront(first)))
        .await;
    rig.wait_for("account 1 in front", |client| client.front == Some(first))
        .await;
    records_saved(home.path(), 2).await;
    let settings = Paths::under(home.path()).config_dir.join("settings.toml");
    for _ in 0..300 {
        if std::fs::read_to_string(&settings)
            .unwrap_or_default()
            .contains("front = 1")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    rig.handle.shutdown().await;
    let identified = (
        worlds.first.gateway().identifies(),
        worlds.second.gateway().identifies(),
    );

    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let client = rig
        .wait_for("both accounts live again", |client| {
            app_of(client, first).is_some_and(live) && app_of(client, second).is_some_and(live)
        })
        .await;
    assert_eq!(client.front, Some(first));
    assert!(client.adding.is_none());
    assert_eq!(user_of(&client, first), Some(DEMO_ID));
    assert_eq!(user_of(&client, second), Some(OTHER_ID));
    // Each signed in again on its own world, with its stored token.
    assert_eq!(worlds.first.gateway().identifies(), identified.0 + 1);
    assert_eq!(worlds.second.gateway().identifies(), identified.1 + 1);
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn devserver_multi_serves_the_second_world() {
    // `--devserver multi`: the client's devserver runs both worlds; the demo login is on the
    // first, and an account can be added on the second.
    let home = tempfile::tempdir().expect("temp dir");
    let config = Config {
        devserver: Some("multi".to_owned()),
        ..Config::default()
    };
    let (_events, _applied, handle) = Runtime::new(config, Paths::under(home.path()))
        .with_devserver_fixtures(fixtures())
        .start();
    let rig = Rig { _events, handle };
    let client = rig
        .wait_for("the demo login", |client| {
            client.accounts.first().is_some_and(|(_, app)| live(app))
        })
        .await;
    let (first, app) = client.accounts.first().cloned().expect("an account");
    let first_world = app.session.instance.clone();
    let second_world = rig.handle.devserver_second_world().expect("a second world");
    assert_eq!(second_world.host_str(), Some("localhost"));
    assert_ne!(second_world.origin(), first_world.origin());
    let second = rig.add(&second_world, OTHER_LOGIN).await;
    let client = rig.handle.client_snapshots().borrow().clone();
    assert!(app_of(&client, first).is_some_and(live));
    assert_eq!(user_of(&client, second), Some(OTHER_ID));
    rig.handle.shutdown().await;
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
    // The client's own logs, from every thread; the devserver's are left out. Every test of
    // this binary logs into it from here on.
    let log = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .with_ansi(false)
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "info,fluxer_devserver=off,tower_http=off",
        ))
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("the only subscriber");

    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (_, second) = two_worlds(&rig, &worlds).await;
    records_saved(home.path(), 2).await;
    rig.send(ClientEvent::Client(ClientAction::Remove(second)))
        .await;
    rig.wait_for("account 2 removed", |client| client.accounts.len() == 1)
        .await;
    rig.handle.shutdown().await;

    let text = String::from_utf8(log.0.lock().unwrap_or_else(PoisonError::into_inner).clone())
        .expect("UTF-8");
    assert!(text.contains("account=a1"), "{text}");
    assert!(text.contains("account=a2"), "{text}");
    let mut secrets = Vec::new();
    for (login, ready) in [
        ("rest/login_ok.json", "gateway/ready.json"),
        ("worlds/second/login_ok.json", "worlds/second/ready.json"),
    ] {
        let login = json(login);
        let ready = json(ready);
        let ready = ready.get("d").unwrap_or(&ready);
        for value in [
            &login["token"],
            &login["user_id"],
            &login["user"]["id"],
            &login["user"]["username"],
            &ready["user"]["id"],
            &ready["user"]["username"],
        ] {
            if let Some(secret) = value.as_str() {
                secrets.push(secret.to_owned());
            }
        }
    }
    for secret in &secrets {
        assert!(!text.contains(secret.as_str()), "the log names {secret:?}");
    }
}

// ---- a run with `--instance` (#1360; spec §6.3, §6.4, §10) --------------------------------
//
// A one-off `--instance` run never deletes, moves or re-keys another account or its token:
// the account recorded on that instance comes to the front, else an account is being added
// there, as "Add an account" does, and every other account stays listed and connected.

/// `http://host:port`: the keyring entry of an instance's token before its user is known.
fn host_entry(instance: &Url) -> String {
    format!(
        "http://{}:{}",
        instance.host_str().expect("a host"),
        instance.port().expect("a port")
    )
}

/// `demo` signed in on the first world (account 1) by a client without accounts, then
/// stopped, its files on disk. Returns its token and its files.
async fn demo_on_the_first_world(
    home: &Path,
    tokens: &Arc<MemoryTokenStore>,
    worlds: &DevWorlds,
) -> (String, Vec<String>) {
    let rig = Rig::start(home, tokens, &worlds.first);
    let first = rig.first(&worlds.first.instance_url, DEMO_LOGIN).await;
    assert_eq!(first, key(1));
    records_saved(home, 1).await;
    own_files_written(home, first).await;
    rig.handle.shutdown().await;
    let token = stored(tokens, &entry(&worlds.first.instance_url, DEMO_ID)).expect("its token");
    (token, account_files(home, first))
}

/// Account 1's files, keyring entry and record are as `demo_on_the_first_world` left them.
fn first_account_whole(
    home: &Path,
    tokens: &MemoryTokenStore,
    worlds: &DevWorlds,
    token: &str,
    files_before: &[String],
) {
    assert_eq!(
        stored(tokens, &entry(&worlds.first.instance_url, DEMO_ID)).as_deref(),
        Some(token),
        "account 1's keyring entry"
    );
    let now = files(home);
    for file in files_before {
        assert!(now.contains(file), "{file} is gone: {now:?}");
    }
    let text = std::fs::read_to_string(Paths::under(home).config_dir.join("settings.toml"))
        .expect("settings.toml");
    assert!(
        text.contains(&format!("instance_url = \"{}\"", worlds.first.instance_url)),
        "{text}"
    );
    assert!(
        text.contains(&format!("user_id = \"{}\"", DEMO_ID.0)),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_instance_run_with_a_sign_in_there_adds_an_account_and_keeps_the_first() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let (token, files_before) = demo_on_the_first_world(home.path(), &tokens, &worlds).await;

    // `--instance <second world>`: account 1 stays listed and connects; an account is being
    // added on the second world.
    let second = &worlds.second.instance_url;
    let rig = Rig::start_on(home.path(), &tokens, &worlds.first, Some(second));
    let client = rig
        .wait_for(
            "account 1 live behind an account being added there",
            |client| {
                client
                    .adding
                    .as_ref()
                    .is_some_and(|(_, app)| app.session.instance == *second)
                    && app_of(client, key(1)).is_some_and(live)
            },
        )
        .await;
    assert_eq!(client.front, Some(key(1)));
    let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
    let added = rig.sign_in(adding, second, OTHER_LOGIN).await;
    records_saved(home.path(), 2).await;
    own_files_written(home.path(), added).await;
    rig.handle.shutdown().await;
    first_account_whole(home.path(), &tokens, &worlds, &token, &files_before);
    assert!(stored(&tokens, &entry(second, OTHER_ID)).is_some());

    // A normal start: both accounts start signed in from their own tokens, no login.
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    rig.wait_for("both accounts signed in", |client| {
        client.adding.is_none()
            && app_of(client, key(1)).is_some_and(live)
            && app_of(client, added).is_some_and(live)
    })
    .await;
    rig.handle.shutdown().await;
    first_account_whole(home.path(), &tokens, &worlds, &token, &files_before);
    // No token of one world ever reached the other.
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
    assert_eq!(gateway_users(&worlds.first), vec![DEMO_ID]);
    assert_eq!(gateway_users(&worlds.second), vec![OTHER_ID]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_instance_run_back_on_the_first_instance_as_the_same_user_keeps_its_files() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let (token, files_before) = demo_on_the_first_world(home.path(), &tokens, &worlds).await;

    let first = &worlds.first.instance_url;
    let second = &worlds.second.instance_url;
    let rig = Rig::start_on(home.path(), &tokens, &worlds.first, Some(second));
    let client = rig
        .wait_for("an account being added on the second world", |client| {
            client
                .adding
                .as_ref()
                .is_some_and(|(_, app)| app.session.instance == *second)
        })
        .await;
    let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
    // The user picks the first world back and signs in as `demo` again: account 1 comes to
    // the front, nothing is added or removed.
    rig.send(ClientEvent::Account(
        adding,
        CoreEvent::User(UserAction::SetInstance(first.clone())),
    ))
    .await;
    rig.send(ClientEvent::Account(
        adding,
        CoreEvent::User(UserAction::SubmitLogin {
            login: DEMO_LOGIN.to_owned(),
            password: SecretString::from(DEMO_PASSWORD),
        }),
    ))
    .await;
    let client = rig
        .wait_for("account 1 in front again", |client| {
            client.adding.is_none()
                && client.front == Some(key(1))
                && app_of(client, key(1)).is_some_and(live)
        })
        .await;
    assert_eq!(client.accounts.len(), 1);
    // The storage operations of the events this snapshot shows were queued before it was
    // published; the shutdown closes the queue and waits for the worker to carry out every
    // one of them, so a deletion they held would have happened by then (no sleep).
    rig.handle.shutdown().await;
    first_account_whole(home.path(), &tokens, &worlds, &token, &files_before);
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// `fixtures/upgrade/one_account` installed under `home` for `instance` (a one-account
/// install of the released build, without its rejoin intent and without a cached `READY`):
/// the upgrade makes it account 1, a record that names no user yet.
fn install_one_account(home: &Path, instance: &Url) {
    let paths = Paths::under(home);
    std::fs::create_dir_all(&paths.config_dir).expect("config dir");
    let text = std::fs::read_to_string(fixtures().join("upgrade/one_account/settings.toml"))
        .expect("the fixture");
    let rejoin = text.find("[rejoin_voice]").expect("the rejoin table");
    let after = text[rejoin..]
        .find("\n[")
        .map_or(text.len(), |at| rejoin + at + 1);
    let text = format!("{}{}", &text[..rejoin], &text[after..])
        .replace("http://127.0.0.1:4567/", instance.as_str());
    std::fs::write(paths.config_dir.join("settings.toml"), text).expect("the settings");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_instance_run_never_moves_a_record_without_a_user() {
    // #1360 (N5): the first start after an upgrade with no cached READY, on another instance.
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let first = &worlds.first.instance_url;
    let second = &worlds.second.instance_url;
    install_one_account(home.path(), first);
    let token = json("rest/login_ok.json")["token"]
        .as_str()
        .expect("a token")
        .to_owned();
    tokens.insert(&host_entry(first), SecretString::from(token.clone()));

    let rig = Rig::start_on(home.path(), &tokens, &worlds.first, Some(second));
    let client = rig
        .wait_for("account 1 restored on its own instance", |client| {
            client
                .adding
                .as_ref()
                .is_some_and(|(_, app)| app.session.instance == *second)
                && app_of(client, key(1))
                    .is_some_and(|app| live(app) && app.session.instance == *first)
        })
        .await;
    assert_eq!(client.accounts.len(), 1);
    records_saved(home.path(), 1).await;
    rig.handle.shutdown().await;

    // The record stays on the first world, now with its user; the token moved under it there.
    let text = std::fs::read_to_string(Paths::under(home.path()).config_dir.join("settings.toml"))
        .expect("settings.toml");
    assert!(
        text.contains(&format!("instance_url = \"{first}\"")),
        "{text}"
    );
    assert!(
        !text.contains(&format!("instance_url = \"{second}\"")),
        "{text}"
    );
    assert_eq!(
        stored(&tokens, &entry(first, DEMO_ID)).as_deref(),
        Some(token.as_str())
    );
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
    assert!(gateway_users(&worlds.second).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_instance_run_back_on_a_signed_out_installs_instance_keeps_its_data() {
    // Review of #1408, F1: an upgraded install signed out on the first world (no user, no
    // token; its half holds drafts and a trusted domain), started with `--instance <second>`:
    // the second world is picked on its login screen. The user picks the first world back
    // and signs in there: the login takes record 1 over; its folder is never deleted.
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let first = &worlds.first.instance_url;
    let second = &worlds.second.instance_url;
    install_one_account(home.path(), first);

    let rig = Rig::start_on(home.path(), &tokens, &worlds.first, Some(second));
    // The record (there only once storage is loaded) followed its login screen there.
    rig.wait_for("account 1's login screen on the second world", |client| {
        client.adding.is_none()
            && client
                .record(key(1))
                .is_some_and(|record| record.instance == *second)
            && app_of(client, key(1)).is_some_and(|app| app.session.instance == *second)
    })
    .await;
    let half = Paths::under(home.path())
        .config_dir
        .join("accounts/1/account.toml");
    let before = std::fs::read_to_string(&half).expect("account 1's half");
    assert!(before.contains("example.org"), "{before}");
    assert!(before.contains("half a thought"), "{before}");
    rig.send(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::SetInstance(first.clone())),
    ))
    .await;
    rig.send(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::SubmitLogin {
            login: DEMO_LOGIN.to_owned(),
            password: SecretString::from(DEMO_PASSWORD),
        }),
    ))
    .await;
    // The half's trusted domain is a list of an earlier version: once signed in, it is merged
    // into the account's own list on the server, and the next write of the half leaves it out
    // (Daily use 22c). Whether the file still names it at the shutdown depends on whether the
    // merge's answer came first, so the test waits for the merge and finds the domain in the
    // account's list instead (it failed about once in twelve runs under load).
    let client = rig
        .wait_for(
            "account 1 signed in on the first world, its domain merged",
            |client| {
                client.adding.is_none()
                    && client.accounts.len() == 1
                    && app_of(client, key(1)).is_some_and(|app| {
                        live(app)
                            && app.session.instance == *first
                            && app.chat.links.local.is_empty()
                            && app
                                .chat
                                .links
                                .trusted_domains
                                .iter()
                                .any(|domain| domain == "example.org")
                    })
            },
        )
        .await;
    assert_eq!(client.front, Some(key(1)));
    // The list naming account 1's user is saved after any deletion the same operations held
    // (storage deletes a dropped account's files before it writes the list).
    records_saved(home.path(), 1).await;
    rig.handle.shutdown().await;
    let text = std::fs::read_to_string(Paths::under(home.path()).config_dir.join("settings.toml"))
        .expect("settings.toml");
    let keys: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("key = "))
        .collect();
    assert_eq!(keys, ["key = 1"], "{text}");
    assert!(
        text.contains(&format!("instance_url = \"{first}\"")),
        "{text}"
    );
    let after = std::fs::read_to_string(&half).expect("account 1's half is still there");
    // The trusted domain is the account's now (above); the rest of the half is kept.
    assert!(after.contains("half a thought"), "{after}");
    assert!(after.contains("local_mutes"), "{after}");
    assert!(
        files(home.path()).contains(&"cache/accounts/1/cache.sqlite3".to_owned()),
        "{:?}",
        files(home.path())
    );
    assert!(
        stored(&tokens, &entry(first, DEMO_ID)).is_some(),
        "its token is under its user on the first world"
    );
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_instance_runs_on_an_instance_with_an_account_add_nothing() {
    // Review of #1408, F6: `--instance <first>` twice, with an account on each world: the
    // first world's account comes to the front, no account is added, the list stays.
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (first, second) = two_worlds(&rig, &worlds).await;
    records_saved(home.path(), 2).await;
    rig.handle.shutdown().await;
    let settings = Paths::under(home.path()).config_dir.join("settings.toml");
    for run in 0..2 {
        let rig = Rig::start_on(
            home.path(),
            &tokens,
            &worlds.first,
            Some(&worlds.first.instance_url),
        );
        let client = rig
            .wait_for("both accounts signed in, the first in front", |client| {
                client.adding.is_none()
                    && client.front == Some(first)
                    && app_of(client, first).is_some_and(live)
                    && app_of(client, second).is_some_and(live)
            })
            .await;
        assert_eq!(client.accounts.len(), 2, "run {run}");
        rig.handle.shutdown().await;
        let text = std::fs::read_to_string(&settings).expect("settings.toml");
        assert_eq!(text.matches("[[accounts]]").count(), 2, "run {run}: {text}");
        assert!(text.contains("next_account_key = 3"), "run {run}: {text}");
        assert!(text.contains("front = 1"), "run {run}: {text}");
    }
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}
