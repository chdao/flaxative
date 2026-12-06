//! The runtime across accounts, live (multi-instance plan, Task 29; spec §7, §8, §11): one
//! call for the client, its tokens and op 4 the owner's; a notification's click brings its own
//! account forward; the video players fetch from every account's media origins and an
//! account's expired media URL is re-signed with that account's token only; a rejected token
//! or a world that goes down leaves the other account and its call alone.
//!
//! The worlds are the devserver's `multi` (`DevWorlds`: `127.0.0.1` and `localhost`, other
//! ports). Account 1 is `demo` on the first world, account 2 `other` on the second (in front
//! once added). The voice room is the scripted `FakeRoom`, the sound devices the virtual
//! `NullHost`; the notifier and the image cache are fakes. Tokens stay in a
//! `MemoryTokenStore`: nothing here names the live instance or touches the desktop.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use flaxative::{ClientSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::chat::{VideoError, VideoState, VideoTarget};
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::video_player;
use flaxative_core::voice::{VoiceConnection, VoiceTarget};
use flaxative_core::{
    AccountKey, App, Auth, ClientAction, ClientEvent, CoreEvent, Notification, UserAction,
};
use flaxative_platform::{
    MemoryTokenStore, NotificationIcon, Notifier, OnClick, Paths, TokenStore,
};
use flaxative_ui::images::{ImageError, ImageLoader, LoadedImage};
use flaxative_voice::{FakeCall, FakeRoom, FakeRoomControl};
use fluxer_devserver::{AuthSeen, DEMO_LOGIN, DEMO_PASSWORD, DevServer, DevWorlds, OTHER_LOGIN};
use fluxer_proto::{GatewayEvent, Message, Snowflake, Timestamp};
use futures_util::future::BoxFuture;
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tokio::sync::{mpsc, watch};
use url::Url;

/// "Forked" on the first world, "Elsewhere" on the second: one id, two guilds.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// `#general` of "Forked", `#lobby` of "Elsewhere".
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The voice channel "Hangout" of "Forked" (first world).
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The DM of `other` ("otto") with "zed" on the second world.
const ZED_DM: Snowflake = Snowflake(1_554_296_065_299_914_752);
/// The users `demo` and `other` sign in as.
const DEMO_ID: Snowflake = Snowflake(1_554_240_000_000_000_001);
const OTHER_ID: Snowflake = Snowflake(1_554_290_000_000_000_001);
/// Members who write: "ada" of "Forked", "zed" of "Elsewhere".
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const ZED: Snowflake = Snowflake(1_554_290_000_000_000_002);
/// What the first world's `VOICE_SERVER_UPDATE` names (the devserver's defaults).
const FIRST_ROOM_HOST: &str = "room";
const FIRST_VOICE_TOKEN: &str = "dev";
/// What the second world's names (set by the tests that call there).
const SECOND_ROOM: &str = "fake://second-room";
const SECOND_VOICE_TOKEN: &str = "second-world-voice-token";
const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn worlds() -> DevWorlds {
    let worlds = DevWorlds::spawn(&fixtures(), "multi");
    worlds
        .second
        .voice_script()
        .set_media_server(SECOND_ROOM, SECOND_VOICE_TOKEN);
    worlds
}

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

/// The client, with its tokens in `tokens`, starting on `first`.
struct Rig {
    /// The UI's queue: the runtime stops when nobody holds it.
    _events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    room: FakeRoomControl,
    shown: Arc<Shown>,
    tokens: Arc<MemoryTokenStore>,
    _home: tempfile::TempDir,
}

impl Rig {
    fn start(first: &DevServer) -> Self {
        let home = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let (room, room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let shown = Arc::new(Shown::default());
        let config = Config {
            update_feed_base: Some(first.update_feed().feed_base()),
            audio_null: true,
            ..Config::default()
        };
        let notifier = Arc::clone(&shown);
        let (events, _applied, handle) = Runtime::new(config, Paths::under(home.path()))
            .with_default_instance(first.instance_url.clone())
            .with_token_store(Arc::clone(&tokens) as Arc<dyn TokenStore>)
            .with_clock(Clock::Fixed(
                Timestamp::from_unix_millis(1_763_100_000_000).expect("a timestamp"),
            ))
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .with_images(Arc::new(NoImages))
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
            tokens,
            _home: home,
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

    /// `demo` on the first world (account 1), then `other` on the second (account 2, in
    /// front).
    async fn two_accounts(&self, worlds: &DevWorlds) -> (AccountKey, AccountKey) {
        let client = self
            .wait_for("the login screen", |client| {
                client.accounts.is_empty() && client.adding.is_some()
            })
            .await;
        let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
        let first = self
            .sign_in(adding, &worlds.first.instance_url, DEMO_LOGIN)
            .await;
        self.send(ClientEvent::Client(ClientAction::StartAdding {
            instance: Some(worlds.second.instance_url.clone()),
        }))
        .await;
        let client = self
            .wait_for("an account being added", |client| client.adding.is_some())
            .await;
        let adding = client.adding.as_ref().map(|(key, _)| *key).expect("adding");
        let second = self
            .sign_in(adding, &worlds.second.instance_url, OTHER_LOGIN)
            .await;
        let client = self.now();
        assert_eq!(
            client.front,
            Some(second),
            "the account added last is in front"
        );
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

    /// Account 1 joins "Hangout" on the first world; returns once its room is joined.
    async fn first_joins_hangout(&self, first: AccountKey) {
        self.act(
            first,
            UserAction::JoinVoice {
                guild_id: Some(FORKED),
                channel_id: HANGOUT,
            },
        )
        .await;
        self.wait_for("account 1 in Hangout", |client| {
            in_call(client, first, hangout())
        })
        .await;
    }

    /// Account 2 joins its DM's call on the second world; returns once its room is joined.
    async fn second_joins_its_dm(&self, second: AccountKey) {
        self.act(
            second,
            UserAction::JoinVoice {
                guild_id: None,
                channel_id: ZED_DM,
            },
        )
        .await;
        self.wait_for("account 2 in its DM's call", |client| {
            in_call(client, second, zed_dm())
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

    /// Gives account `key` a new message in `#general`, as its gateway would.
    async fn message(&self, key: AccountKey, message: Message) {
        let id = message.id;
        let channel = message.channel_id;
        self.send(ClientEvent::Account(
            key,
            CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(message))),
        ))
        .await;
        self.wait_for(&format!("{key} has message {}", id.0), |client| {
            app_of(client, key).is_some_and(|app| {
                app.messages
                    .by_channel
                    .get(&channel)
                    .is_some_and(|messages| messages.items.contains_key(&id))
            })
        })
        .await;
    }

    /// Account `key` plays the video of `message` and waits until it plays or fails.
    async fn play(&self, key: AccountKey, message: Snowflake) -> VideoState {
        let target = video_target(message);
        self.act(key, UserAction::PlayVideo(target)).await;
        let client = self
            .wait_for(&format!("{key}'s video plays or fails"), |client| {
                app_of(client, key)
                    .and_then(|app| video_player(app, &target))
                    .is_some_and(|player| {
                        matches!(player.state, VideoState::Playing | VideoState::Failed(_))
                    })
            })
            .await;
        app_of(&client, key)
            .and_then(|app| video_player(app, &target))
            .map(|player| player.state)
            .expect("a player")
    }

    /// The token stored for `user` on `instance`, once it is filed under the user: the worker
    /// moves it there from the host's entry just after the login, so this waits for it.
    async fn token(&self, instance: &Url, user: Snowflake) -> SecretString {
        let entry = format!(
            "http://{}:{}#{}",
            instance.host_str().expect("a host"),
            instance.port().expect("a port"),
            user.0
        );
        for _ in 0..600 {
            if let Some(token) = self.tokens.load(&entry).expect("the memory store") {
                return token;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no token was stored under the user's entry within 30 s");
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

/// Keys, the front and each account's session and call, for a failure's message (no names,
/// no tokens).
fn describe(client: &ClientSnapshot) -> String {
    let state = |app: &App| {
        format!(
            "{} stale={} voice={:?}",
            match &app.session.auth {
                Auth::LoggedIn { .. } => "logged in",
                Auth::LoggedOut { .. } => "logged out",
                _ => "signing in",
            },
            app.stale,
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
        client.adding.as_ref().map(|(key, _)| *key),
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

/// Signed in, not the cached store, the fixture's guild there.
fn live(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
        && !app.stale
        && app.guilds.by_id.contains_key(&FORKED)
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

/// Waits until `world` saw a request whose path contains `part`; returns their tokens.
async fn requests_seen(world: &DevServer, part: &str) -> Vec<AuthSeen> {
    for _ in 0..600 {
        let seen = requests(world, part);
        if !seen.is_empty() {
            return seen;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} never saw {part}", world.instance_url);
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

fn user(id: Snowflake, name: &str) -> serde_json::Value {
    json!({
        "id": id.0.to_string(),
        "username": name,
        "discriminator": "0000",
        "global_name": null,
        "avatar": null,
        "flags": 0,
    })
}

/// A message in `#general` by `author`, mentioning `mentioned`.
fn mention(id: Snowflake, author: serde_json::Value, mentioned: serde_json::Value) -> Message {
    serde_json::from_value(json!({
        "id": id.0.to_string(),
        "channel_id": GENERAL.0.to_string(),
        "author": author,
        "type": 0,
        "flags": 0,
        "content": "are you there?",
        "timestamp": "2026-11-25T10:00:00.000Z",
        "mentions": [mentioned],
        "attachments": [],
        "embeds": [],
    }))
    .expect("a message")
}

/// The attachment id of every video message here.
const VIDEO_ATTACHMENT: Snowflake = Snowflake(1_554_262_000_000_000_900);

fn video_target(message: Snowflake) -> VideoTarget {
    VideoTarget::Attachment {
        message_id: message,
        attachment_id: VIDEO_ATTACHMENT,
    }
}

/// A message in `#general` with a video attachment served at `origin`'s media route; with
/// `expired`, its signature has run out (the media route answers 404 until it is re-signed).
fn video_message(id: Snowflake, origin: &Url, expired: bool) -> Message {
    let mut url = origin
        .join(&format!(
            "media/attachments/{}/{}/composer.mp4",
            GENERAL.0, VIDEO_ATTACHMENT.0
        ))
        .expect("a URL");
    if expired {
        url.set_query(Some("ex=00000001&is=00000000&hm=5ecre7"));
    }
    serde_json::from_value(json!({
        "id": id.0.to_string(),
        "channel_id": GENERAL.0.to_string(),
        "author": user(ADA, "ada"),
        "type": 0,
        "flags": 0,
        "content": "the clip",
        "timestamp": "2026-11-25T10:00:00.000Z",
        "mentions": [],
        "attachments": [{
            "id": VIDEO_ATTACHMENT.0.to_string(),
            "filename": "composer.mp4",
            "content_type": "video/mp4",
            "size": 3_481_220,
            "url": url.as_str(),
            "proxy_url": url.as_str(),
            "width": 1280,
            "height": 720,
            "duration": 12,
            "flags": 0,
        }],
        "embeds": [],
    }))
    .expect("a message")
}

/// Spec §8: a call on account 2 joins with the second world's voice token and endpoint, its
/// op 4 goes through account 2's gateway (only the second world knows the DM, and only its
/// answer names that room), and the client's one call is account 2's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn call_on_b_uses_bs_voice_token_and_gateway() {
    let worlds = worlds();
    let rig = Rig::start(&worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    rig.second_joins_its_dm(second).await;

    let client = rig.now();
    assert_eq!(client.machine.voice.owner, Some(second));
    assert!(idle(&client, first), "{}", describe(&client));
    assert_eq!(room_steps(&rig.room), ["second-room"]);
    assert_eq!(voice_token(&rig.room), SECOND_VOICE_TOKEN);
    assert!(rig.room.is_connected());

    // Mute goes to the call's account, whichever is in front.
    rig.bring_to_front(first).await;
    rig.send(ClientEvent::Front(CoreEvent::User(
        UserAction::ToggleSelfMute,
    )))
    .await;
    rig.wait_for("the microphone muted in the call", |client| {
        client.machine.voice.local.self_mute
    })
    .await;
    let client = rig.now();
    assert!(in_call(&client, second, zed_dm()), "{}", describe(&client));
    assert!(idle(&client, first));
    for _ in 0..200 {
        if rig.room.mic_muted() == Some(true) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(rig.room.mic_muted(), Some(true));
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// A log writer into a buffer of one test.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn lines(&self) -> Vec<String> {
        let bytes = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        String::from_utf8_lossy(&bytes)
            .lines()
            .map(str::to_owned)
            .collect()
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

/// Spec §8, plan Review Focus 5: joining on account 2 while account 1 is in a call first
/// sends account 1's op 4 without a channel, then account 2's join; the room of account 1 is
/// left before account 2's is joined, and never are two rooms up.
///
/// On the test's own thread (a current-thread runtime), so that the log the executor writes
/// is this test's alone: the op 4s go out on two gateways, so their order is the order the
/// executor handed them over in, which its voice lifecycle log records with each account.
#[tokio::test]
async fn moving_the_call_from_a_to_b_sends_null_on_a_first() {
    let log = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .with_ansi(false)
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "info,fluxer_devserver=off,tower_http=off",
        ))
        .finish();
    // A second live dispatcher: with only one, `tracing-core` asks a thread that is first to
    // reach a log line (another test's) for its own dispatcher alone, which has no
    // subscriber, and that line stays off for this one too. With two, every live dispatcher
    // is asked.
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let _log = tracing::subscriber::set_default(subscriber);

    let worlds = worlds();
    let rig = Rig::start(&worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    rig.first_joins_hangout(first).await;
    assert_eq!(voice_token(&rig.room), FIRST_VOICE_TOKEN);
    assert_eq!(rig.now().machine.voice.owner, Some(first));

    rig.second_joins_its_dm(second).await;
    let client = rig
        .wait_for("account 1 out of Hangout", |client| idle(client, first))
        .await;
    assert_eq!(client.machine.voice.owner, Some(second));
    assert_eq!(voice_token(&rig.room), SECOND_VOICE_TOKEN);
    assert_eq!(room_steps(&rig.room), [FIRST_ROOM_HOST, "-", "second-room"]);
    rig.handle.shutdown().await;

    let lines = log.lines();
    let op4 = |account: &str, channel: &str| {
        lines.iter().position(|line| {
            line.contains("voice: voice state sent (op 4)")
                && line.contains(&format!("account={account}"))
                && line.contains(&format!("channel={channel}"))
        })
    };
    let first_joined = op4(&first.to_string(), &format!("\"{}\"", HANGOUT.0));
    let first_left = op4(&first.to_string(), "null");
    let second_joined = op4(&second.to_string(), &format!("\"{}\"", ZED_DM.0));
    let shown = lines
        .iter()
        .filter(|line| line.contains("op 4") || line.contains("room "))
        .cloned()
        .collect::<Vec<_>>();
    assert!(first_joined.is_some(), "{shown:#?}");
    assert!(
        first_left.is_some_and(|left| first_joined < Some(left)),
        "{shown:#?}"
    );
    assert!(
        second_joined.is_some_and(|joined| first_left < Some(joined)),
        "{shown:#?}"
    );
    // Each op 4 went to its own world, with its own token.
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// Spec §7, plan Review Focus 1: a click on the notification of a background account brings
/// that account forward at the message; the other account, whose channel and message have
/// the same ids, is left as it was, and a click on its own notification brings it back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn notification_click_fronts_the_right_account() {
    let worlds = worlds();
    let rig = Rig::start(&worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    // Account 1 in front, on its DM list; account 2 on its DM list too.
    for key in [second, first] {
        rig.act(key, UserAction::SelectGuild(None)).await;
    }
    rig.bring_to_front(first).await;
    rig.wait_for("both accounts on their DM lists", |client| {
        [first, second]
            .into_iter()
            .all(|key| app_of(client, key).is_some_and(|app| app.ui.selected_guild.is_none()))
    })
    .await;

    // One message id, one channel id, on both accounts: zed mentions otto on the second
    // world, ada mentions the demo user on the first.
    let id = Snowflake(1_554_262_000_000_000_501);
    rig.send(ClientEvent::Account(
        second,
        CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(mention(
            id,
            user(ZED, "zed"),
            user(OTHER_ID, "otto"),
        )))),
    ))
    .await;
    rig.send(ClientEvent::Account(
        first,
        CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(mention(
            id,
            user(ADA, "ada"),
            user(DEMO_ID, "charlie"),
        )))),
    ))
    .await;
    for _ in 0..600 {
        if rig.shown.notifications().len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let shown = rig.shown.notifications();
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert!(
        shown
            .iter()
            .all(|notification| notification.channel_id == GENERAL && notification.message_id == id)
    );
    // With several accounts each title names its account: the two differ.
    assert_ne!(shown[0].title, shown[1].title);
    assert!(
        shown
            .iter()
            .all(|notification| notification.title.contains(" · "))
    );

    // The second account's notification: it comes forward at its `#lobby`.
    rig.shown.click(&shown[0]);
    let client = rig
        .wait_for("account 2 in front at the message", |client| {
            client.front == Some(second)
                && app_of(client, second).is_some_and(|app| {
                    app.ui.selected_guild == Some(FORKED)
                        && app.ui.selected_channel == Some(GENERAL)
                })
        })
        .await;
    assert!(
        app_of(&client, first).is_some_and(|app| app.ui.selected_guild.is_none()),
        "account 1 stays on its DM list"
    );

    // The first account's: it comes back, at its own `#general`.
    rig.shown.click(&shown[1]);
    rig.wait_for("account 1 in front at the message", |client| {
        client.front == Some(first)
            && app_of(client, first).is_some_and(|app| {
                app.ui.selected_guild == Some(FORKED) && app.ui.selected_channel == Some(GENERAL)
            })
    })
    .await;
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// Spec §11: an expired media URL of an account is re-signed on its own instance with its
/// own token; the media itself is fetched without a token; nothing goes to the other world.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn media_request_of_a_carries_only_as_token() {
    let worlds = worlds();
    let rig = Rig::start(&worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    for (key, world, other, user_id, id) in [
        (
            second,
            &worlds.second,
            &worlds.first,
            OTHER_ID,
            Snowflake(1_554_262_000_000_000_601),
        ),
        (
            first,
            &worlds.first,
            &worlds.second,
            DEMO_ID,
            Snowflake(1_554_262_000_000_000_602),
        ),
    ] {
        rig.bring_to_front(key).await;
        rig.open_general(key).await;
        rig.message(key, video_message(id, &world.instance_url, true))
            .await;
        worlds.first.request_log().clear();
        worlds.second.request_log().clear();
        let state = rig.play(key, id).await;
        assert!(
            !matches!(state, VideoState::Failed(VideoError::Unsupported)),
            "{key}: {state:?}"
        );
        assert_eq!(
            requests_seen(world, "/attachments/refresh-urls").await,
            [AuthSeen::Own(user_id)],
            "{key} re-signs on its own instance with its own token"
        );
        assert!(
            requests(world, "/media/attachments/")
                .iter()
                .all(|auth| *auth == AuthSeen::None),
            "{key}: the media is fetched without a token"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            requests(other, "/attachments/").is_empty(),
            "{key}'s media reached the other world"
        );
    }
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// Spec §5.3: the players fetch from every account's media origins (their union), from no
/// other origin (the second world's port on the first world's host is another origin), and
/// from an account's origins only while it is signed in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn players_allow_the_union_of_origins() {
    let worlds = worlds();
    let rig = Rig::start(&worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    let second_port = worlds.second.instance_url.port().expect("a port");
    let elsewhere: Url = format!("http://127.0.0.1:{second_port}/")
        .parse()
        .expect("a URL");

    rig.open_general(second).await;
    let id = Snowflake(1_554_262_000_000_000_701);
    rig.message(
        second,
        video_message(id, &worlds.second.instance_url, false),
    )
    .await;
    assert_eq!(rig.play(second, id).await, VideoState::Playing);

    rig.bring_to_front(first).await;
    rig.open_general(first).await;
    let id = Snowflake(1_554_262_000_000_000_702);
    rig.message(first, video_message(id, &worlds.first.instance_url, false))
        .await;
    assert_eq!(rig.play(first, id).await, VideoState::Playing);
    let id = Snowflake(1_554_262_000_000_000_703);
    rig.message(first, video_message(id, &elsewhere, false))
        .await;
    assert_eq!(
        rig.play(first, id).await,
        VideoState::Failed(VideoError::Unsupported)
    );

    // Without account 2, its world's origins leave the union.
    rig.sign_in_answered(second).await;
    rig.send(ClientEvent::Client(ClientAction::Remove(second)))
        .await;
    rig.wait_for("account 2 removed", |client| client.accounts.len() == 1)
        .await;
    let id = Snowflake(1_554_262_000_000_000_704);
    rig.message(first, video_message(id, &worlds.second.instance_url, false))
        .await;
    assert_eq!(
        rig.play(first, id).await,
        VideoState::Failed(VideoError::Unsupported)
    );
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}

/// Plan Review Focus 4: the second world ends account 2's session (its token is refused
/// from then on). Account 2 is signed out; account 1, its gateway, its token and its call go
/// on untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rejected_token_on_b_keeps_a_and_its_call() {
    let worlds = worlds();
    let rig = Rig::start(&worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    rig.first_joins_hangout(first).await;
    live_sessions(&worlds.first, 1).await;
    let identified = worlds.first.gateway().identifies();
    let first_token = rig.token(&worlds.first.instance_url, DEMO_ID).await;
    let room_before = room_steps(&rig.room);

    // The second world revokes the session, then drops its connection: the client's next
    // IDENTIFY with the old token is refused.
    let revoked = fluxer_api::ApiClient::new(worlds.second.instance_url.clone(), uuid::Uuid::nil())
        .with_token(rig.token(&worlds.second.instance_url, OTHER_ID).await);
    revoked.logout().await.expect("the session ends");
    worlds.second.gateway().drop_connections(false);
    let client = rig
        .wait_for("account 2 signed out", |client| {
            app_of(client, second)
                .is_some_and(|app| !matches!(app.session.auth, Auth::LoggedIn { .. }))
        })
        .await;
    assert_eq!(client.accounts.len(), 2, "account 2 stays listed");
    assert!(in_call(&client, first, hangout()), "{}", describe(&client));
    assert_eq!(client.machine.voice.owner, Some(first));
    tokio::time::sleep(Duration::from_millis(500)).await;

    let client = rig.now();
    assert!(app_of(&client, first).is_some_and(live));
    assert!(in_call(&client, first, hangout()), "{}", describe(&client));
    assert!(rig.room.is_connected());
    assert_eq!(room_steps(&rig.room), room_before, "the room is left alone");
    assert_eq!(voice_token(&rig.room), FIRST_VOICE_TOKEN);
    assert_eq!(worlds.first.gateway().identifies(), identified);
    assert_eq!(worlds.first.gateway().live_connections(), 1);
    assert_eq!(
        rig.token(&worlds.first.instance_url, DEMO_ID)
            .await
            .expose_secret(),
        first_token.expose_secret()
    );
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    for seen in worlds.second.request_log().entries() {
        assert!(
            !matches!(seen.auth, AuthSeen::Foreign),
            "the second world saw the first world's token: {seen:?}"
        );
    }
}

/// Spec §5.3: the second world goes away (its server stops). Account 1 stays live, keeps
/// its call, and its requests still reach the first world.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn second_world_down_does_not_disturb_the_first() {
    let worlds = worlds();
    let rig = Rig::start(&worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    rig.first_joins_hangout(first).await;
    live_sessions(&worlds.first, 1).await;
    let identified = worlds.first.gateway().identifies();
    let room_before = room_steps(&rig.room);

    let DevWorlds {
        first: first_world,
        second: second_world,
    } = worlds;
    second_world.gateway().drop_connections(false);
    drop(second_world);
    rig.wait_for("account 2 no longer live", |client| {
        !app_of(client, second).is_some_and(|app| {
            matches!(
                app.session.gateway,
                flaxative_core::GatewayState::Ready { .. }
            )
        })
    })
    .await;
    // The second world's reconnects fail for a while.
    tokio::time::sleep(Duration::from_secs(2)).await;

    first_world.request_log().clear();
    rig.open_general(first).await;
    assert!(
        requests_seen(&first_world, &format!("/channels/{}/", GENERAL.0))
            .await
            .iter()
            .all(|auth| *auth == AuthSeen::Own(DEMO_ID))
    );
    let client = rig.now();
    assert_eq!(client.accounts.len(), 2);
    assert!(app_of(&client, first).is_some_and(live));
    assert!(in_call(&client, first, hangout()), "{}", describe(&client));
    assert_eq!(client.machine.voice.owner, Some(first));
    assert!(rig.room.is_connected());
    assert_eq!(room_steps(&rig.room), room_before);
    assert_eq!(first_world.gateway().identifies(), identified);
    assert_eq!(first_world.gateway().live_connections(), 1);
    rig.handle.shutdown().await;
    only_own_tokens(&first_world);
}

/// The soundboard requests (`soundboard` in the path) `world` saw, as `METHOD path`.
fn soundboard_requests(world: &DevServer) -> Vec<String> {
    world
        .request_log()
        .entries()
        .into_iter()
        .filter(|seen| seen.path.contains("soundboard"))
        .map(|seen| format!("{} {}", seen.method, seen.path))
        .collect()
}

/// #1407 across accounts (`multi_soundboard`): account 1 on the fork-like first world, account
/// 2 on an upstream-like second world without the soundboard. Each account's
/// `Session::soundboard` is its own instance's answer: account 2's probe finds no soundboard
/// and account 2 sends nothing more of it, its call and its soundboard actions included,
/// while account 1 keeps its soundboard, the call panel's and the control bar's button
/// following the call's owner whichever account is in front.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn soundboard_fact_is_each_accounts_own() {
    use flaxative_core::SoundboardSupport;
    use flaxative_ui::screens::main::call::control_bar;
    use flaxative_ui::screens::main::voice_panel;

    let worlds = DevWorlds::spawn(&fixtures(), "multi_soundboard");
    worlds
        .second
        .voice_script()
        .set_media_server(SECOND_ROOM, SECOND_VOICE_TOKEN);
    let rig = Rig::start(&worlds.first);
    let (first, second) = rig.two_accounts(&worlds).await;
    let support =
        |client: &ClientSnapshot, key| app_of(client, key).map(|app| app.session.soundboard);
    rig.wait_for("each account's soundboard answer", |client| {
        support(client, first) == Some(SoundboardSupport::Supported)
            && support(client, second) == Some(SoundboardSupport::Unsupported)
    })
    .await;
    assert_eq!(
        soundboard_requests(&worlds.second),
        ["GET /api/v1/soundboard-default-sounds"],
        "account 2's one probe"
    );

    // Account 2 in its DM's call, in front: no button, and what it asks of the soundboard
    // sends nothing.
    rig.second_joins_its_dm(second).await;
    let client = rig.now();
    let app = app_of(&client, second).expect("account 2");
    assert!(!control_bar::model(app).soundboard);
    assert_eq!(app.session.soundboard, SoundboardSupport::Unsupported);
    rig.act(second, UserAction::OpenSoundboard).await;
    rig.act(
        second,
        UserAction::PlaySound {
            sound_id: Snowflake(1_554_260_000_000_000_101),
            source_guild_id: None,
        },
    )
    .await;

    // Account 1 takes the call to Hangout; account 2 stays in front. The panel drawn there is
    // account 1's, with account 1's soundboard button; account 1's own bar has it too.
    rig.first_joins_hangout(first).await;
    let client = rig.now();
    assert_eq!(client.front, Some(second));
    assert_eq!(client.machine.voice.owner, Some(first));
    let panel = voice_panel::elsewhere(&client).expect("the owner's panel");
    assert_eq!(panel.owner.as_ref().map(|owner| owner.key), Some(first));
    assert!(panel.soundboard.is_some(), "account 1's soundboard button");
    let app = app_of(&client, first).expect("account 1");
    assert!(control_bar::model(app).soundboard);
    assert!(voice_panel::model(app).is_some_and(|panel| panel.soundboard.is_some()));
    assert_eq!(
        support(&client, second),
        Some(SoundboardSupport::Unsupported),
        "account 1's answer does not reach account 2"
    );

    // Account 1's soundboard asks its own world.
    rig.act(first, UserAction::OpenSoundboard).await;
    let seen = requests_seen(
        &worlds.first,
        &format!("guilds/{}/soundboard-sounds", FORKED.0),
    )
    .await;
    assert!(
        seen.iter()
            .all(|auth| matches!(auth, AuthSeen::Own(id) if *id == DEMO_ID))
    );

    // Nothing more of the soundboard reached the second world: its one probe only.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        soundboard_requests(&worlds.second),
        ["GET /api/v1/soundboard-default-sounds"],
        "account 2 sent no soundboard request beyond its probe"
    );
    rig.handle.shutdown().await;
    only_own_tokens(&worlds.first);
    only_own_tokens(&worlds.second);
}
