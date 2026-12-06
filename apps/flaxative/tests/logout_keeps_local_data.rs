//! "Log out" keeps the account's local data (Charles's decision of 2026-11-25, finding 1 of
//! the whole-branch review of multi-instance, #1278): live, through the whole runtime and
//! local storage, against the devserver. The account's half of the settings is the
//! exhaustive one of `flaxative-platform`'s `settings_round_trip.rs` (every field set:
//! drafts, per-user volumes and local mutes, soundboard favourites and listener mutes,
//! entrance-sound volumes and mutes, stream audio choices, recent searches, trusted domains,
//! forum filters, the navigation), written into `accounts/1/account.toml` before a start
//! that restores the session from its stored token.
//!
//! - Logging out and back in as the same user keeps every field of that half, on disk and in
//!   the store, under the same key; the token is cleared at the logout and the cache emptied.
//! - Logging out, then signing in on the login screen as another user (on the devserver's
//!   second world) adds a second account; the first one's folder and record are untouched.
//!
//! The runtime keeps local storage as an installed client does, with a `MemoryTokenStore`;
//! nothing here names the live instance.

#![cfg(feature = "devserver")]

#[path = "../../../crates/flaxative-platform/tests/support/every_field_set.rs"]
mod every_field_set;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use flaxative::{AppSnapshot, ClientSnapshot, Config, Handle, Runtime};
use flaxative_core::machine::settings::{AccountLocal, AccountRecord};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{AccountKey, ApiResult, App, Auth, CoreEvent, UserAction};
use flaxative_platform::accounts::{AccountIdentity, load_client, save_account_local};
use flaxative_platform::{Cache, MemoryTokenStore, Paths, TokenStore};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, WorldHost};
use fluxer_proto::{Snowflake, Timestamp};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::{mpsc, watch};
use url::Url;

/// "Forked", the fixture's first guild.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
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
    /// The events the store applied, in order: the answers of its requests among them.
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
}

impl Rig {
    /// The client on the devserver's `basic` scenario on `port` (`0`: an ephemeral one),
    /// keeping local storage under `home` and its tokens in `tokens`.
    fn start(home: &Path, tokens: &Arc<MemoryTokenStore>, port: u16) -> Self {
        let config = Config {
            devserver: Some("basic".to_owned()),
            ..Config::default()
        };
        let (events, applied, handle) = Runtime::new(config, Paths::under(home))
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

    /// Waits until the server answered the store's `POST /auth/logout`. The devserver hands a
    /// login the session's token while that session lasts, so a login sent before the
    /// logout is served would get the token the logout then ends (a real server issues a
    /// new one): the next login waits for this.
    /// Empties the queue of applied events, which drops what does not fit: an answer waited
    /// for later then has room.
    fn drain_applied(&mut self) {
        while self.applied.try_recv().is_ok() {}
    }

    async fn logout_answered(&mut self) {
        tokio::time::timeout(STEP, async {
            while let Some(event) = self.applied.recv().await {
                if matches!(event, CoreEvent::Api(ApiResult::LoggedOut)) {
                    return;
                }
            }
            panic!("the runtime stopped before the logout's answer");
        })
        .await
        .expect("timed out waiting for the logout's answer");
    }

    /// The half of the account shown once the store and `account.toml` agree on it and
    /// stay so: what the store holds after the live `READY` (which takes the account's synced
    /// soundboard favourites and trusted domains from the server) has been written back. A
    /// comparison with the disk alone could take the file from before that write-back.
    async fn half_in_step(&self, home: &Path, what: &str) -> AccountLocal {
        let mut agreed: Option<AccountLocal> = None;
        for _ in 0..240 {
            let store = self.handle.snapshots().borrow().local.clone();
            let disk = on_disk(home, AccountKey::FIRST).1;
            if store.as_ref() == Some(&disk) {
                if agreed.as_ref() == Some(&disk) {
                    return disk;
                }
                agreed = Some(disk);
            } else {
                agreed = None;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        panic!("account 1's half in the store and on disk never agreed after {what}");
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
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
}

/// The live `READY` is in: logged in, not the cached store, the fixture's guild there.
fn live_ready(app: &App) -> bool {
    logged_in(app) && !app.stale && app.guilds.by_id.contains_key(&FORKED)
}

/// `http://host:port#<user id>`: the keyring entry of a devserver account's token.
fn entry(instance: &Url, user: Snowflake) -> String {
    format!(
        "http://{}:{}#{}",
        instance.host_str().expect("a host"),
        instance.port().expect("a port"),
        user.0
    )
}

fn stored(tokens: &MemoryTokenStore, name: &str) -> Option<String> {
    tokens
        .load(name)
        .expect("the memory store")
        .map(|token| token.expose_secret().to_owned())
}

/// The record of account `key` and its half as `settings.toml` and `account.toml` hold them.
fn on_disk(home: &Path, key: AccountKey) -> (AccountRecord, AccountLocal) {
    let stored = load_client(&Paths::under(home)).expect("the per-account layout");
    let record = stored
        .accounts
        .accounts
        .iter()
        .find(|record| record.key == key)
        .unwrap_or_else(|| panic!("{key} is listed"))
        .clone();
    let local = stored
        .locals
        .get(&key)
        .unwrap_or_else(|| panic!("{key} has its half"))
        .clone();
    (record, local)
}

/// Polls until `condition` holds.
async fn poll(what: &str, mut condition: impl FnMut() -> bool) {
    for _ in 0..600 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for: {what}");
}

/// A first session (the devserver's demo login) records account 1; its half is then
/// replaced on disk by the exhaustive one, on the devserver's instance, and the client starts
/// again on the same port, restoring the session from the stored token. Returns the rig of
/// that start, the instance, the user and the half as written.
async fn signed_in_with_every_field(
    home: &Path,
    tokens: &Arc<MemoryTokenStore>,
) -> (Rig, Url, Snowflake, AccountLocal) {
    let rig = Rig::start(home, tokens, 0);
    let app = rig.wait_for("login and the live READY", live_ready).await;
    let instance = app.session.instance.clone();
    let user = app.session.user().expect("signed in").id;
    poll("the record names the user", || {
        load_client(&Paths::under(home)).is_some_and(|stored| {
            stored
                .accounts
                .accounts
                .first()
                .is_some_and(|record| record.user_id == Some(user))
        })
    })
    .await;
    rig.handle.shutdown().await;

    let (record, _) = on_disk(home, AccountKey::FIRST);
    let (_, mut local) = every_field_set::every_field_set().split();
    local.instance_url = instance.clone();
    save_account_local(
        &Paths::under(home),
        &AccountIdentity {
            record,
            released_token: false,
        },
        &local,
    )
    .expect("account.toml");
    assert_eq!(
        on_disk(home, AccountKey::FIRST).1,
        local,
        "written as built"
    );

    let port = instance.port().expect("a port");
    port_free(port).await;
    let rig = Rig::start(home, tokens, port);
    rig.wait_for("the restored session's live READY", live_ready)
        .await;
    (rig, instance, user, local)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn log_out_and_back_in_keeps_every_field_of_the_accounts_half() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let (mut rig, instance, user, written) = signed_in_with_every_field(home.path(), &tokens).await;
    // What the signed-in session keeps of it: it may have moved its own place since, and
    // some tables follow the account's synced copy on the server at `READY` (the soundboard's
    // favourites, the trusted domains).
    let before = rig.half_in_step(home.path(), "the restored session").await;
    let app = rig
        .wait_for("the half in the store", |app| app.local.is_some())
        .await;
    assert_eq!(
        app.local.as_ref(),
        Some(&before),
        "the store has what the disk has"
    );
    // Not a vacuous comparison: every field of the half is still set, not its default, but
    // the trusted domains, which the devserver's `READY` replaces with the account's synced
    // list (empty there): the comparisons below hold for them too, on what the session has.
    let empty = AccountLocal::new(instance.clone());
    for (name, set) in [
        (
            "participant volumes",
            before.participant_volumes != empty.participant_volumes,
        ),
        ("soundboard", before.soundboard != empty.soundboard),
        ("stream audio", before.stream_audio != empty.stream_audio),
        ("entrance", before.entrance != empty.entrance),
        ("drafts", before.drafts != empty.drafts),
        (
            "recent searches",
            before.recent_searches != empty.recent_searches,
        ),
        ("forum filters", before.forum_filters != empty.forum_filters),
        ("navigation", before.navigation != empty.navigation),
    ] {
        assert!(set, "{name}: set before the logout");
    }
    assert_eq!(before.drafts, written.drafts, "the drafts as written");
    assert_eq!(
        before.participant_volumes, written.participant_volumes,
        "the volumes as written"
    );
    assert!(stored(&tokens, &entry(&instance, user)).is_some());

    // The cache holds the READY first, so its emptying is seen (review of #1455, note 10).
    let cache = Cache::open_account(&Paths::under(home.path()), AccountKey::FIRST);
    poll("the READY cached", || {
        cache.get_ready().expect("the cache reads").is_some()
    })
    .await;

    // "Log out": signed out, the same account, its token and cache gone, its half kept.
    rig.drain_applied();
    rig.act(UserAction::Logout).await;
    rig.wait_for("logged out", |app| !logged_in(app)).await;
    let client = rig
        .wait_for_client("the same account, signed out", |client| {
            client.adding.is_none()
                && client.accounts.len() == 1
                && client.shown().0 == AccountKey::FIRST
        })
        .await;
    assert_eq!(client.shown().1.local.as_ref(), Some(&before));
    poll("the token cleared", || {
        stored(&tokens, &entry(&instance, user)).is_none()
    })
    .await;
    poll("the cache emptied", || {
        cache.get_ready().expect("the cache reads").is_none()
    })
    .await;
    let (record, after_logout) = on_disk(home.path(), AccountKey::FIRST);
    assert_eq!(record.user_id, Some(user), "the record keeps its user");
    assert_eq!(after_logout, before, "the logout keeps every field");

    // Back in as the same user on its login screen: the same account, all of it there.
    rig.logout_answered().await;
    rig.act(UserAction::SubmitLogin {
        login: DEMO_LOGIN.to_owned(),
        password: SecretString::from(DEMO_PASSWORD),
    })
    .await;
    let app = rig.wait_for("signed in again", live_ready).await;
    assert_eq!(app.session.user().map(|me| me.id), Some(user));
    let client = rig
        .wait_for_client("one account", |client| client.adding.is_none())
        .await;
    assert_eq!(client.accounts.len(), 1);
    assert_eq!(client.shown().0, AccountKey::FIRST);
    let after_login = rig.half_in_step(home.path(), "the login").await;
    rig.handle.shutdown().await;
    let (record, on_disk_after) = on_disk(home.path(), AccountKey::FIRST);
    assert_eq!(record.key, AccountKey::FIRST);
    assert_eq!(record.user_id, Some(user));
    assert_eq!(on_disk_after, after_login);
    assert_eq!(
        after_login, before,
        "signing in again as the same user keeps every field"
    );
    assert!(stored(&tokens, &entry(&instance, user)).is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn log_out_then_another_user_adds_an_account_and_keeps_the_first() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let second = DevServer::spawn_on(&fixtures(), "multi_second", WorldHost::Localhost);
    let (rig, _instance, user, _) = signed_in_with_every_field(home.path(), &tokens).await;
    let before = rig.half_in_step(home.path(), "the restored session").await;
    let first_dir = flaxative_platform::accounts::account_config_dir(
        &Paths::under(home.path()),
        AccountKey::FIRST,
    );

    rig.act(UserAction::Logout).await;
    rig.wait_for("logged out", |app| !logged_in(app)).await;
    rig.act(UserAction::SetInstance(second.instance_url.clone()))
        .await;
    rig.act(UserAction::SubmitLogin {
        login: "other".to_owned(),
        password: SecretString::from(DEMO_PASSWORD),
    })
    .await;
    let client = rig
        .wait_for_client(
            "a second account, signed in on the second world",
            |client| {
                client.adding.is_none()
                    && client.accounts.len() == 2
                    && client.accounts.iter().any(|(_, app)| {
                        logged_in(app) && app.session.instance == second.instance_url
                    })
            },
        )
        .await;
    let (front, _) = client.shown();
    assert_ne!(front, AccountKey::FIRST, "the new account is in front");
    poll("both records saved", || {
        load_client(&Paths::under(home.path()))
            .is_some_and(|stored| stored.accounts.accounts.len() == 2)
    })
    .await;
    rig.handle.shutdown().await;

    let (record, after) = on_disk(home.path(), AccountKey::FIRST);
    assert_eq!(
        record.user_id,
        Some(user),
        "the first record keeps its user"
    );
    assert!(first_dir.join("account.toml").exists());
    // Its half is as it was, but for the instance its login screen was set to (a restart
    // puts the account back on its record's instance).
    assert_eq!(
        AccountLocal {
            instance_url: before.instance_url.clone(),
            ..after
        },
        before,
        "the first account's half is kept"
    );
}

/// Review of #1455, note 10: the launch after "Log out" of a one-account install is the
/// plain login screen of that account: listed under its key, signed out with no error
/// line, no stored token checked (no start-up screen, no "connection issues" banner), no
/// account being added, and none of the several-account screens (no rail, no "Remove this
/// account").
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_next_launch_after_a_log_out_is_the_plain_login_screen() {
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, 0);
    let app = rig.wait_for("login and the live READY", live_ready).await;
    let instance = app.session.instance.clone();
    let user = app.session.user().expect("signed in").id;
    rig.act(UserAction::Logout).await;
    rig.wait_for("logged out", |app| !logged_in(app)).await;
    poll("the token cleared", || {
        stored(&tokens, &entry(&instance, user)).is_none()
    })
    .await;
    rig.handle.shutdown().await;

    // The next launch, without the devserver's demo login: the instance it would fall back
    // to is the devserver's (local), and the update feed is a local devserver's too.
    let feed = DevServer::spawn_on(&fixtures(), "basic", WorldHost::Localhost);
    let config = Config {
        update_feed_base: Some(feed.update_feed().feed_base()),
        audio_null: true,
        ..Config::default()
    };
    let (_events, _applied, handle) = Runtime::new(config, Paths::under(home.path()))
        .with_default_instance(instance.clone())
        .with_token_store(Arc::clone(&tokens) as Arc<dyn TokenStore>)
        .with_clock(Clock::Fixed(
            Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
        ))
        .start();
    let mut snapshots: watch::Receiver<Arc<ClientSnapshot>> = handle.client_snapshots();
    tokio::time::timeout(
        STEP,
        snapshots.wait_for(|client| client.accounts.len() == 1 && client.shown().1.local.is_some()),
    )
    .await
    .expect("timed out waiting for the account")
    .expect("the runtime stopped");
    // A moment for anything the start would do (a token check, an adding).
    tokio::time::sleep(Duration::from_millis(500)).await;
    let client = Arc::clone(&snapshots.borrow());
    let (key, app) = client.shown();
    assert_eq!(key, AccountKey::FIRST);
    assert!(client.adding.is_none());
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(app.session.token().is_none());
    assert!(!app.session.is_restoring(), "no stored token is checked");
    assert_eq!(app.session.instance, instance);
    assert!(
        !flaxative_ui::screens::startup::shown(app),
        "no start-up screen"
    );
    assert_eq!(
        flaxative_ui::screens::main::account_state::state(&client),
        None,
        "the one-account login screen, no rail"
    );
    assert_eq!(
        client.machine.shell.storage_problem, None,
        "no storage banner"
    );
    handle.shutdown().await;
}
