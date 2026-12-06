//! Multiple instances and accounts, the acceptance (multi-instance plan, Task 32; spec §3):
//! one test per acceptance item, end to end and in process.
//!
//! The worlds are the devserver's `multi` (`DevWorlds`: `127.0.0.1` and `localhost`, other
//! ports): `demo` and `demo2` sign in on the first, `other` on the second. The client keeps
//! local storage as an installed client does, under `Paths::under(<temp dir>)`, with its
//! tokens in a `MemoryTokenStore`; the voice room is the scripted `FakeRoom`, the sound
//! devices the virtual `NullHost`, the notifier, the image cache and the relauncher are
//! fakes. No window, no keyring, no desktop, and nothing here names the live instance: every
//! client starts on the first world (`Runtime::with_default_instance`). The UI items are
//! asserted on the `ClientSnapshot` and on what the UI makes of it (`rail_model`,
//! `voice_panel::elsewhere`, `account_label`).
//!
//! The client's own logs, from every test of this binary, go to one buffer
//! ([`captured_log`]); `acc10_no_token_anywhere` searches it, with the recording, the
//! snapshots' `Debug` and the worlds' request logs, for the tokens of the run.

#![cfg(feature = "devserver")]

// A1's other half: the I/O baseline, run in this binary too (`acc01_one_account_is_as_before`).
#[path = "io_baseline.rs"]
mod io_baseline;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use flaxative::shell_rt::ShellPlatform;
use flaxative::{ClientSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::{AdminAction, GuildTab};
use flaxative_core::chat::SearchAction;
use flaxative_core::machine::AccountHealth;
use flaxative_core::notif_settings::Clock;
use flaxative_core::profiles::ProfileAnchor;
use flaxative_core::shell::badge::badge;
use flaxative_core::shell::{BadgeState, ShellAction, TrayAction};
use flaxative_core::voice::{VoiceConnection, VoiceTarget};
use flaxative_core::{
    AccountKey, App, Auth, ClientAction, ClientEvent, CoreEvent, FriendsTab, Notification,
    UserAction,
};
use flaxative_platform::{
    Cache, MemoryTokenStore, NotificationIcon, Notifier, OnClick, Paths, TokenStore,
};
use flaxative_ui::images::{ImageError, ImageLoader, LoadedImage};
use flaxative_ui::screens::main::{RailModel, account_label, rail_model, voice_panel};
use flaxative_voice::{FakeCall, FakeRoom, FakeRoomControl};
use fluxer_devserver::{
    AuthSeen, ChatStep, DEMO_LOGIN, DEMO_PASSWORD, DevServer, DevWorlds, OTHER_LOGIN, SECOND_LOGIN,
};
use fluxer_proto::{ReadyPayload, Snowflake, Timestamp, UserStatus};
use futures_util::future::BoxFuture;
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use url::Url;

/// "Forked" on the first world, "Elsewhere" on the second: one id, two guilds.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// `#general` of "Forked", `#lobby` of "Elsewhere".
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The voice channel "Hangout" of "Forked" (first world).
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The DM of `demo` ("charlie") with "ada" on the first world.
const ADA_DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The DM of `other` ("otto") with "zed" on the second world.
const ZED_DM: Snowflake = Snowflake(1_554_296_065_299_914_752);
/// The users `demo`, `demo2` and `other` sign in as.
const DEMO_ID: Snowflake = Snowflake(1_554_240_000_000_000_001);
const DEMO2_ID: Snowflake = Snowflake(1_554_240_000_000_000_004);
const OTHER_ID: Snowflake = Snowflake(1_554_290_000_000_000_001);
/// Members: "ada" of "Forked", "zed" of the second world.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const ZED: Snowflake = Snowflake(1_554_290_000_000_000_002);
/// What the second world's `VOICE_SERVER_UPDATE` names.
const SECOND_ROOM: &str = "fake://second-room";
const SECOND_VOICE_TOKEN: &str = "second-world-voice-token";
/// The first world's (the devserver's defaults).
const FIRST_ROOM_HOST: &str = "room";
const DRAFT: &str = "half a thought";
const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn json(path: &str) -> Value {
    let text = std::fs::read_to_string(fixtures().join(path)).expect("a fixture");
    serde_json::from_str(&text).expect("JSON")
}

/// Both worlds; the second's voice server names its own room and voice token.
fn worlds() -> DevWorlds {
    let worlds = DevWorlds::spawn(&fixtures(), "multi");
    worlds
        .second
        .voice_script()
        .set_media_server(SECOND_ROOM, SECOND_VOICE_TOKEN);
    worlds
}

// ---- The log of this binary --------------------------------------------------------------

/// A log writer into one buffer for every test of this binary.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
    }
}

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

/// The client's logs (debug and up, the devserver's left out) of every test of this binary
/// since the first asked for it. Every rig asks for it before it starts a client.
fn captured_log() -> &'static Captured {
    static LOG: OnceLock<Captured> = OnceLock::new();
    LOG.get_or_init(|| {
        let log = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_ansi(false)
            .with_env_filter(tracing_subscriber::EnvFilter::new(
                "info,flaxative=debug,flaxative_core=debug,fluxer_api=debug,fluxer_gateway=debug,\
                 flaxative_platform=debug,fluxer_devserver=off,tower_http=off",
            ))
            .finish();
        // Another binary's subscriber cannot be here; one set by a test of this binary can
        // only be this one.
        let _ = tracing::subscriber::set_global_default(subscriber);
        log
    })
}

// ---- Fakes -------------------------------------------------------------------------------

/// What the fake notifier was asked to show, and the click handler it was given.
#[derive(Default)]
struct Shown {
    notifications: Mutex<Vec<Notification>>,
    on_click: Mutex<Option<OnClick>>,
}

impl Shown {
    fn notifications(&self) -> Vec<Notification> {
        self.notifications
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The user clicks `notification`, as the system hands it back.
    fn click(&self, notification: &Notification) {
        let on_click = self
            .on_click
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .expect("the notifier got its click handler");
        on_click(&flaxative_platform::notify::Clicked {
            notification: notification.clone(),
            activation_token: None,
        });
    }
}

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
        self.0
            .notifications
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(notification.clone());
        Ok(())
    }
}

/// An image cache that has nothing: a notification is shown without its icon.
struct NoImages;

impl ImageLoader for NoImages {
    fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        Box::pin(async { Err(ImageError("no images here".to_owned())) })
    }
}

// ---- The client --------------------------------------------------------------------------

/// The client, keeping local storage under `home` and its tokens in `tokens`, starting on
/// `first` (where an account is added when none is stored; its updater asks there too).
struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    shown: Arc<Shown>,
    /// What `settings.toml` held each time the client asked to be relaunched (the tray's
    /// "Restart"): what the next start would read.
    relaunched: Arc<Mutex<Vec<String>>>,
}

impl Rig {
    fn start(home: &Path, tokens: &Arc<MemoryTokenStore>, first: &DevServer) -> Self {
        Self::start_recording(home, tokens, first, None)
    }

    /// With `--record <record>` when given.
    fn start_recording(
        home: &Path,
        tokens: &Arc<MemoryTokenStore>,
        first: &DevServer,
        record: Option<PathBuf>,
    ) -> Self {
        captured_log();
        let (room, room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let shown = Arc::new(Shown::default());
        let relaunched = Arc::new(Mutex::new(Vec::new()));
        let mut platform = ShellPlatform::inert();
        platform.relaunch = {
            let relaunched = Arc::clone(&relaunched);
            let home = home.to_owned();
            Arc::new(move |_: &[OsString]| {
                relaunched
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(settings_text(&home));
                Ok(())
            })
        };
        let config = Config {
            update_feed_base: Some(first.update_feed().feed_base()),
            audio_null: true,
            record,
            ..Config::default()
        };
        let notifier = Arc::clone(&shown);
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home))
            .with_default_instance(first.instance_url.clone())
            .with_token_store(Arc::clone(tokens) as Arc<dyn TokenStore>)
            .with_clock(Clock::Fixed(
                Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
            ))
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .with_images(Arc::new(NoImages))
            .with_shell(platform)
            .with_notifier(move |on_click| {
                *notifier
                    .on_click
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(on_click);
                Box::new(FakeNotifier(notifier))
            })
            .start();
        Self {
            _events: events,
            handle,
            room: room_control,
            shown,
            relaunched,
        }
    }

    async fn send(&self, event: ClientEvent) {
        self.handle
            .client_events()
            .send(event)
            .await
            .expect("the runtime is running");
    }

    async fn act(&self, key: AccountKey, action: UserAction) {
        self.send(ClientEvent::Account(key, CoreEvent::User(action)))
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

    fn now(&self) -> Arc<ClientSnapshot> {
        self.handle.client_snapshots().borrow().clone()
    }

    async fn sign_in(&self, adding: AccountKey, instance: &Url, login: &str) -> AccountKey {
        self.act(adding, UserAction::SetInstance(instance.clone()))
            .await;
        self.act(
            adding,
            UserAction::SubmitLogin {
                login: login.to_owned(),
                password: SecretString::from(DEMO_PASSWORD),
            },
        )
        .await;
        self.wait_for(&format!("{login} signed in as {adding}"), |client| {
            client.adding.is_none() && app_of(client, adding).is_some_and(live)
        })
        .await;
        adding
    }

    /// Signs in as `login` on `instance` at the login screen of a client without accounts.
    async fn first(&self, instance: &Url, login: &str) -> AccountKey {
        let client = self
            .wait_for("the login screen", |client| {
                client.accounts.is_empty() && client.adding.is_some()
            })
            .await;
        let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
        self.sign_in(adding, instance, login).await
    }

    /// "Add an account" (the rail's button: nothing prefilled but the front account's
    /// instance), then `login` on `instance`. Returns the new account's key.
    async fn add(&self, instance: &Url, login: &str) -> AccountKey {
        self.send(ClientEvent::Client(ClientAction::StartAdding {
            instance: None,
        }))
        .await;
        let client = self
            .wait_for("an account being added", |client| client.adding.is_some())
            .await;
        let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
        self.sign_in(adding, instance, login).await
    }

    /// `demo` on the first world (account 1), then `other` on the second (account 2, in
    /// front).
    async fn two_accounts(&self, worlds: &DevWorlds) -> (AccountKey, AccountKey) {
        let first = self.first(&worlds.first.instance_url, DEMO_LOGIN).await;
        let second = self.add(&worlds.second.instance_url, OTHER_LOGIN).await;
        (first, second)
    }

    async fn bring_to_front(&self, key: AccountKey) {
        self.send(ClientEvent::Client(ClientAction::BringToFront(key)))
            .await;
        self.wait_for(&format!("{key} in front"), |client| {
            client.front == Some(key)
        })
        .await;
    }

    /// Opens `#general` (`#lobby` on the second world) of account `key` and waits for its
    /// history.
    async fn open_general(&self, key: AccountKey) {
        self.act(key, UserAction::OpenGuild(FORKED)).await;
        self.act(key, UserAction::SelectChannel(GENERAL)).await;
        self.wait_for(&format!("{key}'s #general"), |client| {
            app_of(client, key).is_some_and(|app| {
                app.ui.selected_channel == Some(GENERAL)
                    && app.messages.by_channel.contains_key(&GENERAL)
            })
        })
        .await;
    }

    /// Account `key` writes `text` in `#general` (open) and sends it; waits until `world`
    /// saw one more request on the channel's messages (the send) with the account's token.
    async fn say(&self, key: AccountKey, world: &DevServer, user: Snowflake, text: &str) {
        let path = format!("/channels/{}/messages", GENERAL.0);
        let before = requests(world, &path).len();
        self.act(
            key,
            UserAction::ComposerEdited {
                channel_id: GENERAL,
                text: text.to_owned(),
                cursor: text.len(),
            },
        )
        .await;
        self.act(key, UserAction::SendDraft(GENERAL)).await;
        poll(&format!("{key}'s message sent"), || {
            requests(world, &path).len() > before
        })
        .await;
        assert!(
            requests(world, &path)[before..]
                .iter()
                .all(|auth| *auth == AuthSeen::Own(user)),
            "{key}'s send carried another token"
        );
    }

    /// Account `key` joins `target`; returns once its room is joined.
    async fn join(&self, key: AccountKey, target: VoiceTarget) {
        self.act(
            key,
            UserAction::JoinVoice {
                guild_id: target.guild_id,
                channel_id: target.channel_id,
            },
        )
        .await;
        self.wait_for(&format!("{key} in its call"), |client| {
            in_call(client, key, target)
        })
        .await;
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

    /// The token stored for `user` on `instance`.
    fn token(tokens: &MemoryTokenStore, instance: &Url, user: Snowflake) -> Option<String> {
        stored(tokens, &entry(instance, user))
    }

    /// The token stored for `user` on `instance`, once it is filed there: a login is saved
    /// under the account's pending entry, and the persist worker moves it under the user
    /// (`RekeyToken`, queued after the `SaveAccounts` that names the user) some moments after
    /// the snapshot a sign-in waits for. Every read of a login right after a sign-in waits
    /// here; panics after [`STEP`].
    async fn saved_token(tokens: &MemoryTokenStore, instance: &Url, user: Snowflake) -> String {
        let entry = entry(instance, user);
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            if let Some(token) = stored(tokens, &entry) {
                return token;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "no token was stored under the user's entry within {STEP:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn hangout() -> VoiceTarget {
    VoiceTarget {
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
    }
}

fn zed_dm() -> VoiceTarget {
    VoiceTarget {
        guild_id: None,
        channel_id: ZED_DM,
    }
}

/// Keys, the front and each account's state, for a failure's message (no names, no tokens).
fn describe(client: &ClientSnapshot) -> String {
    let state = |app: &App| {
        format!(
            "{} stale={} health={:?} voice={:?}",
            match &app.session.auth {
                Auth::LoggedIn { .. } => "logged in",
                Auth::LoggedOut { .. } => "logged out",
                _ => "signing in",
            },
            app.stale,
            flaxative_core::client::health(app),
            app.voice.connection.target(),
        )
    };
    let accounts: Vec<String> = client
        .accounts
        .iter()
        .map(|(key, app)| format!("{key}: {}", state(app)))
        .collect();
    format!(
        "accounts {accounts:?}, front {:?}, adding {:?}, owner {:?}",
        client.front,
        client
            .adding
            .as_ref()
            .map(|(key, app)| format!("{key}: {}", state(app))),
        client.machine.voice.owner,
    )
}

fn app_of(client: &ClientSnapshot, key: AccountKey) -> Option<&App> {
    client
        .accounts
        .iter()
        .chain(client.adding.as_ref())
        .find(|(listed, _)| *listed == key)
        .map(|(_, app)| &**app)
}

fn keys(client: &ClientSnapshot) -> Vec<AccountKey> {
    client.accounts.iter().map(|(key, _)| *key).collect()
}

/// Signed in, not the cached store, the fixture's guild there.
fn live(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
        && !app.stale
        && app.guilds.by_id.contains_key(&FORKED)
}

fn user_of(client: &ClientSnapshot, key: AccountKey) -> Option<Snowflake> {
    app_of(client, key).and_then(|app| app.session.user().map(|user| user.id))
}

/// Account `key`'s room for `target` is joined.
fn in_call(client: &ClientSnapshot, key: AccountKey, target: VoiceTarget) -> bool {
    app_of(client, key).is_some_and(|app| {
        matches!(&app.voice.connection, VoiceConnection::Connected { target: joined, .. } if *joined == target)
    })
}

fn idle(client: &ClientSnapshot, key: AccountKey) -> bool {
    app_of(client, key).is_some_and(|app| matches!(app.voice.connection, VoiceConnection::Idle))
}

/// The rail's group of account `key`.
fn group(rail: &RailModel, key: AccountKey) -> &flaxative_ui::screens::main::RailGroup {
    rail.groups
        .iter()
        .find(|group| group.key == key)
        .unwrap_or_else(|| panic!("{key} has no group in {rail:?}"))
}

/// The health the rail shows on account `key`'s group; `None` while the rail has none for
/// it (a start that has not listed every account yet).
fn health_of(client: &ClientSnapshot, key: AccountKey) -> Option<AccountHealth> {
    rail_model(client)
        .groups
        .iter()
        .find(|group| group.key == key)
        .map(|group| group.health)
}

/// The room connects the session asked for, by host, and its leaves (`-`), in order.
fn room_steps(room: &FakeRoomControl) -> Vec<String> {
    room.calls()
        .into_iter()
        .filter_map(|call| match call {
            FakeCall::Connect { url, .. } => url.host_str().map(str::to_owned),
            FakeCall::Disconnect => Some("-".to_owned()),
            _ => None,
        })
        .collect()
}

fn voice_token(room: &FakeRoomControl) -> String {
    room.last_token()
        .map(|token| token.expose_secret().to_owned())
        .unwrap_or_default()
}

/// The mention count of a badge; a dot or nothing counts none.
fn badge_count(badge: BadgeState) -> u32 {
    match badge {
        BadgeState::Count(count) => count,
        BadgeState::None | BadgeState::Dot => 0,
    }
}

// ---- What the worlds saw -----------------------------------------------------------------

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

/// The token of every request to `world` whose path contains `part`.
fn requests(world: &DevServer, part: &str) -> Vec<AuthSeen> {
    world
        .request_log()
        .entries()
        .into_iter()
        .filter(|seen| seen.path.contains(part))
        .map(|seen| seen.auth)
        .collect()
}

/// Waits until `world` saw a request whose path contains `part` (and which `also` accepts);
/// returns the tokens of all of them.
async fn requests_seen(
    world: &DevServer,
    part: &str,
    also: impl Fn(&fluxer_devserver::SeenRequest) -> bool,
) -> Vec<AuthSeen> {
    for _ in 0..600 {
        if world
            .request_log()
            .entries()
            .iter()
            .any(|seen| seen.path.contains(part) && also(seen))
        {
            return requests(world, part);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} never saw {part}", world.instance_url);
}

/// The `IDENTIFY`s (and `RESUME`s) `world`'s gateway saw with `user`'s token: one per
/// gateway session the account started.
fn gateway_sessions_of(world: &DevServer, user: Snowflake) -> usize {
    world
        .request_log()
        .entries()
        .iter()
        .filter(|seen| seen.path == "/gateway" && seen.auth == AuthSeen::Own(user))
        .count()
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

// ---- What is on disk and in the keyring --------------------------------------------------

fn settings_text(home: &Path) -> String {
    std::fs::read_to_string(Paths::under(home).config_dir.join("settings.toml")).unwrap_or_default()
}

/// Waits until `settings.toml` names `count` accounts with their users.
async fn records_saved(home: &Path, count: usize) {
    for _ in 0..300 {
        let text = settings_text(home);
        if text.matches("[[accounts]]").count() == count
            && text.matches("user_id = ").count() == count
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "settings.toml never listed {count} accounts:\n{}",
        settings_text(home)
    );
}

/// Polls `condition` (something outside the store) until it holds.
async fn poll(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + STEP;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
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

/// Waits until account `key`'s own files are on disk: its half and its cache.
async fn own_files_written(home: &Path, key: AccountKey) {
    let wanted = |files: &[String]| {
        ["account.toml", "cache.sqlite3"].iter().all(|name| {
            let own = format!("/accounts/{}/{name}", key.get());
            files.iter().any(|file| file.ends_with(&own))
        })
    };
    poll(&format!("{key}'s files"), || {
        wanted(&account_files(home, key))
    })
    .await;
}

fn account_toml(home: &Path, key: AccountKey) -> String {
    std::fs::read_to_string(
        Paths::under(home)
            .config_dir
            .join(format!("accounts/{}/account.toml", key.get())),
    )
    .unwrap_or_default()
}

/// `host:port` of an instance URL.
fn host_port(instance: &Url) -> String {
    format!(
        "{}:{}",
        instance.host_str().expect("a host"),
        instance.port().expect("a port")
    )
}

/// `http://host:port`: the keyring entry of an account of the devserver (plain http, so the
/// scheme is in the name, #1365) before its user is known.
fn host_entry(instance: &Url) -> String {
    format!("http://{}", host_port(instance))
}

/// `http://host:port#user`: the keyring entry of an account of the devserver.
fn entry(instance: &Url, user: Snowflake) -> String {
    format!("{}#{}", host_entry(instance), user.0)
}

fn stored(tokens: &MemoryTokenStore, user: &str) -> Option<String> {
    tokens
        .load(user)
        .expect("the memory store")
        .map(|token| token.expose_secret().to_owned())
}

// ---- The acceptance ----------------------------------------------------------------------

/// Spec §3, item 1: with one account the rail is today's, one group with no label and no
/// add button, and no call panel of another account. The other halves of A1: what the client
/// writes and asks the keyring is the I/O baseline (`io_baseline::io_baseline_is_unchanged`,
/// run in this binary too), and the goldens are Task 22's
/// `changed_goldens_are_only_the_allowed_ones`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc01_one_account_is_as_before() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let first = rig.first(&worlds.first.instance_url, DEMO_LOGIN).await;
    let client = rig.now();
    assert_eq!(keys(&client), [first]);

    let rail = rail_model(&client);
    assert_eq!(rail.groups.len(), 1, "{rail:?}");
    assert!(!rail.grouped());
    assert!(!rail.add_button, "no add button with one account");
    let only = &rail.groups[0];
    assert_eq!(only.key, first);
    assert_eq!(only.label, None, "no label with one account");
    assert!(only.front);
    assert_eq!(only.health, AccountHealth::Online);
    // The very rail `flaxative_ui::view(&App, &Local)` draws for the account on its own.
    let (_, app) = client.shown();
    let mut solo = RailModel::solo(app);
    solo.groups[0].key = first;
    assert_eq!(rail, solo);
    assert_eq!(account_label(&client, first), None);
    assert_eq!(voice_panel::elsewhere(&client), None);
    rig.handle.shutdown().await;
    assert!(worlds.second.request_log().entries().is_empty());
    only_own_tokens(&worlds.first);
}

/// Spec §3, item 2: "Add an account" signs in to a second instance, then a second login on
/// the first, without signing out of the first account: its one gateway session goes on
/// (no new `IDENTIFY` with its token, its connection never dropped), and the rail shows
/// three groups in the order added.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc02_add_second_instance_and_second_login() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let first = rig.first(&worlds.first.instance_url, DEMO_LOGIN).await;
    live_sessions(&worlds.first, 1).await;
    let first_sessions = gateway_sessions_of(&worlds.first, DEMO_ID);
    assert_eq!(first_sessions, 1);
    let first_token = Some(Rig::saved_token(&tokens, &worlds.first.instance_url, DEMO_ID).await);

    let second = rig.add(&worlds.second.instance_url, OTHER_LOGIN).await;
    let third = rig.add(&worlds.first.instance_url, SECOND_LOGIN).await;
    let client = rig
        .wait_for("three accounts live", |client| {
            client.accounts.len() == 3 && client.accounts.iter().all(|(_, app)| live(app))
        })
        .await;
    assert_eq!(keys(&client), [first, second, third], "in the order added");
    assert_eq!(
        client.front,
        Some(third),
        "the account added last is in front"
    );
    assert_eq!(user_of(&client, first), Some(DEMO_ID));
    assert_eq!(user_of(&client, second), Some(OTHER_ID));
    assert_eq!(user_of(&client, third), Some(DEMO2_ID));

    let rail = rail_model(&client);
    assert!(rail.grouped());
    assert!(rail.add_button);
    let order: Vec<AccountKey> = rail.groups.iter().map(|group| group.key).collect();
    assert_eq!(order, [first, second, third]);
    let labels: Vec<String> = rail
        .groups
        .iter()
        .map(|group| group.label.clone().expect("a label").0)
        .collect();
    assert_ne!(
        labels[0], labels[2],
        "two logins on one instance: told apart"
    );
    assert!(labels.iter().all(|label| !label.is_empty()), "{labels:?}");
    assert!(
        rail.groups
            .iter()
            .all(|group| group.health == AccountHealth::Online),
        "{rail:?}"
    );

    // Account 1 was never signed out.
    live_sessions(&worlds.first, 2).await;
    assert_eq!(gateway_sessions_of(&worlds.first, DEMO_ID), first_sessions);
    assert_eq!(
        Rig::token(&tokens, &worlds.first.instance_url, DEMO_ID),
        first_token
    );
    assert!(app_of(&client, first).is_some_and(live));
    records_saved(home.path(), 3).await;
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// Spec §3, item 3: a DM on the account not in front (the second world's "zed" writes to
/// "otto" while account 1 is in front) raises its group's unread mark, the client's badge
/// (the sum over the accounts) and one notification, of account 2, whose title names it;
/// the click brings account 2 to the front at that message.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc03_background_message_badges_notifies_and_click_fronts() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    rig.bring_to_front(first).await;
    rig.open_general(first).await;
    // Account 2 looks at its guild, not at the DM.
    rig.open_general(second).await;
    // The end of the first world's `basic` timeline (Ada's presence, after its message in
    // `#general`): that message may have notified, depending on whether account 1 was in
    // front with `#general` open when it came (slow first connections, #1380), so only the
    // notifications after it count.
    rig.wait_for("the end of account 1's timeline", |client| {
        app_of(client, first).is_some_and(|app| app.presence.status(ADA) == UserStatus::Dnd)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = rig.now();
    let badge_before = badge_count(before.machine.shell.badge);
    let mentions_before = group(&rail_model(&before), second).home_mentions;
    let earlier = rig.shown.notifications();
    assert!(
        earlier.iter().all(|shown| shown.channel_id != ZED_DM),
        "no notification of the DM yet: {earlier:?}"
    );
    let earlier = earlier.len();

    worlds
        .second
        .chat_script()
        .run(&ChatStep::Message {
            channel_id: ZED_DM,
            user_id: ZED,
            content: "are you there, otto?".to_owned(),
        })
        .expect("the second world plays the message");
    let client = rig
        .wait_for("the DM's unread mark on account 2's group", |client| {
            client.front == Some(first)
                && group(&rail_model(client), second).home_mentions > mentions_before
        })
        .await;
    let rail = rail_model(&client);
    assert_eq!(group(&rail, second).home_mentions, mentions_before + 1);
    assert!(!group(&rail, second).front);
    assert!(group(&rail, first).front);
    assert_eq!(
        group(&rail, first).home_mentions,
        group(&rail_model(&before), first).home_mentions,
        "account 1's group is left as it was"
    );
    // The badge is the client's, summed over the accounts.
    let client = rig
        .wait_for("the badge counts the DM", |client| {
            badge_count(client.machine.shell.badge) == badge_before + 1
        })
        .await;
    assert_eq!(client.machine.shell.badge, badge(&client.view()));

    poll("the notification", || {
        rig.shown.notifications().len() > earlier
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let shown = rig.shown.notifications().split_off(earlier);
    assert_eq!(shown.len(), 1, "one notification: {shown:?}");
    let notification = &shown[0];
    assert_eq!(notification.channel_id, ZED_DM);
    let label = account_label(&client, second).expect("account 2's label");
    assert!(
        notification.title.ends_with(&format!(" · {label}")),
        "the title names account 2: {:?}",
        notification.title
    );
    let message = notification.message_id;

    rig.shown.click(notification);
    let client = rig
        .wait_for("account 2 in front at the DM's message", |client| {
            client.front == Some(second)
                && app_of(client, second).is_some_and(|app| {
                    app.ui.selected_guild.is_none()
                        && app.ui.selected_channel == Some(ZED_DM)
                        && app
                            .messages
                            .by_channel
                            .get(&ZED_DM)
                            .is_some_and(|messages| messages.items.contains_key(&message))
                })
        })
        .await;
    assert!(
        app_of(&client, first).is_some_and(|app| app.ui.selected_channel == Some(GENERAL)),
        "account 1 stays where it was"
    );
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// What one account opens in `acc04`: its world, the other world, its user, its DM and the
/// member whose profile it opens (with the guild it is seen from).
struct Screens<'a> {
    key: AccountKey,
    world: &'a DevServer,
    other: &'a DevServer,
    user: Snowflake,
    dm: Snowflake,
    member: (Snowflake, Option<Snowflake>),
}

/// The paths of a screen's requests that must never reach the other world.
const SCREEN_PATHS: [&str; 4] = ["/channels/", "/search/", "/profile", "/guilds/"];

/// Spec §3, item 4: in each account (in front in turn) a channel, a DM, friends, search,
/// a community's settings, user settings and a profile work, and every request they make
/// goes to the account's own world with its own token; the other world sees none of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc04_every_screen_works_in_each_account() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    for screens in [
        Screens {
            key: first,
            world: &worlds.first,
            other: &worlds.second,
            user: DEMO_ID,
            dm: ADA_DM,
            member: (ADA, Some(FORKED)),
        },
        Screens {
            key: second,
            world: &worlds.second,
            other: &worlds.first,
            user: OTHER_ID,
            dm: ZED_DM,
            member: (ZED, None),
        },
    ] {
        let Screens {
            key,
            world,
            other,
            user,
            dm,
            member,
        } = screens;
        rig.bring_to_front(key).await;
        worlds.first.request_log().clear();
        worlds.second.request_log().clear();
        let own = |auth: &AuthSeen| *auth == AuthSeen::Own(user);

        // A channel.
        rig.open_general(key).await;
        let seen = requests_seen(world, &format!("/channels/{}/messages", GENERAL.0), |_| {
            true
        })
        .await;
        assert!(seen.iter().all(own), "{key} #general: {seen:?}");

        // A DM.
        rig.act(key, UserAction::SelectGuild(None)).await;
        rig.act(key, UserAction::SelectChannel(dm)).await;
        rig.wait_for(&format!("{key}'s DM"), |client| {
            app_of(client, key).is_some_and(|app| {
                app.ui.selected_guild.is_none()
                    && app.ui.selected_channel == Some(dm)
                    && app.messages.by_channel.contains_key(&dm)
            })
        })
        .await;
        let seen = requests_seen(world, &format!("/channels/{}/messages", dm.0), |_| true).await;
        assert!(seen.iter().all(own), "{key} DM: {seen:?}");

        // Friends.
        rig.act(key, UserAction::OpenFriends(FriendsTab::All)).await;
        rig.wait_for(&format!("{key}'s friends"), |client| {
            app_of(client, key).is_some_and(|app| {
                app.social.friends_tab == FriendsTab::All
                    && flaxative_core::social::friends_page(app).tab == FriendsTab::All
            })
        })
        .await;

        // Search, in the guild.
        rig.open_general(key).await;
        rig.act(
            key,
            UserAction::Search(SearchAction::Edit("hello".to_owned())),
        )
        .await;
        rig.act(key, UserAction::Search(SearchAction::Submit)).await;
        let seen = requests_seen(world, "/search/", |_| true).await;
        assert!(seen.iter().all(own), "{key} search: {seen:?}");
        rig.act(key, UserAction::Search(SearchAction::Close)).await;

        // A community's settings.
        rig.act(
            key,
            UserAction::Admin(AdminAction::OpenGuildSettings {
                guild_id: FORKED,
                tab: Some(GuildTab::Overview),
            }),
        )
        .await;
        rig.wait_for(&format!("{key}'s community settings"), |client| {
            app_of(client, key).is_some_and(|app| app.admin.guild_settings.is_some())
        })
        .await;
        rig.act(key, UserAction::Admin(AdminAction::CloseSettings))
            .await;
        rig.wait_for(&format!("{key}'s community settings closed"), |client| {
            app_of(client, key).is_some_and(|app| app.admin.guild_settings.is_none())
        })
        .await;

        // User settings.
        rig.act(key, UserAction::OpenSettings(None)).await;
        rig.wait_for(&format!("{key}'s user settings"), |client| {
            app_of(client, key).is_some_and(|app| app.ui.settings.is_some())
        })
        .await;
        rig.act(key, UserAction::CloseSettings).await;
        rig.wait_for(&format!("{key}'s user settings closed"), |client| {
            app_of(client, key).is_some_and(|app| app.ui.settings.is_none())
        })
        .await;

        // A profile.
        let (member, seen_from) = member;
        rig.act(
            key,
            UserAction::OpenProfile {
                user_id: member,
                guild_id: seen_from,
                anchor: ProfileAnchor::default(),
            },
        )
        .await;
        let seen = requests_seen(world, &format!("/users/{}/profile", member.0), |_| true).await;
        assert!(seen.iter().all(own), "{key} profile: {seen:?}");
        rig.wait_for(&format!("{key}'s profile popout"), |client| {
            app_of(client, key)
                .is_some_and(|app| flaxative_core::selectors::profile::popout(app).is_some())
        })
        .await;
        rig.act(key, UserAction::CloseProfile).await;

        // Everything went to the account's own world, with its own token or none.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let entries = world.request_log().entries();
        assert!(
            entries
                .iter()
                .all(|seen| seen.auth == AuthSeen::Own(user) || seen.auth == AuthSeen::None),
            "{key}: {entries:?}"
        );
        let leaked: Vec<_> = other
            .request_log()
            .entries()
            .into_iter()
            .filter(|seen| SCREEN_PATHS.iter().any(|part| seen.path.contains(part)))
            .collect();
        assert!(
            leaked.is_empty(),
            "{key}'s screens reached the other world: {leaked:?}"
        );
    }
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// Spec §3, item 5: joining on account 2 while account 1 is in a call leaves account 1's
/// room before account 2's is joined (never two rooms), and the call panel is shown
/// whichever account is in front: account 2's own when it is, account 2's (labelled) when
/// account 1 is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc05_voice_on_b_leaves_a_first_and_panel_stays() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    rig.bring_to_front(first).await;
    rig.join(first, hangout()).await;
    assert_eq!(rig.now().machine.voice.owner, Some(first));
    assert!(voice_panel::model(&app_of(&rig.now(), first).expect("account 1").clone()).is_some());

    rig.bring_to_front(second).await;
    rig.join(second, zed_dm()).await;
    let client = rig
        .wait_for("account 1 out of Hangout", |client| idle(client, first))
        .await;
    assert_eq!(client.machine.voice.owner, Some(second));
    assert_eq!(
        room_steps(&rig.room),
        [FIRST_ROOM_HOST, "-", "second-room"],
        "account 1's room left before account 2's joined"
    );
    assert_eq!(voice_token(&rig.room), SECOND_VOICE_TOKEN);
    assert!(rig.room.is_connected());

    // Account 2 in front: its own panel, as with one account.
    let client = rig.now();
    let (shown, app) = client.shown();
    assert_eq!(shown, second);
    let own = voice_panel::model(app).expect("account 2's own panel");
    assert_eq!(own.status, voice_panel::PanelStatus::Connected);
    assert_eq!(voice_panel::elsewhere(&client), None);

    // Account 1 in front: account 2's panel stays, with account 2's label.
    rig.bring_to_front(first).await;
    let client = rig.now();
    let (_, app) = client.shown();
    assert!(
        voice_panel::model(app).is_none(),
        "account 1 is not in voice"
    );
    let panel = voice_panel::elsewhere(&client).expect("the call's panel");
    assert_eq!(panel.status, voice_panel::PanelStatus::Connected);
    let owner = panel.owner.expect("labelled with its account");
    assert_eq!(owner.key, second);
    assert_eq!(Some(owner.label), account_label(&client, second));
    assert!(in_call(&client, second, zed_dm()), "{}", describe(&client));
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// Spec §3, item 6: "Remove account" of one account (the Accounts tab's, "Sign out" before
/// Charles's decision of 2026-11-25) removes its group, its
/// keyring entry, its `accounts/<n>/` folders in config and cache, its record and its link,
/// and nothing of the other account (its files, its draft, its token, its session).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc06_sign_out_one_removes_only_its_data() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    rig.open_general(first).await;
    rig.act(
        first,
        UserAction::ComposerEdited {
            channel_id: GENERAL,
            text: DRAFT.to_owned(),
            cursor: DRAFT.len(),
        },
    )
    .await;
    records_saved(home.path(), 2).await;
    own_files_written(home.path(), first).await;
    own_files_written(home.path(), second).await;
    poll("account 1's draft on disk", || {
        account_toml(home.path(), first).contains(DRAFT)
    })
    .await;
    live_sessions(&worlds.first, 1).await;
    live_sessions(&worlds.second, 1).await;
    let first_files = account_files(home.path(), first);
    let first_token = Some(Rig::saved_token(&tokens, &worlds.first.instance_url, DEMO_ID).await);
    Rig::saved_token(&tokens, &worlds.second.instance_url, OTHER_ID).await;
    let first_identifies = gateway_sessions_of(&worlds.first, DEMO_ID);
    rig.sign_in_answered(second).await;

    rig.send(ClientEvent::Client(ClientAction::Remove(second)))
        .await;
    let client = rig
        .wait_for("account 2 removed", |client| {
            keys(client) == [first] && client.adding.is_none()
        })
        .await;
    assert_eq!(client.front, Some(first));
    let rail = rail_model(&client);
    assert_eq!(rail.groups.len(), 1, "its group is gone");
    assert_eq!(rail.groups[0].key, first);
    // Its link: the session ends, nothing more goes to its world.
    live_sessions(&worlds.second, 0).await;
    // Its record, folders and keyring entry.
    records_saved(home.path(), 1).await;
    assert!(
        !settings_text(home.path()).contains(&OTHER_ID.0.to_string()),
        "{}",
        settings_text(home.path())
    );
    poll("account 2's folders deleted", || {
        account_files(home.path(), second).is_empty()
    })
    .await;
    let paths = Paths::under(home.path());
    assert!(
        !paths
            .config_dir
            .join(format!("accounts/{}", second.get()))
            .exists()
    );
    assert!(
        !paths
            .cache_dir
            .join(format!("accounts/{}", second.get()))
            .exists()
    );
    assert_eq!(
        Rig::token(&tokens, &worlds.second.instance_url, OTHER_ID),
        None
    );
    // The logout, sent first, may still be on its way: the log is cleared once it is in.
    poll("account 2's logout on its world", || {
        worlds
            .second
            .request_log()
            .entries()
            .iter()
            .any(|seen| seen.path == "/api/v1/auth/logout" && seen.auth == AuthSeen::Own(OTHER_ID))
    })
    .await;
    worlds.second.request_log().clear();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(worlds.second.request_log().entries(), Vec::new());

    // Nothing of account 1's.
    assert_eq!(account_files(home.path(), first), first_files);
    assert!(account_toml(home.path(), first).contains(DRAFT));
    assert_eq!(
        Rig::token(&tokens, &worlds.first.instance_url, DEMO_ID),
        first_token
    );
    assert_eq!(worlds.first.gateway().live_connections(), 1);
    assert_eq!(
        gateway_sessions_of(&worlds.first, DEMO_ID),
        first_identifies
    );
    let client = rig.now();
    assert!(app_of(&client, first).is_some_and(live));
    assert!(app_of(&client, first).is_some_and(|app| {
        app.local
            .as_ref()
            .is_some_and(|local| local.drafts.get(&GENERAL).map(String::as_str) == Some(DRAFT))
    }));
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// Spec §3, item 6, as Charles changed it on 2026-11-25: "Log out" of the last account (the
/// user settings', as today) shows the login screen of its instance, ends the server session
/// and clears the token, and keeps the account: its record and its own file with its draft,
/// as the released build kept them. "Remove this account" on that screen then leaves no
/// account, file or token behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc06_sign_out_last_shows_login() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let first = rig.first(&worlds.first.instance_url, DEMO_LOGIN).await;
    records_saved(home.path(), 1).await;
    own_files_written(home.path(), first).await;
    rig.sign_in_answered(first).await;
    rig.open_general(first).await;
    rig.act(
        first,
        UserAction::ComposerEdited {
            channel_id: GENERAL,
            text: DRAFT.to_owned(),
            cursor: DRAFT.len(),
        },
    )
    .await;
    poll("the draft on disk", || {
        account_toml(home.path(), first).contains(DRAFT)
    })
    .await;

    rig.send(ClientEvent::Front(CoreEvent::User(UserAction::Logout)))
        .await;
    let client = rig
        .wait_for("its login screen", |client| {
            keys(client) == [first]
                && client.adding.is_none()
                && matches!(client.shown().1.session.auth, Auth::LoggedOut { .. })
        })
        .await;
    let (shown, app) = client.shown();
    assert_eq!(shown, first);
    assert_eq!(app.session.instance, worlds.first.instance_url);
    assert_eq!(voice_panel::elsewhere(&client), None);
    live_sessions(&worlds.first, 0).await;
    poll("the token cleared", || {
        Rig::token(&tokens, &worlds.first.instance_url, DEMO_ID).is_none()
    })
    .await;
    assert!(settings_text(home.path()).contains("[[accounts]]"));
    assert!(
        account_toml(home.path(), first).contains(DRAFT),
        "the draft is kept"
    );

    // "Remove this account" on its login screen: the account and its data go.
    rig.send(ClientEvent::Client(ClientAction::Remove(first)))
        .await;
    rig.wait_for("the login screen of an account being added", |client| {
        client.accounts.is_empty()
            && client
                .adding
                .as_ref()
                .is_some_and(|(_, app)| matches!(app.session.auth, Auth::LoggedOut { .. }))
    })
    .await;
    poll("no account left on disk", || {
        !settings_text(home.path()).contains("[[accounts]]")
            && account_files(home.path(), first).is_empty()
    })
    .await;
    rig.handle.shutdown().await;
    assert_eq!(files(home.path()), ["config/settings.toml"]);
    only_own_tokens(&worlds.first);
}

/// Spec §3, item 7: one account's instance going down, or refusing its token, leaves the
/// other account alone, and the account's group shows how it stands (§6.4).
///
/// Down: the second world stops while the client runs (account 2 reconnects; account 1
/// keeps chatting), and stays down over a restart, where account 2's stored token cannot be
/// checked: its group shows `Unreachable`, account 1 signs in again and chats. Rejected: the
/// second world ends account 2's session; its group shows `Rejected` with only its home
/// button, and account 1, its token, its session and its chat are untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc07_instance_down_or_token_rejected_is_isolated() {
    // ---- The second world down.
    let down = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &down.first);
    let (first, second) = rig.two_accounts(&down).await;
    rig.bring_to_front(first).await;
    rig.open_general(first).await;
    records_saved(home.path(), 2).await;
    live_sessions(&down.first, 1).await;
    let identified = gateway_sessions_of(&down.first, DEMO_ID);
    let DevWorlds {
        first: first_world,
        second: second_world,
    } = down;
    second_world.gateway().drop_connections(false);
    drop(second_world);
    rig.wait_for("account 2 no longer online", |client| {
        health_of(client, second) != Some(AccountHealth::Online)
    })
    .await;
    rig.say(first, &first_world, DEMO_ID, "still here").await;
    let client = rig.now();
    assert!(app_of(&client, first).is_some_and(live));
    assert_eq!(health_of(&client, first), Some(AccountHealth::Online));
    assert_eq!(gateway_sessions_of(&first_world, DEMO_ID), identified);
    rig.handle.shutdown().await;

    // The restart with the second world still down.
    let rig = Rig::start(home.path(), &tokens, &first_world);
    let client = rig
        .wait_for("account 2 unreachable, account 1 live", |client| {
            health_of(client, second) == Some(AccountHealth::Unreachable)
                && app_of(client, first).is_some_and(live)
        })
        .await;
    assert_eq!(keys(&client), [first, second]);
    assert_eq!(health_of(&client, first), Some(AccountHealth::Online));
    rig.open_general(first).await;
    rig.say(first, &first_world, DEMO_ID, "still here after the restart")
        .await;
    assert_eq!(
        health_of(&rig.now(), second),
        Some(AccountHealth::Unreachable),
        "{}",
        describe(&rig.now())
    );
    rig.handle.shutdown().await;
    only_own_tokens(&first_world);
    drop(first_world);

    // ---- The second world refuses account 2's token.
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    rig.bring_to_front(first).await;
    rig.open_general(first).await;
    live_sessions(&worlds.first, 1).await;
    let identified = gateway_sessions_of(&worlds.first, DEMO_ID);
    let first_token = Some(Rig::saved_token(&tokens, &worlds.first.instance_url, DEMO_ID).await);
    let revoked = fluxer_api::ApiClient::new(worlds.second.instance_url.clone(), uuid::Uuid::nil())
        .with_token(SecretString::from(
            Rig::saved_token(&tokens, &worlds.second.instance_url, OTHER_ID).await,
        ));
    revoked.logout().await.expect("the session ends");
    worlds.second.gateway().drop_connections(false);
    let client = rig
        .wait_for("account 2 rejected", |client| {
            health_of(client, second) == Some(AccountHealth::Rejected)
        })
        .await;
    assert_eq!(keys(&client), [first, second], "account 2 stays listed");
    let rail = rail_model(&client);
    let rejected = group(&rail, second);
    assert!(
        rejected.guilds.is_empty() && rejected.rail_dms.is_empty(),
        "only its home button: {rejected:?}"
    );
    assert_eq!(client.front, Some(first));
    rig.say(first, &worlds.first, DEMO_ID, "untouched").await;
    let client = rig.now();
    assert!(app_of(&client, first).is_some_and(live));
    assert_eq!(health_of(&client, first), Some(AccountHealth::Online));
    assert_eq!(gateway_sessions_of(&worlds.first, DEMO_ID), identified);
    assert_eq!(worlds.first.gateway().live_connections(), 1);
    assert_eq!(
        Rig::token(&tokens, &worlds.first.instance_url, DEMO_ID),
        first_token
    );
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    assert!(
        worlds
            .second
            .request_log()
            .entries()
            .iter()
            .all(|seen| seen.auth != AuthSeen::Foreign),
        "the second world saw the first world's token"
    );
}

/// Spec §3, item 8: restarted (the tray's "Restart") while in a call on account 2 with
/// account 2 in front: every account is signed in again, account 2 is in front, and the
/// call is joined again on account 2, never on account 1.
///
/// Account 2 is the second login on the first world (`demo2`) and its call "Hangout": the
/// second world has no voice channel, and a DM call is joined again only once the server
/// announces it again, which the devserver does not once the client has left it. Account 1
/// (`demo`, on the same world) sees the same "Hangout" with the same ids, so a rejoin on
/// the wrong account would show; account 3 (`other`, second world) is the other instance.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc08_restart_restores_accounts_front_and_call() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let tokens = Arc::new(MemoryTokenStore::new());
    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let first = rig.first(&worlds.first.instance_url, DEMO_LOGIN).await;
    let second = rig.add(&worlds.first.instance_url, SECOND_LOGIN).await;
    let third = rig.add(&worlds.second.instance_url, OTHER_LOGIN).await;
    rig.bring_to_front(second).await;
    rig.join(second, hangout()).await;
    let client = rig.now();
    assert_eq!(client.machine.voice.owner, Some(second));
    assert!(idle(&client, first) && idle(&client, third));
    records_saved(home.path(), 3).await;
    poll("account 2 in front on disk", || {
        settings_text(home.path()).contains(&format!("front = {}", second.get()))
    })
    .await;
    rig.send(ClientEvent::Front(CoreEvent::User(UserAction::Shell(
        ShellAction::Tray(TrayAction::Restart),
    ))))
    .await;
    poll("the relaunch", || {
        !rig.relaunched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    })
    .await;
    let on_disk = rig
        .relaunched
        .lock()
        .unwrap_or_else(PoisonError::into_inner)[0]
        .clone();
    let intent = on_disk
        .find("[rejoin_voice]")
        .map(|at| on_disk[at..].to_owned())
        .unwrap_or_else(|| panic!("no rejoin intent at the relaunch:\n{on_disk}"));
    assert!(
        intent.contains(&format!("channel_id = \"{}\"", HANGOUT.0)),
        "{intent}"
    );
    assert!(
        intent.contains(&format!("user_id = \"{}\"", DEMO2_ID.0)),
        "{intent}"
    );
    assert!(rig.handle.stopped_on_request(), "the restart stopped it");
    rig.handle.shutdown().await;
    let identified = (
        gateway_sessions_of(&worlds.first, DEMO_ID),
        gateway_sessions_of(&worlds.first, DEMO2_ID),
        gateway_sessions_of(&worlds.second, OTHER_ID),
    );

    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let client = rig
        .wait_for("all signed in, account 2 back in Hangout", |client| {
            [first, second, third]
                .into_iter()
                .all(|key| app_of(client, key).is_some_and(live))
                && in_call(client, second, hangout())
        })
        .await;
    assert_eq!(keys(&client), [first, second, third]);
    assert_eq!(client.front, Some(second), "the same account in front");
    assert!(client.adding.is_none());
    assert_eq!(client.machine.voice.owner, Some(second));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let client = rig.now();
    assert!(idle(&client, first), "{}", describe(&client));
    assert!(idle(&client, third), "{}", describe(&client));
    assert_eq!(room_steps(&rig.room), [FIRST_ROOM_HOST], "one room, once");
    // Each signed in again on its own world, with its stored token: one new session each.
    assert_eq!(
        gateway_sessions_of(&worlds.first, DEMO_ID),
        identified.0 + 1
    );
    assert_eq!(
        gateway_sessions_of(&worlds.first, DEMO2_ID),
        identified.1 + 1
    );
    assert_eq!(
        gateway_sessions_of(&worlds.second, OTHER_ID),
        identified.2 + 1
    );
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// Spec §3, item 9 and §10.4: `fixtures/upgrade/one_account` (a one-account install from
/// before, with its cache and its token under the instance's host) starts signed in, with
/// its drafts and its last channel, its files moved to `accounts/1/`, and its token moved
/// under `host#id`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc09_upgrade_from_recorded_one_account_install() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let instance = worlds.first.instance_url.clone();
    let paths = Paths::under(home.path());
    std::fs::create_dir_all(&paths.config_dir).expect("config dir");
    let text = std::fs::read_to_string(fixtures().join("upgrade/one_account/settings.toml"))
        .expect("the fixture");
    // Without the rejoin intent: the upgrade is the point here, not a call.
    let rejoin = text.find("[rejoin_voice]").expect("the rejoin table");
    let after = text[rejoin..]
        .find("\n[")
        .map_or(text.len(), |at| rejoin + at + 1);
    let text = format!("{}{}", &text[..rejoin], &text[after..])
        .replace("127.0.0.1:4567", &host_port(&instance));
    std::fs::write(paths.config_dir.join("settings.toml"), text).expect("the settings");
    let frame = json("gateway/ready.json");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("READY");
    Cache::open(&paths).put_ready(&ready).expect("the cache");
    let token = json("rest/login_ok.json")["token"]
        .as_str()
        .expect("a token")
        .to_owned();
    let tokens = Arc::new(MemoryTokenStore::new());
    tokens.insert(&host_entry(&instance), SecretString::from(token.clone()));

    let rig = Rig::start(home.path(), &tokens, &worlds.first);
    let client = rig
        .wait_for("the upgraded account signed in", |client| {
            client.accounts.len() == 1 && client.accounts.iter().all(|(_, app)| live(app))
        })
        .await;
    let (key, app) = client.accounts[0].clone();
    assert_eq!(key, AccountKey::FIRST);
    assert_eq!(client.front, Some(key));
    assert_eq!(app.session.user().map(|user| user.id), Some(DEMO_ID));
    let local = app.local.as_ref().expect("its settings");
    assert_eq!(local.drafts.len(), 2, "both drafts");
    assert_eq!(local.drafts.get(&GENERAL).map(String::as_str), Some(DRAFT));
    assert_eq!(
        local
            .navigation
            .last_location
            .as_ref()
            .and_then(|place| place.channel_id),
        Some(GENERAL),
        "the last channel"
    );
    assert!(!rail_model(&client).grouped());
    rig.handle.shutdown().await;

    assert_eq!(
        stored(&tokens, &entry(&instance, DEMO_ID)).as_deref(),
        Some(token.as_str()),
        "the token under host#id"
    );
    assert_eq!(stored(&tokens, &host_entry(&instance)), None);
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
    assert!(account_toml(home.path(), key).contains(DRAFT));
    only_own_tokens(&worlds.first);
    assert!(worlds.second.request_log().entries().is_empty());
}

/// Every file under `dir`, read as text.
fn texts_under(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(texts_under(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            out.push((path, String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
    out
}

/// Spec §3, item 10 and §11: over a whole session of three accounts on two worlds (sign in,
/// `READY`, open a channel, send a message, a DM, sign one out, restart), no token is in the
/// client's log (of every test of this binary so far), in the `--record` output, or in the
/// `Debug` of any snapshot; and every request each world saw carried that world's own token
/// of one of its users, or none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acc10_no_token_anywhere() {
    let worlds = worlds();
    let home = tempfile::tempdir().expect("temp dir");
    let record = home.path().join("record");
    let tokens = Arc::new(MemoryTokenStore::new());
    let mut debug = Vec::new();
    let rig = Rig::start_recording(home.path(), &tokens, &worlds.first, Some(record.clone()));
    let first = rig.first(&worlds.first.instance_url, DEMO_LOGIN).await;
    let second = rig.add(&worlds.second.instance_url, OTHER_LOGIN).await;
    let third = rig.add(&worlds.first.instance_url, SECOND_LOGIN).await;
    let mut session_tokens = vec![
        Rig::saved_token(&tokens, &worlds.first.instance_url, DEMO_ID).await,
        Rig::saved_token(&tokens, &worlds.second.instance_url, OTHER_ID).await,
        Rig::saved_token(&tokens, &worlds.first.instance_url, DEMO2_ID).await,
    ];
    for (key, world, user) in [
        (first, &worlds.first, DEMO_ID),
        (second, &worlds.second, OTHER_ID),
        (third, &worlds.first, DEMO2_ID),
    ] {
        rig.bring_to_front(key).await;
        rig.open_general(key).await;
        rig.say(key, world, user, "no secrets here").await;
        debug.push(rig.now());
    }
    worlds
        .second
        .chat_script()
        .run(&ChatStep::Message {
            channel_id: ZED_DM,
            user_id: ZED,
            content: "psst".to_owned(),
        })
        .expect("the second world plays the message");
    poll("the DM's notification", || {
        !rig.shown.notifications().is_empty()
    })
    .await;
    rig.send(ClientEvent::Client(ClientAction::Remove(third)))
        .await;
    debug.push(
        rig.wait_for("account 3 removed", |client| client.accounts.len() == 2)
            .await,
    );
    records_saved(home.path(), 2).await;
    rig.handle.shutdown().await;

    let rig = Rig::start_recording(home.path(), &tokens, &worlds.first, Some(record.clone()));
    debug.push(
        rig.wait_for("both accounts back", |client| {
            app_of(client, first).is_some_and(live) && app_of(client, second).is_some_and(live)
        })
        .await,
    );
    rig.handle.shutdown().await;

    // The tokens of the run: what was stored, and the worlds' own login answers.
    for path in [
        "rest/login_ok.json",
        "rest/login_ok_demo2.json",
        "worlds/second/login_ok.json",
    ] {
        session_tokens.push(json(path)["token"].as_str().expect("a token").to_owned());
    }
    session_tokens.sort();
    session_tokens.dedup();
    assert!(session_tokens.iter().all(|token| token.len() >= 8));

    let log = captured_log().text();
    assert!(log.contains("account=a2"), "the log is captured");
    let recorded = texts_under(&record);
    assert!(!recorded.is_empty(), "the session was recorded");
    let snapshots: Vec<String> = debug
        .iter()
        .flat_map(|client| {
            std::iter::once(format!("{client:?} {:?}", client.machine)).chain(
                client
                    .accounts
                    .iter()
                    .chain(client.adding.as_ref())
                    .map(|(key, app)| format!("{key}: {app:?}")),
            )
        })
        .collect();
    for token in &session_tokens {
        assert!(!log.contains(token.as_str()), "the log shows a token");
        for (path, text) in &recorded {
            assert!(
                !text.contains(token.as_str()),
                "the recording {} shows a token",
                path.display()
            );
        }
        for text in &snapshots {
            assert!(
                !text.contains(token.as_str()),
                "a snapshot's Debug shows a token"
            );
        }
    }
    for world in [&worlds.first, &worlds.second] {
        let entries = world.request_log().entries();
        assert!(
            entries
                .iter()
                .all(|seen| !matches!(seen.auth, AuthSeen::Foreign | AuthSeen::Unknown)),
            "{}: {entries:?}",
            world.instance_url
        );
    }
    for seen in worlds.second.request_log().entries() {
        if let AuthSeen::Own(user) = seen.auth {
            assert_eq!(user, OTHER_ID, "{seen:?}");
        }
    }
    for seen in worlds.first.request_log().entries() {
        if let AuthSeen::Own(user) = seen.auth {
            assert!(user == DEMO_ID || user == DEMO2_ID, "{seen:?}");
        }
    }
}
